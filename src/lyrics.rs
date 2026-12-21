//! Lyrics über lrclib.net (kostenlos, kein API-Key). Ersetzt den JLyrics-Scraper des Originals.

use serde::Deserialize;

pub struct Lyrics {
    pub title: String,
    pub artist: String,
    pub content: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    track_name: Option<String>,
    artist_name: Option<String>,
    plain_lyrics: Option<String>,
}

/// Säubert YouTube-Titel: "(Official Video)", "[4K]", "ft. X" usw. entfernen.
pub fn clean_title(title: &str) -> String {
    let re = regex::Regex::new(r"(?i)\s*[\(\[][^\)\]]*[\)\]]").unwrap();
    let mut s = re.replace_all(title, "").to_string();
    let re2 = regex::Regex::new(r"(?i)\s+(ft\.?|feat\.?|featuring)\s.*$").unwrap();
    s = re2.replace(&s, "").to_string();
    for junk in ["official video", "official audio", "lyrics", "lyric video", "hd", "4k", "| "] {
        if let Some(i) = s.to_lowercase().find(junk) {
            if i > 3 {
                s.truncate(i);
            }
        }
    }
    s.trim().trim_matches(['-', '|', ' ']).to_string()
}

/// Suchbegriff aus Titel + Kanal (Kanal nur, wenn kein "Artist - Song"-Titel).
pub fn query_from_track(title: &str, author: Option<&str>) -> String {
    let t = clean_title(title);
    if t.contains(" - ") {
        return t;
    }
    match author {
        Some(a) => {
            let a = a.trim_end_matches(" - Topic").trim_end_matches("VEVO").trim();
            format!("{a} {t}")
        }
        None => t,
    }
}

pub async fn fetch(http: &reqwest::Client, query: &str) -> Option<Lyrics> {
    let q = clean_title(query);
    let url = format!("https://lrclib.net/api/search?q={}", urlencoding::encode(&q));
    let items: Vec<Item> = http
        .get(url)
        .header("User-Agent", "MusicBot (Rust rewrite of JMusicBot)")
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let item = items.into_iter().find(|i| i.plain_lyrics.as_ref().map(|l| !l.trim().is_empty()).unwrap_or(false))?;
    Some(Lyrics {
        title: item.track_name.unwrap_or_else(|| q.clone()),
        artist: item.artist_name.unwrap_or_default(),
        content: item.plain_lyrics.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clean() {
        assert_eq!(
            clean_title("Rick Astley - Never Gonna Give You Up (Official Video) (4K Remaster)"),
            "Rick Astley - Never Gonna Give You Up"
        );
        assert_eq!(clean_title("Artist - Song ft. Other [Lyrics]"), "Artist - Song");
    }
}
