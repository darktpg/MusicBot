//! MusicBot – Rust-Neuschreibung von JMusicBot.
//! Start: `./musicbot` im Bot-Ordner (config.toml, token.env, Playlists/, bin/ liegen daneben).

mod bot;
mod commands;
mod config;
mod logbuf;
mod lyrics;
mod playlists;
mod queue;
mod selftest;
mod settings;
mod update;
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
    AutocompleteChoice, Client, ComponentInteraction, Context, CreateAutocompleteResponse, CreateInteractionResponse,
    CreateInteractionResponseMessage, CreateMessage, EventHandler, GatewayIntents, Guild, GuildId, Interaction,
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
        match gid.set_commands(&ctx.http, commands::definitions()).await {
            Ok(cmds) => tracing::info!("{} Slash-Commands auf '{}' registriert", cmds.len(), guild.name),
            Err(e) => tracing::error!("Slash-Commands auf '{}' fehlgeschlagen: {e}", guild.name),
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
            Interaction::Component(ci) if ci.data.custom_id.starts_with("np_") => np_button(&self.bot, &ctx, ci).await,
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

async fn autocomplete(bot: &Arc<Bot>, ctx: &Context, ac: serenity::all::CommandInteraction) {
    let Some(focused) = ac.data.autocomplete() else { return };
    let value = focused.value.trim().to_string();
    let gid = ac.guild_id.map(|g| g.get()).unwrap_or(0);
    let mut choices: Vec<AutocompleteChoice> = Vec::new();
    let cut = |s: &str| util::truncate(s, 100);
    match (ac.data.name.as_str(), focused.name) {
        ("play" | "playnext" | "search", "query") => {
            if ytdl::looks_like_url(&value) {
                if value.len() <= 100 {
                    choices.push(AutocompleteChoice::new(cut(&value), value.clone()));
                }
            } else if !value.is_empty() {
                choices.push(AutocompleteChoice::new(cut(&value), cut(&value)));
                for s in ytdl::youtube_suggestions(&bot.http, &value).await.into_iter().take(10) {
                    if s != value {
                        choices.push(AutocompleteChoice::new(cut(&s), cut(&s)));
                    }
                }
            }
        }
        ("play", "playlist") | ("autoplaylist", "name") | ("playlist", "name") => {
            let lower = value.to_lowercase();
            for n in playlists::names(&bot.playlists_dir()).into_iter().filter(|n| n.to_lowercase().contains(&lower)).take(25) {
                choices.push(AutocompleteChoice::new(cut(&n), cut(&n)));
            }
        }
        ("remove", "position") => {
            choices.push(AutocompleteChoice::new("ALL – all of your songs", "ALL"));
            let p = bot.player(gid);
            let pl = p.lock();
            let lower = value.to_lowercase();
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

fn member_is_dj(bot: &Bot, gid: u64, ci: &ComponentInteraction) -> bool {
    if bot.is_owner(ci.user.id) {
        return true;
    }
    let Some(m) = ci.member.as_ref() else { return false };
    if m.permissions.map(|p| p.contains(Permissions::MANAGE_GUILD)).unwrap_or(false) {
        return true;
    }
    let role = bot.settings.get(gid).dj_role_id;
    role != 0 && (role == gid || m.roles.iter().any(|r| r.get() == role))
}

/// Buttons unter der Now-Playing-Nachricht.
async fn np_button(bot: &Arc<Bot>, ctx: &Context, ci: ComponentInteraction) {
    let Some(gid) = ci.guild_id.map(|g| g.get()) else { return };
    let cfg = bot.cfg();
    let ephemeral = |text: String| {
        CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().content(util::filter(&text)).ephemeral(true))
    };
    let in_channel = {
        let bot_ch = bot.bot_voice_channel(gid);
        let user_ch = ctx.cache.guild(GuildId::new(gid)).and_then(|g| g.voice_states.get(&ci.user.id).and_then(|v| v.channel_id));
        bot_ch.is_some() && bot_ch == user_ch
    };
    let resp = match ci.data.custom_id.as_str() {
        "np_queue" => {
            let (head, embed, _) = commands::music::queue_page(bot, gid, 1);
            CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().content(head).embed(embed).ephemeral(true))
        }
        _ if !bot.is_playing(gid) => ephemeral(format!("{} There must be music playing to use that!", cfg.error)),
        "np_pause" => {
            if !member_is_dj(bot, gid, &ci) {
                ephemeral(format!("{} Only DJs can pause or resume the player!", cfg.error))
            } else {
                let paused = bot.player(gid).lock().paused;
                bot.set_paused(gid, !paused);
                match bot.now_playing(gid).await {
                    Some((c, e)) => CreateInteractionResponse::UpdateMessage(
                        CreateInteractionResponseMessage::new().content(c).embed(e).components(bot.np_buttons(gid)),
                    ),
                    None => CreateInteractionResponse::Acknowledge,
                }
            }
        }
        "np_skip" => {
            if !in_channel {
                ephemeral(format!("{} You must be listening in the bot's voice channel to use that!", cfg.error))
            } else {
                let msg = commands::music::skip_logic(bot, gid, ci.user.id.get(), ctx);
                CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().content(util::filter(&msg)))
            }
        }
        "np_stop" => {
            if !member_is_dj(bot, gid, &ci) {
                ephemeral(format!("{} Only DJs can stop the player!", cfg.error))
            } else {
                bot.stop_and_clear(gid);
                bot.leave(gid).await;
                bot.np_messages.remove(&gid);
                CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().content(format!(
                    "{} The player has stopped and the queue has been cleared.",
                    cfg.success
                )))
            }
        }
        _ => CreateInteractionResponse::Acknowledge,
    };
    if let Err(e) = ci.create_response(&ctx.http, resp).await {
        tracing::warn!("Button-Antwort fehlgeschlagen: {e}");
    }
}

fn start_background_tasks(bot: Arc<Bot>) {
    // Now-Playing-Nachrichten + Alone-Timer alle 5 Sekunden
    let b = bot.clone();
    tokio::spawn(async move {
        let mut iv = tokio::time::interval(Duration::from_secs(5));
        loop {
            iv.tick().await;
            if !b.cfg().npimages {
                b.update_np_messages().await;
            }
            b.alone_tick().await;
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
        np_messages: DashMap::new(),
        alone_since: DashMap::new(),
        logs,
        started: Instant::now(),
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
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("Beende…");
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
