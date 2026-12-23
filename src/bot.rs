//! Zentraler Bot-Zustand und Player-Logik (ersetzt AudioHandler/PlayerManager/NowplayingHandler/
//! AloneInVoiceHandler des Originals).

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dashmap::DashMap;
use parking_lot::{Mutex, RwLock};
use serenity::all::{
    ActivityData, ChannelId, Colour, Context, CreateMessage, GuildId, MessageId, OnlineStatus, UserId,
};
use songbird::events::{Event, EventContext, EventHandler as VoiceEventHandler, TrackEvent};
use songbird::input::Input;
use songbird::tracks::TrackHandle;
use songbird::Songbird;

use crate::config::Config;
use crate::logbuf::LogBuffer;
use crate::playlists;
use crate::queue::{Queue, QueuedTrack, RepeatMode, Requester, Source, TrackInfo};
use crate::settings::SettingsManager;
use crate::util::{escape_md, filter};
use crate::ytdl::{ErrLog, Ytdl};

pub const PLAY_EMOJI: &str = "▶";
pub const PAUSE_EMOJI: &str = "⏸";

pub struct Current {
    pub track: QueuedTrack,
    pub handle: Option<TrackHandle>,
    /// Position, ab der ffmpeg gestartet wurde (Seek)
    pub offset_ms: u64,
    pub gen: u64,
    pub started_at: Instant,
    pub skipped: bool,
    /// 0 = gecachtes Info-JSON, 1 = yt-dlp extrahiert frisch
    pub attempt: u8,
    pub errlog: Option<ErrLog>,
    /// Schon in der Statistik gezählt (Seek/Retry zählen nicht erneut)
    pub counted: bool,
}

/// Vorgestarteter Stream für den nächsten Track (startet ~12 s vor Ende → lückenloser Übergang).
pub struct Preload {
    pub url: String,
    pub input: Input,
    pub errlog: ErrLog,
    pub at: Instant,
}

pub struct GuildPlayer {
    pub queue: Queue,
    pub default_queue: VecDeque<QueuedTrack>,
    pub current: Option<Current>,
    pub votes: HashSet<u64>,
    pub volume: u32,
    pub paused: bool,
    pub generation: u64,
    /// Kanal für Fehlermeldungen beim Abspielen
    pub last_channel: Option<ChannelId>,
    /// Zuletzt gespielt (neueste zuerst, max. 50)
    pub history: VecDeque<QueuedTrack>,
    pub preload: Option<Preload>,
    /// Autoplay: nächster Vorschlag (wird angezeigt und vorab geladen)
    pub autoplay_next: Option<QueuedTrack>,
    /// Weitere Kandidaten aus demselben Mix (für "anderer Vorschlag")
    pub autoplay_pool: Vec<TrackInfo>,
    /// Video-ID, zu der Vorschlag/Pool berechnet wurden
    pub autoplay_seed: Option<String>,
}

pub const HISTORY_MAX: usize = 50;

impl GuildPlayer {
    fn next_gen(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }
}

pub struct Bot {
    pub base: PathBuf,
    pub config_path: PathBuf,
    pub config: Arc<RwLock<Config>>,
    pub settings: SettingsManager,
    pub ytdl: Ytdl,
    pub songbird: Arc<Songbird>,
    pub players: DashMap<u64, Arc<Mutex<GuildPlayer>>>,
    pub ctx: RwLock<Option<Context>>,
    pub owner_id: AtomicU64,
    pub http: reqwest::Client,
    /// Player-Panel pro Server: (Kanal, Nachricht)
    pub panels: DashMap<u64, (ChannelId, MessageId)>,
    /// Zuletzt gesendeter Panel-Inhalt (um unnötige Edits zu sparen)
    pub panel_last: DashMap<u64, String>,
    pub userplaylists: crate::userdata::UserPlaylists,
    pub alone_since: DashMap<u64, Instant>,
    pub logs: LogBuffer,
    pub started: Instant,
    pub stats: crate::stats::Stats,
    /// Autoplay-Berechnung läuft gerade (pro Server)
    pub autoplay_busy: DashMap<u64, ()>,
}

/// Ergebnis von add_track: `None` = spielt sofort, `Some(i)` = Position (1-basiert) in der Queue.
pub type AddPos = Option<usize>;

impl Bot {
    pub fn cfg(&self) -> Config {
        self.config.read().clone()
    }

    pub fn ctx(&self) -> Option<Context> {
        self.ctx.read().clone()
    }

    pub fn owner(&self) -> u64 {
        self.owner_id.load(Ordering::Relaxed)
    }

    pub fn playlists_dir(&self) -> PathBuf {
        self.config.read().playlists_dir(&self.base)
    }

    pub fn player(&self, gid: u64) -> Arc<Mutex<GuildPlayer>> {
        self.players
            .entry(gid)
            .or_insert_with(|| {
                let s = self.settings.get(gid);
                Arc::new(Mutex::new(GuildPlayer {
                    queue: Queue::new(s.queue_type),
                    default_queue: VecDeque::new(),
                    current: None,
                    votes: HashSet::new(),
                    volume: s.volume.min(150),
                    paused: false,
                    generation: 0,
                    last_channel: None,
                    history: VecDeque::new(),
                    preload: None,
                    autoplay_next: None,
                    autoplay_pool: Vec::new(),
                    autoplay_seed: None,
                }))
            })
            .clone()
    }

    pub fn has_player(&self, gid: u64) -> bool {
        self.players.contains_key(&gid)
    }

