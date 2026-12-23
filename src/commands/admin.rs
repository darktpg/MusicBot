//! /settings: interaktives Einstellungs-Panel (nur für den Aufrufer sichtbar).
//! Ansehen darf jeder, ändern nur wer „Server verwalten“ hat (oder der Bot-Owner).

use std::time::Duration;

use serenity::all::{
    ButtonStyle, ChannelId, ComponentInteractionDataKind, CreateActionRow, CreateEmbed, CreateEmbedFooter,
    CreateInteractionResponse, CreateInteractionResponseMessage, CreateSelectMenu, CreateSelectMenuKind,
    CreateSelectMenuOption, RoleId,
};

use super::{button, wait_component, Ctx, Reply, TEXT_CHANNELS, VOICE_CHANNELS};
use crate::bot::Bot;
use crate::queue::{QueueType, RepeatMode};

const SKIP_STEPS: [f64; 6] = [0.0, 0.25, 0.5, 0.55, 0.75, 1.0];

fn settings_embed(bot: &Bot, gid: u64, editable: bool) -> CreateEmbed {
    let s = bot.settings.get(gid);
    let cfg = bot.cfg();
    let skip = if s.skip_ratio < 0.0 { cfg.skipratio } else { s.skip_ratio };
    let any = |id: u64| if id == 0 { "Alle".to_string() } else { format!("<#{id}>") };
    let desc = format!(
        "**Text-Kanal:** {}\n**Voice-Kanal:** {}\n**DJ-Rolle:** {}\n**Queue-Typ:** {} {}\n**Repeat:** {}\n\
         **Autoplay:** {}\n**Skip-Quote:** `{}%`{}\n**Standard-Playlist:** {}\n**Lautstärke:** `{}`",
        any(s.text_channel_id),
        any(s.voice_channel_id),
        match s.dj_role_id {
            0 => "keine (nur Admins)".to_string(),
            r if r == gid => "@everyone".to_string(),
            r => format!("<@&{r}>"),
        },
        s.queue_type.emoji(),
        s.queue_type.name(),
        s.repeat_mode.name(),
        if s.autoplay { "📻 an" } else { "aus" },
        (skip * 100.0).round(),
        if s.skip_ratio < 0.0 { " (global)" } else { "" },
        s.default_playlist.as_ref().map(|p| format!("`{p}`")).unwrap_or_else(|| "keine".into()),
        s.volume,
    );
    CreateEmbed::new()
        .title("⚙️ Server-Einstellungen")
        .colour(bot.bot_colour(gid))
        .description(desc)
        .footer(CreateEmbedFooter::new(if editable {
            "Mit den Menüs unten ändern · Standard-Playlist: /owner autoplaylist"
        } else {
            "Ändern: Berechtigung „Server verwalten“ nötig"
        }))
}

fn settings_components(bot: &Bot, gid: u64) -> Vec<CreateActionRow> {
    let s = bot.settings.get(gid);
    let ch = |id: u64| (id != 0).then(|| vec![ChannelId::new(id)]);
    let tc = CreateSelectMenu::new(
        "s_tc",
        CreateSelectMenuKind::Channel { channel_types: Some(TEXT_CHANNELS.to_vec()), default_channels: ch(s.text_channel_id) },
    )
    .placeholder("Text-Kanal für Befehle (leer = alle)")
    .min_values(0)
    .max_values(1);
    let vc = CreateSelectMenu::new(
        "s_vc",
        CreateSelectMenuKind::Channel { channel_types: Some(VOICE_CHANNELS.to_vec()), default_channels: ch(s.voice_channel_id) },
    )
    .placeholder("Voice-Kanal (leer = alle)")
    .min_values(0)
    .max_values(1);
    let dj = CreateSelectMenu::new(
        "s_dj",
        CreateSelectMenuKind::Role { default_roles: (s.dj_role_id != 0).then(|| vec![RoleId::new(s.dj_role_id)]) },
    )
    .placeholder("DJ-Rolle (leer = nur Admins)")
    .min_values(0)
    .max_values(1);
    let qt = CreateSelectMenu::new(
        "s_qt",
        CreateSelectMenuKind::String {
            options: vec![
                CreateSelectMenuOption::new("Fair – abwechselnd pro Nutzer", "FAIR").default_selection(s.queue_type == QueueType::Fair),
                CreateSelectMenuOption::new("Linear – in Reihenfolge", "LINEAR").default_selection(s.queue_type == QueueType::Linear),
            ],
        },
    );
    let skip = if s.skip_ratio < 0.0 { bot.cfg().skipratio } else { s.skip_ratio };
    let buttons = CreateActionRow::Buttons(vec![
        button("s_repeat", &format!("Repeat: {}", s.repeat_mode.name()), if s.repeat_mode == RepeatMode::Off { ButtonStyle::Secondary } else { ButtonStyle::Success }).emoji('🔁'),
        button("s_autoplay", if s.autoplay { "Autoplay an" } else { "Autoplay aus" }, if s.autoplay { ButtonStyle::Success } else { ButtonStyle::Secondary }).emoji('📻'),
        button("s_skip", &format!("Skip-Quote {}%", (skip * 100.0).round()), ButtonStyle::Secondary).emoji('⏭'),
    ]);
    vec![
        CreateActionRow::SelectMenu(tc),
        CreateActionRow::SelectMenu(vc),
        CreateActionRow::SelectMenu(dj),
        CreateActionRow::SelectMenu(qt),
        buttons,
    ]
}

