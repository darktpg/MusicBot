//! YouTube & Co. über yt-dlp + ffmpeg. Kern der YouTube-Wiedergabe.
//!
//! - `load`: /play-Eingabe → Track / Playlist / keine Treffer
//! - `search`: /search (InnerTube-API, Fallback yt-dlp)
//! - `resolve_quick` / `prefetch`: Info-JSON holen (Schnellstart-Rennen, geteilte In-Flight-Aufrufe, Cache)
//! - `open`: Prozesskette starten und warten, bis Audio fließt → songbird-Input
//!
//! Zeitmessung 2026-12-23 (lokal): Standard-Clients (tv_samsung+visionos) 3,3 s Extraktion **plus**
//! ~4 s Zwangspause (`available_at`, YouTube blendet dem TV-Client eine "Werbung" ein, yt-dlp wartet
//! sie ab). `player_client=visionos` allein: ~2 s ohne Pause, aber ~1 von 5 Videos liefert 403 beim
//! Download. → Beim Kaltstart laufen beide parallel; der schnellere gewinnt, bei 403 übernimmt Standard.
//!
//! Warum Pipe statt direkter URL? Die googlevideo-URLs liefern ohne yt-dlps Downloader (Range-Chunks,
//! Wartezeit) 403 bzw. brechen nach ~160 KB ab. yt-dlp lädt, ffmpeg dekodiert, `stream::PcmStream` puffert.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use futures::future::{BoxFuture, FutureExt, Shared};
use parking_lot::{Mutex, RwLock};
use serde_json::Value;
use songbird::input::{Input, RawAdapter};
use symphonia::core::io::ReadOnlySource;

use crate::config::Config;
use crate::queue::{Source, TrackInfo};
use crate::stream::{PcmStream, BYTES_PER_SEC};

#[derive(Debug)]
pub enum LoadResult {
    Track(TrackInfo),
    Playlist { name: Option<String>, tracks: Vec<TrackInfo>, selected: Option<usize> },
    NoMatches,
}

/// Protokoll der zuletzt gestarteten Prozesskette (für Fehlermeldungen).
pub type ErrLog = Arc<Mutex<Vec<String>>>;

type JsonResult = Result<Arc<String>, String>;
type SharedJson = Shared<BoxFuture<'static, JsonResult>>;

/// Welche Client-Auswahl ein Info-JSON erzeugt hat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// yt-dlps Standard-Clients (zuverlässig, evtl. Wartezeit)
    Std,
    /// Schnellstart-Client (`ytdlp.fast_client`)
    Fast,
}

impl Kind {
    fn key(self, url: &str) -> String {
        match self {
            Kind::Std => format!("std|{url}"),
            Kind::Fast => format!("fast|{url}"),
        }
    }
}

pub struct Ytdl {
    base: PathBuf,
    cfg: Arc<RwLock<Config>>,
    /// Cache: Kind|Seiten-URL → (Info-JSON, Zeitpunkt). YouTube-URLs darin gelten ~6 h, wir nehmen max. 1 h.
    cache: Arc<DashMap<String, (Arc<String>, Instant)>>,
    /// Laufende Extraktionen – mehrere Anfragen für dieselbe URL teilen sich einen yt-dlp-Aufruf.
    inflight: Arc<DashMap<String, (SharedJson, Instant)>>,
    /// URLs, bei denen der Schnellstart-Client 403 lieferte (nicht nochmal probieren)
    fast_bad: DashMap<String, Instant>,
    pub http: reqwest::Client,
}

const STREAM_TTL: Duration = Duration::from_secs(3600);
const YTDLP_TIMEOUT: Duration = Duration::from_secs(90);
/// So viel Audio muss da sein, bevor ein Track an songbird geht (0,3 s)
const READY_BYTES: u64 = (BYTES_PER_SEC as u64 * 3) / 10;
/// Max. Wartezeit auf das erste Audio (inkl. YouTube-Wartezeit und langsamer Server)
const READY_TIMEOUT: Duration = Duration::from_secs(30);

impl Ytdl {
    pub fn new(base: PathBuf, cfg: Arc<RwLock<Config>>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .pool_idle_timeout(Duration::from_secs(90))
            .build()
            .unwrap_or_default();
        Self {
            base,
            cfg,
            cache: Arc::new(DashMap::new()),
            inflight: Arc::new(DashMap::new()),
            fast_bad: DashMap::new(),
            http,
        }
    }

    /// Pfad zum yt-dlp-Binary: Config > bin/yt-dlp > PATH.
    pub fn binary(&self) -> PathBuf {
        let p = self.cfg.read().ytdlp.path.clone();
        if !p.is_empty() {
            return PathBuf::from(p);
        }
        let local = self.base.join("bin").join("yt-dlp");
        if local.exists() {
            return local;
        }
        PathBuf::from("yt-dlp")
    }

    /// PATH mit `bin/` vorne, damit yt-dlp `deno` und `ffmpeg` aus bin/ findet.
    pub fn path_env(&self) -> String {
        let bin = self.base.join("bin");
        let old = std::env::var("PATH").unwrap_or_default();
        format!("{}:{}", bin.display(), old)
    }

