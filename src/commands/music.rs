//! Musik-Befehle: play, search, scsearch, queue, nowplaying, remove, seek, shuffle, skip, lyrics, playlists.

use std::time::Duration;

use serenity::all::{
    ButtonStyle, CreateActionRow, CreateEmbed, CreateEmbedFooter, CreateInteractionResponse,
    CreateInteractionResponseMessage,
};

use super::{button, wait_button, Ctx, Reply};
use crate::bot::AddPos;
use crate::queue::{QueuedTrack, TrackInfo};
use crate::util::{escape_md, filter, format_time, parse_time};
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
            Some(p) => format!(" to the queue at position {p}"),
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
pub fn prepare_input(ctx: &Ctx, raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.starts_with('<') && s.ends_with('>') && s.len() > 2 {
        s = s[1..s.len() - 1].to_string();
    }
    for t in ctx.cfg().transforms {
        if let Ok(re) = regex::Regex::new(&t.pattern) {
            if re.is_match(&s) {
                s = re.replace(&s, t.replacement.as_str()).to_string();
                break;
            }
        }
    }
    s
}

fn queued(ctx: &Ctx, info: TrackInfo, input: &str) -> QueuedTrack {
    let start_ms = if info.duration_ms.is_some() { start_time_from_url(input) } else { 0 };
    QueuedTrack { info, requester: ctx.requester(), start_ms }
}

pub async fn play(ctx: &Ctx) {
    if !ctx.music_check(false, true).await {
        return;
    }
    if let Some(name) = ctx.str("playlist") {
        return play_playlist(ctx, &name).await;
    }
    let query = ctx.str("query");
    let file = ctx.attachment("file");
    if query.is_none() && file.is_none() {
        // Ohne Argumente: pausierten Player fortsetzen oder Hilfe zeigen
        let paused = ctx.bot.player(ctx.gid).lock().paused;
        if ctx.bot.current_title(ctx.gid).is_some() && paused {
            if ctx.is_dj() {
                ctx.bot.set_paused(ctx.gid, false);
                ctx.success(format!("Resumed **{}**.", escape_md(&ctx.bot.current_title(ctx.gid).unwrap_or_default())))
                    .await;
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
             `/play playlist:<name>` - plays the provided playlist"
        ))
        .await;
        return;
    }
    let input = match (&query, &file) {
        (Some(q), _) => prepare_input(ctx, q),
        (None, Some(f)) => f.url.clone(),
        _ => unreachable!(),
    };
    ctx.defer().await;
    let cfg = ctx.cfg();
    ctx.edit(Reply::text(format!("{} Loading... `[{}]`", cfg.loading, input))).await;
    load_and_queue(ctx, &input, false).await;
}

/// Gemeinsame Lade-Logik für /play und /playnext.
pub async fn load_and_queue(ctx: &Ctx, input: &str, playnext: bool) {
    let cfg = ctx.cfg();
    let mut result = ctx.bot.ytdl.load(input).await;
    // Kein Treffer bei einer URL → wie im Original auf YouTube-Suche zurückfallen
    if matches!(result, Ok(LoadResult::NoMatches)) && looks_like_url(input) {
        result = ctx.bot.ytdl.search_first("ytsearch", input).await;
    }
    match result {
        Err(e) => {
            ctx.edit(Reply::text(format!("{} Error loading: {}", cfg.error, e))).await;
        }
        Ok(LoadResult::NoMatches) => {
            ctx.edit(Reply::text(format!("{} No results found for `{}`.", cfg.warning, input))).await;
        }
        Ok(LoadResult::Track(info)) => load_single(ctx, info, None, input, playnext).await,
        Ok(LoadResult::Playlist { selected: Some(i), tracks, name }) => {
            let info = tracks[i].clone();
            if playnext {
                load_single(ctx, info, None, input, true).await
            } else {
                load_single(ctx, info, Some((tracks, i, name)), input, false).await
            }
        }
        Ok(LoadResult::Playlist { tracks, name, .. }) => {
            if playnext {
                // playnext lädt nur den ersten Track
                if let Some(first) = tracks.into_iter().next() {
                    load_single(ctx, first, None, input, true).await;
                }
                return;
            }
            let label = name.as_ref().map(|n| format!("(**{}**) ", escape_md(n))).unwrap_or_default();
            if tracks.is_empty() {
                ctx.edit(Reply::text(format!(
                    "{} The playlist {}could not be loaded or contained 0 entries",
                    cfg.warning, label
                )))
                .await;
                return;
            }
            let total = tracks.len();
            let count = add_all(ctx, tracks, None);
            if count == 0 {
                ctx.edit(Reply::text(format!(
                    "{} All entries in this playlist {}were longer than the allowed maximum (`{}`)",
                    cfg.warning,
                    label,
                    cfg.max_time_str()
                )))
                .await;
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
                ctx.edit(Reply::text(msg)).await;
            }
        }
    }
}

