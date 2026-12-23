//! Web-Dashboard (nur fürs lokale Netzwerk gedacht, Passwort-geschützt).
//! Die API dient gleichzeitig als Test-Harness: /api/guild/:id/play nutzt denselben Code wie /play.

use std::collections::HashSet;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use serenity::all::{ChannelId, ChannelType};

use crate::bot::Bot;
use crate::config::Config;
use crate::queue::{QueuedTrack, Requester};

#[derive(Clone)]
struct AppState {
    bot: Arc<Bot>,
    sessions: Arc<Mutex<HashSet<String>>>,
}

const INDEX: &str = include_str!("../static/index.html");

pub fn start(bot: Arc<Bot>) {
    let cfg = bot.cfg();
    let addr = format!("{}:{}", cfg.web.bind, cfg.web.port);
    let state = AppState { bot, sessions: Arc::new(Mutex::new(HashSet::new())) };
    let app = Router::new()
        .route("/", get(|| async { Html(INDEX) }))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/status", get(status))
        .route("/api/events", get(events))
        .route("/api/guild/:id/settings", post(guild_settings))
        .route("/api/guild/:id/control", post(control))
        .route("/api/guild/:id/play", post(play))
        .route("/api/search", get(search))
        .route("/api/config", get(get_config).post(set_config))
        .route("/api/playlists", get(list_playlists))
        .route("/api/playlists/:name", get(get_playlist).put(put_playlist).delete(delete_playlist))
        .route("/api/cookies", get(get_cookies).post(set_cookies).delete(delete_cookies))
        .route("/api/ytdlp", get(ytdlp_info))
        .route("/api/ytdlp/update", post(ytdlp_update))
        .route("/api/logs", get(logs))
        .route("/api/stats", get(stats))
        .route("/api/stats/reset", post(stats_reset))
        .route("/api/restart", post(restart))
        .route("/api/update", post(upload_update).layer(DefaultBodyLimit::max(400 * 1024 * 1024)))
        .with_state(state);
    tokio::spawn(async move {
        match tokio::net::TcpListener::bind(&addr).await {
            Ok(listener) => {
                tracing::info!("Web-Dashboard läuft auf http://{addr} (im LAN: http://<Server-IP>:{})", cfg.web.port);
                if let Err(e) = axum::serve(listener, app).await {
                    tracing::error!("Dashboard-Fehler: {e}");
                }
            }
            Err(e) => tracing::error!("Dashboard konnte nicht auf {addr} starten: {e}"),
        }
    });
}

type ApiResult = Result<Json<Value>, (StatusCode, String)>;

fn err(code: StatusCode, msg: impl Into<String>) -> (StatusCode, String) {
    (code, msg.into())
}

fn authed(state: &AppState, headers: &HeaderMap) -> Result<(), (StatusCode, String)> {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let token = cookie
        .split(';')
        .filter_map(|c| c.trim().strip_prefix("mb_session="))
        .next()
        .unwrap_or("");
    // Alternativ: Header "X-Password" (für curl/Tests)
    let pw = headers.get("x-password").and_then(|v| v.to_str().ok()).unwrap_or("");
    if (!token.is_empty() && state.sessions.lock().contains(token)) || (!pw.is_empty() && pw == state.bot.cfg().web.password) {
        Ok(())
    } else {
        Err(err(StatusCode::UNAUTHORIZED, "Nicht angemeldet"))
    }
}

#[derive(Deserialize)]
struct LoginReq {
    password: String,
}

async fn login(State(s): State<AppState>, Json(req): Json<LoginReq>) -> Response {
    if req.password != s.bot.cfg().web.password {
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        return (StatusCode::UNAUTHORIZED, "Falsches Passwort").into_response();
    }
    let token = format!("{}{}", crate::config::random_password(), crate::config::random_password());
    s.sessions.lock().insert(token.clone());
    (
        [(header::SET_COOKIE, format!("mb_session={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000"))],
        Json(json!({"ok": true})),
    )
        .into_response()
}

async fn logout(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let cookie = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()).unwrap_or("");
    for c in cookie.split(';') {
        if let Some(t) = c.trim().strip_prefix("mb_session=") {
            s.sessions.lock().remove(t);
        }
    }
    ([(header::SET_COOKIE, "mb_session=; Path=/; Max-Age=0".to_string())], Json(json!({"ok": true}))).into_response()
}

