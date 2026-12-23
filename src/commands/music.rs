//! Musik-Befehle: /play, /search, /skip, /history, /lyrics, /queue show|remove|shuffle, /player seek.

use std::sync::Arc;
use std::time::Duration;

use serenity::all::{
    ButtonStyle, ComponentInteractionDataKind, CreateActionRow, CreateEmbed, CreateEmbedFooter, CreateInteractionResponse,
    CreateInteractionResponseMessage, CreateSelectMenu, CreateSelectMenuKind, CreateSelectMenuOption,
};

use super::{button, wait_component, Ctx, Reply};
use crate::bot::{AddPos, Bot};
use crate::queue::{QueuedTrack, TrackInfo};
use crate::util::{escape_md, filter, format_time, parse_time, truncate};
use crate::ytdl::{looks_like_url, start_time_from_url, LoadResult};

/// "Added **x** (`03:33`) to begin playing" / "to the queue at position n"
pub fn added_msg(success: &str, info: &TrackInfo, pos: AddPos) -> String {
    filter(&format!(
        "{} Added **{}** (`{}`) {}",
        success,
        escape_md(&info.title),
        format_time(info.duration_ms),
        match pos {
            None => "to begin playing".to_string(),
            Some(p) => format!("to the queue at position {p}"),
        }
    ))
}

pub fn too_long_msg(ctx: &Ctx, info: &TrackInfo) -> String {
    let cfg = ctx.cfg();
    format!(
        "{} This track (**{}**) is longer than the allowed maximum: `{}` > `{}`",
        cfg.warning,
        escape_md(&info.title),
        format_time(info.duration_ms),
        cfg.max_time_str()
    )
}

/// Eingabe vorbereiten: `<url>` entpacken, Transforms anwenden.
pub fn prepare_input(bot: &Bot, raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.starts_with('<') && s.ends_with('>') && s.len() > 2 {
        s = s[1..s.len() - 1].to_string();
    }
    for t in bot.cfg().transforms {
        if let Ok(re) = regex::Regex::new(&t.pattern) {
            if re.is_match(&s) {
                s = re.replace(&s, t.replacement.as_str()).to_string();
                break;
            }
        }
    }
    s
}

/// Panel nach Queue-Änderungen aktualisieren (im Hintergrund).
pub fn touch_panel(bot: &Arc<Bot>, gid: u64) {
    let bot = bot.clone();
    tokio::spawn(async move {
        if bot.panels.contains_key(&gid) {
            bot.refresh_panel(gid).await;
        }
    });
}

pub async fn play(ctx: &Ctx) {
    let next = ctx.bool("next").unwrap_or(false);
    if next && !ctx.dj_check().await {
        return;
    }
    // Zuerst bestätigen: der Voice-Join (inkl. DAVE) kann länger als Discords 3-s-Frist dauern
    ctx.defer().await;
    let query = ctx.str("query");
    let file = ctx.attachment("file");
    let playlist = ctx.str("playlist");
    if (playlist.is_some() || (query.is_none() && file.is_none())) && !ctx.music_check(false, true).await {
        return;
    }
    if let Some(name) = playlist {
        return super::playlist::play_named(ctx, &name).await;
    }
    if query.is_none() && file.is_none() {
        // Ohne Argumente: pausierten Player fortsetzen oder Hilfe zeigen
        let paused = ctx.bot.player(ctx.gid).lock().paused;
        if ctx.bot.current_title(ctx.gid).is_some() && paused {
            if ctx.is_dj() {
                ctx.bot.set_paused(ctx.gid, false);
                touch_panel(&ctx.bot, ctx.gid);
                ctx.success(format!("Resumed **{}**.", escape_md(&ctx.bot.current_title(ctx.gid).unwrap_or_default()))).await;
            } else {
                ctx.error("Only DJs can unpause the player!").await;
            }
            return;
        }
        let w = ctx.cfg().warning;
        ctx.reply(format!(
            "{w} Play Commands:\n\n`/play query:<song title>` - plays the first result from Youtube\n\
             `/play query:<URL>` - plays the provided song, playlist, or stream\n\
             `/play file:<attachment>` - plays an uploaded audio file\n\
             `/play playlist:<name>` - plays one of your or the server's playlists\n\
             `/play … next:True` - plays it next (DJ)"
        ))
        .await;
        return;
    }
    let input = match (&query, &file) {
        (Some(q), _) => prepare_input(&ctx.bot, q),
        (None, Some(f)) => f.url.clone(),
        _ => unreachable!(),
    };
    let cfg = ctx.cfg();
    ctx.edit(Reply::text(format!("{} Loading... `[{}]`", cfg.loading, input))).await;
    // Voice-Join und Suche/Extraktion gleichzeitig (spart 1–2 s)
    let (ok, loaded) = tokio::join!(ctx.music_check(false, true), resolve_input(&ctx.bot, &input));
    if !ok {
        return;
    }
    let msg = queue_loaded(&ctx.bot, ctx.gid, ctx.requester(), &input, loaded, next, Some(ctx)).await;
    ctx.edit(Reply::text(msg)).await;
}

