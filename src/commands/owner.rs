//! /owner: autoplaylist, debug, eval, serverplaylist make|delete|append|all, setavatar, setgame, setname, setstatus, shutdown.

use serenity::all::{ActivityData, CreateAttachment, EditProfile, GuildId};

use super::{Ctx, Reply};
use crate::bot::parse_status;
use crate::playlists;

pub async fn handle(ctx: &Ctx, sub: &str) {
    match sub {
        "autoplaylist" => set_default(ctx, ctx.str("name").map(|n| n.strip_prefix("s:").unwrap_or(&n).to_string())).await,
        "debug" => debug(ctx).await,
        "eval" => eval(ctx).await,
        "setavatar" => setavatar(ctx).await,
        "setgame" => setgame(ctx).await,
        "setname" => setname(ctx).await,
        "setstatus" => setstatus(ctx).await,
        "shutdown" => shutdown(ctx).await,
        s if s.starts_with("serverplaylist") => playlist(ctx, s.trim_start_matches("serverplaylist").trim()).await,
        _ => {
            ctx.error("Unknown subcommand").await;
        }
    }
}

async fn set_default(ctx: &Ctx, name: Option<String>) {
    let gname = ctx.sctx.cache.guild(GuildId::new(ctx.gid)).map(|g| g.name.clone()).unwrap_or_default();
    match name {
        None => {
            ctx.bot.settings.update(ctx.gid, |s| s.default_playlist = None);
            ctx.success(format!("Cleared the default playlist for **{gname}**")).await;
        }
        Some(n) if n.eq_ignore_ascii_case("none") => {
            ctx.bot.settings.update(ctx.gid, |s| s.default_playlist = None);
            ctx.success(format!("Cleared the default playlist for **{gname}**")).await;
        }
        Some(n) => {
            if playlists::get(&ctx.bot.playlists_dir(), &n).is_none() {
                ctx.error(format!("Could not find `{n}.txt`!")).await;
            } else {
                ctx.bot.settings.update(ctx.gid, |s| s.default_playlist = Some(n.clone()));
                ctx.success(format!("The default playlist for **{gname}** is now `{n}`")).await;
            }
        }
    }
}

async fn debug(ctx: &Ctx) {
    let cfg = ctx.cfg();
    let ytv = ctx.bot.ytdl.version().await;
    let ffv = tokio::process::Command::new(ctx.bot.ytdl.ffmpeg())
        .arg("-version")
        .output()
        .await
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string())
        .unwrap_or_else(|e| format!("nicht gefunden ({e})"));
    let cache = &ctx.sctx.cache;
    let mut s = String::from("```\nSystem Properties:\n");
    s.push_str(&format!("  os = {} {}\n", std::env::consts::OS, std::env::consts::ARCH));
    s.push_str(&format!("  version = {}\n", env!("CARGO_PKG_VERSION")));
    s.push_str(&format!("  uptime = {}s\n", ctx.bot.started.elapsed().as_secs()));
    s.push_str(&format!("  yt-dlp = {ytv}\n  ffmpeg = {ffv}\n"));
    s.push_str("\nBot Config:\n");
    s.push_str(&format!("  owner = {}\n  game = {}\n  status = {}\n", ctx.bot.owner(), cfg.game, cfg.status));
    s.push_str(&format!("  maxtime = {}\n  skipratio = {}\n  stayinchannel = {}\n", cfg.maxtime, cfg.skipratio, cfg.stayinchannel));
    s.push_str(&format!("  alonetimeuntilstop = {}\n  npimages = {}\n  songinstatus = {}\n", cfg.alonetimeuntilstop, cfg.npimages, cfg.songinstatus));
    s.push_str(&format!("  web = {}:{} ({})\n", cfg.web.bind, cfg.web.port, if cfg.web.enabled { "on" } else { "off" }));
    s.push_str("\nDiscord Info:\n");
    s.push_str(&format!("  id = {}\n  guilds = {}\n", cache.current_user().id, cache.guilds().len()));
    let playing = ctx.bot.players.iter().filter(|e| e.value().lock().current.is_some()).count();
    s.push_str(&format!("  players = {} (playing: {})\n```", ctx.bot.players.len(), playing));
    ctx.send(Reply::text(s)).await;
}