fn track_json(t: &QueuedTrack) -> Value {
    json!({
        "title": t.info.title, "url": t.info.url, "duration": t.info.duration_ms,
        "author": t.info.author, "requester": t.requester.name, "thumbnail": t.info.thumbnail,
        "youtube_id": t.info.youtube_id,
    })
}

async fn status(State(s): State<AppState>, headers: HeaderMap) -> ApiResult {
    authed(&s, &headers)?;
    Ok(Json(status_json(&s.bot).await))
}

/// Live-Updates per Server-Sent Events: sendet den Status, sobald er sich ändert (Prüfung jede Sekunde).
async fn events(State(s): State<AppState>, headers: HeaderMap) -> Result<Sse<impl futures::Stream<Item = Result<Event, std::convert::Infallible>>>, (StatusCode, String)> {
    authed(&s, &headers)?;
    let bot = s.bot.clone();
    let stream = futures::stream::unfold((bot, String::new(), true), |(bot, last, first)| async move {
        loop {
            if !first {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            let text = status_json(&bot).await.to_string();
            if text != last {
                return Some((Ok(Event::default().event("status").data(text.clone())), (bot, text, false)));
            }
            if first {
                return Some((Ok(Event::default().comment("ok")), (bot, text, false)));
            }
        }
    });
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

async fn status_json(bot: &Arc<Bot>) -> Value {
    let ctx = bot.ctx();
    let mut guilds = Vec::new();
    let mut user = Value::Null;
    if let Some(ctx) = &ctx {
        let me = ctx.cache.current_user().clone();
        user = json!({"name": me.name, "id": me.id.to_string(), "avatar": me.face()});
        let mut ids = ctx.cache.guilds();
        ids.sort();
        for gid in ids {
            let Some(g) = ctx.cache.guild(gid).map(|g| g.clone()) else { continue };
            let mut text = Vec::new();
            let mut voice = Vec::new();
            let mut chans: Vec<_> = g.channels.values().collect();
            chans.sort_by_key(|c| c.position);
            for c in chans {
                match c.kind {
                    ChannelType::Text | ChannelType::News => text.push(json!({"id": c.id.to_string(), "name": c.name})),
                    ChannelType::Voice | ChannelType::Stage => voice.push(json!({"id": c.id.to_string(), "name": c.name})),
                    _ => {}
                }
            }
            let mut roles: Vec<_> = g.roles.values().filter(|r| !r.managed).collect();
            roles.sort_by_key(|r| std::cmp::Reverse(r.position));
            let roles: Vec<Value> = roles.iter().map(|r| json!({"id": r.id.to_string(), "name": r.name})).collect();
            let gidu = gid.get();
            let settings = bot.settings.get(gidu);
            let pos = bot.position_ms(gidu).await;
            let (current, queue, paused, volume, history, autoplay_next, preload_url, autoplay_busy) = {
                let p = bot.player(gidu);
                let pl = p.lock();
                (
                    pl.current.as_ref().map(|c| {
                        let mut j = track_json(&c.track);
                        j["loading"] = json!(c.handle.is_none());
                        j
                    }),
                    pl.queue.list.iter().take(200).map(track_json).collect::<Vec<_>>(),
                    pl.paused,
                    pl.volume,
                    pl.history.iter().take(30).map(track_json).collect::<Vec<_>>(),
                    pl.autoplay_next.as_ref().filter(|_| settings.autoplay).map(track_json),
                    pl.preload.as_ref().map(|p| p.url.clone()),
                    bot.autoplay_busy.contains_key(&gidu),
                )
            };
            // Nächster Track: Info vorab geladen ("cached") bzw. Stream schon vorgestartet ("ready")
            let next = bot.next_preview(gidu);
            let next_state = next.as_ref().map(|t| {
                json!({
                    "url": t.info.url,
                    "cached": bot.ytdl.is_cached(&t.info),
                    "ready": preload_url.as_deref() == Some(t.info.url.as_str()),
                })
            });
            let vc = bot.bot_voice_channel(gidu);
            let listeners: Vec<Value> = match vc {
                Some(ch) => {
                    let me = ctx.cache.current_user().id;
                    g.voice_states
                        .values()
                        .filter(|vs| vs.channel_id == Some(ch) && vs.user_id != me)
                        .filter_map(|vs| {
                            let m = g.members.get(&vs.user_id).cloned().or_else(|| vs.member.clone())?;
                            (!m.user.bot).then(|| {
                                json!({
                                    "id": vs.user_id.to_string(),
                                    "name": m.nick.clone().or_else(|| m.user.global_name.clone()).unwrap_or_else(|| m.user.name.clone()),
                                    "avatar": m.face(),
                                    "deaf": vs.deaf || vs.self_deaf,
                                })
                            })
                        })
                        .collect()
                }
                None => Vec::new(),
            };
            let qlen = bot.player(gidu).lock().queue.len();
            guilds.push(json!({
                "id": gid.to_string(), "name": g.name, "icon": g.icon_url(),
                "voice_channel": bot.bot_voice_channel(gidu).map(|c| c.to_string()),
                "text_channels": text, "voice_channels": voice, "roles": roles,
                "current": current, "position": pos, "paused": paused, "volume": volume,
                "queue": queue, "queue_length": qlen, "history": history,
                "autoplay_next": autoplay_next, "autoplay_busy": autoplay_busy, "next": next_state,
                "listeners": listeners,
                "panel": bot.panels.get(&gidu).map(|e| e.value().0.to_string()),
                "settings": {
                    "text_channel_id": settings.text_channel_id.to_string(),
                    "voice_channel_id": settings.voice_channel_id.to_string(),
                    "dj_role_id": settings.dj_role_id.to_string(),
                    "volume": settings.volume,
                    "default_playlist": settings.default_playlist,
                    "repeat_mode": settings.repeat_mode,
                    "skip_ratio": settings.skip_ratio,
                    "queue_type": settings.queue_type,
                    "autoplay": settings.autoplay,
                }
            }));
        }
    }
    json!({
        "connected": ctx.is_some(),
        "version": env!("CARGO_PKG_VERSION"),
        "user": user,
        "owner": bot.owner().to_string(),
        "uptime": bot.started.elapsed().as_secs(),
        "system": system_json(),
        "guilds": guilds,
        "playlists": crate::playlists::names(&bot.playlists_dir()),
    })
}

fn parse_id(v: &Value) -> u64 {
    match v {
        Value::String(s) => s.parse().unwrap_or(0),
        Value::Number(n) => n.as_u64().unwrap_or(0),
        _ => 0,
    }
}

async fn guild_settings(State(s): State<AppState>, headers: HeaderMap, Path(id): Path<u64>, Json(v): Json<Value>) -> ApiResult {
    authed(&s, &headers)?;
    let bot = &s.bot;
    let updated = bot.settings.update(id, |gs| {
        if let Some(x) = v.get("text_channel_id") {
            gs.text_channel_id = parse_id(x);
        }
        if let Some(x) = v.get("voice_channel_id") {
            gs.voice_channel_id = parse_id(x);
        }
        if let Some(x) = v.get("dj_role_id") {
            gs.dj_role_id = parse_id(x);
        }
        if let Some(x) = v.get("default_playlist") {
            gs.default_playlist = x.as_str().filter(|s| !s.is_empty()).map(String::from);
        }
        if let Some(x) = v.get("repeat_mode").and_then(|x| serde_json::from_value(x.clone()).ok()) {
            gs.repeat_mode = x;
        }
        if let Some(x) = v.get("queue_type").and_then(|x| serde_json::from_value(x.clone()).ok()) {
            gs.queue_type = x;
        }
        if let Some(x) = v.get("autoplay").and_then(Value::as_bool) {
            gs.autoplay = x;
        }
        if let Some(x) = v.get("skip_ratio").and_then(Value::as_f64) {
            gs.skip_ratio = if x < 0.0 { -1.0 } else { x.min(1.0) };
        }
    });
    bot.player(id).lock().queue.kind = updated.queue_type;
    if v.get("autoplay").is_some() {
        bot.on_autoplay_toggled(id);
    }
    if let Some(vol) = v.get("volume").and_then(Value::as_u64) {
        bot.set_volume(id, vol.min(150) as u32);
    }
    crate::commands::music::touch_panel(bot, id);
    Ok(Json(json!({"ok": true})))
}

async fn control(State(s): State<AppState>, headers: HeaderMap, Path(id): Path<u64>, Json(v): Json<Value>) -> ApiResult {
    authed(&s, &headers)?;
    let bot = &s.bot;
    let action = v.get("action").and_then(Value::as_str).unwrap_or("");
    match action {
        "pause" => bot.set_paused(id, true),
        "resume" => bot.set_paused(id, false),
        "skip" => bot.skip(id),
        "stop" => {
            bot.stop_and_clear(id);
            bot.leave(id).await;
        }
        "volume" => bot.set_volume(id, v.get("value").and_then(Value::as_u64).unwrap_or(100).min(150) as u32),
        "seek" => {
            let ms = v.get("value").and_then(Value::as_u64).unwrap_or(0);
            bot.seek(id, ms);
        }
        "remove" => {
            let i = v.get("index").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
            let p = bot.player(id);
            let mut pl = p.lock();
            if i < pl.queue.len() {
                pl.queue.remove(i);
            }
        }
        "move" => {
            let from = v.get("from").and_then(Value::as_u64).unwrap_or(0) as usize;
            let to = v.get("to").and_then(Value::as_u64).unwrap_or(0) as usize;
            let p = bot.player(id);
            let mut pl = p.lock();
            if from < pl.queue.len() && to < pl.queue.len() {
                pl.queue.move_item(from, to);
            }
        }
        "clear" => bot.player(id).lock().queue.clear(),
        "previous" => {
            if bot.previous(id).is_none() {
                return Err(err(StatusCode::BAD_REQUEST, "Kein vorheriger Song"));
            }
        }
        "repeat" => {
            let m = v.get("value").and_then(|x| serde_json::from_value(x.clone()).ok());
            bot.settings.update(id, |s| {
                s.repeat_mode = m.unwrap_or(match s.repeat_mode {
                    crate::queue::RepeatMode::Off => crate::queue::RepeatMode::All,
                    crate::queue::RepeatMode::All => crate::queue::RepeatMode::Single,
                    crate::queue::RepeatMode::Single => crate::queue::RepeatMode::Off,
                })
            });
        }
        "autoplay" => {
            bot.settings.update(id, |s| s.autoplay = v.get("value").and_then(Value::as_bool).unwrap_or(!s.autoplay));
            bot.on_autoplay_toggled(id);
        }
        "autoplay_reroll" => bot.refresh_autoplay(id, true).await,
        "autoplay_keep" => {
            // Vorschlag fest in die Queue übernehmen
            let t = bot.player(id).lock().autoplay_next.take();
            if let Some(t) = t {
                bot.add_track(id, t, false);
                let b = bot.clone();
                tokio::spawn(async move { b.refresh_autoplay(id, false).await });
            }
        }
        "skipto" => {
            let i = v.get("index").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
            {
                let p = bot.player(id);
                let mut pl = p.lock();
                if i >= pl.queue.len() {
                    return Err(err(StatusCode::BAD_REQUEST, "Ungültiger Index"));
                }
                pl.queue.skip(i);
            }
            bot.skip(id);
        }
        "play_now" => {
            // Queue-Eintrag nach vorn holen und sofort spielen
            let i = v.get("index").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
            {
                let p = bot.player(id);
                let mut pl = p.lock();
                if i >= pl.queue.len() {
                    return Err(err(StatusCode::BAD_REQUEST, "Ungültiger Index"));
                }
                pl.queue.move_item(i, 0);
            }
            bot.skip(id);
        }
        "replay" => {
            let i = v.get("index").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
            let t = bot.player(id).lock().history.get(i).cloned();
            let Some(mut t) = t else { return Err(err(StatusCode::BAD_REQUEST, "Ungültiger Index")) };
            if !bot.in_voice(id) {
                return Err(err(StatusCode::BAD_REQUEST, "Bot ist in keinem Sprachkanal"));
            }
            t.start_ms = 0;
            t.requester = Requester { id: bot.owner(), name: "Dashboard".into(), avatar: None };
            bot.add_track(id, t, v.get("next").and_then(Value::as_bool).unwrap_or(false));
        }
        "panel" => {
            let ch = v.get("channel_id").map(parse_id).filter(|c| *c != 0).map(ChannelId::new);
            bot.ensure_panel(id, ch, ch.is_some()).await;
        }
        "shuffle" => {
            use rand::seq::SliceRandom;
            bot.player(id).lock().queue.list.shuffle(&mut rand::thread_rng());
        }
        _ => return Err(err(StatusCode::BAD_REQUEST, "Unbekannte Aktion")),
    }
    crate::commands::music::touch_panel(bot, id);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct PlayReq {
    query: String,
    channel_id: Option<String>,
    #[serde(default)]
    next: bool,
}

/// Song über das Dashboard abspielen (gleicher Ladepfad wie /play).
async fn play(State(s): State<AppState>, headers: HeaderMap, Path(id): Path<u64>, Json(req): Json<PlayReq>) -> ApiResult {
    authed(&s, &headers)?;
    let bot = &s.bot;
    let channel = if bot.in_voice(id) {
        None
    } else {
        Some(
            req.channel_id
                .as_deref()
                .and_then(|c| c.parse::<u64>().ok())
                .filter(|c| *c != 0)
                .or_else(|| Some(bot.settings.get(id).voice_channel_id).filter(|c| *c != 0))
                .ok_or_else(|| err(StatusCode::BAD_REQUEST, "Bitte einen Sprachkanal wählen"))?,
        )
    };
    // Voice-Join und Suche/Extraktion gleichzeitig
    let join = async {
        match channel {
            Some(ch) => bot.join(id, ChannelId::new(ch)).await,
            None => Ok(()),
        }
    };
    let query = req.query.trim().to_string();
    let (joined, loaded) = tokio::join!(join, crate::commands::music::resolve_input(bot, &query));
    joined.map_err(|e| err(StatusCode::BAD_GATEWAY, format!("Join fehlgeschlagen: {e}")))?;
    let requester = Requester { id: bot.owner(), name: "Dashboard".into(), avatar: None };
    let msg = crate::commands::music::queue_loaded(bot, id, requester, &query, loaded, req.next, None).await;
    let cfg = bot.cfg();
    let clean = msg.replace(&cfg.success, "").replace(&cfg.warning, "").replace(&cfg.error, "").replace("**", "").replace(['`', '\\'], "");
    if msg.starts_with(&cfg.error) || msg.starts_with(&cfg.warning) {
        return Err(err(StatusCode::BAD_REQUEST, clean.trim().to_string()));
    }
    Ok(Json(json!({"ok": true, "message": clean.trim()})))
}

#[derive(Deserialize)]
struct SearchQ {
    q: String,
    #[serde(default)]
    source: String,
}

async fn search(State(s): State<AppState>, headers: HeaderMap, Query(q): Query<SearchQ>) -> ApiResult {
    authed(&s, &headers)?;
    let prefix = if q.source == "soundcloud" { "scsearch" } else { "ytsearch" };
    let results = s.bot.ytdl.search(prefix, &q.q, 10).await.map_err(|e| err(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(json!(results)))
}

async fn get_config(State(s): State<AppState>, headers: HeaderMap) -> ApiResult {
    authed(&s, &headers)?;
    let mut cfg = serde_json::to_value(s.bot.cfg()).unwrap_or_default();
    let has_token = s.bot.cfg().resolve_token(&s.bot.base).is_some();
    cfg["token"] = json!("");
    cfg["has_token"] = json!(has_token);
    cfg["detected_owner"] = json!(s.bot.owner().to_string());
    cfg["owner"] = json!(s.bot.cfg().owner.to_string());
    Ok(Json(cfg))
}

async fn set_config(State(s): State<AppState>, headers: HeaderMap, Json(mut v): Json<Value>) -> ApiResult {
    authed(&s, &headers)?;
    let old = s.bot.cfg();
    // Token nur überschreiben, wenn ein neuer eingegeben wurde → in token.env speichern
    let new_token = v.get("token").and_then(Value::as_str).unwrap_or("").trim().to_string();
    v["token"] = json!(old.token);
    if let Some(o) = v.get("owner").cloned() {
        v["owner"] = json!(parse_id(&o));
    }
    let mut merged = serde_json::to_value(&old).unwrap_or_default();
    if let (Some(m), Some(n)) = (merged.as_object_mut(), v.as_object()) {
        for (k, val) in n {
            if k == "has_token" || k == "detected_owner" {
                continue;
            }
            if let (Some(Value::Object(mo)), Value::Object(no)) = (m.get_mut(k), val) {
                for (k2, v2) in no {
                    mo.insert(k2.clone(), v2.clone());
                }
            } else {
                m.insert(k.clone(), val.clone());
            }
        }
    }
    let mut cfg: Config = serde_json::from_value(merged).map_err(|e| err(StatusCode::BAD_REQUEST, format!("Ungültige Werte: {e}")))?;
    if cfg.web.password.trim().is_empty() {
        cfg.web.password = old.web.password.clone();
    }
    cfg.save(&s.bot.config_path).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if !new_token.is_empty() {
        std::fs::write(s.bot.base.join("token.env"), format!("token = {new_token}\n"))
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    }
    let restart_needed = !new_token.is_empty() || cfg.web.port != old.web.port || cfg.web.bind != old.web.bind || cfg.loglevel != old.loglevel;
    if cfg.owner != 0 {
        s.bot.owner_id.store(cfg.owner, std::sync::atomic::Ordering::Relaxed);
    }
    *s.bot.config.write() = cfg;
    s.bot.update_presence();
    Ok(Json(json!({"ok": true, "restart_needed": restart_needed})))
}

async fn list_playlists(State(s): State<AppState>, headers: HeaderMap) -> ApiResult {
    authed(&s, &headers)?;
    Ok(Json(json!(crate::playlists::names(&s.bot.playlists_dir()))))
}

async fn get_playlist(State(s): State<AppState>, headers: HeaderMap, Path(name): Path<String>) -> ApiResult {
    authed(&s, &headers)?;
    let text = crate::playlists::read_raw(&s.bot.playlists_dir(), &name).map_err(|e| err(StatusCode::NOT_FOUND, e.to_string()))?;
    Ok(Json(json!({"name": name, "text": text})))
}

#[derive(Deserialize)]
struct PlaylistBody {
    text: String,
}

async fn put_playlist(State(s): State<AppState>, headers: HeaderMap, Path(name): Path<String>, Json(b): Json<PlaylistBody>) -> ApiResult {
    authed(&s, &headers)?;
    crate::playlists::write(&s.bot.playlists_dir(), &name, &b.text).map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({"ok": true})))
}

async fn delete_playlist(State(s): State<AppState>, headers: HeaderMap, Path(name): Path<String>) -> ApiResult {
    authed(&s, &headers)?;
    crate::playlists::delete(&s.bot.playlists_dir(), &name).map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({"ok": true})))
}