/// Eingabe auflösen (Suche/URL/Datei). Kein Treffer bei einer URL → wie im Original YouTube-Suche.
pub async fn resolve_input(bot: &Arc<Bot>, input: &str) -> Result<LoadResult, String> {
    let mut result = bot.ytdl.load(input).await;
    if matches!(result, Ok(LoadResult::NoMatches)) && looks_like_url(input) {
        result = bot.ytdl.search_first("ytsearch", input).await;
    }
    result
}

/// Gemeinsame Lade-Logik für /play, /play next, Kontextmenü und Dashboard. Gibt die Antwort zurück.
/// `ctx` = für das "Playlist laden?"-Menü (nur bei Slash-Commands).
pub async fn load_and_queue(
    bot: &Arc<Bot>,
    gid: u64,
    requester: crate::queue::Requester,
    input: &str,
    playnext: bool,
    ctx: Option<&Ctx>,
) -> String {
    let result = resolve_input(bot, input).await;
    queue_loaded(bot, gid, requester, input, result, playnext, ctx).await
}

/// Geladenes Ergebnis einreihen und Antworttext bauen.
pub async fn queue_loaded(
    bot: &Arc<Bot>,
    gid: u64,
    requester: crate::queue::Requester,
    input: &str,
    result: Result<LoadResult, String>,
    playnext: bool,
    ctx: Option<&Ctx>,
) -> String {
    let cfg = bot.cfg();
    let mk = |info: TrackInfo, start: bool| {
        let start_ms = if start && info.duration_ms.is_some() { start_time_from_url(input) } else { 0 };
        QueuedTrack { info, requester: requester.clone(), start_ms }
    };
    let single = |info: TrackInfo| -> Result<(String, AddPos), String> {
        if cfg.is_too_long(info.duration_ms) {
            return Err(format!(
                "{} This track (**{}**) is longer than the allowed maximum: `{}` > `{}`",
                cfg.warning,
                escape_md(&info.title),
                format_time(info.duration_ms),
                cfg.max_time_str()
            ));
        }
        let pos = bot.add_track(gid, mk(info.clone(), true), playnext);
        Ok((added_msg(&cfg.success, &info, pos), pos))
    };
    let out = match result {
        Err(e) => format!("{} Error loading: {}", cfg.error, e),
        Ok(LoadResult::NoMatches) => format!("{} No results found for `{}`.", cfg.warning, input),
        Ok(LoadResult::Track(info)) => single(info).map(|r| r.0).unwrap_or_else(|e| e),
        Ok(LoadResult::Playlist { selected: Some(i), tracks, .. }) => {
            let info = tracks[i].clone();
            match single(info) {
                Err(e) => e,
                Ok((add_msg, _)) if playnext => add_msg,
                Ok((add_msg, _)) => match ctx {
                    Some(ctx) => offer_playlist(ctx, add_msg, tracks, i).await,
                    None => add_msg,
                },
            }
        }
        Ok(LoadResult::Playlist { tracks, name, .. }) => {
            if playnext {
                // "als Nächstes" lädt nur den ersten Track
                match tracks.into_iter().next() {
                    Some(first) => single(first).map(|r| r.0).unwrap_or_else(|e| e),
                    None => format!("{} The playlist could not be loaded or contained 0 entries", cfg.warning),
                }
            } else {
                let label = name.as_ref().map(|n| format!("(**{}**) ", escape_md(n))).unwrap_or_default();
                let total = tracks.len();
                if total == 0 {
                    format!("{} The playlist {}could not be loaded or contained 0 entries", cfg.warning, label)
                } else {
                    let count = add_all(bot, gid, &requester, tracks, None);
                    if count == 0 {
                        format!(
                            "{} All entries in this playlist {}were longer than the allowed maximum (`{}`)",
                            cfg.warning,
                            label,
                            cfg.max_time_str()
                        )
                    } else {
                        let pl = name.map(|n| format!("playlist **{}**", escape_md(&n))).unwrap_or_else(|| "a playlist".into());
                        let mut msg = format!("{} Found {} with `{}` entries; added to the queue!", cfg.success, pl, total);
                        if count < total {
                            msg.push_str(&format!(
                                "\n{} Tracks longer than the allowed maximum (`{}`) have been omitted.",
                                cfg.warning,
                                cfg.max_time_str()
                            ));
                        }
                        msg
                    }
                }
            }
        }
    };
    touch_panel(bot, gid);
    out
}