async fn eval(ctx: &Ctx) {
    if !ctx.cfg().eval {
        ctx.error("This command is disabled. Enable `eval = true` in config.toml to use it.").await;
        return;
    }
    let code = ctx.str("code").unwrap_or_default();
    let bot = ctx.bot.clone();
    let guilds = ctx.sctx.cache.guilds().len() as i64;
    let gid = ctx.gid as i64;
    let result = tokio::task::spawn_blocking(move || {
        let mut engine = rhai::Engine::new();
        engine.set_max_operations(1_000_000);
        let b = bot.clone();
        engine.register_fn("guilds", move || guilds);
        engine.register_fn("guild_id", move || gid);
        engine.register_fn("queue_size", move || b.player(gid as u64).lock().queue.len() as i64);
        let b2 = bot.clone();
        engine.register_fn("now_playing", move || b2.current_title(gid as u64).unwrap_or_default());
        engine.eval::<rhai::Dynamic>(&code).map(|d| d.to_string()).map_err(|e| e.to_string())
    })
    .await;
    match result {
        Ok(Ok(v)) => ctx.success(format!("Evaluated Successfully:\n```\n{}\n```", crate::util::truncate(&v, 1800))).await,
        Ok(Err(e)) => ctx.error(format!("An exception was thrown:\n```\n{}\n```", crate::util::truncate(&e, 1800))).await,
        Err(e) => ctx.error(format!("Eval failed: {e}")).await,
    };
}

async fn playlist(ctx: &Ctx, sub: &str) {
    let dir = ctx.bot.playlists_dir();
    let name = ctx.str("name").map(|n| n.strip_prefix("s:").unwrap_or(&n).to_string());
    match sub {
        "make" => {
            let n = name.unwrap_or_default().replace(char::is_whitespace, "_");
            if !playlists::valid_name(&n) {
                ctx.error("Invalid playlist name!").await;
                return;
            }
            if playlists::get(&dir, &n).is_some() {
                ctx.error(format!("Playlist `{n}` already exists!")).await;
                return;
            }
            match playlists::create(&dir, &n) {
                Ok(_) => ctx.success(format!("Successfully created playlist `{n}`!")).await,
                Err(e) => ctx.error(format!("I was unable to create the playlist: {e}")).await,
            };
        }
        "delete" => {
            let n = name.unwrap_or_default();
            if playlists::get(&dir, &n).is_none() {
                ctx.error(format!("Playlist `{n}` doesn't exist!")).await;
                return;
            }
            match playlists::delete(&dir, &n) {
                Ok(_) => ctx.success(format!("Successfully deleted playlist `{n}`!")).await,
                Err(e) => ctx.error(format!("I was unable to delete the playlist: {e}")).await,
            };
        }
        "append" => {
            let n = name.unwrap_or_default();
            let Ok(raw) = playlists::read_raw(&dir, &n) else {
                ctx.error(format!("Playlist `{n}` doesn't exist!")).await;
                return;
            };
            let mut text = raw.trim().to_string();
            for item in ctx.str("items").unwrap_or_default().split('|') {
                let mut u = item.trim().to_string();
                if u.starts_with('<') && u.ends_with('>') {
                    u = u[1..u.len() - 1].to_string();
                }
                if !u.is_empty() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&u);
                }
            }
            match playlists::write(&dir, &n, &text) {
                Ok(_) => ctx.success(format!("Successfully added items to playlist `{n}`!")).await,
                Err(e) => ctx.error(format!("I was unable to append to the playlist: {e}")).await,
            };
        }
        "setdefault" => set_default(ctx, name).await,
        _ => {
            let names = playlists::names(&dir);
            if names.is_empty() {
                ctx.warning("There are no playlists in the Playlists folder!").await;
            } else {
                let list: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
                ctx.success(format!("Available playlists:\n{}", list.join(" "))).await;
            }
        }
    }
}

