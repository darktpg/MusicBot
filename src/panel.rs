//! Player-Panel: eine live aktualisierte Nachricht pro Server (v2-Bedienkonzept).
//! Zeigt aktuellen Song + Fortschritt + nächste 5 Titel und bietet alle wichtigen Aktionen als Buttons.

use std::sync::Arc;

use serenity::all::{
    ButtonStyle, ChannelId, CreateActionRow, CreateButton, CreateEmbed, CreateEmbedFooter, CreateMessage,
    EditMessage, GetMessages,
};

use crate::bot::{Bot, PAUSE_EMOJI, PLAY_EMOJI};
use crate::queue::RepeatMode;
use crate::util::{escape_md, format_time, progress_bar, truncate, volume_icon};

impl Bot {
    /// Embed + Buttons des Panels.
    pub async fn panel_content(&self, gid: u64) -> (CreateEmbed, Vec<CreateActionRow>, String) {
        let playing = self.is_playing(gid);
        let pos = if playing { self.position_ms(gid).await } else { 0 };
        let settings = self.settings.get(gid);
        let (cur, next, qlen, qtotal, paused, volume, votes, has_history, auto_next) = {
            let p = self.player(gid);
            let pl = p.lock();
            (
                pl.current.as_ref().filter(|_| playing).map(|c| (c.track.clone(), c.handle.is_none())),
                pl.queue.list.iter().take(5).cloned().collect::<Vec<_>>(),
                pl.queue.len(),
                pl.queue.total_ms(),
                pl.paused,
                pl.volume,
                pl.votes.len(),
                !pl.history.is_empty(),
                pl.autoplay_next.clone().filter(|_| settings.autoplay && pl.queue.is_empty() && pl.default_queue.is_empty()),
            )
        };
        let preloaded = self.player(gid).lock().preload.as_ref().map(|p| p.url.clone());
        let colour = self.bot_colour(gid);
        let mut eb = CreateEmbed::new().colour(colour);
        match &cur {
            Some((t, loading)) => {
                let title = escape_md(&truncate(&t.info.title, 200));
                let link = if t.info.url.starts_with("http") { format!("[**{}**]({})", title, t.info.url) } else { format!("**{title}**") };
                let by = t.info.author.as_ref().map(|a| format!("{} · ", escape_md(a))).unwrap_or_default();
                let req = if t.requester.id == 0 { "📻 Autoplay".to_string() } else { format!("<@{}>", t.requester.id) };
                let progress = match t.info.duration_ms {
                    Some(d) if d > 0 => pos as f64 / d as f64,
                    _ => 0.0,
                };
                let status = if *loading { "⌛".to_string() } else if paused { PAUSE_EMOJI.into() } else { PLAY_EMOJI.into() };
                let desc = format!(
                    "{link}\n{by}{req}\n\n{status} {} `{} / {}` {} {}%",
                    progress_bar(progress),
                    format_time(Some(pos)),
                    format_time(t.info.duration_ms),
                    volume_icon(volume),
                    volume
                );
                eb = eb.title("🎶 Now Playing").description(desc);
                if let Some(id) = &t.info.youtube_id {
                    eb = eb.thumbnail(format!("https://img.youtube.com/vi/{id}/mqdefault.jpg"));
                } else if let Some(th) = &t.info.thumbnail {
                    eb = eb.thumbnail(th);
                }
            }
            None => {
                eb = eb.title("🎶 Nichts läuft gerade").description("Starte Musik mit `/play` – oder schalte 📻 Autoplay ein.");
            }
        }
        if !next.is_empty() {
            let mut lines: String = next
                .iter()
                .enumerate()
                .map(|(i, t)| format!("`{}.` {} `{}`\n", i + 1, escape_md(&truncate(&t.info.title, 60)), format_time(t.info.duration_ms)))
                .collect();
            if qlen > next.len() {
                lines.push_str(&format!("*… und {} weitere*", qlen - next.len()));
            }
            eb = eb.field(format!("Als Nächstes · {} Titel · {}", qlen, format_time(Some(qtotal))), lines, false);
        } else if let Some(a) = &auto_next {
            let ready = if preloaded.as_deref() == Some(a.info.url.as_str()) { " · ⚡ bereit" } else { "" };
            let by = a.info.author.as_ref().map(|x| format!(" · {}", escape_md(x))).unwrap_or_default();
            eb = eb.field(
                format!("📻 Als Nächstes (Autoplay){ready}"),
                format!("[{}]({}){} `{}`", escape_md(&truncate(&a.info.title, 80)), a.info.url, by, format_time(a.info.duration_ms)),
                false,
            );
        }
        let mut footer = format!("{} {} · ", settings.queue_type.emoji(), settings.queue_type.name());
        footer.push_str(&match settings.repeat_mode {
            RepeatMode::Off => "Repeat aus".to_string(),
            m => format!("{} Repeat {}", m.emoji().unwrap_or(""), m.name()),
        });
        footer.push_str(if settings.autoplay { " · 📻 Autoplay an" } else { "" });
        if votes > 0 && cur.is_some() {
            footer.push_str(&format!(" · Skip-Stimmen: {votes}"));
        }
        eb = eb.footer(CreateEmbedFooter::new(footer.clone()));

        let off = cur.is_none();
        let btn = |id: &str, emoji: char| CreateButton::new(id).emoji(emoji).style(ButtonStyle::Secondary);
        let row1 = CreateActionRow::Buttons(vec![
            btn("p_prev", '⏮').disabled(!has_history),
            btn("p_pause", if paused { '▶' } else { '⏸' }).style(if paused { ButtonStyle::Success } else { ButtonStyle::Secondary }).disabled(off),
            btn("p_skip", '⏭').disabled(off),
            btn("p_stop", '⏹').style(ButtonStyle::Danger).disabled(off),
            btn("p_shuffle", '🔀').disabled(qlen < 2),
        ]);
        let repeat_emoji = match settings.repeat_mode {
            RepeatMode::Single => '🔂',
            _ => '🔁',
        };
        let row2 = CreateActionRow::Buttons(vec![
            btn("p_repeat", repeat_emoji).style(if settings.repeat_mode == RepeatMode::Off { ButtonStyle::Secondary } else { ButtonStyle::Success }),
            btn("p_voldown", '🔉'),
            btn("p_volup", '🔊'),
            btn("p_queue", '📜'),
            btn("p_save", '⭐').disabled(off),
        ]);
        let row3 = CreateActionRow::Buttons(vec![
            CreateButton::new("p_autoplay")
                .emoji('📻')
                .label(if settings.autoplay { "Autoplay an" } else { "Autoplay aus" })
                .style(if settings.autoplay { ButtonStyle::Success } else { ButtonStyle::Secondary }),
            CreateButton::new("p_lyrics").emoji('🎤').label("Lyrics").style(ButtonStyle::Secondary).disabled(off),
            CreateButton::new("p_history").emoji('🕘').label("Verlauf").style(ButtonStyle::Secondary).disabled(!has_history),
            CreateButton::new("p_apnext").emoji('🔄').label("Anderer Vorschlag").style(ButtonStyle::Secondary).disabled(auto_next.is_none()),
        ]);
        // Schlüssel für "hat sich etwas geändert?" (Fortschritt sekundengenau reicht)
        let key = format!(
            "{:?}|{}|{}|{}|{}|{}|{}|{}|{:?}|{:?}",
            cur.as_ref().map(|(t, l)| (&t.info.url, *l)),
            pos / 1000,
            paused,
            volume,
            qlen,
            footer,
            next.first().map(|t| t.info.url.clone()).unwrap_or_default(),
            has_history,
            auto_next.as_ref().map(|a| &a.info.url),
            preloaded
        );
        (eb, vec![row1, row2, row3], key)
    }

