//! YouTube & Co. über yt-dlp + ffmpeg. Kern der YouTube-Wiedergabe.
//!
//! - `load`: /play-Eingabe → Track / Playlist / keine Treffer
//! - `search`: /search, /scsearch (schnell, nur Metadaten)
//! - `prefetch`: Info-JSON vorab holen und cachen (schneller Start)
//! - `make_input`: `yt-dlp --load-info-json - -o -` | ffmpeg → PCM → songbird
//!
//! Warum Pipe statt direkter URL? Test 2026-12-21: die von yt-dlp extrahierten googlevideo-URLs
//! (Client TVHTML5) liefern in curl/ffmpeg 403, funktionieren aber in yt-dlps eigenem Downloader.
//! Mit gecachtem Info-JSON startet die Pipe in <1 s.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use parking_lot::{Mutex, RwLock};
use serde_json::Value;
use songbird::input::{ChildContainer, Input, RawAdapter};
use symphonia::core::io::ReadOnlySource;

use crate::config::Config;
use crate::queue::{Source, TrackInfo};

#[derive(Debug)]
pub enum LoadResult {
    Track(TrackInfo),
    Playlist { name: Option<String>, tracks: Vec<TrackInfo>, selected: Option<usize> },
    NoMatches,
}

/// Protokoll des zuletzt gestarteten ffmpeg (für Fehlermeldungen).
pub type ErrLog = Arc<Mutex<Vec<String>>>;

pub struct Ytdl {
    base: PathBuf,
    cfg: Arc<RwLock<Config>>,
    /// Cache: Seiten-URL → (Info-JSON, Zeitpunkt). YouTube-URLs darin gelten ~6h, wir nehmen max. 1h.
    cache: DashMap<String, (Arc<String>, Instant)>,
}

const STREAM_TTL: Duration = Duration::from_secs(3600);
const YTDLP_TIMEOUT: Duration = Duration::from_secs(90);

impl Ytdl {
    pub fn new(base: PathBuf, cfg: Arc<RwLock<Config>>) -> Self {
        Self { base, cfg, cache: DashMap::new() }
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

    /// Führt yt-dlp aus und parst die JSON-Ausgabe (`-J`).
    async fn run_json(&self, extra: &[&str]) -> Result<Value, String> {
        let mut cmd = tokio::process::Command::new(self.binary());
        cmd.env("PATH", self.path_env())
            .args(self.base_args())
            .args(extra)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        tracing::debug!("yt-dlp {:?}", extra);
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
        if let Some((video_id, _list)) = youtube_video_and_list(input) {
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
            let single = format!("https://www.youtube.com/watch?v={video_id}");
            return self.load_single_or_playlist(&single, &max).await;
        }
        self.load_single_or_playlist(input, &max).await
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

    /// Suche mit vollständiger Auflösung des ersten Treffers (ein yt-dlp-Aufruf).
    pub async fn search_first(&self, prefix: &str, query: &str) -> Result<LoadResult, String> {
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

    /// Schnelle Suche (nur Metadaten) für /search und /scsearch.
    pub async fn search(&self, prefix: &str, query: &str, count: u32) -> Result<Vec<TrackInfo>, String> {
        let q = format!("{prefix}{count}:{query}");
        let v = self.run_json(&["-J", "--flat-playlist", &q]).await?;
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

    fn cache_info(&self, page_url: &str, v: &Value) {
        // Nur vollständige Infos (mit Formaten) sind zum Abspielen brauchbar
        if v.get("formats").is_some() || v.get("url").is_some() {
            self.cache.insert(page_url.to_string(), (Arc::new(v.to_string()), Instant::now()));
        }
    }

    fn cached(&self, page_url: &str) -> Option<Arc<String>> {
        let e = self.cache.get(page_url)?;
        (e.1.elapsed() < STREAM_TTL).then(|| e.0.clone())
    }

    /// Info-JSON vorab holen (z.B. für den nächsten Track in der Queue).
    pub async fn prefetch(&self, info: &TrackInfo) -> Result<(), String> {
        if info.source == Source::File || self.cached(&info.url).is_some() {
            return Ok(());
        }
        let v = self.run_json(&["-J", "-f", "bestaudio/best", "--no-playlist", &info.url]).await?;
        self.cache_info(&info.url, &v);
        Ok(())
    }

    pub fn forget(&self, page_url: &str) {
        self.cache.remove(page_url);
    }

    /// Startet die Prozesskette, die 48 kHz f32 Stereo-PCM auf stdout liefert.
    /// `fresh` = Cache ignorieren und yt-dlp selbst extrahieren lassen.
    pub fn spawn_pcm(&self, info: &TrackInfo, start_ms: u64, fresh: bool) -> std::io::Result<(Vec<std::process::Child>, ErrLog)> {
        let log: ErrLog = Arc::new(Mutex::new(Vec::new()));
        let ss = format!("{:.3}", start_ms as f64 / 1000.0);
        if info.source == Source::File {
            let mut f = std::process::Command::new(self.ffmpeg());
            f.args(["-nostdin", "-hide_banner"]).stdin(Stdio::null());
            if start_ms > 0 {
                f.args(["-ss", &ss]);
            }
            f.arg("-i").arg(&info.url).args(PCM_ARGS);
            let child = spawn_logged(f, "ffmpeg", log.clone())?;
            return Ok((vec![child], log));
        }
        let json = if fresh { None } else { self.cached(&info.url) };
        let mut y = std::process::Command::new(self.binary());
        y.env("PATH", self.path_env())
            .args(self.base_args())
            .args(["-f", "bestaudio/best", "--no-playlist", "--quiet", "--no-part", "-o", "-"]);
        if json.is_some() {
            y.args(["--load-info-json", "-"]).stdin(Stdio::piped());
        } else {
            y.arg(&info.url).stdin(Stdio::null());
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
        f.args(["-hide_banner", "-i", "pipe:0"]).stdin(Stdio::from(out));
        if start_ms > 0 {
            // Seek auf der Ausgabeseite: ffmpeg verwirft Audio bis zur Startposition
            f.args(["-ss", &ss]);
        }
        f.args(PCM_ARGS);
        let ff = match spawn_logged(f, "ffmpeg", log.clone()) {
            Ok(c) => c,
            Err(e) => {
                let _ = ytdlp.kill();
                return Err(e);
            }
        };
        Ok((vec![ytdlp, ff], log))
    }

    /// songbird-Input für einen Track.
    pub fn make_input(&self, info: &TrackInfo, start_ms: u64, fresh: bool) -> std::io::Result<(Input, ErrLog)> {
        let (children, log) = self.spawn_pcm(info, start_ms, fresh)?;
        let container = ChildContainer::from(children);
        Ok((RawAdapter::new(ReadOnlySource::new(container), 48000, 2).into(), log))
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