async fn setavatar(ctx: &Ctx) {
    let url = ctx.str("url").or_else(|| ctx.attachment("image").map(|a| a.url.clone()));
    let Some(url) = url else {
        ctx.error("Please provide an image URL or attach an image!").await;
        return;
    };
    ctx.defer().await;
    let att = match CreateAttachment::url(&ctx.sctx.http, &url).await {
        Ok(a) => a,
        Err(e) => {
            ctx.error(format!("Invalid or missing URL: {e}")).await;
            return;
        }
    };
    let mut me = ctx.sctx.cache.current_user().clone();
    match me.edit(&ctx.sctx, EditProfile::new().avatar(&att)).await {
        Ok(_) => ctx.success("Successfully changed avatar.").await,
        Err(e) => ctx.error(format!("Failed to set avatar: {e}")).await,
    };
}

async fn setgame(ctx: &Ctx) {
    let title = ctx.str_exact("value");
    let action = ctx.str_exact("type").unwrap_or_else(|| "playing".into());
    let me = ctx.sctx.cache.current_user().name.clone();
    let status = parse_status(&ctx.cfg().status).unwrap_or(serenity::all::OnlineStatus::Online);
    let Some(title) = title else {
        ctx.sctx.set_presence(None, status);
        ctx.success(format!("**{me}** is no longer playing anything.")).await;
        return;
    };
    let (activity, text) = match action.as_str() {
        "listening" => (ActivityData::listening(&title), format!("**{me}** is now listening to `{title}`")),
        "watching" => (ActivityData::watching(&title), format!("**{me}** is now watching `{title}`")),
        "competing" => (ActivityData::competing(&title), format!("**{me}** is now competing in `{title}`")),
        "streaming" => {
            let user = ctx.str_exact("url").unwrap_or_default();
            let url = if user.starts_with("http") { user } else { format!("https://twitch.tv/{user}") };
            match ActivityData::streaming(&title, url.as_str()) {
                Ok(a) => (a, format!("**{me}** is now streaming `{title}`")),
                Err(_) => {
                    ctx.error("Please include a valid twitch username or URL!").await;
                    return;
                }
            }
        }
        _ => (ActivityData::playing(&title), format!("**{me}** is now playing `{title}`")),
    };
    ctx.sctx.set_presence(Some(activity), status);
    ctx.success(text).await;
}

async fn setname(ctx: &Ctx) {
    let name = ctx.str("name").unwrap_or_default();
    let old = ctx.sctx.cache.current_user().name.clone();
    let mut me = ctx.sctx.cache.current_user().clone();
    match me.edit(&ctx.sctx, EditProfile::new().username(&name)).await {
        Ok(_) => ctx.success(format!("Name changed from `{old}` to `{name}`")).await,
        Err(e) => ctx.error(format!(" The name must be between 2 and 32 characters long ({e})")).await,
    };
}

async fn setstatus(ctx: &Ctx) {
    let s = ctx.str("status").unwrap_or_default();
    let Some(status) = parse_status(&s) else {
        ctx.error("Please include one of the following statuses: `ONLINE`, `IDLE`, `DND`, `INVISIBLE`").await;
        return;
    };
    ctx.sctx.set_presence(crate::bot::parse_game(&ctx.cfg().game), status);
    ctx.success(format!("Set the status to `{}`", s.to_uppercase())).await;
}

async fn shutdown(ctx: &Ctx) {
    ctx.warning("Shutting down...").await;
    let gids: Vec<u64> = ctx.bot.players.iter().map(|e| *e.key()).collect();
    for g in gids {
        ctx.bot.stop_and_clear(g);
        ctx.bot.leave(g).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    tracing::info!("Shutdown über /shutdown");
    ctx.bot.stats.save();
    std::process::exit(0);
}
