//! Slash-Command-Schicht (v2): Kontext, Antworten (standardmäßig nur für den Nutzer sichtbar),
//! Berechtigungen, Registrierung der gruppierten Befehle, Dispatch.

pub mod admin;
pub mod context;
pub mod dj;
pub mod music;
pub mod owner;
pub mod player;
pub mod playlist;

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serenity::all::{
    Attachment, ButtonStyle, ChannelId, ChannelType, CommandInteraction, CommandOptionType, CommandType,
    ComponentInteraction, Context, CreateActionRow, CreateButton, CreateCommand, CreateCommandOption, CreateEmbed,
    CreateInteractionResponse, CreateInteractionResponseFollowup, CreateInteractionResponseMessage,
    EditInteractionResponse, GuildId, Message, Permissions, ResolvedOption, ResolvedValue, User,
};

use crate::bot::Bot;
use crate::config::Config;
use crate::queue::Requester;
use crate::util::filter;

#[derive(PartialEq, Clone, Copy)]
enum RespState {
    None,
    Deferred,
    Done,
}

/// Kontext eines Slash-Command-Aufrufs.
pub struct Ctx {
    pub bot: Arc<Bot>,
    pub sctx: Context,
    pub cmd: CommandInteraction,
    pub gid: u64,
    state: Mutex<RespState>,
}

/// Eine Antwort. **Standard: ephemeral** (nur der Auslöser sieht sie) – öffentlich ist nur das Panel.
#[derive(Clone)]
pub struct Reply {
    pub content: Option<String>,
    pub embeds: Vec<CreateEmbed>,
    pub components: Option<Vec<CreateActionRow>>,
    pub ephemeral: bool,
}

impl Default for Reply {
    fn default() -> Self {
        Self { content: None, embeds: vec![], components: None, ephemeral: true }
    }
}

impl Reply {
    pub fn text(s: impl Into<String>) -> Self {
        Self { content: Some(filter(&s.into())), ..Default::default() }
    }
    pub fn embed(mut self, e: CreateEmbed) -> Self {
        self.embeds.push(e);
        self
    }
    pub fn components(mut self, c: Vec<CreateActionRow>) -> Self {
        self.components = Some(c);
        self
    }
    pub fn to_message(&self) -> CreateInteractionResponseMessage {
        let mut m = CreateInteractionResponseMessage::new().ephemeral(self.ephemeral).embeds(self.embeds.clone());
        if let Some(c) = &self.content {
            m = m.content(c);
        }
        if let Some(c) = &self.components {
            m = m.components(c.clone());
        }
        m
    }
    pub fn to_edit(&self) -> EditInteractionResponse {
        EditInteractionResponse::new()
            .embeds(self.embeds.clone())
            .content(self.content.clone().unwrap_or_default())
            .components(self.components.clone().unwrap_or_default())
    }
}

/// Flacht Subcommand-Gruppen ab: liefert (Pfad, innere Optionen).
fn flatten<'a>(mut opts: Vec<ResolvedOption<'a>>) -> (Vec<String>, Vec<ResolvedOption<'a>>) {
    let mut path = Vec::new();
    loop {
        let next = match opts.first() {
            Some(o) => match &o.value {
                ResolvedValue::SubCommand(inner) | ResolvedValue::SubCommandGroup(inner) => {
                    path.push(o.name.to_string());
                    Some(inner.clone())
                }
                _ => None,
            },
            None => None,
        };
        match next {
            Some(inner) => opts = inner,
            None => return (path, opts),
        }
    }
}

impl Ctx {
    pub fn new(bot: Arc<Bot>, sctx: Context, cmd: CommandInteraction) -> Self {
        let gid = cmd.guild_id.map(|g| g.get()).unwrap_or(0);
        Self { bot, sctx, cmd, gid, state: Mutex::new(RespState::None) }
    }