pub fn add_all(bot: &Arc<Bot>, gid: u64, requester: &crate::queue::Requester, tracks: Vec<TrackInfo>, exclude: Option<usize>) -> usize {
    let cfg = bot.cfg();
    let mut count = 0;
    for (i, info) in tracks.into_iter().enumerate() {
        if Some(i) == exclude || cfg.is_too_long(info.duration_ms) {
            continue;
        }
        bot.add_track(gid, QueuedTrack { info, requester: requester.clone(), start_ms: 0 }, false);
        count += 1;
    }
    count
}

/// Video mit angehängter Playlist: per Button nachladen.
async fn offer_playlist(ctx: &Ctx, add_msg: String, tracks: Vec<TrackInfo>, selected: usize) -> String {
    let cfg = ctx.cfg();
    let prompt = format!(
        "{}\n{} This track has a playlist of **{}** tracks attached. Select 📥 to load playlist.",
        add_msg,
        cfg.warning,
        tracks.len()
    );
    let row = CreateActionRow::Buttons(vec![
        button("m_load", "Load playlist", ButtonStyle::Primary).emoji('📥'),
        button("m_cancel", "Cancel", ButtonStyle::Secondary).emoji('🚫'),
    ]);
    let Some(msg) = ctx.edit(Reply::text(prompt).components(vec![row])).await else { return add_msg };
    let choice = wait_component(&ctx.sctx, &msg, ctx.uid(), Duration::from_secs(30)).await;
    let text = match &choice {
        Some(ci) if ci.data.custom_id == "m_load" => {
            let n = add_all(&ctx.bot, ctx.gid, &ctx.requester(), tracks, Some(selected));
            touch_panel(&ctx.bot, ctx.gid);
            format!("{}\n{} Loaded **{}** additional tracks!", add_msg, cfg.success, n)
        }
        _ => add_msg,
    };
    if let Some(ci) = choice {
        let _ = ci.create_response(&ctx.sctx.http, CreateInteractionResponse::Acknowledge).await;
    }
    text
}

