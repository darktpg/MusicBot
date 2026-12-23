//! MusicBot – Rust-Neuschreibung von JMusicBot.
//! Start: `./musicbot` im Bot-Ordner (config.toml, token.env, Playlists/, bin/ liegen daneben).

mod bot;
mod commands;
mod config;
mod logbuf;
mod innertube;
mod lyrics;
mod panel;
mod playlists;
mod queue;
mod selftest;
mod settings;
mod stats;
mod stream;
mod update;
mod userdata;
mod util;
mod web;
mod ytdl;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use parking_lot::{Mutex, RwLock};
use serenity::all::{
    AutocompleteChoice, Client, Context, CreateAutocompleteResponse, CreateInteractionResponse,
    CreateMessage, EventHandler, GatewayIntents, Guild, Interaction,
    Permissions, Ready, UserId, VoiceState,
};
use songbird::{SerenityInit, Songbird};

use crate::bot::Bot;
use crate::config::Config;

struct Handler {
    bot: Arc<Bot>,
    tasks_started: AtomicBool,
    autoplay_done: Mutex<HashSet<u64>>,
}

#[serenity::async_trait]
impl EventHandler for Handler {
    async fn ready(&self, ctx: Context, ready: Ready) {
        *self.bot.ctx.write() = Some(ctx.clone());
        tracing::info!("Eingeloggt als {} ({}) – {} Server", ready.user.name, ready.user.id, ready.guilds.len());
        detect_owner(&self.bot, &ctx).await;
        self.bot.update_presence();
        // Alte globale Commands entfernen – wir registrieren pro Server (sofort verfügbar)
        if let Err(e) = serenity::all::Command::set_global_commands(&ctx.http, vec![]).await {
            tracing::warn!("Globale Commands konnten nicht geleert werden: {e}");
        }
        let perms = Permissions::VIEW_CHANNEL
            | Permissions::SEND_MESSAGES
            | Permissions::EMBED_LINKS
            | Permissions::READ_MESSAGE_HISTORY
            | Permissions::USE_EXTERNAL_EMOJIS
            | Permissions::CONNECT
            | Permissions::SPEAK;
        let invite = format!(
            "https://discord.com/oauth2/authorize?client_id={}&scope=bot+applications.commands&permissions={}",
            ready.application.id,
            perms.bits()
        );
        if ready.guilds.is_empty() {
            tracing::warn!("Der Bot ist auf keinem Server! Einladen mit: {invite}");
        } else {
            tracing::info!("Einladungslink: {invite}");
        }
        if !self.tasks_started.swap(true, Ordering::SeqCst) {
            start_background_tasks(self.bot.clone());
        }
    }

    async fn guild_create(&self, ctx: Context, guild: Guild, _is_new: Option<bool>) {
        let gid = guild.id;
        // MUSICBOT_DEV_GUILD=<id>: Befehle nur auf diesem Server registrieren (Entwicklung)
        let dev = std::env::var("MUSICBOT_DEV_GUILD").ok().and_then(|v| v.parse::<u64>().ok());
        if dev.map(|d| d == gid.get()).unwrap_or(true) {
            match gid.set_commands(&ctx.http, commands::definitions()).await {
                Ok(cmds) => tracing::info!("{} Slash-Commands auf '{}' registriert", cmds.len(), guild.name),
                Err(e) => tracing::error!("Slash-Commands auf '{}' fehlgeschlagen: {e}", guild.name),
            }
        }
        // Autoplaylist beim Start (wie Listener.onReady des Originals)
        if !self.autoplay_done.lock().insert(gid.get()) {
            return;
        }
        let s = self.bot.settings.get(gid.get());
        if s.default_playlist.is_some() && s.voice_channel_id != 0 {
            let bot = self.bot.clone();
            tokio::spawn(async move {
                let ch = serenity::all::ChannelId::new(s.voice_channel_id);
                if bot.join(gid.get(), ch).await.is_ok() && !bot.play_from_default(gid.get()) {
                    bot.leave(gid.get()).await;
                }
            });
        }
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        match interaction {
            Interaction::Command(cmd) => {
                let bot = self.bot.clone();
                tokio::spawn(commands::dispatch(bot, ctx, cmd));
            }
            Interaction::Autocomplete(ac) => autocomplete(&self.bot, &ctx, ac).await,
            // "m_…"-Buttons gehören zu laufenden Menüs (Collector)
            Interaction::Component(ci) if ci.data.custom_id.starts_with("p_") => {
                let bot = self.bot.clone();
                tokio::spawn(async move { commands::player::panel_button(&bot, &ctx, ci).await });
            }
            _ => {}
        }
    }