    pub fn cfg(&self) -> Config {
        self.bot.cfg()
    }
    pub fn user(&self) -> &User {
        &self.cmd.user
    }
    pub fn uid(&self) -> u64 {
        self.cmd.user.id.get()
    }
    pub fn guild_id(&self) -> GuildId {
        GuildId::new(self.gid)
    }
    pub fn channel_id(&self) -> ChannelId {
        self.cmd.channel_id
    }

    pub fn requester(&self) -> Requester {
        let u = self.user();
        Requester { id: u.id.get(), name: u.global_name.clone().unwrap_or_else(|| u.name.clone()), avatar: Some(u.face()) }
    }

    /// Pfad der Unterbefehle, z.B. "remove" oder "playlist make".
    /// Bei Befehlen mit `action`-Auswahl deren Wert (leer = Standardaktion).
    pub fn sub(&self) -> String {
        let path = flatten(self.cmd.data.options()).0.join(" ");
        if !path.is_empty() {
            return path;
        }
        self.str_exact("action").unwrap_or_default()
    }

    fn value_exact(&self, name: &str) -> Option<ResolvedValue<'_>> {
        flatten(self.cmd.data.options()).1.into_iter().find(|o| o.name == name).map(|o| o.value)
    }
    /// Die gruppierten Befehle haben allgemeine Optionen (`value`, `position`); die Handler fragen
    /// weiter nach ihren sprechenden Namen.
    fn value(&self, name: &str) -> Option<ResolvedValue<'_>> {
        if let Some(v) = self.value_exact(name) {
            return Some(v);
        }
        let alias = match name {
            "from" | "page" => "position",
            "time" | "level" | "mode" | "enabled" | "code" | "title" | "items" | "status" | "url" => "value",
            _ => return None,
        };
        self.value_exact(alias)
    }
    pub fn str_exact(&self, name: &str) -> Option<String> {
        match self.value_exact(name)? {
            ResolvedValue::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
            _ => None,
        }
    }
    pub fn str(&self, name: &str) -> Option<String> {
        match self.value(name)? {
            ResolvedValue::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
            _ => None,
        }
    }
    pub fn int(&self, name: &str) -> Option<i64> {
        match self.value(name)? {
            ResolvedValue::Integer(i) => Some(i),
            ResolvedValue::String(s) => s.trim().trim_end_matches('%').parse().ok(),
            _ => None,
        }
    }
    pub fn bool(&self, name: &str) -> Option<bool> {
        match self.value(name)? {
            ResolvedValue::Boolean(b) => Some(b),
            ResolvedValue::String(s) => match s.trim().to_lowercase().as_str() {
                "an" | "on" | "ein" | "ja" | "yes" | "true" | "1" => Some(true),
                "aus" | "off" | "nein" | "no" | "false" | "0" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }
    pub fn user_opt(&self, name: &str) -> Option<User> {
        match self.value(name)? {
            ResolvedValue::User(u, _) => Some(u.clone()),
            _ => None,
        }
    }
    pub fn attachment(&self, name: &str) -> Option<Attachment> {
        match self.value(name)? {
            ResolvedValue::Attachment(a) => Some(a.clone()),
            _ => None,
        }
    }

    /// "Bot denkt nach…" (ephemeral) – für alles, was länger als 3 s dauern kann.
    pub async fn defer(&self) {
        if *self.state.lock() != RespState::None {
            return;
        }
        let r = self
            .cmd
            .create_response(
                &self.sctx.http,
                CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new().ephemeral(true)),
            )
            .await;
        if r.is_ok() {
            *self.state.lock() = RespState::Deferred;
        }
    }

    /// Antwort senden; gibt die Nachricht zurück (für Menüs).
    pub async fn send(&self, reply: Reply) -> Option<Message> {
        let state = *self.state.lock();
        let http = &self.sctx.http;
        let res = match state {
            RespState::None => match self.cmd.create_response(http, CreateInteractionResponse::Message(reply.to_message())).await {
                Ok(()) => {
                    *self.state.lock() = RespState::Done;
                    self.cmd.get_response(http).await
                }
                Err(e) => Err(e),
            },
            RespState::Deferred => {
                *self.state.lock() = RespState::Done;
                self.cmd.edit_response(http, reply.to_edit()).await
            }
            RespState::Done => {
                let mut f = CreateInteractionResponseFollowup::new().ephemeral(reply.ephemeral).embeds(reply.embeds.clone());
                if let Some(c) = &reply.content {
                    f = f.content(c);
                }
                if let Some(c) = reply.components.clone() {
                    f = f.components(c);
                }
                self.cmd.create_followup(http, f).await
            }
        };
        match res {
            Ok(m) => Some(m),
            Err(e) => {
                tracing::warn!("Antwort auf /{} fehlgeschlagen: {e}", self.cmd.data.name);
                None
            }
        }
    }

    /// Bearbeitet die ursprüngliche Antwort (z.B. "Loading…" → Ergebnis).
    pub async fn edit(&self, reply: Reply) -> Option<Message> {
        if *self.state.lock() == RespState::None {
            return self.send(reply).await;
        }
        *self.state.lock() = RespState::Done;
        self.cmd.edit_response(&self.sctx.http, reply.to_edit()).await.ok()
    }

    pub async fn reply(&self, text: impl Into<String>) -> Option<Message> {
        let t = text.into();
        if *self.state.lock() == RespState::Deferred {
            return self.edit(Reply::text(t)).await;
        }
        self.send(Reply::text(t)).await
    }
    pub async fn success(&self, text: impl AsRef<str>) -> Option<Message> {
        let e = self.cfg().success;
        self.reply(format!("{e} {}", text.as_ref())).await
    }
    pub async fn warning(&self, text: impl AsRef<str>) -> Option<Message> {
        let e = self.cfg().warning;
        self.reply(format!("{e} {}", text.as_ref())).await
    }
    pub async fn error(&self, text: impl AsRef<str>) -> Option<Message> {
        let e = self.cfg().error;
        self.reply(format!("{e} {}", text.as_ref())).await
    }

    pub fn is_owner(&self) -> bool {
        self.bot.is_owner(self.cmd.user.id)
    }

    fn member_perms(&self) -> Permissions {
        self.cmd.member.as_ref().and_then(|m| m.permissions).unwrap_or(Permissions::empty())
    }

    pub fn is_admin(&self) -> bool {
        self.is_owner() || self.member_perms().contains(Permissions::MANAGE_GUILD)
    }

    /// checkDJPermission des Originals.
    pub fn is_dj(&self) -> bool {
        dj_allowed(&self.bot, self.gid, self.cmd.user.id.get(), self.member_perms(), self.cmd.member.as_ref().map(|m| m.roles.as_slice()))
    }

    /// Prüfungen für Musik-Befehle (MusicCommand.execute des Originals).
    pub async fn music_check(&self, be_playing: bool, be_listening: bool) -> bool {
        match music_check(&self.bot, &self.sctx, self.gid, self.cmd.user.id, self.channel_id(), be_playing, be_listening).await {
            Ok(()) => true,
            Err(msg) => {
                self.error(msg).await;
                false
            }
        }
    }

    pub async fn dj_check(&self) -> bool {
        if self.is_dj() {
            true
        } else {
            self.error("Only DJs can use this command!").await;
            false
        }
    }

}