fn cookies_path(bot: &Bot) -> std::path::PathBuf {
    let c = bot.cfg().ytdlp.cookies;
    let c = if c.trim().is_empty() { "cookies.txt".to_string() } else { c };
    let p = std::path::PathBuf::from(&c);
    if p.is_absolute() {
        p
    } else {
        bot.base.join(p)
    }
}

async fn get_cookies(State(s): State<AppState>, headers: HeaderMap) -> ApiResult {
    authed(&s, &headers)?;
    let p = cookies_path(&s.bot);
    let lines = std::fs::read_to_string(&p).map(|t| t.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).count()).ok();
    Ok(Json(json!({"exists": lines.is_some(), "entries": lines.unwrap_or(0), "path": p.display().to_string()})))
}

async fn set_cookies(State(s): State<AppState>, headers: HeaderMap, body: String) -> ApiResult {
    authed(&s, &headers)?;
    if !body.contains('\t') {
        return Err(err(StatusCode::BAD_REQUEST, "Das sieht nicht nach einer cookies.txt im Netscape-Format aus"));
    }
    let p = cookies_path(&s.bot);
    std::fs::write(&p, body).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    if s.bot.cfg().ytdlp.cookies.trim().is_empty() {
        s.bot.config.write().ytdlp.cookies = "cookies.txt".into();
        let _ = s.bot.cfg().save(&s.bot.config_path);
    }
    Ok(Json(json!({"ok": true})))
}