    async fn voice_state_update(&self, ctx: Context, _old: Option<VoiceState>, new: VoiceState) {
        let Some(gid) = new.guild_id else { return };
        let me = ctx.cache.current_user().id;
        if new.user_id == me && new.channel_id.is_none() {
            // Bot wurde getrennt (gekickt oder selbst verlassen)
            if self.bot.players.get(&gid.get()).map(|p| p.lock().current.is_some()).unwrap_or(false) {
                tracing::info!("Guild {gid}: Voice-Verbindung getrennt → Queue geleert");
                self.bot.stop_and_clear(gid.get());
                let _ = self.bot.songbird.remove(gid).await;
            }
        }
        self.bot.check_alone(gid.get());
    }
}

/// Owner aus config oder automatisch über die Discord-API.
async fn detect_owner(bot: &Arc<Bot>, ctx: &Context) {
    let cfg_owner = bot.config.read().owner;
    if cfg_owner != 0 {
        bot.owner_id.store(cfg_owner, Ordering::Relaxed);
        return;
    }
    match ctx.http.get_current_application_info().await {
        Ok(info) => {
            let id = info
                .team
                .as_ref()
                .map(|t| t.owner_user_id.get())
                .or_else(|| info.owner.as_ref().map(|o| o.id.get()))
                .unwrap_or(0);
            bot.owner_id.store(id, Ordering::Relaxed);
            tracing::info!("Owner automatisch erkannt: {id}");
        }
        Err(e) => tracing::warn!("Owner konnte nicht ermittelt werden: {e}"),
    }
}

/// YouTube-Treffer fürs Autocomplete (Discord gibt uns 3 s). Kurzzeit-Cache, weil Discord beim Tippen
/// viele Anfragen schickt und beim Zurücklöschen dieselben Begriffe wiederkommen.
async fn autocomplete_videos(bot: &Arc<Bot>, query: &str) -> Option<Vec<queue::TrackInfo>> {
    type Cache = Mutex<std::collections::HashMap<String, (Instant, Vec<queue::TrackInfo>)>>;
    static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = query.to_lowercase();
    if let Some((at, r)) = cache.lock().get(&key) {
        if at.elapsed() < Duration::from_secs(600) {
            return Some(r.clone());
        }
    }
    let res = tokio::time::timeout(Duration::from_millis(2300), innertube::search(&bot.http, query, 10)).await.ok()?.ok()?;
    let mut c = cache.lock();
    if c.len() > 300 {
        c.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(600));
        if c.len() > 300 {
            c.clear();
        }
    }
    c.insert(key, (Instant::now(), res.clone()));
    Some(res)
}

/// Auswahl-Eintrag für einen Song: "Titel — Kanal (3:45)", Wert = kurzer Link.
fn track_choice(prefix: &str, t: &queue::TrackInfo) -> Option<AutocompleteChoice> {
    let value = match &t.youtube_id {
        Some(id) => format!("https://youtu.be/{id}"),
        None => t.url.clone(),
    };
    if value.is_empty() || value.len() > 100 {
        return None;
    }
    let mut suffix = String::new();
    if let Some(a) = t.author.as_deref().filter(|a| !a.is_empty()) {
        suffix.push_str(&format!(" — {a}"));
    }
    if t.duration_ms.is_some() {
        suffix.push_str(&format!(" ({})", util::format_time(t.duration_ms)));
    }
    let room = 100usize.saturating_sub(prefix.chars().count() + suffix.chars().count()).max(20);
    let name = util::truncate(&format!("{prefix}{}{suffix}", util::truncate(&t.title, room)), 100);
    Some(AutocompleteChoice::new(name, value))
}