    /// Sprachkanal, in dem der Bot laut Cache gerade ist.
    pub fn bot_voice_channel(&self, gid: u64) -> Option<ChannelId> {
        let ctx = self.ctx()?;
        let me = ctx.cache.current_user().id;
        let guild = ctx.cache.guild(GuildId::new(gid))?;
        guild.voice_states.get(&me).and_then(|v| v.channel_id)
    }

    pub fn in_voice(&self, gid: u64) -> bool {
        self.songbird.get(GuildId::new(gid)).is_some() && self.bot_voice_channel(gid).is_some()
    }

    /// Entspricht isMusicPlaying des Originals.
    pub fn is_playing(&self, gid: u64) -> bool {
        self.in_voice(gid) && self.player(gid).lock().current.is_some()
    }

    pub async fn join(&self, gid: u64, channel: ChannelId) -> Result<(), String> {
        match self.songbird.join(GuildId::new(gid), channel).await {
            Ok(call) => {
                let mut c = call.lock().await;
                let _ = c.deafen(true).await;
                Ok(())
            }
            Err(e) => {
                let _ = self.songbird.remove(GuildId::new(gid)).await;
                Err(e.to_string())
            }
        }
    }

    pub async fn leave(&self, gid: u64) {
        let _ = self.songbird.remove(GuildId::new(gid)).await;
        self.alone_since.remove(&gid);
    }

    /// Track einreihen; spielt sofort, wenn nichts läuft.
    pub fn add_track(self: &Arc<Self>, gid: u64, track: QueuedTrack, front: bool) -> AddPos {
        let p = self.player(gid);
        let mut pl = p.lock();
        if pl.current.is_none() {
            let gen = pl.next_gen();
            pl.current = Some(new_current(track, gen));
            drop(pl);
            self.spawn_start(gid, gen);
            None
        } else {
            let pos = if front {
                pl.queue.add_at(0, track);
                1
            } else {
                pl.queue.add(track) + 1
            };
            // Neuer "nächster" Track → Info-JSON sofort vorab holen
            if pos == 1 {
                if let Some(info) = pl.queue.list.first().map(|t| t.info.clone()) {
                    drop(pl);
                    let bot = self.clone();
                    tokio::spawn(async move {
                        let _ = bot.ytdl.prefetch(&info).await;
                    });
                }
            }
            Some(pos)
        }
    }

    fn spawn_start(self: &Arc<Self>, gid: u64, gen: u64) {
        let bot = self.clone();
        tokio::spawn(async move { bot.start_current(gid, gen).await });
    }

    /// Startet den aktuellen Track: vorgestarteter Stream oder yt-dlp (Info-JSON) → ffmpeg → Puffer → songbird.
    async fn start_current(self: Arc<Self>, gid: u64, gen: u64) {
        let p = self.player(gid);
        let t0 = Instant::now();
        let (track, offset, attempt, volume, paused, preload) = {
            let mut pl = p.lock();
            let Some(cur) = pl.current.as_ref().filter(|c| c.gen == gen) else { return };
            let (track, offset, attempt) = (cur.track.clone(), cur.offset_ms, cur.attempt);
            // Vorgestarteter Stream passt? (gleicher Song, von vorn, nicht zu alt)
            let pre = pl.preload.take().filter(|pr| {
                pr.url == track.info.url && offset == 0 && attempt == 0 && pr.at.elapsed() < Duration::from_secs(150)
            });
            (track, offset, attempt, pl.volume, pl.paused, pre)
        };
        let Some(call) = self.songbird.get(GuildId::new(gid)) else {
            tracing::warn!("Guild {gid}: nicht verbunden, Wiedergabe abgebrochen");
            self.stop_and_clear(gid);
            return;
        };
        let from_preload = preload.is_some();
        let (input, errlog) = match preload {
            Some(pr) => (pr.input, pr.errlog),
            None => match self.ytdl.open(&track.info, offset, attempt >= 1).await {
                Ok(x) => x,
                Err(e) => {
                    tracing::warn!("Guild {gid}: '{}' konnte nicht geladen werden: {e}", track.info.title);
                    self.handle_failure(gid, gen, Some(e)).await;
                    return;
                }
            },
        };
        // Generation erneut prüfen: während des Auflösens kann geskippt/gestoppt worden sein
        if p.lock().current.as_ref().map(|c| c.gen) != Some(gen) {
            return;
        }
        let handle = call.lock().await.play_only_input(input);
        let _ = handle.set_volume(volume as f32 / 100.0);
        if paused {
            let _ = handle.pause();
        }
        let h = EndHandler { bot: self.clone(), gid, gen };
        let _ = handle.add_event(Event::Track(TrackEvent::End), h.clone());
        let _ = handle.add_event(Event::Track(TrackEvent::Error), h);
        let (ok, count) = {
            let mut pl = p.lock();
            match pl.current.as_mut().filter(|c| c.gen == gen) {
                Some(cur) => {
                    cur.handle = Some(handle.clone());
                    cur.started_at = Instant::now();
                    cur.errlog = Some(errlog);
                    let count = !cur.counted;
                    cur.counted = true;
                    if offset == 0 || attempt > 0 {
                        pl.votes.clear();
                    }
                    (true, count)
                }
                None => (false, false),
            }
        };
        if !ok {
            let _ = handle.stop();
            return;
        }
        if count {
            self.stats.track_started(gid, &track);
        }
        tracing::info!(
            "Guild {gid}: spielt '{}' (Start nach {:?}{})",
            track.info.title,
            t0.elapsed(),
            if from_preload { ", vorgeladen" } else { "" }
        );
        self.on_track_start(gid, gen);
    }

