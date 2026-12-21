//! Track-Typen und Warteschlange (Port von AbstractQueue/FairQueue/LinearQueue).

use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::util::{escape_md, format_time};

/// Woher der Track kommt – bestimmt, wie er beim Abspielen aufgelöst wird.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Source {
    /// Alles, was yt-dlp auflöst (YouTube, SoundCloud, Bandcamp, Direktlinks …)
    Ytdl,
    /// Lokale Datei auf dem Server
    File,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackInfo {
    pub title: String,
    /// Seiten-URL (z.B. youtube.com/watch?v=…) bzw. Dateipfad
    pub url: String,
    /// `None` = Livestream / unbekannt
    pub duration_ms: Option<u64>,
    pub author: Option<String>,
    pub thumbnail: Option<String>,
    pub source: Source,
    /// YouTube-Video-ID, falls bekannt (für Thumbnails)
    pub youtube_id: Option<String>,
}

impl TrackInfo {
    pub fn is_youtube(&self) -> bool {
        self.youtube_id.is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Requester {
    /// 0 = Autoplay (Standard-Playlist)
    pub id: u64,
    pub name: String,
    pub avatar: Option<String>,
}

#[derive(Debug, Clone)]
pub struct QueuedTrack {
    pub info: TrackInfo,
    pub requester: Requester,
    /// Startposition (für `?t=`-Links)
    pub start_ms: u64,
}

impl QueuedTrack {
    pub fn identifier(&self) -> u64 {
        self.requester.id
    }

    /// Zeile wie QueuedTrack.toString im Original.
    pub fn line(&self) -> String {
        let title = escape_md(&self.info.title);
        let t = if self.info.url.starts_with("http") {
            format!("[**{}**]({})", title, self.info.url)
        } else {
            format!("**{title}**")
        };
        format!("`[{}]` {} - <@{}>", format_time(self.info.duration_ms), t, self.requester.id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum QueueType {
    Linear,
    #[default]
    Fair,
}

impl QueueType {
    pub fn emoji(self) -> &'static str {
        match self {
            QueueType::Linear => "⏩",
            QueueType::Fair => "🔢",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            QueueType::Linear => "Linear",
            QueueType::Fair => "Fair",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "linear" => Some(Self::Linear),
            "fair" => Some(Self::Fair),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    Single,
}

impl RepeatMode {
    pub fn emoji(self) -> Option<&'static str> {
        match self {
            RepeatMode::Off => None,
            RepeatMode::All => Some("🔁"),
            RepeatMode::Single => Some("🔂"),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            RepeatMode::Off => "Off",
            RepeatMode::All => "All",
            RepeatMode::Single => "Single",
        }
    }
}

/// Warteschlange. Der Typ (Fair/Linear) bestimmt nur, wo `add` einfügt.
#[derive(Debug, Default)]
pub struct Queue {
    pub list: Vec<QueuedTrack>,
    pub kind: QueueType,
}

pub trait Identified {
    fn ident(&self) -> u64;
}
impl Identified for QueuedTrack {
    fn ident(&self) -> u64 {
        self.identifier()
    }
}

/// Fair-Algorithmus des Originals: hinter dem letzten Track desselben Users einreihen,
/// dann weiter, bis ein User zum zweiten Mal auftaucht. Gibt den Index zurück.
pub fn fair_index<T: Identified>(list: &[T], ident: u64) -> usize {
    let mut last = list.len() as isize - 1;
    while last > -1 {
        if list[last as usize].ident() == ident {
            break;
        }
        last -= 1;
    }
    let mut idx = (last + 1) as usize;
    let mut seen = std::collections::HashSet::new();
    while idx < list.len() {
        if !seen.insert(list[idx].ident()) {
            break;
        }
        idx += 1;
    }
    idx
}

impl Queue {
    pub fn new(kind: QueueType) -> Self {
        Self { list: Vec::new(), kind }
    }

    /// Fügt ein und gibt den 0-basierten Index zurück.
    pub fn add(&mut self, item: QueuedTrack) -> usize {
        match self.kind {
            QueueType::Linear => {
                self.list.push(item);
                self.list.len() - 1
            }
            QueueType::Fair => {
                let idx = fair_index(&self.list, item.identifier());
                self.list.insert(idx, item);
                idx
            }
        }
    }

    pub fn add_at(&mut self, index: usize, item: QueuedTrack) {
        if index >= self.list.len() {
            self.list.push(item);
        } else {
            self.list.insert(index, item);
        }
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
    pub fn pull(&mut self) -> Option<QueuedTrack> {
        if self.list.is_empty() {
            None
        } else {
            Some(self.list.remove(0))
        }
    }
    pub fn remove(&mut self, index: usize) -> QueuedTrack {
        self.list.remove(index)
    }
    pub fn remove_all(&mut self, ident: u64) -> usize {
        let before = self.list.len();
        self.list.retain(|t| t.identifier() != ident);
        before - self.list.len()
    }
    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// Mischt nur die Tracks eines Users (Positionen der anderen bleiben).
    pub fn shuffle(&mut self, ident: u64) -> usize {
        let idx: Vec<usize> = (0..self.list.len())
            .filter(|&i| self.list[i].identifier() == ident)
            .collect();
        let mut rng = rand::thread_rng();
        for j in 0..idx.len() {
            let first = idx[j];
            let second = idx[rng.gen_range(0..idx.len())];
            self.list.swap(first, second);
        }
        idx.len()
    }

    pub fn skip(&mut self, number: usize) {
        if number > 0 {
            self.list.drain(0..number.min(self.list.len()));
        }
    }

    pub fn move_item(&mut self, from: usize, to: usize) -> &QueuedTrack {
        let item = self.list.remove(from);
        self.list.insert(to, item);
        &self.list[to]
    }

    pub fn total_ms(&self) -> u64 {
        self.list.iter().filter_map(|t| t.info.duration_ms).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: u64) -> QueuedTrack {
        QueuedTrack {
            info: TrackInfo {
                title: format!("t{id}"),
                url: String::new(),
                duration_ms: Some(1000),
                author: None,
                thumbnail: None,
                source: Source::Ytdl,
                youtube_id: None,
            },
            requester: Requester { id, name: String::new(), avatar: None },
            start_ms: 0,
        }
    }

    #[test]
    fn different_identifier_size() {
        let mut q = Queue::new(QueueType::Fair);
        for i in 0..100 {
            q.add(t(i));
        }
        assert_eq!(q.len(), 100);
    }

    #[test]
    fn same_identifier_size() {
        let mut q = Queue::new(QueueType::Fair);
        for _ in 0..100 {
            q.add(t(0));
        }
        assert_eq!(q.len(), 100);
    }

    #[test]
    fn fair_order() {
        // A fügt 3 hinzu, dann B 2 → A B A B A
        let mut q = Queue::new(QueueType::Fair);
        for _ in 0..3 {
            q.add(t(1));
        }
        q.add(t(2));
        q.add(t(2));
        let ids: Vec<u64> = q.list.iter().map(|x| x.identifier()).collect();
        assert_eq!(ids, vec![1, 2, 1, 2, 1]);
    }

    #[test]
    fn linear_order() {
        let mut q = Queue::new(QueueType::Linear);
        q.add(t(1));
        q.add(t(1));
        q.add(t(2));
        let ids: Vec<u64> = q.list.iter().map(|x| x.identifier()).collect();
        assert_eq!(ids, vec![1, 1, 2]);
    }

    #[test]
    fn move_skip_remove() {
        let mut q = Queue::new(QueueType::Linear);
        for i in 1..=5 {
            q.add(t(i));
        }
        assert_eq!(q.move_item(0, 4).identifier(), 1);
        q.skip(2);
        assert_eq!(q.list[0].identifier(), 4);
        assert_eq!(q.remove_all(1), 1);
        assert_eq!(q.shuffle(5), 1);
    }
}
