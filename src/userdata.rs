//! Persönliche Playlists pro Nutzer (`userplaylists.json`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use parking_lot::RwLock;

use crate::queue::TrackInfo;

pub const MAX_PLAYLISTS: usize = 25;
pub const MAX_TRACKS: usize = 500;

/// user_id → (Playlist-Name → Tracks)
type Store = BTreeMap<String, BTreeMap<String, Vec<TrackInfo>>>;

pub struct UserPlaylists {
    path: PathBuf,
    data: RwLock<Store>,
}


impl UserPlaylists {
    pub fn load(path: PathBuf) -> Self {
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Store>(&t).ok())
            .unwrap_or_default();
        Self { path, data: RwLock::new(data) }
    }

    fn save(&self) {
        let text = match serde_json::to_string_pretty(&*self.data.read()) {
            Ok(t) => t,
            Err(e) => return tracing::warn!("userplaylists.json: {e}"),
        };
        let tmp = self.path.with_extension("json.tmp");
        if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &self.path)) {
            tracing::warn!("userplaylists.json speichern: {e}");
        }
    }

    pub fn names(&self, user: u64) -> Vec<(String, usize)> {
        self.data
            .read()
            .get(&user.to_string())
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.len())).collect())
            .unwrap_or_default()
    }

    pub fn get(&self, user: u64, name: &str) -> Option<Vec<TrackInfo>> {
        self.data.read().get(&user.to_string()).and_then(|m| find(m, name).map(|(_, v)| v.clone()))
    }

    pub fn create(&self, user: u64, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 50 {
            return Err("Der Name muss 1–50 Zeichen lang sein.".into());
        }
        {
            let mut d = self.data.write();
            let m = d.entry(user.to_string()).or_default();
            if find(m, name).is_some() {
                return Err(format!("Du hast schon eine Playlist `{name}`."));
            }
            if m.len() >= MAX_PLAYLISTS {
                return Err(format!("Maximal {MAX_PLAYLISTS} Playlists pro Nutzer."));
            }
            m.insert(name.to_string(), Vec::new());
        }
        self.save();
        Ok(())
    }

    pub fn delete(&self, user: u64, name: &str) -> Result<String, String> {
        let real = {
            let mut d = self.data.write();
            let m = d.get_mut(&user.to_string()).ok_or("Du hast keine Playlists.")?;
            let real = find(m, name).map(|(k, _)| k.clone()).ok_or(format!("Playlist `{name}` nicht gefunden."))?;
            m.remove(&real);
            real
        };
        self.save();
        Ok(real)
    }

    /// Fügt Tracks hinzu, gibt neue Länge zurück.
    pub fn add(&self, user: u64, name: &str, tracks: Vec<TrackInfo>) -> Result<usize, String> {
        let len = {
            let mut d = self.data.write();
            let m = d.get_mut(&user.to_string()).ok_or("Du hast keine Playlists – erst `/playlist action:create`.")?;
            let real = find(m, name).map(|(k, _)| k.clone()).ok_or(format!("Playlist `{name}` nicht gefunden."))?;
            let list = m.get_mut(&real).unwrap();
            for t in tracks {
                if list.len() >= MAX_TRACKS {
                    break;
                }
                list.push(t);
            }
            list.len()
        };
        self.save();
        Ok(len)
    }

    pub fn remove(&self, user: u64, name: &str, index: usize) -> Result<TrackInfo, String> {
        let t = {
            let mut d = self.data.write();
            let m = d.get_mut(&user.to_string()).ok_or("Du hast keine Playlists.")?;
            let real = find(m, name).map(|(k, _)| k.clone()).ok_or(format!("Playlist `{name}` nicht gefunden."))?;
            let list = m.get_mut(&real).unwrap();
            if index >= list.len() {
                return Err(format!("Position muss zwischen 1 und {} liegen.", list.len()));
            }
            list.remove(index)
        };
        self.save();
        Ok(t)
    }

    /// Alle Nutzer mit Playlists (für das Dashboard).
    pub fn all(&self) -> Store {
        self.data.read().clone()
    }
}

fn find<'a>(m: &'a BTreeMap<String, Vec<TrackInfo>>, name: &str) -> Option<(&'a String, &'a Vec<TrackInfo>)> {
    m.iter().find(|(k, _)| k.eq_ignore_ascii_case(name.trim()))
}