/// /search: Auswahlmenü mit Titel, Kanal und Dauer – mehrere Treffer auf einmal hinzufügen.
pub async fn search(ctx: &Ctx) {
    ctx.defer().await;
    if !ctx.music_check(false, true).await {
        return;
    }
    let Some(query) = ctx.str("query") else {
        ctx.error("Please include a query.").await;
        return;
    };
    let prefix = if ctx.str("source").as_deref() == Some("soundcloud") { "scsearch" } else { "ytsearch" };
    let cfg = ctx.cfg();
    ctx.defer().await;
    ctx.edit(Reply::text(format!("{} Searching... `[{}]`", cfg.searching, query))).await;
    let n = cfg.ytdlp.search_results.clamp(1, 25);
    let results = match ctx.bot.ytdl.search(prefix, &query, n).await {
        Ok(r) => r,
        Err(e) => {
            ctx.edit(Reply::text(format!("{} Error loading: {}", cfg.error, e))).await;
            return;
        }
    };
    if results.is_empty() {
        ctx.edit(Reply::text(format!("{} No results found for `{}`.", cfg.warning, query))).await;
        return;
    }
    let options: Vec<CreateSelectMenuOption> = results
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let desc = format!("{} · {}", t.author.clone().unwrap_or_else(|| "?".into()), format_time(t.duration_ms));
            CreateSelectMenuOption::new(truncate(&format!("{}. {}", i + 1, t.title), 100), i.to_string()).description(truncate(&desc, 100))
        })
        .collect();
    let menu = CreateSelectMenu::new("m_search", CreateSelectMenuKind::String { options })
        .placeholder("Songs auswählen (mehrere möglich)")
        .min_values(1)
        .max_values(results.len() as u8);
    let list: String = results
        .iter()
        .take(10)
        .enumerate()
        .map(|(i, t)| format!("`{}.` [{}]({}) `{}`\n", i + 1, escape_md(&truncate(&t.title, 70)), t.url, format_time(t.duration_ms)))
        .collect();
    let mut embed = CreateEmbed::new().colour(ctx.bot.bot_colour(ctx.gid)).description(list).footer(CreateEmbedFooter::new("Menü läuft nach 1 Minute ab"));
    if let Some(id) = results.first().and_then(|t| t.youtube_id.clone()) {
        embed = embed.thumbnail(format!("https://img.youtube.com/vi/{id}/mqdefault.jpg"));
    }
    let Some(msg) = ctx
        .edit(
            Reply::text(format!("{} Search results for `{}`:", cfg.success, query))
                .embed(embed)
                .components(vec![CreateActionRow::SelectMenu(menu)]),
        )
        .await
    else {
        return;
    };
    let Some(ci) = wait_component(&ctx.sctx, &msg, ctx.uid(), Duration::from_secs(60)).await else {
        ctx.edit(Reply::text(format!("{} Search for `{}` timed out.", cfg.warning, query))).await;
        return;
    };
    let picked: Vec<usize> = match &ci.data.kind {
        ComponentInteractionDataKind::StringSelect { values } => values.iter().filter_map(|v| v.parse().ok()).collect(),
        _ => vec![],
    };
    let _ = ci.create_response(&ctx.sctx.http, CreateInteractionResponse::Acknowledge).await;
    // Nutzer kann inzwischen den Kanal gewechselt haben → Bot ggf. neu verbinden
    if !ctx.bot.in_voice(ctx.gid) {
        if let Some(vc) = ctx.sctx.cache.guild(ctx.guild_id()).and_then(|g| g.voice_states.get(&ctx.cmd.user.id).and_then(|v| v.channel_id)) {
            let _ = ctx.bot.join(ctx.gid, vc).await;
        }
    }
    let mut lines = Vec::new();
    for i in picked {
        let Some(info) = results.get(i).cloned() else { continue };
        if cfg.is_too_long(info.duration_ms) {
            lines.push(too_long_msg(ctx, &info));
            continue;
        }
        let pos = ctx.bot.add_track(ctx.gid, QueuedTrack { info: info.clone(), requester: ctx.requester(), start_ms: 0 }, false);
        lines.push(added_msg(&cfg.success, &info, pos));
    }
    touch_panel(&ctx.bot, ctx.gid);
    ctx.edit(Reply::text(truncate(&lines.join("\n"), 1990))).await;
}

