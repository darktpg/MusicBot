//! Slash-Command-Schicht: Kontext, Antworten, Berechtigungen, Registrierung, Dispatch.

pub mod admin;
pub mod dj;
pub mod music;
pub mod owner;

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serenity::all::{
    Attachment, ButtonStyle, ChannelId, CommandInteraction, CommandOptionType, ComponentInteraction, Context,
    CreateActionRow, CreateButton, CreateCommand, CreateCommandOption, CreateEmbed, CreateInteractionResponse,
    CreateInteractionResponseFollowup, CreateInteractionResponseMessage, EditInteractionResponse, GuildId, Message,
    PartialChannel, Permissions, ResolvedValue, Role, User,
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

/// Eine Antwort (Text, Embeds, Buttons).
#[derive(Default, Clone)]
pub struct Reply {
    pub content: Option<String>,
    pub embeds: Vec<CreateEmbed>,
    pub components: Option<Vec<CreateActionRow>>,
    pub ephemeral: bool,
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
    pub fn ephemeral(mut self) -> Self {
        self.ephemeral = true;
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
        let mut m = EditInteractionResponse::new().embeds(self.embeds.clone());
        m = m.content(self.content.clone().unwrap_or_default());
        m = m.components(self.components.clone().unwrap_or_default());
        m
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
        Requester {
            id: u.id.get(),
            name: u.global_name.clone().unwrap_or_else(|| u.name.clone()),
            avatar: Some(u.face()),
        }
    }

    /// Optionen (bei Subcommands die inneren).
    fn value(&self, name: &str) -> Option<ResolvedValue<'_>> {
        let opts = self.cmd.data.options();
        let opts = match opts.first().map(|o| &o.value) {
            Some(ResolvedValue::SubCommand(inner)) => inner.clone(),
            _ => opts,
        };
        opts.into_iter().find(|o| o.name == name).map(|o| o.value)
    }
    pub fn subcommand(&self) -> Option<String> {
        self.cmd.data.options().first().and_then(|o| match o.value {
            ResolvedValue::SubCommand(_) => Some(o.name.to_string()),
            _ => None,
        })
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
            _ => None,
        }
    }
    pub fn user_opt(&self, name: &str) -> Option<User> {
        match self.value(name)? {
            ResolvedValue::User(u, _) => Some(u.clone()),
            _ => None,
        }
    }
    pub fn channel(&self, name: &str) -> Option<PartialChannel> {
        match self.value(name)? {
            ResolvedValue::Channel(c) => Some(c.clone()),
            _ => None,
        }
    }
    pub fn role(&self, name: &str) -> Option<Role> {
        match self.value(name)? {
            ResolvedValue::Role(r) => Some(r.clone()),
            _ => None,
        }
    }
    pub fn attachment(&self, name: &str) -> Option<Attachment> {
        match self.value(name)? {
            ResolvedValue::Attachment(a) => Some(a.clone()),
            _ => None,
        }
    }

    /// "Bot denkt nach…" – für alles, was länger als 3s dauern kann.
    pub async fn defer(&self) {
        if *self.state.lock() != RespState::None {
            return;
        }
        let r = self
            .cmd
            .create_response(&self.sctx.http, CreateInteractionResponse::Defer(CreateInteractionResponseMessage::new()))
            .await;
        if r.is_ok() {
            *self.state.lock() = RespState::Deferred;
        }
    }

    /// Antwort senden; gibt die Nachricht zurück (für Menüs / Now-Playing-Updates).
    pub async fn send(&self, reply: Reply) -> Option<Message> {
        let state = *self.state.lock();
        let http = &self.sctx.http;
        let res = match state {
            RespState::None => {
                let r = self.cmd.create_response(http, CreateInteractionResponse::Message(reply.to_message())).await;
                match r {
                    Ok(()) => {
                        *self.state.lock() = RespState::Done;
                        self.cmd.get_response(http).await
                    }
                    Err(e) => Err(e),
                }
            }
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
        self.send(Reply::text(text)).await
    }
    pub async fn success(&self, text: impl AsRef<str>) -> Option<Message> {
        let e = self.cfg().success;
        self.reply(format!("{e} {}", text.as_ref())).await
    }
    pub async fn warning(&self, text: impl AsRef<str>) -> Option<Message> {
        let e = self.cfg().warning;
        self.reply(format!("{e} {}", text.as_ref())).await
    }
    /// Fehler: wenn möglich nur für den Aufrufer sichtbar.
    pub async fn error(&self, text: impl AsRef<str>) -> Option<Message> {
        let e = self.cfg().error;
        let ephemeral = *self.state.lock() == RespState::None;
        let mut r = Reply::text(format!("{e} {}", text.as_ref()));
        r.ephemeral = ephemeral;
        if *self.state.lock() == RespState::Deferred {
            return self.edit(r).await;
        }
        self.send(r).await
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
        if self.is_owner() || self.gid == 0 || self.member_perms().contains(Permissions::MANAGE_GUILD) {
            return true;
        }
        let role = self.bot.settings.get(self.gid).dj_role_id;
        if role == 0 {
            return false;
        }
        role == self.gid
            || self.cmd.member.as_ref().map(|m| m.roles.iter().any(|r| r.get() == role)).unwrap_or(false)
    }

    /// Prüfungen für Musik-Befehle (MusicCommand.execute des Originals).
    pub async fn music_check(&self, be_playing: bool, be_listening: bool) -> bool {
        let settings = self.bot.settings.get(self.gid);
        if settings.text_channel_id != 0 && self.channel_id().get() != settings.text_channel_id {
            self.error(format!("You can only use that command in <#{}>!", settings.text_channel_id)).await;
            return false;
        }
        if be_playing && !self.bot.is_playing(self.gid) {
            self.error("There must be music playing to use that!").await;
            return false;
        }
        if be_listening {
            let current = self
                .bot
                .bot_voice_channel(self.gid)
                .or_else(|| (settings.voice_channel_id != 0).then(|| ChannelId::new(settings.voice_channel_id)));
            let (user_vc, deaf, afk) = {
                match self.sctx.cache.guild(self.guild_id()) {
                    Some(g) => {
                        let vs = g.voice_states.get(&self.cmd.user.id);
                        (
                            vs.and_then(|v| v.channel_id),
                            vs.map(|v| v.deaf || v.self_deaf).unwrap_or(false),
                            g.afk_metadata.as_ref().map(|a| a.afk_channel_id),
                        )
                    }
                    None => (None, false, None),
                }
            };
            let where_ = current.map(|c| format!("<#{c}>")).unwrap_or_else(|| "a voice channel".into());
            match user_vc {
                Some(vc) if !deaf && current.map(|c| c == vc).unwrap_or(true) => {
                    if afk == Some(vc) {
                        self.error("You cannot use that command in an AFK channel!").await;
                        return false;
                    }
                    if !self.bot.in_voice(self.gid) {
                        if let Err(e) = self.bot.join(self.gid, vc).await {
                            tracing::warn!("Join fehlgeschlagen: {e}");
                            self.error(format!("I am unable to connect to <#{vc}>!")).await;
                            return false;
                        }
                    }
                }
                _ => {
                    self.error(format!("You must be listening in {where_} to use that!")).await;
                    return false;
                }
            }
        }
        self.bot.player(self.gid).lock().last_channel = Some(self.channel_id());
        true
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

/// Wartet auf einen Button-Klick des Aufrufers auf `msg`. Andere bekommen einen Hinweis.
pub async fn wait_button(sctx: &Context, msg: &Message, user: u64, timeout: Duration) -> Option<ComponentInteraction> {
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
                CreateInteractionResponse::Message(
                    CreateInteractionResponseMessage::new().content("This menu is not for you.").ephemeral(true),
                ),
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

pub fn definitions() -> Vec<CreateCommand> {
    use CommandOptionType as T;
    let admin = Permissions::MANAGE_GUILD;
    let owner = Permissions::ADMINISTRATOR;
    vec![
        // General
        CreateCommand::new("help").description("shows all commands"),
        CreateCommand::new("settings").description("shows the bots settings"),
        // Music
        CreateCommand::new("play")
            .description("plays the provided song (title, URL or file) – or a playlist")
            .add_option(opt(T::String, "query", "song title or URL (YouTube, SoundCloud, …)", false).set_autocomplete(true))
            .add_option(opt(T::Attachment, "file", "audio file to play", false))
            .add_option(opt(T::String, "playlist", "plays the provided playlist", false).set_autocomplete(true)),
        CreateCommand::new("playlists").description("shows the available playlists"),
        CreateCommand::new("nowplaying").description("shows the song that is currently playing"),
        CreateCommand::new("queue")
            .description("shows the current queue")
            .add_option(opt(T::Integer, "page", "page number", false).min_int_value(1)),
        CreateCommand::new("remove")
            .description("removes a song from the queue")
            .add_option(opt(T::String, "position", "position in the queue, or ALL for all your songs", true).set_autocomplete(true)),
        CreateCommand::new("search")
            .description("searches Youtube for a provided query")
            .add_option(opt(T::String, "query", "search query", true).set_autocomplete(true)),
        CreateCommand::new("scsearch")
            .description("searches Soundcloud for a provided query")
            .add_option(opt(T::String, "query", "search query", true)),
        CreateCommand::new("seek")
            .description("seeks the current song")
            .add_option(opt(T::String, "time", "[+ | -] <HH:MM:SS | MM:SS | SS> or <0h0m0s | 0m0s | 0s>", true)),
        CreateCommand::new("shuffle").description("shuffles songs you have added"),
        CreateCommand::new("skip").description("votes to skip the current song"),
        CreateCommand::new("lyrics")
            .description("shows the lyrics of a song")
            .add_option(opt(T::String, "song", "song name (default: current song)", false)),
        // Admin
        CreateCommand::new("queuetype")
            .description("changes the queue type")
            .default_member_permissions(admin)
            .add_option(opt(T::String, "type", "queue type", false).add_string_choice("linear", "linear").add_string_choice("fair", "fair")),
        CreateCommand::new("setdj")
            .description("sets the DJ role for certain music commands (empty = NONE)")
            .default_member_permissions(admin)
            .add_option(opt(T::Role, "role", "DJ role – leave empty to clear", false)),
        CreateCommand::new("setskip")
            .description("sets a server-specific skip percentage")
            .default_member_permissions(admin)
            .add_option(opt(T::Integer, "percent", "0 - 100", true).min_int_value(0).max_int_value(100)),
        CreateCommand::new("settc")
            .description("sets the text channel for music commands (empty = NONE)")
            .default_member_permissions(admin)
            .add_option(opt(T::Channel, "channel", "text channel – leave empty to clear", false).channel_types(vec![serenity::all::ChannelType::Text])),
        CreateCommand::new("setvc")
            .description("sets the voice channel for playing music (empty = NONE)")
            .default_member_permissions(admin)
            .add_option(
                opt(T::Channel, "channel", "voice channel – leave empty to clear", false)
                    .channel_types(vec![serenity::all::ChannelType::Voice, serenity::all::ChannelType::Stage]),
            ),
        // DJ
        CreateCommand::new("forceremove")
            .description("removes all entries by a user from the queue")
            .add_option(opt(T::User, "user", "user", true)),
        CreateCommand::new("forceskip").description("skips the current song"),
        CreateCommand::new("movetrack")
            .description("move a track in the current queue to a different position")
            .add_option(opt(T::Integer, "from", "from position", true).min_int_value(1))
            .add_option(opt(T::Integer, "to", "to position", true).min_int_value(1)),
        CreateCommand::new("pause").description("pauses the current song"),
        CreateCommand::new("resume").description("resumes the paused song"),
        CreateCommand::new("playnext")
            .description("plays a single song next")
            .add_option(opt(T::String, "query", "song title or URL", false).set_autocomplete(true))
            .add_option(opt(T::Attachment, "file", "audio file", false)),
        CreateCommand::new("repeat")
            .description("re-adds music to the queue when finished")
            .add_option(
                opt(T::String, "mode", "empty = toggle off/all", false)
                    .add_string_choice("off", "off")
                    .add_string_choice("all", "all")
                    .add_string_choice("single", "single"),
            ),
        CreateCommand::new("skipto")
            .description("skips to the specified song")
            .add_option(opt(T::Integer, "position", "position", true).min_int_value(1)),
        CreateCommand::new("stop").description("stops the current song and clears the queue"),
        CreateCommand::new("volume")
            .description("sets or shows volume")
            .add_option(opt(T::Integer, "volume", "0-150", false).min_int_value(0).max_int_value(150)),
        // Owner
        CreateCommand::new("autoplaylist")
            .description("sets the default playlist for the server (owner)")
            .default_member_permissions(owner)
            .add_option(opt(T::String, "name", "playlist name – leave empty for NONE", false).set_autocomplete(true)),
        CreateCommand::new("debug").description("shows debug info (owner)").default_member_permissions(owner),
        CreateCommand::new("eval")
            .description("evaluates rhai code (owner, must be enabled in config)")
            .default_member_permissions(owner)
            .add_option(opt(T::String, "code", "code", true)),
        CreateCommand::new("playlist")
            .description("playlist management (owner)")
            .default_member_permissions(owner)
            .add_option(
                CreateCommandOption::new(T::SubCommand, "make", "makes a new playlist")
                    .add_sub_option(opt(T::String, "name", "name", true)),
            )
            .add_option(
                CreateCommandOption::new(T::SubCommand, "delete", "deletes an existing playlist")
                    .add_sub_option(opt(T::String, "name", "name", true).set_autocomplete(true)),
            )
            .add_option(
                CreateCommandOption::new(T::SubCommand, "append", "appends songs to an existing playlist")
                    .add_sub_option(opt(T::String, "name", "name", true).set_autocomplete(true))
                    .add_sub_option(opt(T::String, "items", "URLs or titles, separated by |", true)),
            )
            .add_option(
                CreateCommandOption::new(T::SubCommand, "setdefault", "sets the default playlist for the server")
                    .add_sub_option(opt(T::String, "name", "name – leave empty for NONE", false).set_autocomplete(true)),
            )
            .add_option(CreateCommandOption::new(T::SubCommand, "all", "lists all available playlists")),
        CreateCommand::new("setavatar")
            .description("sets the avatar of the bot (owner)")
            .default_member_permissions(owner)
            .add_option(opt(T::String, "url", "image URL", false))
            .add_option(opt(T::Attachment, "image", "image file", false)),
        CreateCommand::new("setgame")
            .description("sets the game the bot is playing (owner)")
            .default_member_permissions(owner)
            .add_option(
                opt(T::String, "action", "activity type", false)
                    .add_string_choice("playing", "playing")
                    .add_string_choice("listening", "listening")
                    .add_string_choice("watching", "watching")
                    .add_string_choice("streaming", "streaming")
                    .add_string_choice("competing", "competing"),
            )
            .add_option(opt(T::String, "title", "title (empty = no game)", false))
            .add_option(opt(T::String, "url", "twitch username/URL for streaming", false)),
        CreateCommand::new("setname")
            .description("sets the name of the bot (owner)")
            .default_member_permissions(owner)
            .add_option(opt(T::String, "name", "new name", true)),
        CreateCommand::new("setstatus")
            .description("sets the status the bot displays (owner)")
            .default_member_permissions(owner)
            .add_option(
                opt(T::String, "status", "status", true)
                    .add_string_choice("online", "ONLINE")
                    .add_string_choice("idle", "IDLE")
                    .add_string_choice("dnd", "DND")
                    .add_string_choice("invisible", "INVISIBLE"),
            ),
        CreateCommand::new("shutdown").description("safely shuts down (owner)").default_member_permissions(owner),
    ]
}

/// Help-Text (wie der Help-Befehl von JDA-Utilities, gruppiert nach Kategorie).
pub fn help_text(cfg: &Config) -> String {
    let cats: [(&str, &[(&str, &str)]); 5] = [
        ("", &[("settings", "shows the bots settings")]),
        (
            "Music",
            &[
                ("play <title|URL|file|playlist>", "plays the provided song"),
                ("playlists", "shows the available playlists"),
                ("nowplaying", "shows the song that is currently playing"),
                ("queue [page]", "shows the current queue"),
                ("remove <position|ALL>", "removes a song from the queue"),
                ("search <query>", "searches Youtube for a provided query"),
                ("scsearch <query>", "searches Soundcloud for a provided query"),
                ("seek <time>", "seeks the current song"),
                ("shuffle", "shuffles songs you have added"),
                ("skip", "votes to skip the current song"),
                ("lyrics [song]", "shows the lyrics of a song"),
            ],
        ),
        (
            "Admin",
            &[
                ("queuetype [linear|fair]", "changes the queue type"),
                ("setdj [role]", "sets the DJ role for certain music commands"),
                ("setskip <0-100>", "sets a server-specific skip percentage"),
                ("settc [channel]", "sets the text channel for music commands"),
                ("setvc [channel]", "sets the voice channel for playing music"),
            ],
        ),
        (
            "DJ",
            &[
                ("forceremove <user>", "removes all entries by a user from the queue"),
                ("forceskip", "skips the current song"),
                ("movetrack <from> <to>", "move a track in the current queue to a different position"),
                ("pause / resume", "pauses / resumes the current song"),
                ("playnext <title|URL>", "plays a single song next"),
                ("repeat [off|all|single]", "re-adds music to the queue when finished"),
                ("skipto <position>", "skips to the specified song"),
                ("stop", "stops the current song and clears the queue"),
                ("volume [0-150]", "sets or shows volume"),
            ],
        ),
        (
            "Owner",
            &[
                ("autoplaylist [name]", "sets the default playlist for the server"),
                ("debug", "shows debug info"),
                ("eval <code>", "evaluates code"),
                ("playlist <make|delete|append|setdefault|all>", "playlist management"),
                ("setavatar <url|image>", "sets the avatar of the bot"),
                ("setgame [action] [title]", "sets the game the bot is playing"),
                ("setname <name>", "sets the name of the bot"),
                ("setstatus <status>", "sets the status the bot displays"),
                ("shutdown", "safely shuts down"),
            ],
        ),
    ];
    let mut s = String::from("**Commands:**\n");
    for (cat, cmds) in cats {
        if !cat.is_empty() {
            s.push_str(&format!("\n  __{cat}__:\n"));
        }
        for (c, h) in cmds {
            s.push_str(&format!("\n`/{c}` - {h}"));
        }
        s.push('\n');
    }
    let _ = cfg;
    s.push_str("\nWeb-Dashboard: im lokalen Netzwerk erreichbar (siehe Server-Log).");
    s
}

/// Leitet einen Slash-Command an den passenden Handler weiter.
pub async fn dispatch(bot: Arc<Bot>, sctx: Context, cmd: CommandInteraction) {
    let name = cmd.data.name.clone();
    tracing::info!("/{name} von {} in Guild {:?}", cmd.user.name, cmd.guild_id);
    if cmd.guild_id.is_none() {
        let _ = cmd
            .create_response(
                &sctx.http,
                CreateInteractionResponse::Message(
                    CreateInteractionResponseMessage::new().content("Commands only work in servers.").ephemeral(true),
                ),
            )
            .await;
        return;
    }
    let ctx = Ctx::new(bot, sctx, cmd);
    match name.as_str() {
        "help" => {
            let cfg = ctx.cfg();
            ctx.send(Reply::text(help_text(&cfg)).ephemeral()).await;
        }
        "settings" => admin::settings(&ctx).await,
        "play" => music::play(&ctx).await,
        "playlists" => music::playlists(&ctx).await,
        "nowplaying" => music::nowplaying(&ctx).await,
        "queue" => music::queue(&ctx).await,
        "remove" => music::remove(&ctx).await,
        "search" => music::search(&ctx, "ytsearch").await,
        "scsearch" => music::search(&ctx, "scsearch").await,
        "seek" => music::seek(&ctx).await,
        "shuffle" => music::shuffle(&ctx).await,
        "skip" => music::skip(&ctx).await,
        "lyrics" => music::lyrics(&ctx).await,
        "queuetype" | "setdj" | "setskip" | "settc" | "setvc" => {
            if !ctx.is_admin() {
                ctx.error("You need the **Manage Server** permission to use this command!").await;
                return;
            }
            match name.as_str() {
                "queuetype" => admin::queuetype(&ctx).await,
                "setdj" => admin::setdj(&ctx).await,
                "setskip" => admin::setskip(&ctx).await,
                "settc" => admin::settc(&ctx).await,
                _ => admin::setvc(&ctx).await,
            }
        }
        "forceremove" => dj::forceremove(&ctx).await,
        "forceskip" => dj::forceskip(&ctx).await,
        "movetrack" => dj::movetrack(&ctx).await,
        "pause" => dj::pause(&ctx).await,
        "resume" => dj::resume(&ctx).await,
        "playnext" => dj::playnext(&ctx).await,
        "repeat" => dj::repeat(&ctx).await,
        "skipto" => dj::skipto(&ctx).await,
        "stop" => dj::stop(&ctx).await,
        "volume" => dj::volume(&ctx).await,
        "autoplaylist" | "debug" | "eval" | "playlist" | "setavatar" | "setgame" | "setname" | "setstatus" | "shutdown" => {
            if !ctx.is_owner() {
                ctx.error("Only the bot owner can use this command!").await;
                return;
            }
            match name.as_str() {
                "autoplaylist" => owner::autoplaylist(&ctx).await,
                "debug" => owner::debug(&ctx).await,
                "eval" => owner::eval(&ctx).await,
                "playlist" => owner::playlist(&ctx).await,
                "setavatar" => owner::setavatar(&ctx).await,
                "setgame" => owner::setgame(&ctx).await,
                "setname" => owner::setname(&ctx).await,
                "setstatus" => owner::setstatus(&ctx).await,
                _ => owner::shutdown(&ctx).await,
            }
        }
        _ => {
            ctx.error("Unknown command").await;
        }
    }
}
