//! /player panel und die Buttons des Player-Panels (Custom-IDs `p_*`).

use std::sync::Arc;
use std::time::Duration;

use rand::seq::SliceRandom;
use serenity::all::{
    ComponentInteraction, ComponentInteractionDataKind, Context, CreateEmbed, CreateEmbedAuthor, CreateInteractionResponse,
    CreateInteractionResponseFollowup, CreateInteractionResponseMessage, CreateMessage, GuildId, Permissions,
};

use super::music::{current_lyrics_query, history_view, lyrics_embeds, queue_page, replay, skip_logic};
use super::{dj_allowed, wait_component, Ctx};
use crate::bot::Bot;
use crate::queue::{RepeatMode, Requester};
use crate::util::{escape_md, filter, format_time};

pub async fn panel(ctx: &Ctx) {
    if !ctx.music_check(false, false).await {
        return;
    }
    ctx.bot.ensure_panel(ctx.gid, Some(ctx.channel_id()), true).await;
    if ctx.bot.panels.get(&ctx.gid).map(|e| e.value().0 == ctx.channel_id()).unwrap_or(false) {
        ctx.success("Player-Panel ist da 👇").await;
    } else {
        ctx.error("Ich kann in diesem Kanal nicht schreiben (Rechte: Nachrichten senden, Links einbetten).").await;
    }
}

fn eph(text: impl Into<String>) -> CreateInteractionResponse {
    CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().content(filter(&text.into())).ephemeral(true))
}

fn requester_of(ci: &ComponentInteraction) -> Requester {
    let u = &ci.user;
    Requester { id: u.id.get(), name: u.global_name.clone().unwrap_or_else(|| u.name.clone()), avatar: Some(u.face()) }
}

/// Panel neu rendern und die Button-Interaktion damit beantworten (sofortiges Feedback).
async fn update_panel_response(bot: &Bot, gid: u64) -> CreateInteractionResponse {
    let (embed, comps, key) = bot.panel_content(gid).await;
    bot.panel_last.insert(gid, key);
    CreateInteractionResponse::UpdateMessage(CreateInteractionResponseMessage::new().embed(embed).components(comps))
}

