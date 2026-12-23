//! /playlist: persönliche Playlists pro Nutzer (userplaylists.json) + Server-Playlists abspielen.
//! Autocomplete-Werte: `u:<name>` = eigene Playlist, `s:<name>` = Server-Playlist (Playlists/*.txt).

use rand::seq::SliceRandom;
use serenity::all::CreateEmbed;

use super::music::{add_all, prepare_input, touch_panel};
use super::{Ctx, Reply};
use crate::queue::{QueuedTrack, TrackInfo};
use crate::util::{escape_md, format_time, truncate};
use crate::ytdl::LoadResult;

/// Zerlegt einen Autocomplete-Wert in (persönlich?, Name). Ohne Präfix: erst eigene, dann Server.
fn split_name(ctx: &Ctx, raw: &str) -> (Option<bool>, String) {
    if let Some(n) = raw.strip_prefix("u:") {
        (Some(true), n.to_string())
    } else if let Some(n) = raw.strip_prefix("s:") {
        (Some(false), n.to_string())
    } else if ctx.bot.userplaylists.get(ctx.uid(), raw).is_some() {
        (Some(true), raw.to_string())
    } else {
        (None, raw.to_string())
    }
}

/// Eigener Playlist-Name (Präfix `u:` aus dem Autocomplete entfernen).
fn own_name(raw: &str) -> String {
    raw.strip_prefix("u:").unwrap_or(raw).to_string()
}

pub async fn handle(ctx: &Ctx, sub: &str) {
    match sub {
        "play" => {
            ctx.defer().await;
            if !ctx.music_check(false, true).await {
                return;
            }
            let name = ctx.str("name").unwrap_or_default();
            play_named(ctx, &name).await
        }
        "list" => list(ctx).await,
        "show" => show(ctx).await,
        "create" => {
            let name = ctx.str("name").unwrap_or_default();
            match ctx.bot.userplaylists.create(ctx.uid(), &name) {
                Ok(()) => ctx.success(format!("Playlist `{name}` angelegt. Songs hinzufügen: `/playlist action:add` oder ⭐ im Panel.")).await,
                Err(e) => ctx.error(e).await,
            };
        }
        "delete" => {
            let name = own_name(&ctx.str("name").unwrap_or_default());
            match ctx.bot.userplaylists.delete(ctx.uid(), &name) {
                Ok(real) => ctx.success(format!("Playlist `{real}` gelöscht.")).await,
                Err(e) => ctx.error(e).await,
            };
        }
        "add" => add(ctx).await,
        "remove" => {
            let name = own_name(&ctx.str("name").unwrap_or_default());
            let pos = ctx.int("position").unwrap_or(0).max(1) as usize;
            match ctx.bot.userplaylists.remove(ctx.uid(), &name, pos - 1) {
                Ok(t) => ctx.success(format!("**{}** aus `{name}` entfernt.", escape_md(&t.title))).await,
                Err(e) => ctx.error(e).await,
            };
        }
        "savequeue" => {
            let name = ctx.str("name").unwrap_or_default();
            let tracks: Vec<TrackInfo> = {
                let p = ctx.bot.player(ctx.gid);
                let pl = p.lock();
                pl.current.iter().map(|c| c.track.info.clone()).chain(pl.queue.list.iter().map(|t| t.info.clone())).collect()
            };
            if tracks.is_empty() {
                ctx.error("Es läuft nichts und die Warteschlange ist leer.").await;
                return;
            }
            if ctx.bot.userplaylists.get(ctx.uid(), &name).is_none() {
                if let Err(e) = ctx.bot.userplaylists.create(ctx.uid(), &name) {
                    ctx.error(e).await;
                    return;
                }
            }
            let n = tracks.len();
            match ctx.bot.userplaylists.add(ctx.uid(), &name, tracks) {
                Ok(len) => ctx.success(format!("{n} Songs in `{name}` gespeichert (jetzt {len}).")).await,
                Err(e) => ctx.error(e).await,
            };
        }
        _ => {
            ctx.error("Unknown subcommand").await;
        }
    }
}

/// Spielt eine eigene oder eine Server-Playlist (für `/play playlist:` und `/playlist play`).
pub async fn play_named(ctx: &Ctx, raw: &str) {
    let (personal, name) = split_name(ctx, raw);
    if personal == Some(true) {
        let Some(tracks) = ctx.bot.userplaylists.get(ctx.uid(), &name) else {
            ctx.error(format!("Du hast keine Playlist `{name}`.")).await;
            return;
        };
        if tracks.is_empty() {
            ctx.warning(format!("Playlist `{name}` ist leer.")).await;
            return;
        }
        let total = tracks.len();
        let n = add_all(&ctx.bot, ctx.gid, &ctx.requester(), tracks, None);
        touch_panel(&ctx.bot, ctx.gid);
        let mut s = format!("{} **{n}** Songs aus deiner Playlist `{name}` hinzugefügt.", ctx.cfg().success);
        if n < total {
            s.push_str(&format!("\n{} {} Songs waren zu lang.", ctx.cfg().warning, total - n));
        }
        ctx.reply(s).await;
        return;
    }
    play_server_playlist(ctx, &name).await
}