async fn delete_cookies(State(s): State<AppState>, headers: HeaderMap) -> ApiResult {
    authed(&s, &headers)?;
    let _ = std::fs::remove_file(cookies_path(&s.bot));
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct StatsQ {
    #[serde(default)]
    guild: String,
    #[serde(default)]
    days: Option<u32>,
}

async fn stats(State(s): State<AppState>, headers: HeaderMap, Query(q): Query<StatsQ>) -> ApiResult {
    authed(&s, &headers)?;
    let guild = q.guild.parse::<u64>().ok().filter(|g| *g != 0);
    let days = q.days.filter(|d| *d > 0);
    let bot = s.bot.clone();
    let report = tokio::task::spawn_blocking(move || bot.stats.report(guild, days))
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(report))
}

async fn stats_reset(State(s): State<AppState>, headers: HeaderMap, Json(v): Json<Value>) -> ApiResult {
    authed(&s, &headers)?;
    let guild = v.get("guild").map(parse_id).filter(|g| *g != 0);
    s.bot.stats.reset(guild);
    s.bot.stats.save();
    Ok(Json(json!({"ok": true})))
}

/// Speicher (RSS) des Bots und Systemlast – für die Statusanzeige im Dashboard.
fn system_json() -> Value {
    let rss_mb = std::fs::read_to_string("/proc/self/status").ok().and_then(|t| {
        t.lines().find(|l| l.starts_with("VmRSS:")).and_then(|l| l.split_whitespace().nth(1)).and_then(|kb| kb.parse::<f64>().ok()).map(|kb| (kb / 1024.0 * 10.0).round() / 10.0)
    });
    let mut load = [0f64; 3];
    // SAFETY: getloadavg schreibt höchstens 3 Werte in das übergebene Array
    let n = unsafe { libc::getloadavg(load.as_mut_ptr(), 3) };
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    json!({
        "rss_mb": rss_mb,
        "load": if n == 3 { json!(load.iter().map(|l| (l * 100.0).round() / 100.0).collect::<Vec<_>>()) } else { Value::Null },
        "cpus": cpus,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
    })
}

