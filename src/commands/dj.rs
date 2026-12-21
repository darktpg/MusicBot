//! DJ-Befehle: forceremove, forceskip, movetrack, pause, resume, playnext, repeat, skipto, stop, volume.

use super::{Ctx, Reply};
use crate::queue::RepeatMode;
use crate::util::{escape_md, volume_icon};

pub async fn forceremove(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(true, false).await {
        return;
    }
    let Some(target) = ctx.user_opt("user") else {
        ctx.error("You need to mention a user!").await;
        return;
    };
    let p = ctx.bot.player(ctx.gid);
    if p.lock().queue.is_empty() {
        ctx.error("There is nothing in the queue!").await;
        return;
    }
    let count = p.lock().queue.remove_all(target.id.get());
    if count == 0 {
        ctx.warning(format!("**{}** doesn't have any songs in the queue!", target.name)).await;
    } else {
        ctx.success(format!("Successfully removed `{count}` entries from {}.", target.name)).await;
    }
}

pub async fn forceskip(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(true, false).await {
        return;
    }
    let title = escape_md(&ctx.bot.current_title(ctx.gid).unwrap_or_default());
    let req = ctx.bot.current_requester(ctx.gid).unwrap_or_default();
    ctx.bot.skip(ctx.gid);
    ctx.success(format!(
        "Skipped **{}** {}",
        title,
        if req.id == 0 { "(autoplay)".to_string() } else { format!("(requested by **{}**)", req.name) }
    ))
    .await;
}

pub async fn movetrack(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(true, false).await {
        return;
    }
    let (Some(from), Some(to)) = (ctx.int("from"), ctx.int("to")) else {
        ctx.error("Please include two valid indexes.").await;
        return;
    };
    if from == to {
        ctx.error("Can't move a track to the same position.").await;
        return;
    }
    let p = ctx.bot.player(ctx.gid);
    let size = p.lock().queue.len() as i64;
    for pos in [from, to] {
        if pos < 1 || pos > size {
            ctx.error(format!("`{pos}` is not a valid position in the queue!")).await;
            return;
        }
    }
    let title = p.lock().queue.move_item(from as usize - 1, to as usize - 1).info.title.clone();
    ctx.success(format!("Moved **{}** from position `{}` to `{}`.", escape_md(&title), from, to)).await;
}

pub async fn pause(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(true, false).await {
        return;
    }
    if ctx.bot.player(ctx.gid).lock().paused {
        ctx.warning("The player is already paused! Use `/resume` or `/play` to unpause!").await;
        return;
    }
    ctx.bot.set_paused(ctx.gid, true);
    ctx.success(format!(
        "Paused **{}**. Type `/resume` or `/play` to unpause!",
        escape_md(&ctx.bot.current_title(ctx.gid).unwrap_or_default())
    ))
    .await;
}

pub async fn resume(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(true, false).await {
        return;
    }
    if !ctx.bot.player(ctx.gid).lock().paused {
        ctx.warning("The player is not paused!").await;
        return;
    }
    ctx.bot.set_paused(ctx.gid, false);
    ctx.success(format!("Resumed **{}**.", escape_md(&ctx.bot.current_title(ctx.gid).unwrap_or_default()))).await;
}

pub async fn playnext(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(false, true).await {
        return;
    }
    let input = match (ctx.str("query"), ctx.attachment("file")) {
        (Some(q), _) => super::music::prepare_input(ctx, &q),
        (None, Some(f)) => f.url.clone(),
        _ => {
            ctx.warning("Please include a song title or URL!").await;
            return;
        }
    };
    ctx.defer().await;
    ctx.edit(Reply::text(format!("{} Loading... `[{}]`", ctx.cfg().loading, input))).await;
    super::music::load_and_queue(ctx, &input, true).await;
}

pub async fn repeat(ctx: &Ctx) {
    if !ctx.dj_check().await {
        return;
    }
    let current = ctx.bot.settings.get(ctx.gid).repeat_mode;
    let value = match ctx.str("mode").map(|s| s.to_lowercase()).as_deref() {
        None => {
            if current == RepeatMode::Off {
                RepeatMode::All
            } else {
                RepeatMode::Off
            }
        }
        Some("off") | Some("false") => RepeatMode::Off,
        Some("all") | Some("on") | Some("true") => RepeatMode::All,
        Some("single") | Some("one") => RepeatMode::Single,
        Some(_) => {
            ctx.error("Valid options are `off`, `all` or `single` (or leave empty to toggle between `off` and `all`)").await;
            return;
        }
    };
    ctx.bot.settings.update(ctx.gid, |s| s.repeat_mode = value);
    ctx.success(format!("Repeat mode is now `{}`", value.name())).await;
}

pub async fn skipto(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(true, false).await {
        return;
    }
    let index = ctx.int("position").unwrap_or(0);
    let p = ctx.bot.player(ctx.gid);
    let size = p.lock().queue.len() as i64;
    if index < 1 || index > size {
        ctx.error(format!("Position must be a valid integer between 1 and {size}!")).await;
        return;
    }
    let title = {
        let mut pl = p.lock();
        pl.queue.skip(index as usize - 1);
        pl.queue.list[0].info.title.clone()
    };
    ctx.bot.skip(ctx.gid);
    ctx.success(format!("Skipped to **{}**", escape_md(&title))).await;
}

pub async fn stop(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(false, false).await {
        return;
    }
    ctx.bot.stop_and_clear(ctx.gid);
    ctx.bot.leave(ctx.gid).await;
    ctx.success("The player has stopped and the queue has been cleared.").await;
}

pub async fn volume(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(false, false).await {
        return;
    }
    let vol = ctx.bot.player(ctx.gid).lock().volume;
    match ctx.int("volume") {
        None => {
            ctx.reply(format!("{} Current volume is `{}`", volume_icon(vol), vol)).await;
        }
        Some(n) if !(0..=150).contains(&n) => {
            ctx.error("Volume must be a valid integer between 0 and 150!").await;
        }
        Some(n) => {
            ctx.bot.set_volume(ctx.gid, n as u32);
            ctx.reply(format!("{} Volume changed from `{}` to `{}`", volume_icon(n as u32), vol, n)).await;
        }
    }
}
