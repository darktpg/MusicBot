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
use songbird::tracks::TrackHandle;
use songbird::Songbird;

use crate::config::Config;
use crate::logbuf::LogBuffer;
use crate::playlists;
use crate::queue::{Queue, QueuedTrack, RepeatMode, Requester, Source};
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
        } else if front {
            pl.queue.add_at(0, track);
            Some(1)
        } else {
            Some(pl.queue.add(track) + 1)
        }
    }

    fn spawn_start(self: &Arc<Self>, gid: u64, gen: u64) {
        let bot = self.clone();
        tokio::spawn(async move { bot.start_current(gid, gen).await });
    }

    /// Startet den aktuellen Track: yt-dlp (Info-JSON) → ffmpeg → songbird.
    async fn start_current(self: Arc<Self>, gid: u64, gen: u64) {
        let p = self.player(gid);
        let (track, offset, attempt, volume, paused) = {
            let pl = p.lock();
            let Some(cur) = pl.current.as_ref().filter(|c| c.gen == gen) else { return };
            (cur.track.clone(), cur.offset_ms, cur.attempt, pl.volume, pl.paused)
        };
        let Some(call) = self.songbird.get(GuildId::new(gid)) else {
            tracing::warn!("Guild {gid}: nicht verbunden, Wiedergabe abgebrochen");
            self.stop_and_clear(gid);
            return;
        };
        if attempt == 0 {
            // Info-JSON sicherstellen (meist schon vom Laden/Prefetch im Cache)
            if let Err(e) = self.ytdl.prefetch(&track.info).await {
                tracing::warn!("Guild {gid}: '{}' konnte nicht geladen werden: {e}", track.info.title);
                self.handle_failure(gid, gen, Some(e)).await;
                return;
            }
        }
        let input = self.ytdl.make_input(&track.info, offset, attempt >= 1).map_err(|e| e.to_string());
        let (input, errlog) = match input {
            Ok(i) => i,
            Err(e) => {
                tracing::warn!("Guild {gid}: '{}' konnte nicht geladen werden: {e}", track.info.title);
                self.handle_failure(gid, gen, Some(e)).await;
                return;
            }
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
        let ok = {
            let mut pl = p.lock();
            match pl.current.as_mut().filter(|c| c.gen == gen) {
                Some(cur) => {
                    cur.handle = Some(handle.clone());
                    cur.started_at = Instant::now();
                    cur.errlog = Some(errlog);
                    if offset == 0 || attempt > 0 {
                        pl.votes.clear();
                    }
                    true
                }
                None => false,
            }
        };
        if !ok {
            let _ = handle.stop();
            return;
        }
        tracing::info!("Guild {gid}: spielt '{}'", track.info.title);
        self.on_track_start(gid);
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

    fn on_track_start(self: &Arc<Self>, gid: u64) {
        self.update_presence();
        let bot = self.clone();
        tokio::spawn(async move { bot.ensure_panel(gid, None, false).await });
        // Nächsten Track vorab auflösen → schneller Übergang
        let next = self.player(gid).lock().queue.list.first().map(|t| t.info.clone());
        if let Some(info) = next {
            let bot = self.clone();
            tokio::spawn(async move {
                let _ = bot.ytdl.prefetch(&info).await;
            });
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

    /// Autoplay: nächsten ähnlichen Song über den YouTube-Mix (`list=RD<id>`) holen.
    pub async fn autoplay_next(self: &Arc<Self>, gid: u64) -> bool {
        // MUSICBOT_AUTOPLAY_ALONE=1: auch ohne Zuhörer (nur zum Testen)
        let alone_ok = std::env::var("MUSICBOT_AUTOPLAY_ALONE").is_ok();
        if !self.in_voice(gid) || (self.is_alone(gid) && !alone_ok) {
            tracing::info!("Guild {gid}: Autoplay übersprungen (nicht verbunden oder allein im Kanal)");
            return false;
        }
        let (seed, seed_info, recent): (Option<String>, Option<crate::queue::TrackInfo>, HashSet<String>) = {
            let p = self.player(gid);
            let pl = p.lock();
            let seed_t = pl.history.iter().find(|t| t.info.youtube_id.is_some()).map(|t| t.info.clone());
            let mut recent: HashSet<String> = pl.history.iter().filter_map(|t| t.info.youtube_id.clone()).collect();
            recent.extend(pl.queue.list.iter().filter_map(|t| t.info.youtube_id.clone()));
            (seed_t.as_ref().and_then(|t| t.youtube_id.clone()), seed_t, recent)
        };
        let Some(seed) = seed else {
            tracing::info!("Guild {gid}: Autoplay – kein YouTube-Song im Verlauf als Ausgangspunkt");
            return false;
        };
        let cfg = self.cfg();
        let usable = |t: &crate::queue::TrackInfo| {
            t.youtube_id.as_ref().map(|id| id != &seed && !recent.contains(id)).unwrap_or(false)
                && !cfg.is_too_long(t.duration_ms)
                && t.duration_ms.map(|d| d > 30_000 && d < 15 * 60_000).unwrap_or(false)
        };
        // 1. YouTube-Mix (ähnliche Songs)
        let url = format!("https://www.youtube.com/watch?v={seed}&list=RD{seed}");
        let mut pick = match self.ytdl.load(&url).await {
            Ok(crate::ytdl::LoadResult::Playlist { tracks, .. }) => tracks.into_iter().find(|t| usable(t)),
            Ok(_) => None,
            Err(e) => {
                tracing::warn!("Autoplay-Mix für {seed}: {e}");
                None
            }
        };
        // 2. Fallback (manche Videos haben keinen Mix): Suche nach Kanal bzw. Titel
        if pick.is_none() {
            let q = seed_info.as_ref().map(|t| t.author.clone().unwrap_or_else(|| t.title.clone())).unwrap_or_default();
            if !q.is_empty() {
                if let Ok(res) = self.ytdl.search("ytsearch", &q, 10).await {
                    pick = res.into_iter().find(|t| usable(t));
                }
            }
        }
        let Some(info) = pick else {
            tracing::info!("Guild {gid}: Autoplay – nichts Passendes gefunden");
            return false;
        };
        // Nur wenn inzwischen nichts anderes gestartet wurde
        if self.player(gid).lock().current.is_some() {
            return true;
        }
        tracing::info!("Guild {gid}: Autoplay → {}", info.title);
        let requester = Requester { id: 0, name: "Autoplay".into(), avatar: None };
        self.add_track(gid, QueuedTrack { info, requester, start_ms: 0 }, false);
        true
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
    }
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