    pub fn ffmpeg(&self) -> PathBuf {
        let local = self.base.join("bin").join("ffmpeg");
        if local.exists() {
            local
        } else {
            PathBuf::from("ffmpeg")
        }
    }

    fn base_args(&self) -> Vec<String> {
        let cfg = self.cfg.read();
        let mut args: Vec<String> = vec![
            "--ignore-config".into(),
            "--no-warnings".into(),
            "--no-progress".into(),
            "--socket-timeout".into(),
            "15".into(),
            // Eigener Cache-Ordner: Player-JS + gelöste JS-Challenges bleiben erhalten, auch wenn der
            // Dienst-Benutzer kein beschreibbares $HOME hat (sonst jedes Mal neu → +1–2 s pro Song)
            "--cache-dir".into(),
            self.base.join("cache").join("yt-dlp").display().to_string(),
        ];
        let cookies = cfg.ytdlp.cookies.trim();
        if !cookies.is_empty() {
            let p = if Path::new(cookies).is_absolute() { PathBuf::from(cookies) } else { self.base.join(cookies) };
            if p.exists() {
                args.push("--cookies".into());
                args.push(p.display().to_string());
            }
        }
        args.extend(cfg.ytdlp.extra_args.iter().filter(|a| !a.trim().is_empty()).cloned());
        args
    }

    fn low_priority(&self) -> bool {
        self.cfg.read().ytdlp.low_priority
    }

    /// yt-dlp-Befehl für eine JSON-Abfrage (besitzt alles → als 'static-Future nutzbar).
    fn json_cmd(&self, extra: &[&str]) -> tokio::process::Command {
        let mut cmd = tokio::process::Command::new(self.binary());
        cmd.env("PATH", self.path_env())
            .args(self.base_args())
            .args(extra)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if self.low_priority() {
            nice_tokio(&mut cmd);
        }
        cmd
    }

    /// Führt yt-dlp aus und parst die JSON-Ausgabe (`-J`).
    async fn run_json(&self, extra: &[&str]) -> Result<Value, String> {
        tracing::debug!("yt-dlp {:?}", extra);
        exec_json(self.json_cmd(extra)).await
    }

    /// Ist der Schnellstart für diese URL möglich?
    fn fast_ok(&self, info: &TrackInfo) -> bool {
        if info.youtube_id.is_none() {
            return false;
        }
        let cfg = self.cfg.read();
        // Eigene player_client-Vorgaben des Admins nicht überstimmen
        if cfg.ytdlp.fast_client.trim().is_empty() || cfg.ytdlp.extra_args.iter().any(|a| a.contains("player_client")) {
            return false;
        }
        drop(cfg);
        !self.fast_bad.get(&info.url).map(|e| e.elapsed() < STREAM_TTL).unwrap_or(false)
    }

    /// Startet (oder teilt) eine Extraktion; das Ergebnis landet im Cache. Läuft im Hintergrund weiter,
    /// auch wenn niemand wartet (→ Prefetch).
    fn extract(&self, url: &str, kind: Kind) -> SharedJson {
        let key = kind.key(url);
        if let Some(json) = self.cached_key(&key) {
            return futures::future::ready(Ok(json)).boxed().shared();
        }
        if let Some(e) = self.inflight.get(&key) {
            if e.1.elapsed() < Duration::from_secs(120) {
                return e.0.clone();
            }
        }
        let mut args: Vec<String> = vec!["-J".into(), "-f".into(), "bestaudio/best".into(), "--no-playlist".into()];
        if kind == Kind::Fast {
            let client = self.cfg.read().ytdlp.fast_client.trim().to_string();
            args.push("--extractor-args".into());
            args.push(format!("youtube:player_client={client}"));
        }
        args.push(url.to_string());
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let cmd = self.json_cmd(&refs);
        let (cache, inflight, k2) = (self.cache.clone(), self.inflight.clone(), key.clone());
        let started = Instant::now();
        let task = tokio::spawn(async move {
            let res = exec_json(cmd).await.and_then(|v| {
                if v.get("formats").is_some() || v.get("url").is_some() {
                    Ok(Arc::new(v.to_string()))
                } else {
                    Err("Keine abspielbaren Formate gefunden".to_string())
                }
            });
            tracing::debug!("Extraktion {k2} in {:?}: {}", started.elapsed(), if res.is_ok() { "ok" } else { "Fehler" });
            if let Ok(j) = &res {
                cache.insert(k2.clone(), (j.clone(), Instant::now()));
            }
            inflight.remove(&k2);
            res
        });
        let fut = async move { task.await.unwrap_or_else(|e| Err(e.to_string())) }.boxed().shared();
        self.inflight.insert(key, (fut.clone(), Instant::now()));
        fut
    }

    fn cached_key(&self, key: &str) -> Option<Arc<String>> {
        let e = self.cache.get(key)?;
        (e.1.elapsed() < STREAM_TTL).then(|| e.0.clone())
    }

