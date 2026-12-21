//! Server-spezifische Einstellungen (`serversettings.json`).
//! Format kompatibel zum Original, d.h. eine alte serversettings.json kann übernommen werden.

use std::collections::HashMap;
use std::path::PathBuf;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::queue::{QueueType, RepeatMode};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuildSettings {
    #[serde(default, with = "id_str", skip_serializing_if = "is_zero")]
    pub text_channel_id: u64,
    #[serde(default, with = "id_str", skip_serializing_if = "is_zero")]
    pub voice_channel_id: u64,
    #[serde(default, with = "id_str", skip_serializing_if = "is_zero")]
    pub dj_role_id: u64,
    #[serde(default = "default_volume")]
    pub volume: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_playlist: Option<String>,
    #[serde(default, deserialize_with = "repeat_compat")]
    pub repeat_mode: RepeatMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// -1 = globale Einstellung verwenden
    #[serde(default = "default_skip")]
    pub skip_ratio: f64,
    #[serde(default)]
    pub queue_type: QueueType,
    /// Ähnliche Songs automatisch abspielen, wenn die Queue leer ist
    #[serde(default)]
    pub autoplay: bool,
}

fn default_volume() -> u32 {
    100
}
fn default_skip() -> f64 {
    -1.0
}
fn is_zero(v: &u64) -> bool {
    *v == 0
}

impl Default for GuildSettings {
    fn default() -> Self {
        Self {
            text_channel_id: 0,
            voice_channel_id: 0,
            dj_role_id: 0,
            volume: 100,
            default_playlist: None,
            repeat_mode: RepeatMode::Off,
            prefix: None,
            skip_ratio: -1.0,
            queue_type: QueueType::Fair,
            autoplay: false,
        }
    }
}

/// Ältere Original-Versionen speicherten `repeat` als bool.
fn repeat_compat<'de, D: serde::Deserializer<'de>>(d: D) -> Result<RepeatMode, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v {
        serde_json::Value::Bool(true) => RepeatMode::All,
        serde_json::Value::String(s) => match s.to_uppercase().as_str() {
            "ALL" => RepeatMode::All,
            "SINGLE" => RepeatMode::Single,
            _ => RepeatMode::Off,
        },
        _ => RepeatMode::Off,
    })
}

mod id_str {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &u64, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&v.to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        Ok(match v {
            serde_json::Value::String(s) => s.parse().unwrap_or(0),
            serde_json::Value::Number(n) => n.as_u64().unwrap_or(0),
            _ => 0,
        })
    }
}

pub struct SettingsManager {
    path: PathBuf,
    map: RwLock<HashMap<u64, GuildSettings>>,
}

impl SettingsManager {
    pub fn load(path: PathBuf) -> Self {
        let map = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<HashMap<String, GuildSettings>>(&t).ok())
            .map(|m| m.into_iter().filter_map(|(k, v)| k.parse().ok().map(|k| (k, v))).collect())
            .unwrap_or_default();
        Self { path, map: RwLock::new(map) }
    }

    pub fn get(&self, guild: u64) -> GuildSettings {
        self.map.read().get(&guild).cloned().unwrap_or_default()
    }

    pub fn all(&self) -> HashMap<u64, GuildSettings> {
        self.map.read().clone()
    }

    /// Ändert die Settings eines Servers und speichert sofort.
    pub fn update<F: FnOnce(&mut GuildSettings)>(&self, guild: u64, f: F) -> GuildSettings {
        let result = {
            let mut map = self.map.write();
            let entry = map.entry(guild).or_default();
            f(entry);
            entry.clone()
        };
        self.save();
        result
    }

    fn save(&self) {
        let map: HashMap<String, GuildSettings> =
            self.map.read().iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        match serde_json::to_string_pretty(&map) {
            Ok(text) => {
                let tmp = self.path.with_extension("json.tmp");
                if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &self.path)) {
                    tracing::warn!("Konnte serversettings.json nicht speichern: {e}");
                }
            }
            Err(e) => tracing::warn!("Konnte Settings nicht serialisieren: {e}"),
        }
    }
}