fn add_all(ctx: &Ctx, tracks: Vec<TrackInfo>, exclude: Option<usize>) -> usize {
    let cfg = ctx.cfg();
    let mut count = 0;
    for (i, info) in tracks.into_iter().enumerate() {
        if Some(i) == exclude || cfg.is_too_long(info.duration_ms) {
            continue;
        }
        ctx.bot.add_track(ctx.gid, QueuedTrack { info, requester: ctx.requester(), start_ms: 0 }, false);
        count += 1;
    }
    count
}

async fn load_single(
    ctx: &Ctx,
    info: TrackInfo,
    playlist: Option<(Vec<TrackInfo>, usize, Option<String>)>,
    input: &str,
    playnext: bool,
) {
    let cfg = ctx.cfg();
    if cfg.is_too_long(info.duration_ms) {
        ctx.edit(Reply::text(too_long_msg(ctx, &info))).await;
        return;
    }
    let pos = ctx.bot.add_track(ctx.gid, queued(ctx, info.clone(), input), playnext);
    let add_msg = added_msg(&cfg.success, &info, pos);
    let Some((tracks, selected, _name)) = playlist else {
        ctx.edit(Reply::text(add_msg)).await;
        return;
    };
    // Video mit angehängter Playlist: per Button nachladen (Original: Reaktionen 📥/🚫)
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
    let Some(msg) = ctx.edit(Reply::text(prompt).components(vec![row])).await else { return };
    let choice = wait_button(&ctx.sctx, &msg, ctx.uid(), Duration::from_secs(30)).await;
    let final_text = match &choice {
        Some(ci) if ci.data.custom_id == "m_load" => {
            let n = add_all(ctx, tracks, Some(selected));
            format!("{}\n{} Loaded **{}** additional tracks!", add_msg, cfg.success, n)
        }
        _ => add_msg,
    };
    match choice {
        Some(ci) => {
            let _ = ci
                .create_response(
                    &ctx.sctx.http,
                    CreateInteractionResponse::UpdateMessage(
                        CreateInteractionResponseMessage::new().content(final_text).components(vec![]),
                    ),
                )
                .await;
        }
        None => {
            ctx.edit(Reply::text(final_text)).await;
        }
    }
}