    fn cache_info(&self, page_url: &str, v: &Value) {
        // Nur vollständige Infos (mit Formaten) sind zum Abspielen brauchbar
        if v.get("formats").is_some() || v.get("url").is_some() {
            self.cache.insert(Kind::Std.key(page_url), (Arc::new(v.to_string()), Instant::now()));
        }
    }

    pub fn is_cached(&self, info: &TrackInfo) -> bool {
        info.source == Source::File
            || self.cached_key(&Kind::Std.key(&info.url)).is_some()
            || (self.fast_ok(info) && self.cached_key(&Kind::Fast.key(&info.url)).is_some())
    }

    /// Info-JSON so schnell wie möglich: Cache → sonst Rennen Schnellstart-Client vs. Standard.
    pub async fn resolve_quick(&self, info: &TrackInfo) -> Result<(Arc<String>, Kind), String> {
        if let Some(j) = self.cached_key(&Kind::Std.key(&info.url)) {
            return Ok((j, Kind::Std));
        }
        let fast_ok = self.fast_ok(info);
        if fast_ok {
            if let Some(j) = self.cached_key(&Kind::Fast.key(&info.url)) {
                return Ok((j, Kind::Fast));
            }
        }
        let std = self.extract(&info.url, Kind::Std);
        if !fast_ok {
            return std.await.map(|j| (j, Kind::Std));
        }
        let fast = self.extract(&info.url, Kind::Fast);
        tokio::select! {
            r = fast.clone() => match r {
                Ok(j) => Ok((j, Kind::Fast)),
                Err(_) => std.await.map(|j| (j, Kind::Std)),
            },
            r = std.clone() => match r {
                Ok(j) => Ok((j, Kind::Std)),
                Err(e) => fast.await.map(|j| (j, Kind::Fast)).map_err(|_| e),
            },
        }
    }

    /// Info-JSON vorab holen (nächster Track, Autoplay-Vorschlag). Wartet auf das Ergebnis.
    pub async fn prefetch(&self, info: &TrackInfo) -> Result<(), String> {
        if self.is_cached(info) {
            return Ok(());
        }
        self.extract(&info.url, Kind::Std).await.map(|_| ())
    }

    /// Kaltstart vorbereiten (z.B. direkt nach der Suche, noch während des Voice-Joins).
    pub fn warm(&self, info: &TrackInfo) {
        if info.source == Source::File || self.is_cached(info) {
            return;
        }
        drop(self.extract(&info.url, Kind::Std)); // läuft als eigener Task weiter
        if self.fast_ok(info) {
            drop(self.extract(&info.url, Kind::Fast));
        }
    }

    pub fn forget(&self, page_url: &str) {
        self.cache.remove(&Kind::Std.key(page_url));
        self.cache.remove(&Kind::Fast.key(page_url));
    }

    fn mark_fast_bad(&self, page_url: &str) {
        self.cache.remove(&Kind::Fast.key(page_url));
        self.fast_bad.insert(page_url.to_string(), Instant::now());
    }

    /// Lädt eine /play-Eingabe. Freitext → YouTube-Suche (erster Treffer).
    pub async fn load(&self, input: &str) -> Result<LoadResult, String> {
        let input = input.trim();
        if let Some(info) = local_file(input).await {
            return Ok(LoadResult::Track(info));
        }
        if !looks_like_url(input) {
            return self.search_first("ytsearch", input).await;
        }
        let max = (self.cfg.read().maxytplaylistpages.max(1) * 100).to_string();

        // YouTube-Video mit Playlist-Parameter: Playlist laden, Video als "ausgewählt" markieren
        if let Some((video_id, list)) = youtube_video_and_list(input) {
            // Mixe (RD…) über die Web-API – yt-dlp braucht dafür ~20 s
            if list.starts_with("RD") && self.cfg.read().ytdlp.fast_search {
                if let Ok(mut tracks) = crate::innertube::related(&self.http, &video_id).await {
                    if let Ok((json, _)) = self.resolve_quick(&video_stub(&video_id)).await {
                        if let Some(first) = serde_json::from_str::<Value>(&json).ok().as_ref().and_then(track_from_json) {
                            tracks.insert(0, first);
                            return Ok(LoadResult::Playlist { name: Some("YouTube Mix".into()), tracks, selected: Some(0) });
                        }
                    }
                }
            }
            if let Ok(v) = self.run_json(&["-J", "--flat-playlist", "--yes-playlist", "--playlist-end", &max, input]).await {
                if v.get("_type").and_then(Value::as_str) == Some("playlist") {
                    let tracks = entries(&v);
                    let selected = tracks.iter().position(|t| t.youtube_id.as_deref() == Some(&video_id));
                    if tracks.len() > 1 && selected.is_some() {
                        return Ok(LoadResult::Playlist { name: str_field(&v, "title"), tracks, selected });
                    }
                }
            }
            // Fallback: nur das Video
            return self.load_youtube_video(&video_id).await;
        }
        if let Some(id) = youtube_video_id(input) {
            return self.load_youtube_video(&id).await;
        }
        self.load_single_or_playlist(input, &max).await
    }