/// DJ-Recht: Owner, "Server verwalten" oder DJ-Rolle (Rolle = @everyone erlaubt allen).
pub fn dj_allowed(bot: &Bot, gid: u64, uid: u64, perms: Permissions, roles: Option<&[serenity::all::RoleId]>) -> bool {
    if uid == bot.owner() || gid == 0 || perms.contains(Permissions::MANAGE_GUILD) {
        return true;
    }
    let role = bot.settings.get(gid).dj_role_id;
    role != 0 && (role == gid || roles.map(|r| r.iter().any(|r| r.get() == role)).unwrap_or(false))
}

/// Musik-Checks, gemeinsam für Befehle, Buttons und Kontextmenü. `Err` = Fehlermeldung.
pub async fn music_check(
    bot: &Arc<Bot>,
    sctx: &Context,
    gid: u64,
    user: serenity::all::UserId,
    channel: ChannelId,
    be_playing: bool,
    be_listening: bool,
) -> Result<(), String> {
    let settings = bot.settings.get(gid);
    if settings.text_channel_id != 0 && channel.get() != settings.text_channel_id {
        return Err(format!("You can only use that command in <#{}>!", settings.text_channel_id));
    }
    if be_playing && !bot.is_playing(gid) {
        return Err("There must be music playing to use that!".into());
    }
    if be_listening {
        let current = bot
            .bot_voice_channel(gid)
            .or_else(|| (settings.voice_channel_id != 0).then(|| ChannelId::new(settings.voice_channel_id)));
        let (user_vc, deaf, afk) = match sctx.cache.guild(GuildId::new(gid)) {
            Some(g) => {
                let vs = g.voice_states.get(&user);
                (
                    vs.and_then(|v| v.channel_id),
                    vs.map(|v| v.deaf || v.self_deaf).unwrap_or(false),
                    g.afk_metadata.as_ref().map(|a| a.afk_channel_id),
                )
            }
            None => (None, false, None),
        };
        let where_ = current.map(|c| format!("<#{c}>")).unwrap_or_else(|| "a voice channel".into());
        match user_vc {
            Some(vc) if !deaf && current.map(|c| c == vc).unwrap_or(true) => {
                if afk == Some(vc) {
                    return Err("You cannot use that command in an AFK channel!".into());
                }
                if !bot.in_voice(gid) {
                    if let Err(e) = bot.join(gid, vc).await {
                        tracing::warn!("Join fehlgeschlagen: {e}");
                        return Err(format!("I am unable to connect to <#{vc}>!"));
                    }
                }
            }
            _ => return Err(format!("You must be listening in {where_} to use that!")),
        }
    }
    bot.player(gid).lock().last_channel = Some(channel);
    Ok(())
}