async fn autocomplete(bot: &Arc<Bot>, ctx: &Context, ac: serenity::all::CommandInteraction) {
    let Some(focused) = ac.data.autocomplete() else { return };
    let value = focused.value.trim().to_string();
    let gid = ac.guild_id.map(|g| g.get()).unwrap_or(0);
    let mut choices: Vec<AutocompleteChoice> = Vec::new();
    let cut = |s: &str| util::truncate(s, 100);
    // gewählte Aktion der gruppierten Befehle (/queue, /player, /playlist, /owner)
    let action = ac.data.options.iter().find(|o| o.name == "action").and_then(|o| o.value.as_str()).unwrap_or("").to_string();
    let lower = value.to_lowercase();
    let server_lists = |choices: &mut Vec<AutocompleteChoice>, prefix: &str| {
        for n in playlists::names(&bot.playlists_dir()).into_iter().filter(|n| n.to_lowercase().contains(&lower)).take(25) {
            choices.push(AutocompleteChoice::new(cut(&format!("🖥 {n}")), cut(&format!("{prefix}{n}"))));
        }
    };
    let own_lists = |choices: &mut Vec<AutocompleteChoice>| {
        for (n, c) in bot.userplaylists.names(ac.user.id.get()).into_iter().filter(|(n, _)| n.to_lowercase().contains(&lower)) {
            choices.push(AutocompleteChoice::new(cut(&format!("👤 {n} ({c})")), cut(&format!("u:{n}"))));
        }
    };
    let fixed = |choices: &mut Vec<AutocompleteChoice>, items: &[(&str, &str)]| {
        for (label, v) in items {
            if lower.is_empty() || label.to_lowercase().contains(&lower) || v.contains(&lower) {
                choices.push(AutocompleteChoice::new(*label, *v));
            }
        }
    };
    match (ac.data.name.as_str(), focused.name) {
        // Songeingabe: echte YouTube-Treffer zur Auswahl. Wer nichts auswählt und abschickt, bekommt
        // wie bisher die Suche nach dem getippten Text (erster Eintrag = genau dieser Text).
        ("play", "query") | ("playlist", "query") => {
            if ytdl::looks_like_url(&value) {
                if value.len() <= 100 {
                    choices.push(AutocompleteChoice::new(cut(&value), value.clone()));
                }
            } else if value.is_empty() {
                // noch nichts getippt → zuletzt gespielt / aktueller Autoplay-Mix
                let p = bot.player(gid);
                let pl = p.lock();
                let mut seen = HashSet::new();
                let recent = pl.history.iter().map(|q| &q.info).chain(pl.autoplay_pool.iter());
                for t in recent {
                    if seen.insert(t.url.clone()) {
                        let prefix = if pl.history.iter().any(|q| q.info.url == t.url) { "🕘 " } else { "📻 " };
                        if let Some(c) = track_choice(prefix, t) {
                            choices.push(c);
                        }
                    }
                    if choices.len() >= 15 {
                        break;
                    }
                }
            } else {
                choices.push(AutocompleteChoice::new(cut(&format!("🔎 {value}")), cut(&value)));
                match autocomplete_videos(bot, &value).await {
                    Some(res) if !res.is_empty() => {
                        choices.extend(res.iter().filter_map(|t| track_choice("▶ ", t)));
                    }
                    _ => {
                        for sug in ytdl::youtube_suggestions(&bot.http, &value).await.into_iter().take(10) {
                            if sug != value {
                                choices.push(AutocompleteChoice::new(cut(&format!("🔎 {sug}")), cut(&sug)));
                            }
                        }
                    }
                }
            }
        }
        // /search zeigt danach selbst eine Trefferliste → hier Suchvorschläge (Text)
        ("search", "query") => {
            if !value.is_empty() && !ytdl::looks_like_url(&value) {
                choices.push(AutocompleteChoice::new(cut(&value), cut(&value)));
                for s in ytdl::youtube_suggestions(&bot.http, &value).await.into_iter().take(10) {
                    if s != value {
                        choices.push(AutocompleteChoice::new(cut(&s), cut(&s)));
                    }
                }
            }
        }
        ("play", "playlist") => {
            own_lists(&mut choices);
            server_lists(&mut choices, "s:");
        }
        ("playlist", "name") => {
            own_lists(&mut choices);
            if action == "play" {
                server_lists(&mut choices, "s:");
            }
        }
        ("owner", "name") => server_lists(&mut choices, ""),
        ("owner", "value") if action == "setstatus" => {
            fixed(&mut choices, &[("🟢 Online", "ONLINE"), ("🌙 Abwesend", "IDLE"), ("⛔ Bitte nicht stören", "DND"), ("👻 Unsichtbar", "INVISIBLE")])
        }
        ("player", "value") => match action.as_str() {
            "volume" => {
                let cur = bot.player(gid).lock().volume;
                choices.push(AutocompleteChoice::new(format!("Aktuell: {cur}"), cur.to_string()));
                fixed(&mut choices, &[("25", "25"), ("50", "50"), ("75", "75"), ("100 (normal)", "100"), ("125", "125"), ("150 (max)", "150")]);
            }
            "repeat" => fixed(&mut choices, &[("Aus", "off"), ("🔁 Ganze Warteschlange", "all"), ("🔂 Aktueller Song", "single")]),
            "autoplay" => fixed(&mut choices, &[("An", "an"), ("Aus", "aus")]),
            "seek" => {
                if !value.is_empty() {
                    choices.push(AutocompleteChoice::new(cut(&value), cut(&value)));
                }
                fixed(&mut choices, &[("+30 s vor", "+30"), ("−30 s zurück", "-30"), ("+1 min vor", "+1:00"), ("Zum Anfang", "0")]);
            }
            _ => {}
        },
        ("queue", "position") => {
            if action == "remove" {
                choices.push(AutocompleteChoice::new("ALL – alle deine Songs", "ALL"));
            }
            let p = bot.player(gid);
            let pl = p.lock();
            for (i, t) in pl.queue.list.iter().enumerate() {
                let label = format!("{}. {}", i + 1, t.info.title);
                if lower.is_empty() || label.to_lowercase().contains(&lower) {
                    choices.push(AutocompleteChoice::new(cut(&label), (i + 1).to_string()));
                }
                if choices.len() >= 25 {
                    break;
                }
            }
        }
        _ => {}
    }
    choices.truncate(25);
    let _ = ac
        .create_response(&ctx.http, CreateInteractionResponse::Autocomplete(CreateAutocompleteResponse::new().set_choices(choices)))
        .await;
}