    /// Einzelnes YouTube-Video: über das Schnellstart-Rennen auflösen (Info-JSON landet im Cache).
    async fn load_youtube_video(&self, id: &str) -> Result<LoadResult, String> {
        let stub = video_stub(id);
        let (json, _) = self.resolve_quick(&stub).await?;
        let v: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        track_from_json(&v).map(LoadResult::Track).ok_or_else(|| "Konnte die Track-Infos nicht lesen".to_string())
    }

    async fn load_single_or_playlist(&self, url: &str, max: &str) -> Result<LoadResult, String> {
        match self
            .run_json(&["-J", "--flat-playlist", "-f", "bestaudio/best", "--playlist-end", max, url])
            .await
        {
            Ok(v) => {
                if v.get("_type").and_then(Value::as_str) == Some("playlist") {
                    let tracks = entries(&v);
                    if tracks.is_empty() {
                        return Ok(LoadResult::Playlist { name: str_field(&v, "title"), tracks, selected: None });
                    }
                    if tracks.len() == 1 {
                        return Ok(LoadResult::Track(tracks.into_iter().next().unwrap()));
                    }
                    Ok(LoadResult::Playlist { name: str_field(&v, "title"), tracks, selected: None })
                } else {
                    let info = track_from_json(&v).ok_or("Konnte die Track-Infos nicht lesen")?;
                    self.cache_info(&info.url, &v);
                    Ok(LoadResult::Track(info))
                }
            }
            Err(e) if e.contains("Unsupported URL") || e.contains("is not a valid URL") => Ok(LoadResult::NoMatches),
            Err(e) => Err(e),
        }
    }

    /// Erster Suchtreffer. YouTube: Web-API (schnell, nur Metadaten) + sofortiger Start der Extraktion;
    /// sonst/als Fallback ein yt-dlp-Aufruf mit vollständiger Auflösung.
    pub async fn search_first(&self, prefix: &str, query: &str) -> Result<LoadResult, String> {
        if prefix == "ytsearch" && self.cfg.read().ytdlp.fast_search {
            match crate::innertube::search(&self.http, query, 1).await {
                Ok(mut r) if !r.is_empty() => {
                    let info = r.remove(0);
                    self.warm(&info);
                    return Ok(LoadResult::Track(info));
                }
                Ok(_) => {}
                Err(e) => tracing::info!("Schnelle Suche fehlgeschlagen ({e}) – nehme yt-dlp"),
            }
        }
        let q = format!("{prefix}1:{query}");
        let v = self.run_json(&["-J", "-f", "bestaudio/best", "--no-playlist", &q]).await?;
        let first = v.get("entries").and_then(Value::as_array).and_then(|a| a.first()).cloned();
        match first {
            Some(e) => match track_from_json(&e) {
                Some(info) => {
                    self.cache_info(&info.url, &e);
                    Ok(LoadResult::Track(info))
                }
                None => Ok(LoadResult::NoMatches),
            },
            None => Ok(LoadResult::NoMatches),
        }
    }

    /// Schnelle Suche (nur Metadaten) für /search und das Dashboard.
    pub async fn search(&self, prefix: &str, query: &str, count: u32) -> Result<Vec<TrackInfo>, String> {
        if prefix == "ytsearch" && self.cfg.read().ytdlp.fast_search {
            match crate::innertube::search(&self.http, query, count as usize).await {
                Ok(r) => return Ok(r),
                Err(e) => tracing::info!("Schnelle Suche fehlgeschlagen ({e}) – nehme yt-dlp"),
            }
        }
        let q = format!("{prefix}{count}:{query}");
        let v = self.run_json(&["-J", "--flat-playlist", &q]).await?;
        Ok(entries(&v))
    }

    /// Ähnliche Songs (Autoplay): Web-API, Fallback yt-dlp-Mix.
    pub async fn related(&self, video_id: &str) -> Result<Vec<TrackInfo>, String> {
        if self.cfg.read().ytdlp.fast_search {
            match crate::innertube::related(&self.http, video_id).await {
                Ok(r) => return Ok(r),
                Err(e) => tracing::info!("Autoplay über Web-API fehlgeschlagen ({e}) – nehme yt-dlp"),
            }
        }
        let url = format!("https://www.youtube.com/watch?v={video_id}&list=RD{video_id}");
        let v = self.run_json(&["-J", "--flat-playlist", "--yes-playlist", "--playlist-end", "50", &url]).await?;
        Ok(entries(&v))
    }

    /// Lädt alle Einträge einer Playlist-Zeile (URL oder Suchbegriff) – für Playlist-Dateien.
    pub async fn load_all(&self, input: &str) -> Result<Vec<TrackInfo>, String> {
        match self.load(input).await? {
            LoadResult::Track(t) => Ok(vec![t]),
            LoadResult::Playlist { tracks, selected: Some(i), .. } => Ok(vec![tracks[i].clone()]),
            LoadResult::Playlist { tracks, .. } => Ok(tracks),
            LoadResult::NoMatches => match self.search_first("ytsearch", input).await? {
                LoadResult::Track(t) => Ok(vec![t]),
                _ => Err("No matches found.".into()),
            },
        }
    }