/// Wartet auf eine Komponenten-Interaktion des Aufrufers auf `msg`. Andere bekommen einen Hinweis.
pub async fn wait_component(sctx: &Context, msg: &Message, user: u64, timeout: Duration) -> Option<ComponentInteraction> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            return None;
        }
        let ci = msg.await_component_interaction(&sctx.shard).timeout(left).await?;
        if ci.user.id.get() == user {
            return Some(ci);
        }
        let _ = ci
            .create_response(
                &sctx.http,
                CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().content("This menu is not for you.").ephemeral(true)),
            )
            .await;
    }
}

pub fn button(id: &str, label: &str, style: ButtonStyle) -> CreateButton {
    CreateButton::new(id).label(label).style(style)
}

// ---------------------------------------------------------------------------------------------
// Registrierung
// ---------------------------------------------------------------------------------------------

fn opt(kind: CommandOptionType, name: &str, desc: &str, required: bool) -> CreateCommandOption {
    CreateCommandOption::new(kind, name, desc).required(required)
}

/// Aktions-Auswahl: eine Gruppe = ein Eintrag im Discord-Befehlsmenü (Unterbefehle würden jeweils
/// als eigener Eintrag erscheinen).
fn action(desc: &str, required: bool, choices: &[(&str, &str)]) -> CreateCommandOption {
    let mut o = opt(CommandOptionType::String, "action", desc, required);
    for (label, value) in choices {
        o = o.add_string_choice(*label, *value);
    }
    o
}