/// Queue-Seite als (Kopfzeile, Embed, Seitenzahl).
pub fn queue_page(bot: &Bot, gid: u64, page: usize) -> (String, CreateEmbed, usize) {
    let cfg = bot.cfg();
    let settings = bot.settings.get(gid);
    let p = bot.player(gid);
    let pl = p.lock();
    let pages = pl.queue.len().div_ceil(10).max(1);
    let page = page.clamp(1, pages);
    let lines: String = pl
        .queue
        .list
        .iter()
        .enumerate()
        .skip((page - 1) * 10)
        .take(10)
        .map(|(i, t)| format!("`{}.` {}\n", i + 1, t.line()))
        .collect();
    let mut head = String::new();
    if let Some(c) = &pl.current {
        head.push_str(&format!(
            "{} **{}**\n",
            if pl.paused { crate::bot::PAUSE_EMOJI } else { crate::bot::PLAY_EMOJI },
            escape_md(&c.track.info.title)
        ));
    }
    head.push_str(&format!(
        "{} Current Queue | {} entries | `{}` | {} `{}`{}",
        cfg.success,
        pl.queue.len(),
        format_time(Some(pl.queue.total_ms())),
        settings.queue_type.emoji(),
        settings.queue_type.name(),
        settings.repeat_mode.emoji().map(|e| format!(" | {e}")).unwrap_or_default()
    ));
    drop(pl);
    let embed = CreateEmbed::new()
        .colour(bot.bot_colour(gid))
        .description(if lines.is_empty() { "*Die Warteschlange ist leer.*".into() } else { lines })
        .footer(CreateEmbedFooter::new(format!("Page {page}/{pages}")));
    (filter(&head), embed, pages)
}

pub fn queue_nav(pages: usize) -> Vec<CreateActionRow> {
    if pages <= 1 {
        vec![]
    } else {
        vec![CreateActionRow::Buttons(vec![button("m_prev", "◀", ButtonStyle::Secondary), button("m_next", "▶", ButtonStyle::Secondary)])]
    }
}

pub async fn queue(ctx: &Ctx) {
    if !ctx.music_check(true, false).await {
        return;
    }
    let mut page = ctx.int("page").unwrap_or(1).max(1) as usize;
    let (head, embed, pages) = queue_page(&ctx.bot, ctx.gid, page);
    let Some(msg) = ctx.send(Reply::text(head).embed(embed).components(queue_nav(pages))).await else { return };
    if pages <= 1 {
        return;
    }
    while let Some(ci) = wait_component(&ctx.sctx, &msg, ctx.uid(), Duration::from_secs(120)).await {
        let (_, _, pages) = queue_page(&ctx.bot, ctx.gid, 1);
        page = match ci.data.custom_id.as_str() {
            "m_prev" => if page <= 1 { pages } else { page - 1 },
            _ => if page >= pages { 1 } else { page + 1 },
        };
        let (head, embed, pages) = queue_page(&ctx.bot, ctx.gid, page);
        let _ = ci
            .create_response(
                &ctx.sctx.http,
                CreateInteractionResponse::UpdateMessage(CreateInteractionResponseMessage::new().content(head).embed(embed).components(queue_nav(pages))),
            )
            .await;
    }
    let _ = ctx.cmd.edit_response(&ctx.sctx.http, serenity::all::EditInteractionResponse::new().components(vec![])).await;
}

pub async fn remove(ctx: &Ctx) {
    if !ctx.music_check(true, true).await {
        return;
    }
    let arg = ctx.str("position").unwrap_or_default();
    let p = ctx.bot.player(ctx.gid);
    if p.lock().queue.is_empty() {
        ctx.error("There is nothing in the queue!").await;
        return;
    }
    if arg.eq_ignore_ascii_case("all") {
        let count = p.lock().queue.remove_all(ctx.uid());
        touch_panel(&ctx.bot, ctx.gid);
        if count == 0 {
            ctx.warning("You don't have any songs in the queue!").await;
        } else {
            ctx.success(format!("Successfully removed your {count} entries.")).await;
        }
        return;
    }
    let size = p.lock().queue.len();
    let pos: usize = arg.parse().unwrap_or(0);
    if pos < 1 || pos > size {
        ctx.error(format!("Position must be a valid integer between 1 and {size}!")).await;
        return;
    }
    let is_dj = ctx.is_dj();
    let qt = p.lock().queue.list[pos - 1].clone();
    if qt.identifier() == ctx.uid() || is_dj {
        p.lock().queue.remove(pos - 1);
        touch_panel(&ctx.bot, ctx.gid);
        let who = if qt.identifier() == ctx.uid() {
            String::new()
        } else if qt.requester.name.is_empty() {
            " (requested by someone)".into()
        } else {
            format!(" (requested by **{}**)", qt.requester.name)
        };
        ctx.success(format!("Removed **{}** from the queue{}", escape_md(&qt.info.title), who)).await;
    } else {
        ctx.error(format!("You cannot remove **{}** because you didn't add it!", escape_md(&qt.info.title))).await;
    }
}