pub async fn panel_button(bot: &Arc<Bot>, sctx: &Context, ci: ComponentInteraction) {
    let Some(gid) = ci.guild_id.map(|g| g.get()) else { return };
    let cfg = bot.cfg();
    let id = ci.data.custom_id.clone();
    let uid = ci.user.id.get();
    let is_dj = {
        let perms = ci.member.as_ref().and_then(|m| m.permissions).unwrap_or(Permissions::empty());
        dj_allowed(bot, gid, uid, perms, ci.member.as_ref().map(|m| m.roles.as_slice()))
    };
    let in_channel = {
        let bot_ch = bot.bot_voice_channel(gid);
        let user_ch = sctx.cache.guild(GuildId::new(gid)).and_then(|g| g.voice_states.get(&ci.user.id).and_then(|v| v.channel_id));
        bot_ch.is_some() && bot_ch == user_ch
    };
    let need_dj = matches!(id.as_str(), "p_prev" | "p_pause" | "p_stop" | "p_shuffle" | "p_repeat" | "p_voldown" | "p_volup" | "p_autoplay" | "p_apnext");
    let need_listen = need_dj || id == "p_skip";
    let http = &sctx.http;

    if need_dj && !is_dj {
        let _ = ci.create_response(http, eph(format!("{} Only DJs can use this button!", cfg.error))).await;
        return;
    }
    if need_listen && !in_channel && !(id == "p_prev" && !bot.in_voice(gid)) && !(id == "p_autoplay" || id == "p_apnext") {
        let where_ = bot.bot_voice_channel(gid).map(|c| format!("<#{c}>")).unwrap_or_else(|| "the bot's voice channel".into());
        let _ = ci.create_response(http, eph(format!("{} You must be listening in {where_} to use that!", cfg.error))).await;
        return;
    }

    let resp = match id.as_str() {
        "p_pause" => {
            if bot.is_playing(gid) {
                let paused = bot.player(gid).lock().paused;
                bot.set_paused(gid, !paused);
            }
            update_panel_response(bot, gid).await
        }
        "p_skip" => {
            let msg = skip_logic(bot, gid, uid, sctx);
            let _ = ci.create_response(http, eph(msg)).await;
            bot.refresh_panel(gid).await;
            return;
        }
        "p_stop" => {
            bot.stop_and_clear(gid);
            bot.leave(gid).await;
            update_panel_response(bot, gid).await
        }
        "p_prev" => {
            if bot.player(gid).lock().history.is_empty() {
                eph(format!("{} Es gibt keinen vorherigen Song.", cfg.warning))
            } else if bot.in_voice(gid) {
                bot.previous(gid);
                update_panel_response(bot, gid).await
            } else {
                // Erst bestätigen, dann verbinden (Voice-Join kann > 3 s dauern)
                let _ = ci.create_response(http, CreateInteractionResponse::Acknowledge).await;
                match super::music_check(bot, sctx, gid, ci.user.id, ci.channel_id, false, true).await {
                    Ok(()) => {
                        bot.previous(gid);
                        bot.refresh_panel(gid).await;
                    }
                    Err(e) => {
                        let _ = ci
                            .create_followup(http, CreateInteractionResponseFollowup::new().content(filter(&format!("{} {e}", cfg.error))).ephemeral(true))
                            .await;
                    }
                }
                return;
            }
        }
        "p_shuffle" => {
            {
                let p = bot.player(gid);
                let mut pl = p.lock();
                pl.queue.list.shuffle(&mut rand::thread_rng());
            }
            update_panel_response(bot, gid).await
        }
        "p_repeat" => {
            bot.settings.update(gid, |s| {
                s.repeat_mode = match s.repeat_mode {
                    RepeatMode::Off => RepeatMode::All,
                    RepeatMode::All => RepeatMode::Single,
                    RepeatMode::Single => RepeatMode::Off,
                }
            });
            update_panel_response(bot, gid).await
        }
        "p_voldown" | "p_volup" => {
            let vol = bot.player(gid).lock().volume as i64;
            let step = if id == "p_volup" { 10 } else { -10 };
            bot.set_volume(gid, (vol + step).clamp(0, 150) as u32);
            update_panel_response(bot, gid).await
        }
        "p_autoplay" => {
            bot.settings.update(gid, |s| s.autoplay = !s.autoplay);
            // Eingeschaltet: Vorschlag berechnen bzw. sofort loslegen, wenn nichts läuft
            bot.on_autoplay_toggled(gid);
            update_panel_response(bot, gid).await
        }
        "p_apnext" => {
            // Pool ist meist schon geladen → sofort; sonst ~1 s (innerhalb der 3-s-Frist)
            bot.refresh_autoplay(gid, true).await;
            update_panel_response(bot, gid).await
        }
        "p_queue" => {
            let (head, embed, _) = queue_page(bot, gid, 1);
            CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().content(head).embed(embed).ephemeral(true))
        }
        "p_save" => {
            let cur = bot.player(gid).lock().current.as_ref().map(|c| c.track.info.clone());
            let Some(info) = cur else {
                let _ = ci.create_response(http, eph(format!("{} There must be music playing to use that!", cfg.error))).await;
                return;
            };
            let gname = sctx.cache.guild(GuildId::new(gid)).map(|g| g.name.clone()).unwrap_or_default();
            let mut eb = CreateEmbed::new()
                .title(escape_md(&info.title))
                .colour(bot.bot_colour(gid))
                .description(format!(
                    "{}\n`{}`{}",
                    info.url,
                    format_time(info.duration_ms),
                    info.author.as_ref().map(|a| format!(" · {}", escape_md(a))).unwrap_or_default()
                ))
                .author(CreateEmbedAuthor::new(format!("⭐ Gespeichert auf {gname}")));
            if info.url.starts_with("http") {
                eb = eb.url(&info.url);
            }
            if let Some(yid) = &info.youtube_id {
                eb = eb.thumbnail(format!("https://img.youtube.com/vi/{yid}/mqdefault.jpg"));
            }
            let dm = ci.user.direct_message(http, CreateMessage::new().embed(eb)).await;
            match dm {
                Ok(_) => eph(format!("{} **{}** per DM gespeichert.", cfg.success, escape_md(&info.title))),
                Err(_) => eph(format!("{} DMs sind zu – hier der Link: {}", cfg.warning, info.url)),
            }
        }
        "p_lyrics" => {
            let Some(q) = current_lyrics_query(bot, gid) else {
                let _ = ci.create_response(http, eph(format!("{} There must be music playing to use that!", cfg.error))).await;
                return;
            };
            let _ = ci
                .create_response(http, CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new().ephemeral(true)))
                .await;
            match lyrics_embeds(bot, gid, &q).await {
                Some(embeds) => {
                    for (i, e) in embeds.into_iter().enumerate() {
                        if i == 0 {
                            let _ = ci.edit_response(http, serenity::all::EditInteractionResponse::new().embed(e)).await;
                        } else {
                            let _ = ci.create_followup(http, CreateInteractionResponseFollowup::new().embed(e).ephemeral(true)).await;
                        }
                    }
                }
                None => {
                    let _ = ci
                        .edit_response(
                            http,
                            serenity::all::EditInteractionResponse::new()
                                .content(format!("{} Lyrics for `{}` could not be found! Try `/lyrics song:<name>`", cfg.error, q)),
                        )
                        .await;
                }
            }
            return;
        }
        "p_history" => {
            let Some((embed, comps, tracks)) = history_view(bot, gid) else {
                let _ = ci.create_response(http, eph(format!("{} Es wurde noch nichts gespielt.", cfg.warning))).await;
                return;
            };
            let r = CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().embed(embed).components(comps).ephemeral(true));
            if ci.create_response(http, r).await.is_err() {
                return;
            }
            let Ok(msg) = ci.get_response(http).await else { return };
            let Some(sel) = wait_component(sctx, &msg, uid, Duration::from_secs(120)).await else {
                let _ = ci.edit_response(http, serenity::all::EditInteractionResponse::new().components(vec![])).await;
                return;
            };
            let picked: Vec<usize> = match &sel.data.kind {
                ComponentInteractionDataKind::StringSelect { values } => values.iter().filter_map(|v| v.parse().ok()).collect(),
                _ => vec![],
            };
            let _ = sel.create_response(http, CreateInteractionResponse::Acknowledge).await;
            let text = replay(bot, sctx, gid, ci.user.id, ci.channel_id, requester_of(&ci), picked.into_iter().filter_map(|i| tracks.get(i).cloned()).collect()).await;
            let _ = ci.edit_response(http, serenity::all::EditInteractionResponse::new().content(filter(&text)).embeds(vec![]).components(vec![])).await;
            return;
        }
        _ => CreateInteractionResponse::Acknowledge,
    };
    if let Err(e) = ci.create_response(http, resp).await {
        tracing::warn!("Panel-Button {id}: {e}");
    }
}