pub fn definitions() -> Vec<CreateCommand> {
    use CommandOptionType as T;
    vec![
        CreateCommand::new("play")
            .description("Spielt einen Song, Link, Datei oder eine Playlist")
            .add_option(opt(T::String, "query", "Songtitel oder Link – kurz warten zeigt YouTube-Treffer zur Auswahl", false).set_autocomplete(true))
            .add_option(opt(T::Attachment, "file", "Audiodatei", false))
            .add_option(opt(T::String, "playlist", "Playlist abspielen (deine oder Server-Playlist)", false).set_autocomplete(true))
            .add_option(opt(T::Boolean, "next", "Als Nächstes spielen (DJ)", false)),
        CreateCommand::new("search")
            .description("Sucht auf YouTube oder SoundCloud – Treffer per Auswahlmenü hinzufügen")
            .add_option(opt(T::String, "query", "Suchbegriff", true).set_autocomplete(true))
            .add_option(opt(T::String, "source", "Quelle", false).add_string_choice("YouTube", "youtube").add_string_choice("SoundCloud", "soundcloud")),
        CreateCommand::new("skip").description("Stimmt fürs Überspringen des aktuellen Songs (eigene Songs sofort)"),
        CreateCommand::new("queue")
            .description("Warteschlange anzeigen und bearbeiten")
            .add_option(action(
                "Was tun? (leer = anzeigen)",
                false,
                &[
                    ("📜 Anzeigen", "show"),
                    ("🗑 Song entfernen (eigene; DJ alle)", "remove"),
                    ("🔀 Meine Songs mischen", "shuffle"),
                    ("↕ Song verschieben (DJ)", "move"),
                    ("⏭ Zu Position springen (DJ)", "skipto"),
                    ("👤 Alle Songs eines Nutzers entfernen (DJ)", "removeuser"),
                    ("🧹 Leeren (DJ)", "clear"),
                ],
            ))
            .add_option(opt(T::String, "position", "Song/Position (Entfernen, Verschieben, Springen) bzw. Seite", false).set_autocomplete(true))
            .add_option(opt(T::Integer, "to", "Verschieben: nach Position", false).min_int_value(1))
            .add_option(opt(T::User, "user", "Nutzer (Alle Songs entfernen)", false)),
        CreateCommand::new("player")
            .description("Player steuern (leer = Player-Panel mit Buttons)")
            .add_option(action(
                "Was tun? (leer = Panel anzeigen)",
                false,
                &[
                    ("🎛 Panel anzeigen", "panel"),
                    ("⏸ Pausieren (DJ)", "pause"),
                    ("▶ Fortsetzen (DJ)", "resume"),
                    ("⏭ Sofort überspringen (DJ)", "forceskip"),
                    ("⏹ Stoppen + Queue leeren (DJ)", "stop"),
                    ("⏩ Spulen (DJ oder eigener Song)", "seek"),
                    ("🔊 Lautstärke (DJ)", "volume"),
                    ("🔁 Wiederholen (DJ)", "repeat"),
                    ("📻 Autoplay (DJ)", "autoplay"),
                ],
            ))
            .add_option(opt(T::String, "value", "Spulen: 1:30 / +30 · Lautstärke: 0–150 · Wiederholen: off/all/single · Autoplay: an/aus", false).set_autocomplete(true)),
        CreateCommand::new("playlist")
            .description("Deine persönlichen Playlists (und Server-Playlists abspielen)")
            .add_option(action(
                "Was tun? (leer = Übersicht)",
                false,
                &[
                    ("📂 Übersicht", "list"),
                    ("▶ Abspielen", "play"),
                    ("📄 Inhalt anzeigen", "show"),
                    ("➕ Song hinzufügen (leer = aktueller Song)", "add"),
                    ("➖ Song entfernen", "remove"),
                    ("💾 Queue als Playlist speichern", "savequeue"),
                    ("🆕 Neue Playlist", "create"),
                    ("🗑 Playlist löschen", "delete"),
                ],
            ))
            .add_option(opt(T::String, "name", "Playlist", false).set_autocomplete(true))
            .add_option(opt(T::String, "query", "Hinzufügen: Songtitel oder Link (leer = aktueller Song)", false).set_autocomplete(true))
            .add_option(opt(T::Integer, "position", "Entfernen: Position in der Playlist", false).min_int_value(1)),
        CreateCommand::new("history").description("Zuletzt gespielt – Songs nochmal spielen"),
        CreateCommand::new("lyrics")
            .description("Songtext anzeigen")
            .add_option(opt(T::String, "song", "Songname (leer = aktueller Song)", false)),
        CreateCommand::new("settings").description("Server-Einstellungen anzeigen/ändern (Ändern: Server verwalten)"),
        CreateCommand::new("help").description("Alle Befehle"),
        CreateCommand::new("owner")
            .description("Bot-Verwaltung (nur Bot-Owner)")
            .default_member_permissions(Permissions::ADMINISTRATOR)
            .add_option(action(
                "Was tun?",
                true,
                &[
                    ("🐞 Debug-Infos", "debug"),
                    ("📃 Standard-Playlist des Servers (name, leer = keine)", "autoplaylist"),
                    ("📁 Server-Playlists auflisten", "serverplaylist all"),
                    ("🆕 Server-Playlist anlegen (name)", "serverplaylist make"),
                    ("➕ An Server-Playlist anhängen (name, value = Links mit |)", "serverplaylist append"),
                    ("🗑 Server-Playlist löschen (name)", "serverplaylist delete"),
                    ("🎮 Aktivität setzen (type, value = Titel)", "setgame"),
                    ("🟢 Status setzen (value)", "setstatus"),
                    ("✏ Namen setzen (name)", "setname"),
                    ("🖼 Avatar setzen (value = URL oder image)", "setavatar"),
                    ("🧪 rhai-Code ausführen (value)", "eval"),
                    ("⏻ Bot beenden", "shutdown"),
                ],
            ))
            .add_option(opt(T::String, "name", "Server-Playlist bzw. neuer Bot-Name", false).set_autocomplete(true))
            .add_option(opt(T::String, "value", "Wert (Titel, Status, URL, Links, Code …)", false).set_autocomplete(true))
            .add_option(
                opt(T::String, "type", "Aktivität: Art", false)
                    .add_string_choice("playing", "playing")
                    .add_string_choice("listening", "listening")
                    .add_string_choice("watching", "watching")
                    .add_string_choice("streaming", "streaming")
                    .add_string_choice("competing", "competing"),
            )
            .add_option(opt(T::String, "url", "Aktivität streaming: Twitch-Name/URL", false))
            .add_option(opt(T::Attachment, "image", "Avatar-Bild", false)),
        // Rechtsklick → Apps
        CreateCommand::new(context::PLAY_NAME).kind(CommandType::Message),
        CreateCommand::new(context::QUEUE_NAME).kind(CommandType::Message),
    ]
}

