//! Admin-Befehle (queuetype, setdj, setskip, settc, setvc) und /settings.

use serenity::all::{CreateEmbed, CreateEmbedFooter, GuildId};

use super::{Ctx, Reply};
use crate::queue::{QueueType, RepeatMode};

pub async fn settings(ctx: &Ctx) {
    let s = ctx.bot.settings.get(ctx.gid);
    let (name, guilds, connections) = {
        let cache = &ctx.sctx.cache;
        let me = cache.current_user().name.clone();
        let guilds = cache.guilds().len();
        let conns = cache.guilds().iter().filter(|g| ctx.bot.bot_voice_channel(g.get()).is_some()).count();
        (me, guilds, conns)
    };
    let (tc_name, role_name) = match ctx.sctx.cache.guild(GuildId::new(ctx.gid)) {
        Some(g) => (
            g.channels.get(&serenity::all::ChannelId::new(s.text_channel_id.max(1))).map(|c| c.name.clone()),
            g.roles.get(&serenity::all::RoleId::new(s.dj_role_id.max(1))).map(|r| r.name.clone()),
        ),
        None => (None, None),
    };
    let skip = if s.skip_ratio < 0.0 { ctx.cfg().skipratio } else { s.skip_ratio };
    let desc = format!(
        "Text Channel: {}\nVoice Channel: {}\nDJ Role: {}\nRepeat Mode: {}\nQueue Type: {}\nDefault Playlist: {}\nSkip Ratio: `{}%`\nVolume: `{}`",
        if s.text_channel_id == 0 { "Any".into() } else { tc_name.map(|n| format!("**#{n}**")).unwrap_or_else(|| format!("<#{}>", s.text_channel_id)) },
        if s.voice_channel_id == 0 { "Any".into() } else { format!("<#{}>", s.voice_channel_id) },
        if s.dj_role_id == 0 { "None".into() } else { role_name.map(|n| format!("**{n}**")).unwrap_or_else(|| "None".into()) },
        if s.repeat_mode == RepeatMode::Off { s.repeat_mode.name().to_string() } else { format!("**{}**", s.repeat_mode.name()) },
        if s.queue_type == QueueType::Fair { s.queue_type.name().to_string() } else { format!("**{}**", s.queue_type.name()) },
        s.default_playlist.as_ref().map(|p| format!("**{p}**")).unwrap_or_else(|| "None".into()),
        (skip * 100.0).round(),
        s.volume,
    );
    let embed = CreateEmbed::new()
        .colour(ctx.bot.bot_colour(ctx.gid))
        .description(desc)
        .footer(CreateEmbedFooter::new(format!("{guilds} servers | {connections} audio connections")));
    ctx.send(Reply::text(format!("🎧 **{}** settings:", name)).embed(embed)).await;
}

pub async fn queuetype(ctx: &Ctx) {
    let current = ctx.bot.settings.get(ctx.gid).queue_type;
    let Some(arg) = ctx.str("type") else {
        ctx.success(format!("Current queue type is: `{}`.", current.name())).await;
        return;
    };
    let Some(value) = QueueType::parse(&arg) else {
        ctx.error("Invalid queue type. Valid types are: [linear|fair]").await;
        return;
    };
    if value != current {
        ctx.bot.settings.update(ctx.gid, |s| s.queue_type = value);
        ctx.bot.player(ctx.gid).lock().queue.kind = value;
    }
    ctx.success(format!("Queue type was set to `{}`.", value.name())).await;
}

pub async fn setdj(ctx: &Ctx) {
    match ctx.role("role") {
        None => {
            ctx.bot.settings.update(ctx.gid, |s| s.dj_role_id = 0);
            ctx.success("DJ role cleared; Only Admins can use the DJ commands.").await;
        }
        Some(r) => {
            ctx.bot.settings.update(ctx.gid, |s| s.dj_role_id = r.id.get());
            ctx.success(format!("DJ commands can now be used by users with the **{}** role.", r.name)).await;
        }
    }
}

pub async fn setskip(ctx: &Ctx) {
    let Some(val) = ctx.int("percent").filter(|v| (0..=100).contains(v)) else {
        ctx.error("The provided value must be between 0 and 100!").await;
        return;
    };
    ctx.bot.settings.update(ctx.gid, |s| s.skip_ratio = val as f64 / 100.0);
    let gname = ctx.sctx.cache.guild(GuildId::new(ctx.gid)).map(|g| g.name.clone()).unwrap_or_default();
    ctx.success(format!("Skip percentage has been set to `{val}%` of listeners on *{gname}*")).await;
}

pub async fn settc(ctx: &Ctx) {
    match ctx.channel("channel") {
        None => {
            ctx.bot.settings.update(ctx.gid, |s| s.text_channel_id = 0);
            ctx.success("Music commands can now be used in any channel").await;
        }
        Some(c) => {
            ctx.bot.settings.update(ctx.gid, |s| s.text_channel_id = c.id.get());
            ctx.success(format!("Music commands can now only be used in <#{}>", c.id)).await;
        }
    }
}

pub async fn setvc(ctx: &Ctx) {
    match ctx.channel("channel") {
        None => {
            ctx.bot.settings.update(ctx.gid, |s| s.voice_channel_id = 0);
            ctx.success("Music can now be played in any channel").await;
        }
        Some(c) => {
            ctx.bot.settings.update(ctx.gid, |s| s.voice_channel_id = c.id.get());
            ctx.success(format!("Music can now only be played in <#{}>", c.id)).await;
        }
    }
}
