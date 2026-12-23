//! Direkter Zugriff auf YouTubes Web-API ("InnerTube") für **Suche** und **Mix/ähnliche Videos**.
//!
//! Gemessen 2026-12-23: Suche 0,3–0,8 s (yt-dlp: 2,2 s + Prozessstart), Mix 1,3 s (yt-dlp: **23 s**).
//! Nur Metadaten – die eigentliche Stream-Auflösung bleibt bei yt-dlp. Schlägt hier etwas fehl
//! (YouTube ändert das Format), fallen die Aufrufer automatisch auf yt-dlp zurück.

use std::time::Duration;

use serde_json::{json, Value};

use crate::queue::{Source, TrackInfo};

const API: &str = "https://www.youtube.com/youtubei/v1/";
const CLIENT_VERSION: &str = "2.20251220.01.00";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";
/// Suchfilter "Typ: Video"
const PARAMS_VIDEOS: &str = "EgIQAQ==";

async fn post(http: &reqwest::Client, endpoint: &str, mut body: Value) -> Result<Value, String> {
    body["context"] = json!({
        "client": { "clientName": "WEB", "clientVersion": CLIENT_VERSION, "hl": "en", "gl": "US" }
    });
    let resp = http
        .post(format!("{API}{endpoint}?prettyPrint=false"))
        .header("User-Agent", UA)
        .header("X-YouTube-Client-Name", "1")
        .header("X-YouTube-Client-Version", CLIENT_VERSION)
        .header("Origin", "https://www.youtube.com")
        .json(&body)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .map_err(|e| format!("InnerTube {endpoint}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("InnerTube {endpoint}: HTTP {}", resp.status()));
    }
    resp.json().await.map_err(|e| format!("InnerTube {endpoint}: {e}"))
}

/// YouTube-Suche (nur Videos). Leeres Ergebnis wird als Fehler gemeldet → Aufrufer nimmt yt-dlp.
pub async fn search(http: &reqwest::Client, query: &str, count: usize) -> Result<Vec<TrackInfo>, String> {
    let v = post(http, "search", json!({ "query": query, "params": PARAMS_VIDEOS })).await?;
    let mut out = Vec::new();
    collect(&v, "videoRenderer", &mut |r| {
        if let Some(t) = from_video_renderer(r) {
            out.push(t);
        }
    });
    if out.is_empty() {
        collect(&v, "lockupViewModel", &mut |r| {
            if let Some(t) = from_lockup(r) {
                out.push(t);
            }
        });
    }
    out.truncate(count);
    if out.is_empty() {
        return Err("InnerTube-Suche: keine Treffer erkannt".into());
    }
    Ok(out)
}

/// Ähnliche Songs zu einem Video: YouTube-Mix (`RD<id>`), sonst die "ähnlichen Videos" der Watch-Seite.
pub async fn related(http: &reqwest::Client, video_id: &str) -> Result<Vec<TrackInfo>, String> {
    let v = post(http, "next", json!({ "videoId": video_id, "playlistId": format!("RD{video_id}") })).await?;
    let mut out = Vec::new();
    if let Some(items) = v.pointer("/contents/twoColumnWatchNextResults/playlist/playlist/contents").and_then(Value::as_array) {
        for it in items {
            if let Some(t) = it.get("playlistPanelVideoRenderer").and_then(from_panel_renderer) {
                out.push(t);
            }
        }
    }
    if out.len() < 3 {
        collect(&v, "lockupViewModel", &mut |r| {
            if let Some(t) = from_lockup(r) {
                out.push(t);
            }
        });
        collect(&v, "compactVideoRenderer", &mut |r| {
            if let Some(t) = from_video_renderer(r) {
                out.push(t);
            }
        });
    }
    out.retain(|t| t.youtube_id.as_deref() != Some(video_id));
    if out.is_empty() {
        return Err("InnerTube: keine ähnlichen Videos".into());
    }
    Ok(out)
}

/// Sucht rekursiv alle Objekte unter dem Schlüssel `key`.
fn collect(v: &Value, key: &str, f: &mut dyn FnMut(&Value)) {
    match v {
        Value::Object(m) => {
            for (k, val) in m {
                if k == key {
                    f(val);
                } else {
                    collect(val, key, f);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| collect(x, key, f)),
        _ => {}
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    let v = v?;
    v.get("simpleText")
        .and_then(Value::as_str)
        .map(String::from)
        .or_else(|| {
            v.get("runs").and_then(Value::as_array).map(|r| r.iter().filter_map(|x| x.get("text").and_then(Value::as_str)).collect())
        })
        .or_else(|| v.get("content").and_then(Value::as_str).map(String::from))
        .filter(|s: &String| !s.is_empty())
}

/// "4:02" / "1:02:03" → ms
pub fn parse_length(s: &str) -> Option<u64> {
    let mut total = 0u64;
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    for p in parts {
        total = total * 60 + p.trim().parse::<u64>().ok()?;
    }
    Some(total * 1000)
}

fn track(id: &str, title: String, author: Option<String>, duration_ms: Option<u64>) -> Option<TrackInfo> {
    if id.len() != 11 {
        return None;
    }
    Some(TrackInfo {
        title,
        url: format!("https://www.youtube.com/watch?v={id}"),
        duration_ms,
        author,
        thumbnail: Some(format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")),
        source: Source::Ytdl,
        youtube_id: Some(id.to_string()),
    })
}

fn from_video_renderer(r: &Value) -> Option<TrackInfo> {
    let id = r.get("videoId")?.as_str()?;
    let title = text(r.get("title"))?;
    let author = text(r.get("ownerText")).or_else(|| text(r.get("longBylineText"))).or_else(|| text(r.get("shortBylineText")));
    let duration = text(r.get("lengthText")).and_then(|l| parse_length(&l));
    track(id, title, author, duration)
}

fn from_panel_renderer(r: &Value) -> Option<TrackInfo> {
    let id = r.get("videoId")?.as_str()?;
    let title = text(r.get("title"))?;
    let author = text(r.get("shortBylineText")).or_else(|| text(r.get("longBylineText")));
    let duration = text(r.get("lengthText")).and_then(|l| parse_length(&l));
    track(id, title, author, duration)
}

/// Neues Layout ("lockupViewModel") – nur Videos.
fn from_lockup(r: &Value) -> Option<TrackInfo> {
    if r.get("contentType").and_then(Value::as_str) != Some("LOCKUP_CONTENT_TYPE_VIDEO") {
        return None;
    }
    let id = r.get("contentId")?.as_str()?;
    let meta = r.pointer("/metadata/lockupMetadataViewModel")?;
    let title = meta.pointer("/title/content").and_then(Value::as_str)?.to_string();
    let author = meta
        .pointer("/metadata/contentMetadataViewModel/metadataRows/0/metadataParts/0/text/content")
        .and_then(Value::as_str)
        .map(String::from);
    let mut duration = None;
    collect(r, "thumbnailBadgeViewModel", &mut |b| {
        if duration.is_none() {
            duration = b.get("text").and_then(Value::as_str).and_then(parse_length);
        }
    });
    track(id, title, author, duration)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        assert_eq!(parse_length("4:02"), Some(242_000));
        assert_eq!(parse_length("1:02:03"), Some(3_723_000));
        assert_eq!(parse_length("LIVE"), None);
    }
}