    /// Wird von songbird bei Track-Ende/Fehler aufgerufen.
    pub async fn on_track_end(self: &Arc<Self>, gid: u64, gen: u64) {
        let p = self.player(gid);
        let (failed, skipped) = {
            let pl = p.lock();
            let Some(cur) = pl.current.as_ref().filter(|c| c.gen == gen) else { return };
            let played = cur.offset_ms + cur.started_at.elapsed().as_millis() as u64;
            let ran = cur.started_at.elapsed();
            // Sofortiges Ende ohne Skip = Stream konnte nicht gelesen werden
            let expected_long = cur.track.info.duration_ms.map(|d| d > played + 5000).unwrap_or(true);
            let errs = cur.errlog.as_ref().map(|l| !l.lock().is_empty()).unwrap_or(false);
            let failed = !cur.skipped && ran < Duration::from_secs(3) && expected_long
                || (!cur.skipped && errs && ran < Duration::from_secs(10) && expected_long);
            (failed, cur.skipped)
        };
        if failed {
            let msg = {
                let pl = p.lock();
                pl.current
                    .as_ref()
                    .and_then(|c| c.errlog.as_ref())
                    .and_then(|l| l.lock().last().cloned())
            };
            self.handle_failure(gid, gen, msg).await;
            return;
        }
        self.advance(gid, gen, !skipped).await;
    }

    /// Wiederholversuch bei Fehlern: einmal frisch extrahieren, dann überspringen.
    async fn handle_failure(self: &Arc<Self>, gid: u64, gen: u64, error: Option<String>) {
        let p = self.player(gid);
        let retry = {
            let mut pl = p.lock();
            let new_gen = pl.generation + 1;
            match pl.current.as_mut().filter(|c| c.gen == gen) {
                Some(cur) if cur.attempt < 1 && cur.track.info.source != Source::File => {
                    cur.attempt += 1;
                    cur.gen = new_gen;
                    cur.handle = None;
                    cur.errlog = None;
                    self.ytdl.forget(&cur.track.info.url);
                    Some(new_gen)
                }
                Some(_) => None,
                None => return,
            }
        };
        if let Some(new_gen) = retry {
            p.lock().generation = new_gen;
            tracing::info!("Guild {gid}: neuer Versuch (gen {new_gen})");
            self.spawn_start(gid, new_gen);
            return;
        }
        // Endgültig fehlgeschlagen → melden und weiter
        let (title, channel) = {
            let pl = p.lock();
            (pl.current.as_ref().map(|c| c.track.info.title.clone()).unwrap_or_default(), pl.last_channel)
        };
        let cfg = self.cfg();
        let text = format!(
            "{} Could not play **{}**{}",
            cfg.error,
            escape_md(&title),
            error.map(|e| format!(": `{}`", crate::util::truncate(&e, 300))).unwrap_or_default()
        );
        if let (Some(ch), Some(ctx)) = (channel, self.ctx()) {
            let _ = ch.send_message(&ctx.http, CreateMessage::new().content(filter(&text))).await;
        }
        self.advance(gid, gen, false).await;
    }

    /// Nächsten Track starten (onTrackEnd des Originals).
    async fn advance(self: &Arc<Self>, gid: u64, gen: u64, finished: bool) {
        let p = self.player(gid);
        let repeat = self.settings.get(gid).repeat_mode;
        let next_gen = {
            let mut pl = p.lock();
            let Some(cur) = pl.current.take_if(|c| c.gen == gen) else { return };
            push_history(&mut pl, &cur.track);
            if finished && repeat != RepeatMode::Off {
                let mut clone = cur.track.clone();
                clone.start_ms = 0;
                match repeat {
                    RepeatMode::All => {
                        pl.queue.add(clone);
                    }
                    _ => pl.queue.add_at(0, clone),
                }
            }
            let next = pl.queue.pull().or_else(|| pl.default_queue.pop_front());
            match next {
                Some(t) => {
                    let g = pl.next_gen();
                    pl.current = Some(new_current(t, g));
                    Some(g)
                }
                None => {
                    pl.next_gen();
                    None
                }
            }
        };
        match next_gen {
            Some(g) => self.spawn_start(gid, g),
            None => {
                if self.play_from_default(gid) {
                    return;
                }
                if self.settings.get(gid).autoplay {
                    // Vorab berechneter (und meist schon vorgeladener) Vorschlag → sofort weiter
                    if self.start_autoplay_candidate(gid) {
                        return;
                    }
                    let bot = self.clone();
                    tokio::spawn(async move {
                        if !bot.autoplay_next(gid).await {
                            bot.on_queue_empty(gid).await;
                        }
                    });
                    return;
                }
                self.on_queue_empty(gid).await;
            }
        }
    }

    async fn on_queue_empty(self: &Arc<Self>, gid: u64) {
        self.player(gid).lock().preload = None;
        self.update_presence();
        self.refresh_panel(gid).await;
        if let Some(call) = self.songbird.get(GuildId::new(gid)) {
            call.lock().await.stop();
        }
        if !self.config.read().stayinchannel {
            self.leave(gid).await;
        }
        self.player(gid).lock().paused = false;
    }