async fn play_playlist(ctx: &Ctx, name: &str) {
    let cfg = ctx.cfg();
    let dir = ctx.bot.playlists_dir();
    let Some(pl) = crate::playlists::get(&dir, name) else {
        ctx.error(format!("I could not find `{name}.txt` in the Playlists folder.")).await;
        return;
    };
    ctx.defer().await;
    ctx.edit(Reply::text(format!("{} Loading playlist **{}**... ({} items)", cfg.loading, name, pl.items.len())))
        .await;
    let mut loaded = 0usize;
    let mut errors: Vec<String> = Vec::new();
    let mut collected: Vec<TrackInfo> = Vec::new();
    for (i, item) in pl.items.iter().enumerate() {
        match ctx.bot.ytdl.load_all(item).await {
            Ok(tracks) => {
                for t in tracks {
                    if cfg.is_too_long(t.duration_ms) {
                        errors.push(format!("`[{}]` **{}**: This track is longer than the allowed maximum", i + 1, item));
                        continue;
                    }
                    if pl.shuffle {
                        collected.push(t);
                    } else {
                        ctx.bot.add_track(ctx.gid, QueuedTrack { info: t, requester: ctx.requester(), start_ms: 0 }, false);
                    }
                    loaded += 1;
                }
            }
            Err(e) => errors.push(format!("`[{}]` **{}**: {}", i + 1, item, e)),
        }
    }
    if pl.shuffle {
        use rand::seq::SliceRandom;
        collected.shuffle(&mut rand::thread_rng());
        for t in collected {
            ctx.bot.add_track(ctx.gid, QueuedTrack { info: t, requester: ctx.requester(), start_ms: 0 }, false);
        }
    }
    let mut s = if loaded == 0 {
        format!("{} No tracks were loaded!", cfg.warning)
    } else {
        format!("{} Loaded **{}** tracks!", cfg.success, loaded)
    };
    if !errors.is_empty() {
        s.push_str("\nThe following tracks failed to load:");
        for e in errors {
            s.push('\n');
            s.push_str(&e);
        }
    }
    if s.chars().count() > 2000 {
        s = s.chars().take(1994).collect::<String>() + " (...)";
    }
    ctx.edit(Reply::text(s)).await;
}

/// /search und /scsearch: Ergebnisliste mit Auswahl-Buttons.
pub async fn search(ctx: &Ctx, prefix: &str) {
    if !ctx.music_check(false, true).await {
        return;
    }
    let Some(query) = ctx.str("query") else {
        ctx.error("Please include a query.").await;
        return;
    };
    let cfg = ctx.cfg();
    ctx.defer().await;
    ctx.edit(Reply::text(format!("{} Searching... `[{}]`", cfg.searching, query))).await;
    let n = cfg.ytdlp.search_results.clamp(1, 5);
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
    let numbers = ["1️⃣", "2️⃣", "3️⃣", "4️⃣", "5️⃣"];
    let desc: String = results
        .iter()
        .enumerate()
        .map(|(i, t)| {
            format!(
                "{} `[{}]` [**{}**]({}){}\n",
                numbers[i],
                format_time(t.duration_ms),
                escape_md(&crate::util::truncate(&t.title, 90)),
                t.url,
                t.author.as_ref().map(|a| format!(" · {}", escape_md(a))).unwrap_or_default()
            )
        })
        .collect();
    let mut buttons: Vec<_> = (0..results.len())
        .map(|i| button(&format!("m_pick_{i}"), &(i + 1).to_string(), ButtonStyle::Primary))
        .collect();
    buttons.push(button("m_cancel", "Cancel", ButtonStyle::Danger).emoji('✖'));
    let embed = CreateEmbed::new()
        .colour(ctx.bot.bot_colour(ctx.gid))
        .description(desc)
        .footer(CreateEmbedFooter::new("Pick a result – menu expires in 1 minute"));
    let Some(msg) = ctx
        .edit(
            Reply::text(format!("{} Search results for `{}`:", cfg.success, query))
                .embed(embed)
                .components(vec![CreateActionRow::Buttons(buttons)]),
        )
        .await
    else {
        return;
    };
    let Some(ci) = wait_button(&ctx.sctx, &msg, ctx.uid(), Duration::from_secs(60)).await else {
        ctx.edit(Reply::text(format!("{} Search for `{}` timed out.", cfg.warning, query))).await;
        return;
    };
    let update = |text: String| {
        CreateInteractionResponse::UpdateMessage(
            CreateInteractionResponseMessage::new().content(filter(&text)).embeds(vec![]).components(vec![]),
        )
    };
    let Some(idx) = ci.data.custom_id.strip_prefix("m_pick_").and_then(|s| s.parse::<usize>().ok()) else {
        let _ = ci.create_response(&ctx.sctx.http, update(format!("{} Search cancelled.", cfg.warning))).await;
        return;
    };
    let info = results[idx].clone();
    if cfg.is_too_long(info.duration_ms) {
        let _ = ci.create_response(&ctx.sctx.http, update(too_long_msg(ctx, &info))).await;
        return;
    }
    // Nutzer kann inzwischen den Kanal verlassen haben → Bot ggf. neu verbinden
    if !ctx.bot.in_voice(ctx.gid) {
        if let Some(vc) = ctx
            .sctx
            .cache
            .guild(ctx.guild_id())
            .and_then(|g| g.voice_states.get(&ctx.cmd.user.id).and_then(|v| v.channel_id))
        {
            let _ = ctx.bot.join(ctx.gid, vc).await;
        }
    }
    let pos = ctx.bot.add_track(ctx.gid, QueuedTrack { info: info.clone(), requester: ctx.requester(), start_ms: 0 }, false);
    let _ = ci.create_response(&ctx.sctx.http, update(added_msg(&cfg.success, &info, pos))).await;
}