pub async fn seek(ctx: &Ctx) {
    if !ctx.music_check(true, true).await {
        return;
    }
    let (info, owner) = {
        let p = ctx.bot.player(ctx.gid);
        let pl = p.lock();
        let Some(c) = pl.current.as_ref() else { return };
        (c.track.info.clone(), c.track.requester.id)
    };
    let Some(duration) = info.duration_ms else {
        ctx.error("This track is not seekable.").await;
        return;
    };
    if !ctx.is_dj() && owner != ctx.uid() {
        ctx.error(format!("You cannot seek **{}** because you didn't add it!", escape_md(&info.title))).await;
        return;
    }
    let arg = ctx.str("time").unwrap_or_default();
    let Some(st) = parse_time(&arg) else {
        ctx.error(
            "Invalid seek! Expected format: [+ | -] <HH:MM:SS | MM:SS | SS>|<0h0m0s | 0m0s | 0s>\n\
             Examples: `1:02:23` `+1:10` `-90`, `1h10m`, `+90s`",
        )
        .await;
        return;
    };
    let current = ctx.bot.position_ms(ctx.gid).await as i64;
    let target = if st.relative { current + st.milliseconds } else { st.milliseconds }.max(0) as u64;
    if target > duration {
        ctx.error(format!(
            "Cannot seek to `{}` because the current track is `{}` long!",
            format_time(Some(target)),
            format_time(Some(duration))
        ))
        .await;
        return;
    }
    ctx.bot.seek(ctx.gid, target);
    ctx.success(format!("Successfully seeked to `{}/{}`!", format_time(Some(target)), format_time(Some(duration)))).await;
}

pub async fn shuffle(ctx: &Ctx) {
    if !ctx.music_check(true, true).await {
        return;
    }
    let s = ctx.bot.player(ctx.gid).lock().queue.shuffle(ctx.uid());
    touch_panel(&ctx.bot, ctx.gid);
    match s {
        0 => ctx.error("You don't have any music in the queue to shuffle!").await,
        1 => ctx.warning("You only have one song in the queue!").await,
        n => ctx.success(format!("You successfully shuffled your {n} entries.")).await,
    };
}

/// Voteskip-Logik, gemeinsam für /skip und den ⏭-Button.
pub fn skip_logic(bot: &Arc<Bot>, gid: u64, uid: u64, sctx: &serenity::all::Context) -> String {
    let cfg = bot.cfg();
    let Some(req) = bot.current_requester(gid) else { return format!("{} There must be music playing to use that!", cfg.error) };
    let title = escape_md(&bot.current_title(gid).unwrap_or_default());
    let mut ratio = bot.settings.get(gid).skip_ratio;
    if ratio < 0.0 {
        ratio = cfg.skipratio;
    }
    if uid == req.id || ratio == 0.0 {
        bot.skip(gid);
        return format!("{} Skipped **{}**", cfg.success, title);
    }
    let me = sctx.cache.current_user().id;
    let (listeners, members): (usize, Vec<u64>) = {
        let Some(ch) = bot.bot_voice_channel(gid) else { return format!("{} I'm not in a voice channel!", cfg.error) };
        match sctx.cache.guild(serenity::all::GuildId::new(gid)) {
            Some(g) => {
                let in_ch: Vec<_> = g.voice_states.values().filter(|v| v.channel_id == Some(ch) && v.user_id != me).collect();
                let is_bot = |id: &serenity::all::UserId| g.members.get(id).map(|m| m.user.bot).unwrap_or(false);
                (
                    in_ch.iter().filter(|v| !is_bot(&v.user_id) && !(v.deaf || v.self_deaf)).count(),
                    in_ch.iter().map(|v| v.user_id.get()).collect(),
                )
            }
            None => (0, vec![]),
        }
    };
    let p = bot.player(gid);
    let mut msg;
    let skippers;
    {
        let mut pl = p.lock();
        if pl.votes.contains(&uid) {
            msg = format!("{} You already voted to skip this song `[", cfg.warning);
        } else {
            msg = format!("{} You voted to skip the song `[", cfg.success);
            pl.votes.insert(uid);
        }
        skippers = members.iter().filter(|m| pl.votes.contains(m)).count();
    }
    let required = (listeners as f64 * ratio).ceil() as usize;
    msg.push_str(&format!("{skippers} votes, {required}/{listeners} needed]`"));
    if skippers >= required {
        msg.push_str(&format!(
            "\n{} Skipped **{}** {}",
            cfg.success,
            title,
            if req.id == 0 { "(autoplay)".to_string() } else { format!("(requested by **{}**)", req.name) }
        ));
        bot.skip(gid);
    }
    msg
}