    /// Öffnet einen Track zum Abspielen: Info-JSON (Cache/Rennen) → Prozesskette → wartet, bis Audio
    /// fließt. Schlägt ein Weg fehl (z.B. 403 beim Schnellstart-Client), kommt sofort der nächste.
    /// `fresh` = Caches verwerfen (Wiederholung nach einem Abbruch).
    pub async fn open(&self, info: &TrackInfo, start_ms: u64, fresh: bool) -> Result<(Input, ErrLog), String> {
        let (stream, log) = self.open_pcm(info, start_ms, fresh).await?;
        Ok((RawAdapter::new(ReadOnlySource::new(stream), 48000, 2).into(), log))
    }

    /// Wie `open`, liefert aber den rohen PCM-Stream (Selftest).
    pub async fn open_pcm(&self, info: &TrackInfo, start_ms: u64, fresh: bool) -> Result<(PcmStream, ErrLog), String> {
        if info.source == Source::File {
            return self.try_open(info, start_ms, None).await;
        }
        if fresh {
            self.forget(&info.url);
        }
        let started = Instant::now();
        let (json, kind) = self.resolve_quick(info).await?;
        let t_resolve = started.elapsed();
        match self.try_open(info, start_ms, Some(json)).await {
            Ok(x) => {
                tracing::info!("'{}' bereit in {:?} (Info {:?}, {:?})", info.title, started.elapsed(), t_resolve, kind);
                return Ok(x);
            }
            Err(e) => {
                tracing::warn!("'{}': Start mit {:?}-Infos fehlgeschlagen: {e}", info.title, kind);
                match kind {
                    Kind::Fast => self.mark_fast_bad(&info.url),
                    Kind::Std => {
                        self.cache.remove(&Kind::Std.key(&info.url));
                    }
                }
            }
        }
        // Zweiter Weg: Standard-Clients (läuft meist schon parallel) bzw. frische Extraktion
        let json = self.extract(&info.url, Kind::Std).await?;
        let res = self.try_open(info, start_ms, Some(json)).await;
        if res.is_ok() {
            tracing::info!("'{}' bereit in {:?} (zweiter Versuch)", info.title, started.elapsed());
        }
        res
    }

    async fn try_open(&self, info: &TrackInfo, start_ms: u64, json: Option<Arc<String>>) -> Result<(PcmStream, ErrLog), String> {
        let (children, log) = self.spawn_pcm(info, start_ms, json).map_err(|e| format!("Prozessstart fehlgeschlagen: {e}"))?;
        let stream = PcmStream::new(children).map_err(|e| e.to_string())?;
        let shared = stream.shared();
        let ready = tokio::task::spawn_blocking(move || shared.wait_ready(READY_BYTES, READY_TIMEOUT))
            .await
            .map_err(|e| e.to_string())?;
        if let Err(e) = ready {
            drop(stream);
            // stderr-Threads kurz Zeit geben, die Fehlermeldung einzusammeln
            tokio::time::sleep(Duration::from_millis(150)).await;
            let detail = log.lock().iter().rev().find(|l| l.contains("ERROR") || l.contains("rror")).cloned();
            return Err(detail.map(|d| friendly_error(d.split_once(": ").map(|x| x.1).unwrap_or(&d))).unwrap_or_else(|| e.to_string()));
        }
        Ok((stream, log))
    }