async fn ytdlp_info(State(s): State<AppState>, headers: HeaderMap) -> ApiResult {
    authed(&s, &headers)?;
    let deno = tokio::process::Command::new("deno")
        .env("PATH", s.bot.ytdl.path_env())
        .arg("--version")
        .output()
        .await
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string())
        .unwrap_or_else(|_| "nicht gefunden".into());
    let ffmpeg = tokio::process::Command::new(s.bot.ytdl.ffmpeg())
        .arg("-version")
        .output()
        .await
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string())
        .unwrap_or_else(|_| "nicht gefunden".into());
    Ok(Json(json!({
        "version": s.bot.ytdl.version().await,
        "path": s.bot.ytdl.binary().display().to_string(),
        "managed": s.bot.ytdl.binary().starts_with(s.bot.base.join("bin")),
        "deno": deno, "ffmpeg": ffmpeg,
    })))
}

async fn ytdlp_update(State(s): State<AppState>, headers: HeaderMap) -> ApiResult {
    authed(&s, &headers)?;
    let out = s.bot.ytdl.self_update().await.map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({"output": out, "version": s.bot.ytdl.version().await})))
}

async fn logs(State(s): State<AppState>, headers: HeaderMap) -> ApiResult {
    authed(&s, &headers)?;
    Ok(Json(json!(s.bot.logs.lines())))
}

async fn restart(State(s): State<AppState>, headers: HeaderMap) -> ApiResult {
    authed(&s, &headers)?;
    tracing::info!("Neustart über das Dashboard angefordert");
    s.bot.stats.save();
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        crate::update::restart_self();
    });
    Ok(Json(json!({"ok": true})))
}

/// Neue Release-ZIP hochladen → installieren → Neustart.
async fn upload_update(State(s): State<AppState>, headers: HeaderMap, body: Bytes) -> ApiResult {
    authed(&s, &headers)?;
    if body.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "Keine Datei empfangen"));
    }
    tracing::info!("Update-ZIP empfangen ({} MB)", body.len() / 1024 / 1024);
    s.bot.stats.save();
    let base = s.bot.base.clone();
    let res = tokio::task::spawn_blocking(move || crate::update::apply_zip(&base, &body))
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        crate::update::restart_self();
    });
    Ok(Json(json!({"ok": true, "old": res.old_version, "new": res.new_version})))
}