pub async fn skip(ctx: &Ctx) {
    if !ctx.music_check(true, true).await {
        return;
    }
    let msg = skip_logic(&ctx.bot, ctx.gid, ctx.uid(), &ctx.sctx);
    touch_panel(&ctx.bot, ctx.gid);
    ctx.reply(msg).await;
}

/// Verlauf als Auswahlmenü (für /history und den 🕘-Button).
pub fn history_view(bot: &Bot, gid: u64) -> Option<(CreateEmbed, Vec<CreateActionRow>, Vec<TrackInfo>)> {
    let hist: Vec<QueuedTrack> = bot.player(gid).lock().history.iter().take(25).cloned().collect();
    if hist.is_empty() {
        return None;
    }
    let desc: String = hist
        .iter()
        .take(15)
        .enumerate()
        .map(|(i, t)| {
            format!(
                "`{}.` {} `{}`{}\n",
                i + 1,
                escape_md(&truncate(&t.info.title, 70)),
                format_time(t.info.duration_ms),
                if t.requester.id == 0 { " 📻".to_string() } else { format!(" · <@{}>", t.requester.id) }
            )
        })
        .collect();
    let options: Vec<CreateSelectMenuOption> = hist
        .iter()
        .enumerate()
        .map(|(i, t)| {
            CreateSelectMenuOption::new(truncate(&format!("{}. {}", i + 1, t.info.title), 100), i.to_string())
                .description(truncate(&format!("{} · {}", t.info.author.clone().unwrap_or_default(), format_time(t.info.duration_ms)), 100))
        })
        .collect();
    let n = options.len() as u8;
    let menu = CreateSelectMenu::new("m_hist", CreateSelectMenuKind::String { options })
        .placeholder("Nochmal spielen …")
        .min_values(1)
        .max_values(n);
    let embed = CreateEmbed::new().title("🕘 Zuletzt gespielt").colour(bot.bot_colour(gid)).description(desc);
    Some((embed, vec![CreateActionRow::SelectMenu(menu)], hist.into_iter().map(|t| t.info).collect()))
}

pub async fn history(ctx: &Ctx) {
    if !ctx.music_check(false, false).await {
        return;
    }
    let Some((embed, comps, tracks)) = history_view(&ctx.bot, ctx.gid) else {
        ctx.warning("Es wurde noch nichts gespielt.").await;
        return;
    };
    let Some(msg) = ctx.send(Reply::default().embed(embed).components(comps)).await else { return };
    let Some(ci) = wait_component(&ctx.sctx, &msg, ctx.uid(), Duration::from_secs(120)).await else {
        let _ = ctx.cmd.edit_response(&ctx.sctx.http, serenity::all::EditInteractionResponse::new().components(vec![])).await;
        return;
    };
    let picked: Vec<usize> = match &ci.data.kind {
        ComponentInteractionDataKind::StringSelect { values } => values.iter().filter_map(|v| v.parse().ok()).collect(),
        _ => vec![],
    };
    let _ = ci.create_response(&ctx.sctx.http, CreateInteractionResponse::Acknowledge).await;
    let text = replay(&ctx.bot, &ctx.sctx, ctx.gid, ctx.cmd.user.id, ctx.channel_id(), ctx.requester(), picked.into_iter().filter_map(|i| tracks.get(i).cloned()).collect()).await;
    ctx.edit(Reply::text(text)).await;
}