pub async fn nowplaying(ctx: &Ctx) {
    if !ctx.music_check(false, false).await {
        return;
    }
    match ctx.bot.now_playing(ctx.gid).await {
        Some((content, embed)) => {
            let comps = ctx.bot.np_buttons(ctx.gid);
            if let Some(m) = ctx.send(Reply::text(content).embed(embed).components(comps)).await {
                if !ctx.cfg().npimages {
                    ctx.bot.np_messages.insert(ctx.gid, (m.channel_id, m.id));
                }
            }
        }
        None => {
            let (content, embed) = ctx.bot.no_music(ctx.gid);
            ctx.send(Reply::text(content).embed(embed)).await;
            ctx.bot.np_messages.remove(&ctx.gid);
        }
    }
}

/// Queue-Seite als (Kopfzeile, Embed, Seitenzahl).
pub fn queue_page(bot: &crate::bot::Bot, gid: u64, page: usize) -> (String, CreateEmbed, usize) {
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
        .description(lines)
        .footer(CreateEmbedFooter::new(format!("Page {page}/{pages}")));
    (filter(&head), embed, pages)
}

pub async fn queue(ctx: &Ctx) {
    if !ctx.music_check(true, false).await {
        return;
    }
    let cfg = ctx.cfg();
    if ctx.bot.player(ctx.gid).lock().queue.is_empty() {
        let np = ctx.bot.now_playing(ctx.gid).await;
        let has_np = np.is_some();
        let (_, embed) = np.unwrap_or_else(|| ctx.bot.no_music(ctx.gid));
        let m = ctx.send(Reply::text(format!("{} There is no music in the queue!", cfg.warning)).embed(embed)).await;
        if let (Some(m), true) = (m, has_np && !cfg.npimages) {
            ctx.bot.np_messages.insert(ctx.gid, (m.channel_id, m.id));
        }
        return;
    }
    let mut page = ctx.int("page").unwrap_or(1).max(1) as usize;
    let (head, embed, pages) = queue_page(&ctx.bot, ctx.gid, page);
    let nav = |pages: usize| {
        if pages <= 1 {
            vec![]
        } else {
            vec![CreateActionRow::Buttons(vec![
                button("m_prev", "◀", ButtonStyle::Secondary),
                button("m_next", "▶", ButtonStyle::Secondary),
                button("m_stop", "■", ButtonStyle::Secondary),
            ])]
        }
    };
    let Some(msg) = ctx.send(Reply::text(head).embed(embed).components(nav(pages))).await else { return };
    if pages <= 1 {
        return;
    }
    while let Some(ci) = wait_button(&ctx.sctx, &msg, ctx.uid(), Duration::from_secs(60)).await {
        let (_, _, pages) = queue_page(&ctx.bot, ctx.gid, 1);
        match ci.data.custom_id.as_str() {
            "m_prev" => page = if page <= 1 { pages } else { page - 1 },
            "m_next" => page = if page >= pages { 1 } else { page + 1 },
            _ => {
                let _ = ci
                    .create_response(
                        &ctx.sctx.http,
                        CreateInteractionResponse::UpdateMessage(CreateInteractionResponseMessage::new().components(vec![])),
                    )
                    .await;
                return;
            }
        }
        let (head, embed, pages) = queue_page(&ctx.bot, ctx.gid, page);
        let _ = ci
            .create_response(
                &ctx.sctx.http,
                CreateInteractionResponse::UpdateMessage(
                    CreateInteractionResponseMessage::new().content(head).embed(embed).components(nav(pages)),
                ),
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
    if qt.identifier() == ctx.uid() {
        p.lock().queue.remove(pos - 1);
        ctx.success(format!("Removed **{}** from the queue", escape_md(&qt.info.title))).await;
    } else if is_dj {
        p.lock().queue.remove(pos - 1);
        let who = if qt.requester.name.is_empty() { "someone".to_string() } else { format!("**{}**", qt.requester.name) };
        ctx.success(format!("Removed **{}** from the queue (requested by {})", escape_md(&qt.info.title), who)).await;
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
    ctx.success(format!(
        "Successfully seeked to `{}/{}`!",
        format_time(Some(target)),
        format_time(Some(duration))
    ))
    .await;
}

pub async fn shuffle(ctx: &Ctx) {
    if !ctx.music_check(true, true).await {
        return;
    }
    let s = ctx.bot.player(ctx.gid).lock().queue.shuffle(ctx.uid());
    match s {
        0 => ctx.error("You don't have any music in the queue to shuffle!").await,
        1 => ctx.warning("You only have one song in the queue!").await,
        n => ctx.success(format!("You successfully shuffled your {n} entries.")).await,
    };
}

/// Voteskip-Logik, gemeinsam für /skip und den ⏭-Button. Gibt die Antwort zurück.
pub fn skip_logic(bot: &std::sync::Arc<crate::bot::Bot>, gid: u64, uid: u64, sctx: &serenity::all::Context) -> String {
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
    ctx.reply(msg).await;
}

pub async fn lyrics(ctx: &Ctx) {
    if !ctx.music_check(false, false).await {
        return;
    }
    let manual = ctx.str("song");
    let title = match &manual {
        Some(t) => t.clone(),
        None => {
            if ctx.bot.is_playing(ctx.gid) {
                let (t, a) = {
                    let p = ctx.bot.player(ctx.gid);
                    let pl = p.lock();
                    let c = pl.current.as_ref().unwrap();
                    (c.track.info.title.clone(), c.track.info.author.clone())
                };
                crate::lyrics::query_from_track(&t, a.as_deref())
            } else {
                ctx.error("There must be music playing to use that!").await;
                return;
            }
        }
    };
    ctx.defer().await;
    let Some(l) = crate::lyrics::fetch(&ctx.bot.http, &title).await else {
        ctx.edit(Reply::text(format!(
            "{} Lyrics for `{}` could not be found!{}",
            ctx.cfg().error,
            title,
            if manual.is_none() { " Try entering the song name manually (`/lyrics song:<song name>`)" } else { "" }
        )))
        .await;
        return;
    };
    let colour = ctx.bot.bot_colour(ctx.gid);
    let content = l.content.trim().to_string();
    if content.len() > 15000 {
        ctx.edit(Reply::text(format!("{} Lyrics for `{}` found but likely not correct.", ctx.cfg().warning, title))).await;
        return;
    }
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
    for (i, chunk) in chunks.into_iter().enumerate() {
        let mut eb = CreateEmbed::new().colour(colour).description(chunk);
        if i == 0 {
            eb = eb.title(&l.title).author(serenity::all::CreateEmbedAuthor::new(&l.artist));
        }
        if i == 0 {
            ctx.edit(Reply::default().embed(eb)).await;
        } else {
            ctx.send(Reply::default().embed(eb)).await;
        }
    }
}

pub async fn playlists(ctx: &Ctx) {
    if !ctx.music_check(false, false).await {
        return;
    }
    let dir = ctx.bot.playlists_dir();
    if !dir.exists() {
        let _ = std::fs::create_dir_all(&dir);
        ctx.warning("Playlists folder does not exist and could not be created!").await;
        return;
    }
    let names = crate::playlists::names(&dir);
    if names.is_empty() {
        ctx.warning("There are no playlists in the Playlists folder!").await;
        return;
    }
    let mut s = format!("{} Available playlists:\n", ctx.cfg().success);
    for n in names {
        s.push_str(&format!("`{n}` "));
    }
    s.push_str("\nType `/play playlist:<name>` to play a playlist");
    ctx.reply(s).await;
}