    /// Startet die Prozesskette, die 48 kHz f32 Stereo-PCM auf stdout liefert.
    /// `json` = Info-JSON für `--load-info-json` (sonst extrahiert yt-dlp selbst).
    pub fn spawn_pcm(&self, info: &TrackInfo, start_ms: u64, json: Option<Arc<String>>) -> std::io::Result<(Vec<std::process::Child>, ErrLog)> {
        let log: ErrLog = Arc::new(Mutex::new(Vec::new()));
        let ss = format!("{:.3}", start_ms as f64 / 1000.0);
        let low = self.low_priority();
        if info.source == Source::File {
            let mut f = std::process::Command::new(self.ffmpeg());
            f.args(["-nostdin", "-hide_banner"]).stdin(Stdio::null());
            if start_ms > 0 {
                f.args(["-ss", &ss]);
            }
            f.arg("-i").arg(&info.url).args(PCM_ARGS);
            if low {
                nice_std(&mut f);
            }
            let child = spawn_logged(f, "ffmpeg", log.clone())?;
            return Ok((vec![child], log));
        }
        let mut y = std::process::Command::new(self.binary());
        y.env("PATH", self.path_env())
            .args(self.base_args())
            .args(["-f", "bestaudio/best", "--no-playlist", "--quiet", "--no-part", "-o", "-"]);
        if json.is_some() {
            y.args(["--load-info-json", "-"]).stdin(Stdio::piped());
        } else {
            y.arg(&info.url).stdin(Stdio::null());
        }
        if low {
            nice_std(&mut y);
        }
        let mut ytdlp = spawn_logged(y, "yt-dlp", log.clone())?;
        if let (Some(json), Some(mut stdin)) = (json, ytdlp.stdin.take()) {
            std::thread::spawn(move || {
                use std::io::Write;
                let _ = stdin.write_all(json.as_bytes());
            });
        }
        let out = ytdlp.stdout.take().expect("yt-dlp stdout");
        let mut f = std::process::Command::new(self.ffmpeg());
        // Kleine Probe-Größe → erstes Audio schneller (Opus/AAC brauchen keine lange Analyse)
        f.args(["-hide_banner", "-probesize", "64k", "-analyzeduration", "500000", "-i", "pipe:0"]).stdin(Stdio::from(out));
        if start_ms > 0 {
            // Seek auf der Ausgabeseite: ffmpeg verwirft Audio bis zur Startposition
            f.args(["-ss", &ss]);
        }
        f.args(PCM_ARGS);
        if low {
            nice_std(&mut f);
        }
        let ff = match spawn_logged(f, "ffmpeg", log.clone()) {
            Ok(c) => c,
            Err(e) => {
                let _ = ytdlp.kill();
                return Err(e);
            }
        };
        Ok((vec![ytdlp, ff], log))
    }

    /// Version von yt-dlp (für Dashboard / debug).
    pub async fn version(&self) -> String {
        let out = tokio::process::Command::new(self.binary()).arg("--version").output().await;
        match out {
            Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
            Err(e) => format!("nicht gefunden ({e})"),
        }
    }

    /// `yt-dlp -U` – nur möglich, wenn yt-dlp als Standalone-Binary in bin/ liegt.
    pub async fn self_update(&self) -> Result<String, String> {
        let bin = self.binary();
        let out = tokio::process::Command::new(&bin)
            .arg("-U")
            .output()
            .await
            .map_err(|e| e.to_string())?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        Ok(text.trim().to_string())
    }
}

/// Führt einen vorbereiteten yt-dlp-Befehl aus und parst die letzte JSON-Zeile.
async fn exec_json(mut cmd: tokio::process::Command) -> Result<Value, String> {
    let started = Instant::now();
    let out = tokio::time::timeout(YTDLP_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "yt-dlp hat zu lange gebraucht (Timeout)".to_string())?
        .map_err(|e| format!("yt-dlp konnte nicht gestartet werden: {e}. Ist yt-dlp installiert?"))?;
    tracing::debug!("yt-dlp fertig in {:?}", started.elapsed());
    let stdout = String::from_utf8_lossy(&out.stdout);
    if let Some(json_line) = stdout.lines().rev().find(|l| l.trim_start().starts_with('{')) {
        if let Ok(v) = serde_json::from_str::<Value>(json_line) {
            return Ok(v);
        }
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    Err(friendly_error(&stderr))
}

/// Niedrige CPU-Priorität (nice 10) für Kindprozesse: der Audio-Mixer des Bots hat dann immer Vorrang,
/// auch wenn deno/yt-dlp gerade den nächsten Song auflöst (wichtig auf kleinen 1-Kern-Servern).
#[cfg(unix)]
fn nice_std(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: setpriority ist ein einfacher Syscall ohne Allokation (async-signal-safe).
    unsafe {
        cmd.pre_exec(|| {
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            Ok(())
        });
    }
}
#[cfg(not(unix))]
fn nice_std(_cmd: &mut std::process::Command) {}

#[cfg(unix)]
fn nice_tokio(cmd: &mut tokio::process::Command) {
    // SAFETY: siehe nice_std
    unsafe {
        cmd.pre_exec(|| {
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            Ok(())
        });
    }
}
#[cfg(not(unix))]
fn nice_tokio(_cmd: &mut tokio::process::Command) {}

fn video_stub(id: &str) -> TrackInfo {
    TrackInfo {
        title: id.to_string(),
        url: format!("https://www.youtube.com/watch?v={id}"),
        duration_ms: None,
        author: None,
        thumbnail: None,
        source: Source::Ytdl,
        youtube_id: Some(id.to_string()),
    }
}

/// Video-ID aus watch?v=, youtu.be/, /shorts/, /live/, music.youtube.com.
pub fn youtube_video_id(url: &str) -> Option<String> {
    let l = url.to_lowercase();
    if !(l.contains("youtube.com/") || l.contains("youtu.be/")) {
        return None;
    }
    let id = if let Some(rest) = url.split("youtu.be/").nth(1) {
        rest.split(['?', '&', '/', '#']).next().map(String::from)
    } else if let Some(q) = url.split_once('?').map(|x| x.1) {
        q.split('&').find_map(|p| p.strip_prefix("v=")).map(|v| v.split('#').next().unwrap_or(v).to_string())
    } else {
        None
    }
    .or_else(|| {
        ["/shorts/", "/live/", "/embed/"]
            .iter()
            .find_map(|m| url.split(m).nth(1))
            .and_then(|r| r.split(['?', '&', '/', '#']).next().map(String::from))
    })?;
    (id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')).then_some(id)
}

const PCM_ARGS: [&str; 10] = ["-loglevel", "error", "-vn", "-f", "f32le", "-ar", "48000", "-ac", "2", "pipe:1"];

/// Startet einen Prozess (stdout = Pipe) und sammelt stderr im ErrLog.
fn spawn_logged(mut cmd: std::process::Command, name: &'static str, log: ErrLog) -> std::io::Result<std::process::Child> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
                // "Broken pipe" entsteht normal beim Skippen/Stoppen
                if line.contains("Broken pipe") || line.contains("Errno 32") || line.contains("Exception ignored") || line.contains("BrokenPipeError") || line.trim().is_empty() {
                    continue;
                }
                tracing::warn!("{name}: {line}");
                let mut l = log.lock();
                if l.len() < 20 {
                    l.push(format!("{name}: {line}"));
                }
            }
        });
    }
    Ok(child)
}