/// Tracks erneut einreihen (Verlauf / persönliche Playlists). Prüft Voice-Bedingungen.
pub async fn replay(
    bot: &Arc<Bot>,
    sctx: &serenity::all::Context,
    gid: u64,
    user: serenity::all::UserId,
    channel: serenity::all::ChannelId,
    requester: crate::queue::Requester,
    tracks: Vec<TrackInfo>,
) -> String {
    let cfg = bot.cfg();
    if let Err(e) = super::music_check(bot, sctx, gid, user, channel, false, true).await {
        return format!("{} {e}", cfg.error);
    }
    let total = tracks.len();
    let first = tracks.first().cloned();
    let n = add_all(bot, gid, &requester, tracks, None);
    touch_panel(bot, gid);
    match (n, first) {
        (0, _) => format!("{} Nichts hinzugefügt.", cfg.warning),
        (1, Some(t)) if total == 1 => format!("{} Added **{}** to the queue", cfg.success, escape_md(&t.title)),
        (n, _) => format!("{} **{n}** Songs hinzugefügt.", cfg.success),
    }
}

pub async fn lyrics(ctx: &Ctx) {
    if !ctx.music_check(false, false).await {
        return;
    }
    let manual = ctx.str("song");
    let title = match &manual {
        Some(t) => t.clone(),
        None => match current_lyrics_query(&ctx.bot, ctx.gid) {
            Some(q) => q,
            None => {
                ctx.error("There must be music playing to use that!").await;
                return;
            }
        },
    };
    ctx.defer().await;
    match lyrics_embeds(&ctx.bot, ctx.gid, &title).await {
        Some(embeds) => {
            for (i, eb) in embeds.into_iter().enumerate() {
                if i == 0 {
                    ctx.edit(Reply::default().embed(eb)).await;
                } else {
                    ctx.send(Reply::default().embed(eb)).await;
                }
            }
        }
        None => {
            ctx.edit(Reply::text(format!(
                "{} Lyrics for `{}` could not be found!{}",
                ctx.cfg().error,
                title,
                if manual.is_none() { " Try entering the song name manually (`/lyrics song:<song name>`)" } else { "" }
            )))
            .await;
        }
    }
}

pub fn current_lyrics_query(bot: &Bot, gid: u64) -> Option<String> {
    if !bot.is_playing(gid) {
        return None;
    }
    let p = bot.player(gid);
    let pl = p.lock();
    let c = pl.current.as_ref()?;
    Some(crate::lyrics::query_from_track(&c.track.info.title, c.track.info.author.as_deref()))
}

/// Lyrics als Embeds (aufgeteilt auf max. 4000 Zeichen).
pub async fn lyrics_embeds(bot: &Bot, gid: u64, title: &str) -> Option<Vec<CreateEmbed>> {
    let l = crate::lyrics::fetch(&bot.http, title).await?;
    let content = l.content.trim().to_string();
    if content.len() > 15000 {
        return None;
    }
    let colour = bot.bot_colour(gid);
    let mut chunks = Vec::new();
    let mut rest = content.as_str();
    while rest.chars().count() > 4000 {
        let cut: usize = rest.char_indices().nth(4000).map(|(i, _)| i).unwrap_or(rest.len());
        let window = &rest[..cut];
        let idx = window.rfind("\n\n").or_else(|| window.rfind('\n')).or_else(|| window.rfind(' ')).unwrap_or(cut);
        let idx = if idx == 0 { cut } else { idx };
        chunks.push(rest[..idx].trim().to_string());
        rest = rest[idx..].trim_start();
    }
    chunks.push(rest.trim().to_string());
    Some(
        chunks
            .into_iter()
            .enumerate()
            .map(|(i, c)| {
                let eb = CreateEmbed::new().colour(colour).description(c);
                if i == 0 {
                    eb.title(&l.title).author(serenity::all::CreateEmbedAuthor::new(&l.artist))
                } else {
                    eb
                }
            })
            .collect(),
    )
}