    /// Standard-Playlist laden, wenn die Queue leer ist (playFromDefault).
    pub fn play_from_default(self: &Arc<Self>, gid: u64) -> bool {
        let Some(name) = self.settings.get(gid).default_playlist else { return false };
        let Some(pl) = playlists::get(&self.playlists_dir(), &name) else { return false };
        if pl.items.is_empty() {
            return false;
        }
        let bot = self.clone();
        tokio::spawn(async move {
            let mut loaded = 0usize;
            let cfg = bot.cfg();
            let mut all = Vec::new();
            for item in &pl.items {
                match bot.ytdl.load_all(item).await {
                    Ok(tracks) => {
                        for info in tracks.into_iter().filter(|t| !cfg.is_too_long(t.duration_ms)) {
                            let qt = QueuedTrack { info, requester: Requester::default(), start_ms: 0 };
                            if loaded == 0 && !pl.shuffle {
                                bot.start_default(gid, qt);
                            } else {
                                all.push(qt);
                            }
                            loaded += 1;
                        }
                    }
                    Err(e) => tracing::warn!("Autoplaylist '{}': {item}: {e}", pl.name),
                }
                if !bot.in_voice(gid) {
                    return;
                }
            }
            if pl.shuffle {
                use rand::seq::SliceRandom;
                all.shuffle(&mut rand::thread_rng());
            }
            {
                let p = bot.player(gid);
                let mut g = p.lock();
                g.default_queue.extend(all);
            }
            let start = {
                let p = bot.player(gid);
                let mut g = p.lock();
                if g.current.is_none() {
                    g.default_queue.pop_front()
                } else {
                    None
                }
            };
            if let Some(t) = start {
                bot.start_default(gid, t);
            } else if loaded == 0 {
                bot.on_queue_empty(gid).await;
            }
        });
        true
    }

    fn start_default(self: &Arc<Self>, gid: u64, t: QueuedTrack) {
        let p = self.player(gid);
        let mut pl = p.lock();
        if pl.current.is_none() {
            let g = pl.next_gen();
            pl.current = Some(new_current(t, g));
            drop(pl);
            self.spawn_start(gid, g);
        } else {
            pl.default_queue.push_back(t);
        }
    }

    fn on_track_start(self: &Arc<Self>, gid: u64, gen: u64) {
        self.update_presence();
        let bot = self.clone();
        tokio::spawn(async move { bot.ensure_panel(gid, None, false).await });
        // Nächsten Track vorab auflösen → schneller Übergang
        if let Some(next) = self.next_preview(gid) {
            let bot = self.clone();
            tokio::spawn(async move {
                let _ = bot.ytdl.prefetch(&next.info).await;
            });
        }
        // Autoplay: Vorschlag schon jetzt berechnen, damit er angezeigt und vorgeladen werden kann
        if self.settings.get(gid).autoplay && self.player(gid).lock().queue.is_empty() {
            let bot = self.clone();
            tokio::spawn(async move { bot.refresh_autoplay(gid, false).await });
        }
        let bot = self.clone();
        tokio::spawn(async move { bot.preload_watch(gid, gen).await });
    }

    /// Was als Nächstes läuft (Repeat, Queue, Standard-Playlist, Autoplay-Vorschlag).
    pub fn next_preview(&self, gid: u64) -> Option<QueuedTrack> {
        let repeat = self.settings.get(gid).repeat_mode;
        let autoplay = self.settings.get(gid).autoplay;
        let p = self.player(gid);
        let pl = p.lock();
        if repeat == RepeatMode::Single {
            if let Some(c) = &pl.current {
                return Some(c.track.clone());
            }
        }
        if let Some(t) = pl.queue.list.first().or_else(|| pl.default_queue.front()) {
            return Some(t.clone());
        }
        if repeat == RepeatMode::All {
            if let Some(c) = &pl.current {
                return Some(c.track.clone());
            }
        }
        if autoplay {
            return pl.autoplay_next.clone();
        }
        None
    }