/// Macht aus yt-dlp-stderr eine verständliche Fehlermeldung.
fn friendly_error(stderr: &str) -> String {
    let line = stderr
        .lines()
        .rev()
        .find(|l| l.starts_with("ERROR:"))
        .or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()))
        .unwrap_or("Unbekannter Fehler")
        .trim();
    let msg = line.trim_start_matches("ERROR:").trim();
    // "[youtube] abc123: Video unavailable" → "Video unavailable"
    let msg = match msg.strip_prefix('[') {
        Some(rest) => rest.split_once("] ").map(|(_, r)| r).unwrap_or(rest),
        None => msg,
    };
    let msg = match msg.split_once(": ") {
        Some((id, r)) if !id.contains(' ') && id.len() <= 20 => r,
        _ => msg,
    };
    let mut msg = msg.to_string();
    if msg.contains("Sign in to confirm") {
        msg.push_str(" – YouTube blockiert diese Server-IP. Lade im Dashboard eine cookies.txt hoch.");
    }
    if msg.contains("No supported JavaScript runtime") || msg.contains("JS runtime") {
        msg.push_str(" – deno fehlt (install.sh erneut ausführen).");
    }
    crate::util::truncate(&msg, 300)
}

fn str_field(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from)
}

fn entries(v: &Value) -> Vec<TrackInfo> {
    v.get("entries")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(track_from_json).collect())
        .unwrap_or_default()
}

/// Baut TrackInfo aus einem yt-dlp-JSON-Objekt (voll oder "flat").
pub fn track_from_json(v: &Value) -> Option<TrackInfo> {
    let extractor = str_field(v, "extractor_key").or_else(|| str_field(v, "ie_key")).unwrap_or_default();
    let id = str_field(v, "id");
    let is_youtube = extractor.to_lowercase().starts_with("youtube");
    let mut url = str_field(v, "webpage_url")
        .or_else(|| str_field(v, "original_url"))
        .or_else(|| str_field(v, "url"))?;
    if is_youtube {
        if let Some(id) = &id {
            if id.len() == 11 {
                url = format!("https://www.youtube.com/watch?v={id}");
            }
        }
    }
    let live_flag = v.get("is_live").and_then(Value::as_bool).unwrap_or(false);
    // Bei Livestreams hängt yt-dlp das Datum an "title" an – "fulltitle" ist der Originaltitel
    let title = if live_flag { str_field(v, "fulltitle").or_else(|| str_field(v, "title")) } else { str_field(v, "title").or_else(|| str_field(v, "fulltitle")) }
        .unwrap_or_else(|| url.clone());
    // Gelöschte/private Videos in Playlists überspringen
    if title == "[Deleted video]" || title == "[Private video]" {
        return None;
    }
    let live = v.get("is_live").and_then(Value::as_bool).unwrap_or(false)
        || str_field(v, "live_status").as_deref() == Some("is_live");
    let duration_ms = if live {
        None
    } else {
        v.get("duration").and_then(Value::as_f64).map(|d| (d * 1000.0) as u64)
    };
    let author = str_field(v, "uploader")
        .or_else(|| str_field(v, "channel"))
        .or_else(|| str_field(v, "artist"))
        .or_else(|| str_field(v, "creator"));
    let thumbnail = str_field(v, "thumbnail").or_else(|| {
        v.get("thumbnails")
            .and_then(Value::as_array)
            .and_then(|a| a.last())
            .and_then(|t| str_field(t, "url"))
    });
    Some(TrackInfo {
        title,
        url,
        duration_ms,
        author,
        thumbnail,
        source: Source::Ytdl,
        youtube_id: if is_youtube { id.filter(|i| i.len() == 11) } else { None },
    })
}

pub fn looks_like_url(s: &str) -> bool {
    let l = s.to_lowercase();
    (l.starts_with("http://") || l.starts_with("https://")) && !s.contains(char::is_whitespace)
}

