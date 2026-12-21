//! Rechtsklick → Apps auf einer Nachricht: „▶ Abspielen“ / „➕ In die Queue“.
//! Links werden aus Text, Embeds und Anhängen gelesen; ohne Link wird der Text als Suche verwendet.
//! (Discord liefert den Nachrichteninhalt bei Kontextmenü-Befehlen auch ohne Message-Content-Intent.)

use serenity::all::Message;

use super::music::load_and_queue;
use super::{Ctx, Reply};
use crate::util::truncate;

pub const PLAY_NAME: &str = "▶ Abspielen";
pub const QUEUE_NAME: &str = "➕ In die Queue";
const MAX_LINKS: usize = 10;

/// Links (http/https) aus einer Nachricht, ohne Duplikate, in Reihenfolge.
pub fn links(msg: &Message) -> Vec<String> {
    let re = regex::Regex::new(r#"https?://[^\s<>"'\)\]]+"#).expect("regex");
    let mut out: Vec<String> = Vec::new();
    let mut push = |u: &str| {
        let u = u.trim_end_matches(['.', ',', '!', '?', '>', '|']).to_string();
        if !u.is_empty() && !out.contains(&u) {
            out.push(u);
        }
    };
    for m in re.find_iter(&msg.content) {
        push(m.as_str());
    }
    for e in &msg.embeds {
        if let Some(u) = &e.url {
            push(u);
        }
    }
    for a in &msg.attachments {
        let audio = a.content_type.as_deref().map(|c| c.starts_with("audio/") || c.starts_with("video/")).unwrap_or(false);
        if audio {
            push(&a.url);
        }
    }
    out.truncate(MAX_LINKS);
    out
}

pub async fn handle(ctx: &Ctx, play_now: bool) {
    let Some(msg) = ctx.cmd.data.resolved.messages.values().next().cloned() else {
        ctx.error("Nachricht nicht gefunden.").await;
        return;
    };
    let mut inputs = links(&msg);
    if inputs.is_empty() {
        let text = msg.content.trim();
        if text.is_empty() {
            ctx.error("In dieser Nachricht ist kein Link und kein Text.").await;
            return;
        }
        inputs.push(truncate(text, 200));
    }
    ctx.defer().await;
    if !ctx.music_check(false, true).await {
        return;
    }
    // „Abspielen“ = sofort (DJ). Ohne DJ-Recht wird normal eingereiht.
    let now = play_now && ctx.is_dj();
    let was_playing = ctx.bot.is_playing(ctx.gid);
    ctx.defer().await;
    let cfg = ctx.cfg();
    ctx.edit(Reply::text(format!("{} Loading {} …", cfg.loading, if inputs.len() == 1 { format!("`{}`", inputs[0]) } else { format!("{} Links", inputs.len()) })))
        .await;
    let mut lines = Vec::new();
    for (i, input) in inputs.iter().enumerate() {
        // Beim sofortigen Abspielen nur der erste Link nach vorne, der Rest normal
        let front = now && i == 0;
        lines.push(load_and_queue(&ctx.bot, ctx.gid, ctx.requester(), input, front, None).await);
    }
    if now && was_playing {
        ctx.bot.skip(ctx.gid);
    }
    if play_now && !now {
        lines.push(format!("{} Nur DJs können sofort abspielen – der Song wurde eingereiht.", cfg.warning));
    }
    ctx.edit(Reply::text(truncate(&lines.join("\n"), 1990))).await;
}