    /// Panel sicherstellen: anlegen oder – falls darunter schon andere Nachrichten stehen – neu unten posten.
    /// `prefer` = Kanal, in dem das Panel erscheinen soll (z.B. wo /play benutzt wurde).
    pub async fn ensure_panel(self: &Arc<Self>, gid: u64, prefer: Option<ChannelId>, force_move: bool) {
        let Some(ctx) = self.ctx() else { return };
        let existing = self.panels.get(&gid).map(|e| *e.value());
        let channel = match (existing, prefer) {
            (Some((ch, _)), Some(p)) if force_move && ch != p => p,
            (Some((ch, _)), _) => ch,
            (None, Some(p)) => p,
            (None, None) => {
                // Kanal, in dem zuletzt ein Befehl kam → Befehlskanal → Text-Chat des Sprachkanals
                let last = self.player(gid).lock().last_channel;
                let tc = self.settings.get(gid).text_channel_id;
                match last.or((tc != 0).then(|| ChannelId::new(tc))).or_else(|| self.bot_voice_channel(gid)) {
                    Some(c) => c,
                    None => return,
                }
            }
        };
        let (embed, comps, key) = self.panel_content(gid).await;
        // Nach einem Neustart: steht unser altes Panel noch ganz unten, wird es weiterverwendet
        let existing = match existing {
            Some(e) => Some(e),
            None => {
                let me = ctx.cache.current_user().id;
                channel.messages(&ctx.http, GetMessages::new().limit(1)).await.ok().and_then(|m| {
                    m.into_iter()
                        .next()
                        .filter(|m| m.author.id == me && m.components.iter().flat_map(|r| r.components.iter()).any(|c| matches!(c, serenity::all::ActionRowComponent::Button(b) if matches!(&b.data, serenity::all::ButtonKind::NonLink { custom_id, .. } if custom_id == "p_pause"))))
                        .map(|m| (channel, m.id))
                })
            }
        };
        if let Some((ch, msg)) = existing {
            let at_bottom = ch == channel
                && ch
                    .messages(&ctx.http, GetMessages::new().limit(1))
                    .await
                    .ok()
                    .and_then(|m| m.first().map(|m| m.id == msg))
                    .unwrap_or(false);
            if at_bottom {
                if ch.edit_message(&ctx.http, msg, EditMessage::new().embed(embed.clone()).components(comps.clone())).await.is_ok() {
                    self.panels.insert(gid, (ch, msg));
                    self.panel_last.insert(gid, key);
                    return;
                }
            } else {
                let _ = ch.delete_message(&ctx.http, msg).await;
            }
        }
        match channel.send_message(&ctx.http, CreateMessage::new().embed(embed).components(comps)).await {
            Ok(m) => {
                self.panels.insert(gid, (channel, m.id));
                self.panel_last.insert(gid, key);
            }
            Err(e) => {
                tracing::warn!("Guild {gid}: Player-Panel in <#{channel}> nicht möglich (fehlen Rechte?): {e}");
                self.panels.remove(&gid);
            }
        }
    }

    /// Panel aktualisieren (nur wenn sich etwas geändert hat).
    pub async fn refresh_panel(&self, gid: u64) {
        let Some((ch, msg)) = self.panels.get(&gid).map(|e| *e.value()) else { return };
        let Some(ctx) = self.ctx() else { return };
        let (embed, comps, key) = self.panel_content(gid).await;
        if self.panel_last.get(&gid).map(|k| *k == key).unwrap_or(false) {
            return;
        }
        match ch.edit_message(&ctx.http, msg, EditMessage::new().embed(embed).components(comps)).await {
            Ok(_) => {
                self.panel_last.insert(gid, key);
            }
            Err(e) => {
                tracing::debug!("Panel-Update Guild {gid} fehlgeschlagen ({e}) – Panel vergessen");
                self.panels.remove(&gid);
                self.panel_last.remove(&gid);
            }
        }
    }

    /// Alle Panels aktualisieren (Hintergrund-Task alle 5 s).
    pub async fn update_panels(&self) {
        let gids: Vec<u64> = self.panels.iter().map(|e| *e.key()).collect();
        for gid in gids {
            self.refresh_panel(gid).await;
        }
    }
}