    /// Beobachtet den laufenden Track: ~40 s vor Ende Autoplay-Vorschlag sicherstellen, ~12 s vor Ende
    /// den Stream des nächsten Tracks vorstarten (yt-dlp + ffmpeg laufen schon, Puffer ist voll).
    async fn preload_watch(self: Arc<Self>, gid: u64, gen: u64) {
        let duration = {
            let p = self.player(gid);
            let pl = p.lock();
            match pl.current.as_ref().filter(|c| c.gen == gen) {
                Some(c) => c.track.info.duration_ms,
                None => return,
            }
        };
        let Some(duration) = duration.filter(|d| *d > 20_000) else { return };
        let mut autoplay_checked = false;
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if self.player(gid).lock().current.as_ref().map(|c| c.gen) != Some(gen) {
                return;
            }
            let remaining = duration.saturating_sub(self.position_ms(gid).await);
            if remaining < 40_000 && !autoplay_checked {
                autoplay_checked = true;
                let need = self.settings.get(gid).autoplay && {
                    let p = self.player(gid);
                    let pl = p.lock();
                    pl.queue.is_empty() && pl.default_queue.is_empty() && pl.autoplay_next.is_none()
                };
                if need {
                    self.refresh_autoplay(gid, false).await;
                }
            }
            if remaining < 12_000 {
                self.preload_next(gid).await;
                return;
            }
        }
    }

    async fn preload_next(self: &Arc<Self>, gid: u64) {
        let Some(next) = self.next_preview(gid) else { return };
        if next.start_ms != 0 || next.info.duration_ms.is_none() {
            return;
        }
        if self.player(gid).lock().preload.as_ref().map(|p| p.url == next.info.url).unwrap_or(false) {
            return;
        }
        match self.ytdl.open(&next.info, 0, false).await {
            Ok((input, errlog)) => {
                let p = self.player(gid);
                let mut pl = p.lock();
                // Nur behalten, wenn es immer noch der nächste ist und noch etwas läuft
                if pl.current.is_some() {
                    tracing::debug!("Guild {gid}: '{}' vorgestartet", next.info.title);
                    pl.preload = Some(Preload { url: next.info.url.clone(), input, errlog, at: Instant::now() });
                }
            }
            Err(e) => tracing::debug!("Guild {gid}: Vorstarten von '{}' fehlgeschlagen: {e}", next.info.title),
        }
    }

    /// Aktuellen Track beenden (skip/forceskip/skipto).
    pub fn skip(self: &Arc<Self>, gid: u64) {
        let p = self.player(gid);
        let (handle, gen) = {
            let mut pl = p.lock();
            let Some(cur) = pl.current.as_mut() else { return };
            cur.skipped = true;
            (cur.handle.clone(), cur.gen)
        };
        match handle {
            Some(h) => {
                let _ = h.stop();
            }
            None => {
                // Noch beim Laden → direkt weiter
                let bot = self.clone();
                tokio::spawn(async move { bot.advance(gid, gen, false).await });
            }
        }
    }

    /// Stoppt und leert alles (stopAndClear).
    pub fn stop_and_clear(&self, gid: u64) {
        let p = self.player(gid);
        let handle = {
            let mut pl = p.lock();
            pl.queue.clear();
            pl.default_queue.clear();
            pl.next_gen();
            pl.paused = false;
            pl.preload = None;
            pl.autoplay_next = None;
            pl.autoplay_pool.clear();
            pl.autoplay_seed = None;
            let cur = pl.current.take();
            if let Some(c) = &cur {
                push_history(&mut pl, &c.track);
            }
            cur.and_then(|c| c.handle)
        };
        if let Some(h) = handle {
            let _ = h.stop();
        }
        self.update_presence();
    }

    pub async fn position_ms(&self, gid: u64) -> u64 {
        let (handle, offset) = {
            let p = self.player(gid);
            let pl = p.lock();
            match pl.current.as_ref() {
                Some(c) => (c.handle.clone(), c.offset_ms),
                None => return 0,
            }
        };
        match handle {
            Some(h) => match h.get_info().await {
                Ok(info) => offset + info.position.as_millis() as u64,
                Err(_) => offset,
            },
            None => offset,
        }
    }

    /// Seek = ffmpeg mit neuer Startposition neu starten.
    pub fn seek(self: &Arc<Self>, gid: u64, ms: u64) {
        let p = self.player(gid);
        let (old, gen) = {
            let mut pl = p.lock();
            let g = pl.next_gen();
            let Some(cur) = pl.current.as_mut() else { return };
            cur.offset_ms = ms;
            cur.gen = g;
            cur.attempt = 0;
            (cur.handle.take(), g)
        };
        if let Some(h) = old {
            let _ = h.stop();
        }
        self.spawn_start(gid, gen);
    }

    pub fn set_paused(&self, gid: u64, paused: bool) {
        let p = self.player(gid);
        let mut pl = p.lock();
        pl.paused = paused;
        if let Some(h) = pl.current.as_ref().and_then(|c| c.handle.as_ref()) {
            let _ = if paused { h.pause() } else { h.play() };
        }
    }

    pub fn set_volume(&self, gid: u64, volume: u32) {
        let p = self.player(gid);
        let mut pl = p.lock();
        pl.volume = volume;
        if let Some(h) = pl.current.as_ref().and_then(|c| c.handle.as_ref()) {
            let _ = h.set_volume(volume as f32 / 100.0);
        }
        drop(pl);
        self.settings.update(gid, |s| s.volume = volume);
    }

    pub fn current_title(&self, gid: u64) -> Option<String> {
        self.player(gid).lock().current.as_ref().map(|c| c.track.info.title.clone())
    }

    pub fn current_requester(&self, gid: u64) -> Option<Requester> {
        self.player(gid).lock().current.as_ref().map(|c| c.track.requester.clone())
    }

    pub fn status_emoji(&self, gid: u64) -> &'static str {
        if self.player(gid).lock().paused {
            PAUSE_EMOJI
        } else {
            PLAY_EMOJI
        }
    }

    pub fn bot_colour(&self, gid: u64) -> Colour {
        let fallback = Colour::new(0x5865F2);
        let Some(ctx) = self.ctx() else { return fallback };
        let me = ctx.cache.current_user().id;
        let Some(guild) = ctx.cache.guild(GuildId::new(gid)) else { return fallback };
        let Some(member) = guild.members.get(&me) else { return fallback };
        member
            .roles
            .iter()
            .filter_map(|r| guild.roles.get(r))
            .filter(|r| r.colour.0 != 0)
            .max_by_key(|r| r.position)
            .map(|r| r.colour)
            .unwrap_or(fallback)
    }

    /// Vorheriger Titel aus dem Verlauf; der aktuelle wandert an den Anfang der Queue.
    pub fn previous(self: &Arc<Self>, gid: u64) -> Option<String> {
        let p = self.player(gid);
        let (old, g, title) = {
            let mut pl = p.lock();
            let prev = pl.history.pop_front()?;
            let g = pl.next_gen();
            let old = pl.current.take();
            if let Some(c) = &old {
                let mut t = c.track.clone();
                t.start_ms = 0;
                pl.queue.add_at(0, t);
            }
            let title = prev.info.title.clone();
            let mut prev = prev;
            prev.start_ms = 0;
            pl.current = Some(new_current(prev, g));
            (old.and_then(|c| c.handle), g, title)
        };
        if let Some(h) = old {
            let _ = h.stop();
        }
        self.spawn_start(gid, g);
        Some(title)
    }

    fn autoplay_allowed(&self, gid: u64) -> bool {
        // MUSICBOT_AUTOPLAY_ALONE=1: auch ohne Zuhörer (nur zum Testen)
        let alone_ok = std::env::var("MUSICBOT_AUTOPLAY_ALONE").is_ok();
        self.in_voice(gid) && (!self.is_alone(gid) || alone_ok)
    }

    /// Startet den vorab berechneten Autoplay-Vorschlag (falls vorhanden). `true` = läuft.
    fn start_autoplay_candidate(self: &Arc<Self>, gid: u64) -> bool {
        if !self.autoplay_allowed(gid) {
            return false;
        }
        let cand = {
            let p = self.player(gid);
            let mut pl = p.lock();
            if pl.current.is_some() {
                return true;
            }
            pl.autoplay_next.take()
        };
        let Some(t) = cand else { return false };
        tracing::info!("Guild {gid}: Autoplay → {} (vorbereitet)", t.info.title);
        self.add_track(gid, t, false);
        true
    }

    /// Autoplay-Vorschlag berechnen: ähnliche Songs zum aktuellen (bzw. letzten) YouTube-Song über den
    /// YouTube-Mix (Web-API, ~1 s). `reroll` = anderen Vorschlag aus demselben Mix nehmen.
    pub async fn refresh_autoplay(self: &Arc<Self>, gid: u64, reroll: bool) {
        if self.autoplay_busy.insert(gid, ()).is_some() {
            return;
        }
        self.refresh_autoplay_inner(gid, reroll).await;
        self.autoplay_busy.remove(&gid);
        crate::commands::music::touch_panel(self, gid);
    }

    async fn refresh_autoplay_inner(self: &Arc<Self>, gid: u64, reroll: bool) {
        let (seed_info, recent, old_seed, old_cand) = {
            let p = self.player(gid);
            let pl = p.lock();
            let seed = pl
                .current
                .as_ref()
                .map(|c| &c.track.info)
                .filter(|i| i.youtube_id.is_some())
                .or_else(|| pl.history.iter().map(|t| &t.info).find(|i| i.youtube_id.is_some()))
                .cloned();
            let mut recent: HashSet<String> = pl.history.iter().filter_map(|t| t.info.youtube_id.clone()).collect();
            recent.extend(pl.queue.list.iter().filter_map(|t| t.info.youtube_id.clone()));
            if let Some(c) = &pl.current {
                recent.extend(c.track.info.youtube_id.clone());
            }
            // Titel der letzten Songs – gegen "derselbe Song als Live/Remix/Lyrics-Video"
            let mut cores: Vec<String> = pl.history.iter().take(15).map(|t| title_core(&t.info.title)).collect();
            if let Some(c) = &pl.current {
                cores.push(title_core(&c.track.info.title));
            }
            cores.retain(|c| c.len() >= 4);
            (seed, (recent, cores), pl.autoplay_seed.clone(), pl.autoplay_next.clone())
        };
        let (recent, cores) = recent;
        let Some(seed_info) = seed_info else {
            tracing::info!("Guild {gid}: Autoplay – kein YouTube-Song als Ausgangspunkt");
            return;
        };
        let seed = seed_info.youtube_id.clone().unwrap_or_default();
        let cfg = self.cfg();
        let usable = |t: &TrackInfo| {
            let core = title_core(&t.title);
            t.youtube_id.as_ref().map(|id| id != &seed && !recent.contains(id)).unwrap_or(false)
                && !cfg.is_too_long(t.duration_ms)
                && t.duration_ms.map(|d| d > 30_000 && d < 15 * 60_000).unwrap_or(false)
                && !cores.iter().any(|c| core.contains(c.as_str()) || (core.len() >= 4 && c.contains(core.as_str())))
        };
        // Gleicher Ausgangspunkt und schon ein gültiger Vorschlag → nichts zu tun
        if !reroll && old_seed.as_deref() == Some(seed.as_str()) {
            if let Some(c) = &old_cand {
                if usable(&c.info) {
                    return;
                }
            }
        }
        let mut pool: Vec<TrackInfo> = if old_seed.as_deref() == Some(seed.as_str()) { self.player(gid).lock().autoplay_pool.clone() } else { Vec::new() };
        if pool.iter().filter(|t| usable(t)).count() == 0 {
            pool = match self.ytdl.related(&seed).await {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!("Autoplay-Mix für {seed}: {e}");
                    Vec::new()
                }
            };
            // Fallback (manche Videos haben keinen Mix): Suche nach Kanal bzw. Titel
            if pool.iter().filter(|t| usable(t)).count() == 0 {
                let q = seed_info.author.clone().unwrap_or_else(|| seed_info.title.clone());
                if let Ok(res) = self.ytdl.search("ytsearch", &q, 10).await {
                    pool.extend(res);
                }
            }
        }
        // Beim Neu-Würfeln den bisherigen Vorschlag überspringen
        let skip = if reroll { old_cand.as_ref().and_then(|c| c.info.youtube_id.clone()) } else { None };
        pool.retain(|t| usable(t) && t.youtube_id != skip);
        let pick = if pool.is_empty() { None } else { Some(pool.remove(0)) };
        let Some(info) = pick else {
            tracing::info!("Guild {gid}: Autoplay – nichts Passendes gefunden");
            let p = self.player(gid);
            let mut pl = p.lock();
            pl.autoplay_next = None;
            pl.autoplay_seed = Some(seed);
            return;
        };
        tracing::info!("Guild {gid}: Autoplay-Vorschlag: {}", info.title);
        {
            let p = self.player(gid);
            let mut pl = p.lock();
            pl.autoplay_next = Some(QueuedTrack { info: info.clone(), requester: autoplay_requester(), start_ms: 0 });
            pl.autoplay_pool = pool;
            pl.autoplay_seed = Some(seed);
            // Ein evtl. vorgestarteter Stream für den alten Vorschlag ist nutzlos
            if pl.preload.as_ref().map(|p| p.url != info.url).unwrap_or(false) && pl.queue.is_empty() {
                pl.preload = None;
            }
        }
        // Info-JSON vorab holen → Start ohne Wartezeit
        let bot = self.clone();
        tokio::spawn(async move {
            let _ = bot.ytdl.prefetch(&info).await;
        });
    }

    /// Autoplay, wenn nichts läuft (Queue leer, kein vorbereiteter Vorschlag): berechnen und starten.
    pub async fn autoplay_next(self: &Arc<Self>, gid: u64) -> bool {
        if !self.autoplay_allowed(gid) {
            tracing::info!("Guild {gid}: Autoplay übersprungen (nicht verbunden oder allein im Kanal)");
            return false;
        }
        if self.start_autoplay_candidate(gid) {
            return true;
        }
        self.refresh_autoplay(gid, false).await;
        self.start_autoplay_candidate(gid)
    }

    /// Nach dem Einschalten von Autoplay: Vorschlag berechnen bzw. sofort losspielen.
    pub fn on_autoplay_toggled(self: &Arc<Self>, gid: u64) {
        let on = self.settings.get(gid).autoplay;
        let bot = self.clone();
        if !on {
            let p = self.player(gid);
            let mut pl = p.lock();
            pl.autoplay_next = None;
            if pl.queue.is_empty() {
                pl.preload = None;
            }
            return;
        }
        let idle = self.player(gid).lock().current.is_none();
        tokio::spawn(async move {
            if idle {
                if bot.in_voice(gid) {
                    bot.autoplay_next(gid).await;
                }
            } else {
                bot.refresh_autoplay(gid, false).await;
            }
        });
    }

    /// Statistik-Tick: alle Server, in denen der Bot im Sprachkanal ist.
    pub async fn stats_tick(&self) {
        let Some(ctx) = self.ctx() else { return };
        let me = ctx.cache.current_user().id;
        let gids: Vec<u64> = self.players.iter().map(|e| *e.key()).collect();
        for gid in gids {
            let Some(ch) = self.bot_voice_channel(gid) else { continue };
            if self.songbird.get(GuildId::new(gid)).is_none() {
                continue;
            }
            let (playing, track) = {
                let p = self.player(gid);
                let pl = p.lock();
                let playing = !pl.paused && pl.current.as_ref().map(|c| c.handle.is_some()).unwrap_or(false);
                (playing, pl.current.as_ref().map(|c| (c.track.info.url.clone(), c.track.requester.id)))
            };
            let sample = {
                let Some(guild) = ctx.cache.guild(GuildId::new(gid)) else { continue };
                let members = guild
                    .voice_states
                    .values()
                    .filter(|vs| vs.channel_id == Some(ch) && vs.user_id != me)
                    .filter_map(|vs| {
                        let m = guild.members.get(&vs.user_id).cloned().or_else(|| vs.member.clone())?;
                        if m.user.bot {
                            return None;
                        }
                        let name = m.nick.clone().or_else(|| m.user.global_name.clone()).unwrap_or_else(|| m.user.name.clone());
                        Some((vs.user_id.get(), name, Some(m.face()), !(vs.deaf || vs.self_deaf)))
                    })
                    .collect();
                crate::stats::Sample {
                    gid,
                    guild_name: guild.name.clone(),
                    channel: ch.get(),
                    channel_name: guild.channels.get(&ch).map(|c| c.name.clone()).unwrap_or_default(),
                    playing,
                    members,
                    track,
                }
            };
            self.stats.record(&sample);
        }
    }

    /// Presence: Song im Status (songinstatus) oder konfiguriertes Spiel.
    pub fn update_presence(&self) {
        let Some(ctx) = self.ctx() else { return };
        let cfg = self.cfg();
        let status = parse_status(&cfg.status).unwrap_or(OnlineStatus::Online);
        if cfg.songinstatus {
            let playing: Vec<u64> = self
                .players
                .iter()
                .filter(|e| e.value().lock().current.is_some() && self.in_voice(*e.key()))
                .map(|e| *e.key())
                .collect();
            if playing.len() == 1 {
                if let Some(title) = self.current_title(playing[0]) {
                    ctx.set_presence(Some(ActivityData::listening(crate::util::truncate(&title, 120))), status);
                    return;
                }
            }
        }
        ctx.set_presence(parse_game(&cfg.game), status);
    }

    /// Alone-Handler: prüfen, ob der Bot allein im Kanal ist.
    pub fn check_alone(&self, gid: u64) {
        if self.config.read().alonetimeuntilstop <= 0 || !self.has_player(gid) {
            return;
        }
        let alone = self.is_alone(gid);
        if alone {
            self.alone_since.entry(gid).or_insert_with(Instant::now);
        } else {
            self.alone_since.remove(&gid);
        }
    }

    pub fn is_alone(&self, gid: u64) -> bool {
        let Some(ch) = self.bot_voice_channel(gid) else { return false };
        let Some(ctx) = self.ctx() else { return false };
        let Some(guild) = ctx.cache.guild(GuildId::new(gid)) else { return false };
        !guild.voice_states.values().any(|vs| {
            vs.channel_id == Some(ch)
                && !(vs.deaf || vs.self_deaf)
                && !guild
                    .members
                    .get(&vs.user_id)
                    .map(|m| m.user.bot)
                    .or_else(|| vs.member.as_ref().map(|m| m.user.bot))
                    .unwrap_or(false)
                && vs.user_id != ctx.cache.current_user().id
        })
    }

    pub async fn alone_tick(&self) {
        let limit = self.config.read().alonetimeuntilstop;
        if limit <= 0 {
            return;
        }
        let expired: Vec<u64> = self
            .alone_since
            .iter()
            .filter(|e| e.value().elapsed().as_secs() as i64 >= limit)
            .map(|e| *e.key())
            .collect();
        for gid in expired {
            tracing::info!("Guild {gid}: allein im Kanal → stoppe");
            self.stop_and_clear(gid);
            self.leave(gid).await;
        }
    }

    pub fn is_owner(&self, user: UserId) -> bool {
        user.get() == self.owner()
    }
}