async fn play_server_playlist(ctx: &Ctx, name: &str) {
    let cfg = ctx.cfg();
    let dir = ctx.bot.playlists_dir();
    let Some(pl) = crate::playlists::get(&dir, name) else {
        ctx.error(format!("I could not find the playlist `{name}`.")).await;
        return;
    };
    ctx.defer().await;
    ctx.edit(Reply::text(format!("{} Loading playlist **{}**... ({} items)", cfg.loading, name, pl.items.len()))).await;
    let mut collected: Vec<TrackInfo> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut loaded = 0usize;
    for (i, item) in pl.items.iter().enumerate() {
        match ctx.bot.ytdl.load_all(item).await {
            Ok(tracks) => {
                for t in tracks {
                    if cfg.is_too_long(t.duration_ms) {
                        errors.push(format!("`[{}]` **{}**: This track is longer than the allowed maximum", i + 1, item));
                        continue;
                    }
                    loaded += 1;
                    if pl.shuffle {
                        collected.push(t);
                    } else {
                        // Sofort einreihen → erster Song startet, während der Rest lädt
                        ctx.bot.add_track(ctx.gid, QueuedTrack { info: t, requester: ctx.requester(), start_ms: 0 }, false);
                    }
                }
            }
            Err(e) => errors.push(format!("`[{}]` **{}**: {}", i + 1, item, e)),
        }
    }
    if pl.shuffle {
        collected.shuffle(&mut rand::thread_rng());
        add_all(&ctx.bot, ctx.gid, &ctx.requester(), collected, None);
    }
    touch_panel(&ctx.bot, ctx.gid);
    let mut s = if loaded == 0 { format!("{} No tracks were loaded!", cfg.warning) } else { format!("{} Loaded **{}** tracks!", cfg.success, loaded) };
    if !errors.is_empty() {
        s.push_str("\nThe following tracks failed to load:");
        for e in errors {
            s.push('\n');
            s.push_str(&e);
        }
    }
    ctx.edit(Reply::text(truncate(&s, 1990))).await;
}

async fn list(ctx: &Ctx) {
    let own = ctx.bot.userplaylists.names(ctx.uid());
    let server = crate::playlists::names(&ctx.bot.playlists_dir());
    let own_s = if own.is_empty() {
        "*Noch keine – `/playlist action:create name:<…>`*".to_string()
    } else {
        own.iter().map(|(n, c)| format!("`{n}` ({c})")).collect::<Vec<_>>().join("\n")
    };
    let server_s = if server.is_empty() { "*keine*".to_string() } else { server.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(" ") };
    let eb = CreateEmbed::new()
        .colour(ctx.bot.bot_colour(ctx.gid))
        .title("📂 Playlists")
        .field("Deine Playlists", truncate(&own_s, 1024), false)
        .field("Server-Playlists", truncate(&server_s, 1024), false);
    ctx.send(Reply::default().embed(eb)).await;
}

async fn show(ctx: &Ctx) {
    let name = own_name(&ctx.str("name").unwrap_or_default());
    let Some(tracks) = ctx.bot.userplaylists.get(ctx.uid(), &name) else {
        ctx.error(format!("Du hast keine Playlist `{name}`.")).await;
        return;
    };
    let total: u64 = tracks.iter().filter_map(|t| t.duration_ms).sum();
    let mut desc: String = tracks
        .iter()
        .take(30)
        .enumerate()
        .map(|(i, t)| format!("`{}.` [{}]({}) `{}`\n", i + 1, escape_md(&truncate(&t.title, 60)), t.url, format_time(t.duration_ms)))
        .collect();
    if tracks.len() > 30 {
        desc.push_str(&format!("*… und {} weitere*", tracks.len() - 30));
    }
    if desc.is_empty() {
        desc = "*leer*".into();
    }
    let eb = CreateEmbed::new()
        .colour(ctx.bot.bot_colour(ctx.gid))
        .title(format!("📂 {name} · {} Songs · {}", tracks.len(), format_time(Some(total))))
        .description(truncate(&desc, 4000));
    ctx.send(Reply::default().embed(eb)).await;
}

async fn add(ctx: &Ctx) {
    let name = own_name(&ctx.str("name").unwrap_or_default());
    if ctx.bot.userplaylists.get(ctx.uid(), &name).is_none() {
        ctx.error(format!("Du hast keine Playlist `{name}` – erst `/playlist action:create`.")).await;
        return;
    }
    let current = ctx.bot.player(ctx.gid).lock().current.as_ref().map(|c| c.track.info.clone());
    let tracks: Vec<TrackInfo> = match ctx.str("query") {
        None => match current {
            Some(info) => vec![info],
            None => {
                ctx.error("Es läuft gerade nichts – gib einen Song oder Link an.").await;
                return;
            }
        },
        Some(q) => {
            ctx.defer().await;
            let input = prepare_input(&ctx.bot, &q);
            match ctx.bot.ytdl.load(&input).await {
                Ok(LoadResult::Track(t)) => vec![t],
                Ok(LoadResult::Playlist { selected: Some(i), tracks, .. }) => vec![tracks[i].clone()],
                Ok(LoadResult::Playlist { tracks, .. }) => tracks,
                Ok(LoadResult::NoMatches) => {
                    ctx.error(format!("Keine Treffer für `{q}`.")).await;
                    return;
                }
                Err(e) => {
                    ctx.error(format!("Error loading: {e}")).await;
                    return;
                }
            }
        }
    };
    let n = tracks.len();
    let first = tracks.first().map(|t| t.title.clone()).unwrap_or_default();
    match ctx.bot.userplaylists.add(ctx.uid(), &name, tracks) {
        Ok(len) if n == 1 => ctx.success(format!("**{}** zu `{name}` hinzugefügt ({len} Songs).", escape_md(&first))).await,
        Ok(len) => ctx.success(format!("{n} Songs zu `{name}` hinzugefügt ({len} Songs).")).await,
        Err(e) => ctx.error(e).await,
    };
}