pub fn help_text() -> String {
    let lines: &[(&str, &str)] = &[
        ("**Musik**", ""),
        ("/play query:<Titel|Link> [file] [playlist] [next]", "abspielen – kurz warten zeigt YouTube-Treffer (next = als Nächstes, DJ)"),
        ("/search query:<…> [source]", "suchen und per Menü auswählen (Mehrfachauswahl)"),
        ("/skip", "Skip-Abstimmung (eigene Songs sofort)"),
        ("/queue [action]", "Warteschlange: anzeigen, entfernen, mischen, verschieben, springen, leeren"),
        ("/history", "zuletzt gespielt, nochmal spielen"),
        ("/lyrics [song]", "Songtext"),
        ("**Player**", ""),
        ("/player", "Player-Panel mit allen Buttons in diesem Kanal"),
        ("/player action:… [value]", "Pause, Fortsetzen, Stopp, Skip, Spulen, Lautstärke, Wiederholen, Autoplay (DJ)"),
        ("**Playlists**", ""),
        ("/playlist [action] [name]", "deine Playlists: abspielen, anzeigen, anlegen, hinzufügen, speichern …"),
        ("**Verwaltung**", ""),
        ("/settings", "Server-Einstellungen mit Auswahlmenüs"),
        ("/owner action:…", "Bot-Owner: Avatar, Name, Status, Server-Playlists, Debug, Shutdown"),
        ("**Rechtsklick auf eine Nachricht → Apps**", ""),
        ("▶ Abspielen / ➕ In die Queue", "Links aus der Nachricht abspielen"),
    ];
    let mut s = String::new();
    for (a, b) in lines {
        if b.is_empty() {
            s.push_str(&format!("\n{a}\n"));
        } else {
            s.push_str(&format!("`{a}` – {b}\n"));
        }
    }
    s.push_str("\nAm einfachsten: `/play` und dann alles über das Player-Panel steuern. 🎶");
    s
}