pub async fn settings(ctx: &Ctx) {
    let editable = ctx.is_admin();
    let mut reply = Reply::default().embed(settings_embed(&ctx.bot, ctx.gid, editable));
    if editable {
        reply = reply.components(settings_components(&ctx.bot, ctx.gid));
    }
    let Some(msg) = ctx.send(reply).await else { return };
    if !editable {
        return;
    }
    let gid = ctx.gid;
    while let Some(ci) = wait_component(&ctx.sctx, &msg, ctx.uid(), Duration::from_secs(300)).await {
        let first_channel = |kind: &ComponentInteractionDataKind| match kind {
            ComponentInteractionDataKind::ChannelSelect { values } => values.first().map(|c| c.get()).unwrap_or(0),
            _ => 0,
        };
        match ci.data.custom_id.as_str() {
            "s_tc" => {
                let v = first_channel(&ci.data.kind);
                ctx.bot.settings.update(gid, |s| s.text_channel_id = v);
            }
            "s_vc" => {
                let v = first_channel(&ci.data.kind);
                ctx.bot.settings.update(gid, |s| s.voice_channel_id = v);
            }
            "s_dj" => {
                let v = match &ci.data.kind {
                    ComponentInteractionDataKind::RoleSelect { values } => values.first().map(|r| r.get()).unwrap_or(0),
                    _ => 0,
                };
                ctx.bot.settings.update(gid, |s| s.dj_role_id = v);
            }
            "s_qt" => {
                if let ComponentInteractionDataKind::StringSelect { values } = &ci.data.kind {
                    if let Some(qt) = values.first().and_then(|v| QueueType::parse(v)) {
                        ctx.bot.settings.update(gid, |s| s.queue_type = qt);
                        ctx.bot.player(gid).lock().queue.kind = qt;
                    }
                }
            }
            "s_repeat" => {
                ctx.bot.settings.update(gid, |s| {
                    s.repeat_mode = match s.repeat_mode {
                        RepeatMode::Off => RepeatMode::All,
                        RepeatMode::All => RepeatMode::Single,
                        RepeatMode::Single => RepeatMode::Off,
                    }
                });
            }
            "s_autoplay" => {
                ctx.bot.settings.update(gid, |s| s.autoplay = !s.autoplay);
                ctx.bot.on_autoplay_toggled(gid);
            }
            "s_skip" => {
                let global = ctx.cfg().skipratio;
                ctx.bot.settings.update(gid, |s| {
                    let cur = if s.skip_ratio < 0.0 { global } else { s.skip_ratio };
                    let idx = SKIP_STEPS.iter().position(|v| *v > cur + 0.001).unwrap_or(0);
                    s.skip_ratio = SKIP_STEPS[idx];
                });
            }
            _ => {}
        }
        super::music::touch_panel(&ctx.bot, gid);
        let _ = ci
            .create_response(
                &ctx.sctx.http,
                CreateInteractionResponse::UpdateMessage(
                    CreateInteractionResponseMessage::new()
                        .embed(settings_embed(&ctx.bot, gid, true))
                        .components(settings_components(&ctx.bot, gid)),
                ),
            )
            .await;
    }
    let _ = ctx.cmd.edit_response(&ctx.sctx.http, serenity::all::EditInteractionResponse::new().components(vec![])).await;
}
