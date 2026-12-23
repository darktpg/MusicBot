//! DJ-Befehle: /queue move|clear|skipto|removeuser, /player pause|resume|stop|forceskip|volume|repeat|autoplay.

use super::music::touch_panel;
use super::Ctx;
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
    touch_panel(&ctx.bot, ctx.gid);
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
    touch_panel(&ctx.bot, ctx.gid);
    ctx.success(format!("Moved **{}** from position `{}` to `{}`.", escape_md(&title), from, to)).await;
}

pub async fn clear(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(true, false).await {
        return;
    }
    let n = {
        let p = ctx.bot.player(ctx.gid);
        let mut pl = p.lock();
        let n = pl.queue.len();
        pl.queue.clear();
        n
    };
    touch_panel(&ctx.bot, ctx.gid);
    ctx.success(format!("Removed **{n}** entries from the queue.")).await;
}

pub async fn pause(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(true, false).await {
        return;
    }
    if ctx.bot.player(ctx.gid).lock().paused {
        ctx.warning("The player is already paused! Use `/player action:resume` or ⏯ to unpause!").await;
        return;
    }
    ctx.bot.set_paused(ctx.gid, true);
    touch_panel(&ctx.bot, ctx.gid);
    ctx.success(format!("Paused **{}**.", escape_md(&ctx.bot.current_title(ctx.gid).unwrap_or_default()))).await;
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
    touch_panel(&ctx.bot, ctx.gid);
    ctx.success(format!("Resumed **{}**.", escape_md(&ctx.bot.current_title(ctx.gid).unwrap_or_default()))).await;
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
        Some("off") => RepeatMode::Off,
        Some("all") => RepeatMode::All,
        Some(_) => RepeatMode::Single,
    };
    ctx.bot.settings.update(ctx.gid, |s| s.repeat_mode = value);
    touch_panel(&ctx.bot, ctx.gid);
    ctx.success(format!("Repeat mode is now `{}`", value.name())).await;
}

pub async fn autoplay(ctx: &Ctx) {
    if !ctx.dj_check().await {
        return;
    }
    let current = ctx.bot.settings.get(ctx.gid).autoplay;
    let value = ctx.bool("enabled").unwrap_or(!current);
    ctx.bot.settings.update(ctx.gid, |s| s.autoplay = value);
    ctx.bot.on_autoplay_toggled(ctx.gid);
    touch_panel(&ctx.bot, ctx.gid);
    ctx.success(if value {
        "📻 Autoplay ist **an** – wenn die Warteschlange leer ist, laufen ähnliche Songs weiter."
    } else {
        "📻 Autoplay ist **aus**."
    })
    .await;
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
    touch_panel(&ctx.bot, ctx.gid);
    ctx.success("The player has stopped and the queue has been cleared.").await;
}

pub async fn volume(ctx: &Ctx) {
    if !ctx.dj_check().await || !ctx.music_check(false, false).await {
        return;
    }
    let vol = ctx.bot.player(ctx.gid).lock().volume;
    match ctx.int("level") {
        None => {
            ctx.reply(format!("{} Current volume is `{}`", volume_icon(vol), vol)).await;
        }
        Some(n) => {
            let n = n.clamp(0, 150) as u32;
            ctx.bot.set_volume(ctx.gid, n);
            touch_panel(&ctx.bot, ctx.gid);
            ctx.reply(format!("{} Volume changed from `{}` to `{}`", volume_icon(n), vol, n)).await;
        }
    }
}
