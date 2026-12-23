//! Globale Konfiguration (`config.toml`). Entspricht der config.txt des Originals,
//! ergänzt um Web-Dashboard- und yt-dlp-Einstellungen. Per Dashboard änderbar.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Bot-Token. Kann auch in `token.env` (`token = ...`) oder als Env `DISCORD_TOKEN` stehen.
    pub token: String,
    /// Owner-ID. 0 = automatisch über die Discord-API ermitteln.
    pub owner: u64,
    /// "DEFAULT", "NONE", oder "Playing X" / "Listening to X" / "Watching X" / "Competing in X"
    pub game: String,
    /// ONLINE, IDLE, DND, INVISIBLE
    pub status: String,
    pub songinstatus: bool,
    pub success: String,
    pub warning: String,
    pub error: String,
    pub loading: String,
    pub searching: String,
    pub npimages: bool,
    pub stayinchannel: bool,
    /// Maximale Tracklänge in Sekunden (<=0 = unbegrenzt)
    pub maxtime: i64,
    pub maxytplaylistpages: u32,
    pub skipratio: f64,
    /// Sekunden allein im Channel bis Stop (<=0 = nie)
    pub alonetimeuntilstop: i64,
    pub playlistsfolder: String,
    /// yt-dlp täglich aktualisieren und Owner benachrichtigen
    pub updatealerts: bool,
    pub loglevel: String,
    pub eval: bool,
    pub transforms: Vec<Transform>,
    pub web: WebConfig,
    pub ytdlp: YtdlpConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Transform {
    /// Regex, die auf die /play-Eingabe passt
    pub pattern: String,
    /// Ersetzung ($1, $2 … möglich)
    pub replacement: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WebConfig {
    pub enabled: bool,
    pub bind: String,
    pub port: u16,
    /// Passwort für das Dashboard. Leer = wird beim Start generiert und gespeichert.
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct YtdlpConfig {
    /// Pfad zu yt-dlp. Leer = `bin/yt-dlp` falls vorhanden, sonst `yt-dlp` aus PATH.
    pub path: String,
    /// Zusätzliche Argumente für jeden yt-dlp-Aufruf (z.B. `--extractor-args youtube:player_client=web`)
    pub extra_args: Vec<String>,
    /// Cookie-Datei (Netscape-Format), hilft gegen "Sign in to confirm you're not a bot"
    pub cookies: String,
    /// Anzahl Suchergebnisse bei /search
    pub search_results: u32,
    /// Schnellstart: YouTube-Client, der parallel zu den Standard-Clients abgefragt wird (ohne
    /// Werbe-Wartezeit, ~2 s statt ~7 s). Leer = aus. Fällt bei Fehlern automatisch auf Standard zurück.
    pub fast_client: String,
    /// Schnelle Suche/Autoplay direkt über YouTubes Web-API statt über yt-dlp
    pub fast_search: bool,
    /// yt-dlp/ffmpeg mit niedriger CPU-Priorität starten (verhindert Aussetzer beim Vorladen)
    pub low_priority: bool,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self { enabled: true, bind: "0.0.0.0".into(), port: 8080, password: String::new() }
    }
}

impl Default for YtdlpConfig {
    fn default() -> Self {
        Self {
            path: String::new(),
            extra_args: Vec::new(),
            cookies: "cookies.txt".into(),
            search_results: 5,
            fast_client: "visionos".into(),
            fast_search: true,
            low_priority: true,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            token: String::new(),
            owner: 0,
            game: "DEFAULT".into(),
            status: "ONLINE".into(),
            songinstatus: false,
            success: "🎶".into(),
            warning: "💡".into(),
            error: "🚫".into(),
            loading: "⌚".into(),
            searching: "🔎".into(),
            npimages: false,
            stayinchannel: false,
            maxtime: 0,
            maxytplaylistpages: 10,
            skipratio: 0.55,
            alonetimeuntilstop: 0,
            playlistsfolder: "Playlists".into(),
            updatealerts: true,
            loglevel: "info".into(),
            eval: false,
            transforms: Vec::new(),
            web: WebConfig::default(),
            ytdlp: YtdlpConfig::default(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            let cfg = Config::default();
            cfg.save(path)?;
            return Ok(cfg);
        }
        let text = std::fs::read_to_string(path).with_context(|| format!("{} lesen", path.display()))?;
        let cfg: Config = toml::from_str(&text).with_context(|| format!("{} ist ungültig", path.display()))?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self)?;
        let header = "# MusicBot Konfiguration – kann auch im Web-Dashboard bearbeitet werden.\n\
                      # Token am besten in token.env ablegen (token = ...).\n\n";
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, format!("{header}{text}"))?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Token-Reihenfolge: Env `DISCORD_TOKEN` > `token.env` > config.toml.
    pub fn resolve_token(&self, base: &Path) -> Option<String> {
        if let Ok(t) = std::env::var("DISCORD_TOKEN") {
            let t = clean_token(&t);
            if !t.is_empty() {
                return Some(t);
            }
        }
        if let Ok(text) = std::fs::read_to_string(base.join("token.env")) {
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with('#') || line.is_empty() {
                    continue;
                }
                let value = match line.split_once('=') {
                    Some((k, v)) if k.trim().eq_ignore_ascii_case("token") || k.trim().eq_ignore_ascii_case("DISCORD_TOKEN") => v,
                    Some(_) => continue,
                    None => line,
                };
                let t = clean_token(value);
                if !t.is_empty() {
                    return Some(t);
                }
            }
        }
        let t = clean_token(&self.token);
        if t.is_empty() || t == "BOT_TOKEN_HERE" {
            None
        } else {
            Some(t)
        }
    }

    pub fn is_too_long(&self, duration_ms: Option<u64>) -> bool {
        match duration_ms {
            Some(d) if self.maxtime > 0 => d > self.maxtime as u64 * 1000,
            _ => false,
        }
    }

    pub fn max_time_str(&self) -> String {
        if self.maxtime <= 0 {
            "no maximum".into()
        } else {
            crate::util::format_time(Some(self.maxtime as u64 * 1000))
        }
    }

    pub fn playlists_dir(&self, base: &Path) -> PathBuf {
        let p = PathBuf::from(&self.playlistsfolder);
        if p.is_absolute() {
            p
        } else {
            base.join(p)
        }
    }
}

fn clean_token(t: &str) -> String {
    t.trim().trim_matches('"').trim_matches('\'').trim().to_string()
}

/// Erzeugt ein zufälliges Passwort für das Dashboard.
pub fn random_password() -> String {
    use rand::Rng;
    const CHARS: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut rng = rand::thread_rng();
    (0..12).map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char).collect()
}
