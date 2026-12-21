//! Playlists als .txt-Dateien im Playlists-Ordner (wie im Original).
//! Eine Zeile = URL oder Suchbegriff, `#shuffle` / `//shuffle` mischt, `#`/`//` = Kommentar.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use rand::seq::SliceRandom;

pub struct Playlist {
    pub name: String,
    pub items: Vec<String>,
    pub shuffle: bool,
}

/// Nur sichere Dateinamen zulassen (kein Pfad-Traversal).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.contains(['/', '\\', '\0'])
        && !name.starts_with('.')
}

fn file(dir: &Path, name: &str) -> Result<PathBuf> {
    if !valid_name(name) {
        bail!("Ungültiger Playlist-Name");
    }
    Ok(dir.join(format!("{name}.txt")))
}

pub fn names(dir: &Path) -> Vec<String> {
    if !dir.exists() {
        let _ = std::fs::create_dir_all(dir);
        return Vec::new();
    }
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    n.strip_suffix(".txt").map(|s| s.to_string())
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|s| s.to_lowercase());
    out
}

pub fn get(dir: &Path, name: &str) -> Option<Playlist> {
    if !names(dir).iter().any(|n| n == name) {
        return None;
    }
    let text = std::fs::read_to_string(file(dir, name).ok()?).ok()?;
    let mut shuffle = false;
    let mut items = Vec::new();
    for line in text.lines() {
        let s = line.trim();
        if s.is_empty() {
            continue;
        }
        if s.starts_with('#') || s.starts_with("//") {
            let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
            if compact.eq_ignore_ascii_case("#shuffle") || compact.eq_ignore_ascii_case("//shuffle") {
                shuffle = true;
            }
        } else {
            items.push(s.to_string());
        }
    }
    if shuffle {
        items.shuffle(&mut rand::thread_rng());
    }
    Some(Playlist { name: name.to_string(), items, shuffle })
}

pub fn read_raw(dir: &Path, name: &str) -> Result<String> {
    Ok(std::fs::read_to_string(file(dir, name)?)?)
}

pub fn create(dir: &Path, name: &str) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let f = file(dir, name)?;
    if f.exists() {
        bail!("existiert bereits");
    }
    std::fs::write(f, "")?;
    Ok(())
}

pub fn delete(dir: &Path, name: &str) -> Result<()> {
    std::fs::remove_file(file(dir, name)?)?;
    Ok(())
}

pub fn write(dir: &Path, name: &str, text: &str) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(file(dir, name)?, text.trim())?;
    Ok(())
}