fn start_background_tasks(bot: Arc<Bot>) {
    // Player-Panels + Alone-Timer alle 5 Sekunden
    let b = bot.clone();
    tokio::spawn(async move {
        let mut iv = tokio::time::interval(Duration::from_secs(5));
        loop {
            iv.tick().await;
            b.update_panels().await;
            b.alone_tick().await;
        }
    });
    // Statistik: alle 10 s zählen, jede Minute speichern
    let b = bot.clone();
    tokio::spawn(async move {
        let mut iv = tokio::time::interval(Duration::from_secs(stats::TICK));
        iv.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut n = 0u64;
        loop {
            iv.tick().await;
            b.stats_tick().await;
            n += 1;
            if n % 6 == 0 {
                let b2 = b.clone();
                let _ = tokio::task::spawn_blocking(move || b2.stats.save()).await;
            }
        }
    });
    // yt-dlp aktuell halten (YouTube ändert sich ständig)
    let b = bot.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30)).await;
        loop {
            let managed = b.ytdl.binary().starts_with(b.base.join("bin"));
            if b.cfg().updatealerts && managed {
                match b.ytdl.self_update().await {
                    Ok(out) => {
                        tracing::info!("yt-dlp Update-Check: {}", out.lines().last().unwrap_or(""));
                        if out.contains("Updated yt-dlp to") || out.contains("Updating to") {
                            notify_owner(&b, &format!("🔄 yt-dlp wurde aktualisiert:\n```\n{}\n```", util::truncate(&out, 1500)))
                                .await;
                        }
                    }
                    Err(e) => tracing::warn!("yt-dlp Update fehlgeschlagen: {e}"),
                }
            }
            tokio::time::sleep(Duration::from_secs(24 * 3600)).await;
        }
    });
}

pub async fn notify_owner(bot: &Bot, text: &str) {
    let (Some(ctx), owner) = (bot.ctx(), bot.owner()) else { return };
    if owner == 0 {
        return;
    }
    if let Ok(dm) = UserId::new(owner).create_dm_channel(&ctx.http).await {
        let _ = dm.send_message(&ctx.http, CreateMessage::new().content(text)).await;
    }
}