/// Erkennt `youtube.com/watch?v=X&list=Y` → (X, Y).
pub fn youtube_video_and_list(url: &str) -> Option<(String, String)> {
    let l = url.to_lowercase();
    if !(l.contains("youtube.com/") || l.contains("youtu.be/")) {
        return None;
    }
    let query = url.split_once('?')?.1;
    let mut v = None;
    let mut list = None;
    for pair in query.split('&') {
        match pair.split_once('=') {
            Some(("v", val)) => v = Some(val.to_string()),
            Some(("list", val)) => list = Some(val.to_string()),
            _ => {}
        }
    }
    if v.is_none() && l.contains("youtu.be/") {
        v = url.split("youtu.be/").nth(1).map(|r| r.split(['?', '&', '/']).next().unwrap_or("").to_string());
    }
    match (v, list) {
        (Some(v), Some(list)) if v.len() == 11 && !list.is_empty() => Some((v, list)),
        _ => None,
    }
}

/// Startzeit aus `?t=90` / `&t=1m30s` / `&start=90`.
pub fn start_time_from_url(url: &str) -> u64 {
    let Some((_, query)) = url.split_once('?') else { return 0 };
    for pair in query.split('&') {
        if let Some(("t" | "start", val)) = pair.split_once('=') {
            let val = val.trim_end_matches('s');
            if let Ok(secs) = val.parse::<u64>() {
                return secs * 1000;
            }
            if let Some(st) = crate::util::parse_time(&format!("{val}s")) {
                return st.milliseconds.max(0) as u64;
            }
        }
    }
    0
}

/// Lokale Datei → TrackInfo (Dauer via ffprobe).
async fn local_file(input: &str) -> Option<TrackInfo> {
    if looks_like_url(input) || input.len() > 4096 {
        return None;
    }
    let p = Path::new(input);
    if !p.is_file() {
        return None;
    }
    let out = tokio::process::Command::new("ffprobe")
        .args(["-v", "quiet", "-print_format", "json", "-show_format", input])
        .output()
        .await
        .ok()?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let fmt = v.get("format")?;
    let duration_ms = fmt
        .get("duration")
        .and_then(Value::as_str)
        .and_then(|d| d.parse::<f64>().ok())
        .map(|d| (d * 1000.0) as u64);
    let tags = fmt.get("tags");
    let tag = |k: &str| tags.and_then(|t| t.get(k).or_else(|| t.get(k.to_uppercase()))).and_then(Value::as_str).map(String::from);
    Some(TrackInfo {
        title: tag("title").unwrap_or_else(|| p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()),
        url: input.to_string(),
        duration_ms,
        author: tag("artist"),
        thumbnail: None,
        source: Source::File,
        youtube_id: None,
    })
}

/// YouTube-Suchvorschläge für die Autovervollständigung von /play und /search.
pub async fn youtube_suggestions(http: &reqwest::Client, query: &str) -> Vec<String> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let url = format!(
        "https://suggestqueries-clients6.youtube.com/complete/search?client=firefox&ds=yt&oe=utf-8&q={}",
        urlencoding::encode(query)
    );
    let Ok(resp) = http.get(url).timeout(Duration::from_millis(2000)).send().await else { return Vec::new() };
    let Ok(bytes) = resp.bytes().await else { return Vec::new() };
    let text = String::from_utf8(bytes.to_vec()).unwrap_or_else(|e| e.into_bytes().iter().map(|&b| b as char).collect());
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return Vec::new() };
    v.get(1)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_and_list() {
        assert_eq!(
            youtube_video_and_list("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL123"),
            Some(("dQw4w9WgXcQ".into(), "PL123".into()))
        );
        assert_eq!(
            youtube_video_and_list("https://youtu.be/dQw4w9WgXcQ?list=PLx&t=3"),
            Some(("dQw4w9WgXcQ".into(), "PLx".into()))
        );
        assert_eq!(youtube_video_and_list("https://www.youtube.com/watch?v=dQw4w9WgXcQ"), None);
        assert_eq!(youtube_video_and_list("https://www.youtube.com/playlist?list=PL1"), None);
    }

    #[test]
    fn start_time() {
        assert_eq!(start_time_from_url("https://youtu.be/x?t=90"), 90_000);
        assert_eq!(start_time_from_url("https://www.youtube.com/watch?v=x&t=1m30s"), 90_000);
        assert_eq!(start_time_from_url("https://www.youtube.com/watch?v=x"), 0);
    }

    #[test]
    fn errors() {
        assert_eq!(
            friendly_error("WARNING: x\nERROR: [youtube] dQw4w9WgXcQ: Video unavailable\n"),
            "Video unavailable"
        );
        assert!(friendly_error("ERROR: [youtube] abc: Sign in to confirm you're not a bot").contains("cookies"));
    }

    #[test]
    fn urls() {
        assert!(looks_like_url("https://youtube.com/watch?v=1"));
        assert!(!looks_like_url("never gonna give you up"));
    }
}