fn push_history(pl: &mut GuildPlayer, t: &QueuedTrack) {
    // Doppelte direkt hintereinander vermeiden (z.B. Repeat Single)
    if pl.history.front().map(|h| h.info.url == t.info.url).unwrap_or(false) {
        return;
    }
    pl.history.push_front(t.clone());
    pl.history.truncate(HISTORY_MAX);
}

fn new_current(track: QueuedTrack, gen: u64) -> Current {
    Current {
        offset_ms: track.start_ms,
        track,
        handle: None,
        gen,
        started_at: Instant::now(),
        skipped: false,
        attempt: 0,
        errlog: None,
        counted: false,
    }
}

/// Kern eines Songtitels zum Vergleichen: klein, ohne (…)/[…], ohne "official video" o.ä.
/// "The Weeknd - Save Your Tears (Official Music Video)" → "the weeknd - save your tears"
pub fn title_core(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in title.to_lowercase().chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let out = out.split(['|', '/']).next().unwrap_or("").to_string();
    let mut out = out.replace("official music video", "").replace("official video", "").replace("official audio", "").replace("lyrics", "").replace("lyric video", "");
    out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    out.trim_matches(|c: char| !c.is_alphanumeric()).to_string()
}

pub fn autoplay_requester() -> Requester {
    Requester { id: 0, name: "Autoplay".into(), avatar: None }
}