/// Leitet einen Slash-Command (oder Kontextmenü-Befehl) an den passenden Handler weiter.
pub async fn dispatch(bot: Arc<Bot>, sctx: Context, cmd: CommandInteraction) {
    let name = cmd.data.name.clone();
    if cmd.guild_id.is_none() {
        let _ = cmd
            .create_response(
                &sctx.http,
                CreateInteractionResponse::Message(CreateInteractionResponseMessage::new().content("Commands only work in servers.").ephemeral(true)),
            )
            .await;
        return;
    }
    let ctx = Ctx::new(bot, sctx, cmd);
    let mut sub = ctx.sub();
    if sub.is_empty() {
        sub = match name.as_str() {
            "queue" => "show",
            "player" => "panel",
            "playlist" => "list",
            _ => "",
        }
        .to_string();
    }
    tracing::info!("/{name} {sub} von {} in Guild {}", ctx.cmd.user.name, ctx.gid);
    match (name.as_str(), sub.as_str()) {
        ("help", _) => {
            ctx.send(Reply::text(help_text())).await;
        }
        ("play", _) => music::play(&ctx).await,
        ("search", _) => music::search(&ctx).await,
        ("skip", _) => music::skip(&ctx).await,
        ("history", _) => music::history(&ctx).await,
        ("lyrics", _) => music::lyrics(&ctx).await,
        ("queue", "show") => music::queue(&ctx).await,
        ("queue", "remove") => music::remove(&ctx).await,
        ("queue", "shuffle") => music::shuffle(&ctx).await,
        ("queue", "move") => dj::movetrack(&ctx).await,
        ("queue", "clear") => dj::clear(&ctx).await,
        ("queue", "skipto") => dj::skipto(&ctx).await,
        ("queue", "removeuser") => dj::forceremove(&ctx).await,
        ("player", "panel") => player::panel(&ctx).await,
        ("player", "pause") => dj::pause(&ctx).await,
        ("player", "resume") => dj::resume(&ctx).await,
        ("player", "stop") => dj::stop(&ctx).await,
        ("player", "forceskip") => dj::forceskip(&ctx).await,
        ("player", "seek") => music::seek(&ctx).await,
        ("player", "volume") => dj::volume(&ctx).await,
        ("player", "repeat") => dj::repeat(&ctx).await,
        ("player", "autoplay") => dj::autoplay(&ctx).await,
        ("playlist", _) => {
            let needs_name = matches!(sub.as_str(), "play" | "show" | "create" | "delete" | "add" | "remove" | "savequeue");
            if needs_name && ctx.str("name").is_none() {
                ctx.error("Bitte gib bei `name` an, welche Playlist.").await;
                return;
            }
            playlist::handle(&ctx, &sub).await
        }
        ("settings", _) => admin::settings(&ctx).await,
        ("owner", _) => {
            if !ctx.is_owner() {
                ctx.error("Only the bot owner can use this command!").await;
                return;
            }
            owner::handle(&ctx, &sub).await
        }
        (n, _) if n == context::PLAY_NAME => context::handle(&ctx, true).await,
        (n, _) if n == context::QUEUE_NAME => context::handle(&ctx, false).await,
        _ => {
            ctx.error("Unknown command").await;
        }
    }
}

pub const TEXT_CHANNELS: &[ChannelType] = &[ChannelType::Text, ChannelType::News];
pub const VOICE_CHANNELS: &[ChannelType] = &[ChannelType::Voice, ChannelType::Stage];