fn base_dir() -> PathBuf {
    // Arbeitsverzeichnis = Bot-Ordner (systemd setzt WorkingDirectory)
    std::env::var("MUSICBOT_HOME").map(PathBuf::from).unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| ".".into()))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let base = base_dir();
    let _ = update::exe_path();
    if std::env::args().nth(1).as_deref() == Some("version") {
        println!("{}", update::version_string());
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("selftest") {
        return selftest::run(base, std::env::args().skip(2).collect()).await;
    }
    let config_path = base.join("config.toml");
    let mut cfg = Config::load(&config_path)?;

    let logs = logbuf::LogBuffer::default();
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(format!(
            "warn,musicbot={lvl},songbird=warn,serenity=warn",
            lvl = if cfg.loglevel.is_empty() { "info" } else { &cfg.loglevel }
        ))
    });
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(logs.clone()).with_ansi(false).init();

    tracing::info!("MusicBot {} startet in {}", env!("CARGO_PKG_VERSION"), base.display());

    if cfg.web.password.is_empty() {
        cfg.web.password = config::random_password();
        cfg.save(&config_path)?;
        tracing::info!("Dashboard-Passwort wurde generiert (steht in config.toml unter [web])");
    }

    let token = cfg.resolve_token(&base);
    let config = Arc::new(RwLock::new(cfg.clone()));
    let songbird = Songbird::serenity();
    let bot = Arc::new(Bot {
        base: base.clone(),
        config_path: config_path.clone(),
        config: config.clone(),
        settings: settings::SettingsManager::load(base.join("serversettings.json")),
        ytdl: ytdl::Ytdl::new(base.clone(), config.clone()),
        songbird: songbird.clone(),
        players: DashMap::new(),
        ctx: RwLock::new(None),
        owner_id: AtomicU64::new(cfg.owner),
        http: reqwest::Client::builder().timeout(Duration::from_secs(15)).build()?,
        panels: DashMap::new(),
        panel_last: DashMap::new(),
        userplaylists: userdata::UserPlaylists::load(base.join("userplaylists.json")),
        alone_since: DashMap::new(),
        logs,
        started: Instant::now(),
        stats: stats::Stats::load(base.join("stats.json")),
        autoplay_busy: DashMap::new(),
    });

    tracing::info!("yt-dlp: {} ({})", bot.ytdl.version().await, bot.ytdl.binary().display());

    if cfg.web.enabled {
        web::start(bot.clone());
    }

    let Some(token) = token else {
        tracing::error!("Kein Bot-Token gefunden! Trage ihn in token.env ein (token = ...) oder im Dashboard.");
        // Dashboard weiterlaufen lassen, damit der Token dort gesetzt werden kann
        futures_park().await;
        return Ok(());
    };

    // Nur nicht-privilegierte Intents nötig (Slash-Commands brauchen keinen Message-Content)
    let intents = GatewayIntents::GUILDS | GatewayIntents::GUILD_VOICE_STATES;
    let handler = Handler { bot: bot.clone(), tasks_started: AtomicBool::new(false), autoplay_done: Mutex::new(HashSet::new()) };
    let mut client = Client::builder(&token, intents)
        .event_handler(handler)
        .register_songbird_with(songbird)
        .await?;

    let shard_manager = client.shard_manager.clone();
    let b = bot.clone();
    tokio::spawn(async move {
        // Ctrl+C oder SIGTERM (systemctl stop/restart)
        #[cfg(unix)]
        {
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM-Handler");
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
        }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("Beende…");
        b.stats.save();
        shard_manager.shutdown_all().await;
    });

    if let Err(e) = client.start().await {
        let msg = e.to_string();
        if msg.contains("401") || msg.to_lowercase().contains("authentication") || msg.contains("InvalidAuthentication") {
            tracing::error!("Discord lehnt den Token ab (401). Bitte im Developer Portal einen neuen Bot-Token erzeugen und in token.env oder im Dashboard eintragen.");
        } else {
            tracing::error!("Discord-Verbindung fehlgeschlagen: {msg}");
        }
        if cfg.web.enabled {
            futures_park().await;
        }
        return Err(e.into());
    }
    Ok(())
}

/// Blockiert für immer (Dashboard läuft weiter, z.B. um den Token zu korrigieren).
async fn futures_park() {
    loop {
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}