#[derive(Clone)]
struct EndHandler {
    bot: Arc<Bot>,
    gid: u64,
    gen: u64,
}

#[async_trait]
impl VoiceEventHandler for EndHandler {
    async fn act(&self, _ctx: &EventContext<'_>) -> Option<Event> {
        let (bot, gid, gen) = (self.bot.clone(), self.gid, self.gen);
        tokio::spawn(async move { bot.on_track_end(gid, gen).await });
        None
    }
}

pub fn parse_status(s: &str) -> Option<OnlineStatus> {
    match s.trim().to_uppercase().as_str() {
        "ONLINE" => Some(OnlineStatus::Online),
        "IDLE" => Some(OnlineStatus::Idle),
        "DND" => Some(OnlineStatus::DoNotDisturb),
        "INVISIBLE" => Some(OnlineStatus::Invisible),
        _ => None,
    }
}

/// "Playing X" / "Listening to X" / "Watching X" / "Competing in X" / DEFAULT / NONE.
pub fn parse_game(game: &str) -> Option<ActivityData> {
    let g = game.trim();
    let lower = g.to_lowercase();
    if g.is_empty() || lower == "none" {
        return None;
    }
    if lower == "default" {
        return Some(ActivityData::listening("/play"));
    }
    if let Some(rest) = strip_ci(g, "listening to ").or_else(|| strip_ci(g, "listening ")) {
        return Some(ActivityData::listening(rest));
    }
    if let Some(rest) = strip_ci(g, "watching ") {
        return Some(ActivityData::watching(rest));
    }
    if let Some(rest) = strip_ci(g, "competing in ").or_else(|| strip_ci(g, "competing ")) {
        return Some(ActivityData::competing(rest));
    }
    if let Some(rest) = strip_ci(g, "playing ") {
        return Some(ActivityData::playing(rest));
    }
    Some(ActivityData::playing(g))
}

fn strip_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|p| p.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

#[cfg(test)]
mod tests {
    use super::title_core;

    #[test]
    fn title_cores() {
        assert_eq!(title_core("The Weeknd - Save Your Tears (Official Music Video)"), "the weeknd - save your tears");
        assert_eq!(title_core("The Weeknd - Save Your Tears / In Your Eyes (Live on The 2020 AMAs)"), "the weeknd - save your tears");
        assert_eq!(title_core("Daft Punk - Around the World [Official Audio]"), "daft punk - around the world");
    }
}
