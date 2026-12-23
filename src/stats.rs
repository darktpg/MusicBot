//! Nutzungsstatistik (`stats.json`): Wer war wie lange mit dem Bot in welchem Sprachkanal, wie lange lief
//! Musik, welche Songs, wer hat was gewünscht. Gezählt wird alle `TICK` Sekunden (Hintergrund-Task),
//! gespeichert jede Minute. Tage in Serverzeit (`YYYY-MM-DD`).
//!
//! "anwesend" = Nutzer war mit dem Bot im selben Sprachkanal; "zugehört" = dabei lief Musik und der
//! Nutzer war nicht taub geschaltet.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{Datelike, Duration as ChronoDuration, Local, NaiveDate, Timelike};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::queue::QueuedTrack;

pub const TICK: u64 = 10;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StatsData {
    /// Unix-Zeit des ersten Eintrags
    pub since: i64,
    pub guilds: HashMap<String, GuildStats>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GuildStats {
    pub name: String,
    pub users: HashMap<String, UserStats>,
    pub channels: HashMap<String, ChannelStats>,
    pub tracks: HashMap<String, TrackStat>,
    pub days: BTreeMap<String, DayStat>,
    /// Musikzeit (s) nach Stunde 0–23
    pub hours: Vec<u64>,
    /// Musikzeit (s) nach Wochentag Mo–So
    pub weekdays: Vec<u64>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UserStats {
    pub name: String,
    pub avatar: Option<String>,
    /// Datum → Tageswerte
    pub days: BTreeMap<String, UserDay>,
}

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct UserDay {
    /// Kanal-ID → [anwesend s, zugehört s]
    pub channels: HashMap<String, [u64; 2]>,
    /// gewünschte Songs
    pub requested: u64,
    /// Musikzeit (s) der selbst gewünschten Songs
    pub requested_secs: u64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelStats {
    pub name: String,
    /// Datum → [verbunden s, Musik s, Hörer-Sekunden]
    pub days: BTreeMap<String, [u64; 3]>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackStat {
    pub title: String,
    pub author: Option<String>,
    pub youtube_id: Option<String>,
    /// Datum → Anzahl Starts
    pub days: BTreeMap<String, u64>,
    pub secs: u64,
    pub last: i64,
}

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct DayStat {
    pub connected_secs: u64,
    pub playing_secs: u64,
    /// Summe über alle Zuhörer (2 Leute × 1 h = 2 h)
    pub listener_secs: u64,
    pub songs: u64,
    pub peak_listeners: u64,
}

/// Momentaufnahme eines Servers für einen Tick.
pub struct Sample {
    pub gid: u64,
    pub guild_name: String,
    pub channel: u64,
    pub channel_name: String,
    pub playing: bool,
    /// (id, Name, Avatar, hört zu = nicht taub)
    pub members: Vec<(u64, String, Option<String>, bool)>,
    /// Aktueller Track (für Spielzeit pro Song und "gewünschte Musikzeit")
    pub track: Option<(String, u64)>,
}

pub struct Stats {
    path: PathBuf,
    data: Mutex<StatsData>,
    dirty: AtomicBool,
}

fn today() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

impl Stats {
    pub fn load(path: PathBuf) -> Self {
        let data: StatsData = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Self { path, data: Mutex::new(data), dirty: AtomicBool::new(false) }
    }

    pub fn save(&self) {
        if !self.dirty.swap(false, Ordering::Relaxed) {
            return;
        }
        let text = match serde_json::to_string(&*self.data.lock()) {
            Ok(t) => t,
            Err(e) => return tracing::warn!("Statistik nicht serialisierbar: {e}"),
        };
        let tmp = self.path.with_extension("json.tmp");
        if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &self.path)) {
            tracing::warn!("Statistik konnte nicht gespeichert werden: {e}");
            self.dirty.store(true, Ordering::Relaxed);
        }
    }

    fn guild(d: &mut StatsData, gid: u64) -> &mut GuildStats {
        if d.since == 0 {
            d.since = Local::now().timestamp();
        }
        let g = d.guilds.entry(gid.to_string()).or_default();
        if g.hours.len() != 24 {
            g.hours.resize(24, 0);
        }
        if g.weekdays.len() != 7 {
            g.weekdays.resize(7, 0);
        }
        g
    }

    /// Ein Tick (TICK Sekunden) für einen Server, in dem der Bot verbunden ist.
    pub fn record(&self, s: &Sample) {
        let day = today();
        let now = Local::now();
        let mut d = self.data.lock();
        let g = Self::guild(&mut d, s.gid);
        g.name = s.guild_name.clone();
        let listening = s.members.iter().filter(|m| m.3).count() as u64;
        let ch = g.channels.entry(s.channel.to_string()).or_default();
        ch.name = s.channel_name.clone();
        let cd = ch.days.entry(day.clone()).or_default();
        cd[0] += TICK;
        let dd = g.days.entry(day.clone()).or_default();
        dd.connected_secs += TICK;
        if s.playing {
            cd[1] += TICK;
            cd[2] += TICK * listening;
            dd.playing_secs += TICK;
            dd.listener_secs += TICK * listening;
            dd.peak_listeners = dd.peak_listeners.max(listening);
            g.hours[now.hour() as usize] += TICK;
            g.weekdays[now.weekday().num_days_from_monday() as usize] += TICK;
            if let Some((url, requester)) = &s.track {
                if let Some(t) = g.tracks.get_mut(url) {
                    t.secs += TICK;
                }
                if *requester != 0 {
                    let u = g.users.entry(requester.to_string()).or_default();
                    u.days.entry(day.clone()).or_default().requested_secs += TICK;
                }
            }
        }
        for (id, name, avatar, listens) in &s.members {
            let u = g.users.entry(id.to_string()).or_default();
            u.name = name.clone();
            if avatar.is_some() {
                u.avatar = avatar.clone();
            }
            let e = u.days.entry(day.clone()).or_default().channels.entry(s.channel.to_string()).or_default();
            e[0] += TICK;
            if s.playing && *listens {
                e[1] += TICK;
            }
        }
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// Ein Song wurde gestartet.
    pub fn track_started(&self, gid: u64, t: &QueuedTrack) {
        let day = today();
        let mut d = self.data.lock();
        let g = Self::guild(&mut d, gid);
        let ts = g.tracks.entry(t.info.url.clone()).or_default();
        ts.title = t.info.title.clone();
        ts.author = t.info.author.clone();
        ts.youtube_id = t.info.youtube_id.clone();
        *ts.days.entry(day.clone()).or_default() += 1;
        ts.last = Local::now().timestamp();
        g.days.entry(day.clone()).or_default().songs += 1;
        if t.requester.id != 0 {
            let u = g.users.entry(t.requester.id.to_string()).or_default();
            if u.name.is_empty() {
                u.name = t.requester.name.clone();
            }
            if u.avatar.is_none() {
                u.avatar = t.requester.avatar.clone();
            }
            u.days.entry(day).or_default().requested += 1;
        }
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// Auswertung für das Dashboard. `guild` = None → alle Server; `days` = None → gesamter Zeitraum.
    pub fn report(&self, guild: Option<u64>, days: Option<u32>) -> Value {
        let d = self.data.lock();
        let today = Local::now().date_naive();
        let first_day = days.map(|n| today - ChronoDuration::days(n.max(1) as i64 - 1));
        let in_range = |k: &str| match first_day {
            None => true,
            Some(f) => NaiveDate::parse_from_str(k, "%Y-%m-%d").map(|x| x >= f).unwrap_or(false),
        };
        let gs: Vec<(&String, &GuildStats)> = d.guilds.iter().filter(|(id, _)| guild.map(|g| g.to_string() == **id).unwrap_or(true)).collect();

        // Tageswerte (lückenlos für den Zeitraum)
        let mut daily: BTreeMap<String, DayStat> = BTreeMap::new();
        let mut hours = vec![0u64; 24];
        let mut weekdays = vec![0u64; 7];
        let mut users: HashMap<String, (String, Option<String>, u64, u64, u64, u64, HashMap<String, [u64; 2]>, HashSet<String>)> = HashMap::new();
        let mut channels: HashMap<String, (String, String, [u64; 3])> = HashMap::new();
        let mut tracks: HashMap<String, (String, Option<String>, Option<String>, u64, u64)> = HashMap::new();
        let mut channel_names: HashMap<String, String> = HashMap::new();
        for (_, g) in &gs {
            for (k, v) in &g.days {
                if in_range(k) {
                    let e = daily.entry(k.clone()).or_default();
                    e.connected_secs += v.connected_secs;
                    e.playing_secs += v.playing_secs;
                    e.listener_secs += v.listener_secs;
                    e.songs += v.songs;
                    e.peak_listeners = e.peak_listeners.max(v.peak_listeners);
                }
            }
            // Stunden/Wochentage gibt es nur gesamt (kein Tagesbezug gespeichert)
            for (i, h) in g.hours.iter().enumerate().take(24) {
                hours[i] += h;
            }
            for (i, w) in g.weekdays.iter().enumerate().take(7) {
                weekdays[i] += w;
            }
            for (cid, c) in &g.channels {
                channel_names.insert(cid.clone(), c.name.clone());
                let e = channels.entry(cid.clone()).or_insert_with(|| (c.name.clone(), g.name.clone(), [0; 3]));
                for (k, v) in &c.days {
                    if in_range(k) {
                        for (acc, x) in e.2.iter_mut().zip(v) {
                            *acc += x;
                        }
                    }
                }
            }
            for (uid, u) in &g.users {
                let e = users.entry(uid.clone()).or_insert_with(|| (u.name.clone(), u.avatar.clone(), 0, 0, 0, 0, HashMap::new(), HashSet::new()));
                if e.1.is_none() {
                    e.1 = u.avatar.clone();
                }
                for (k, day) in &u.days {
                    if !in_range(k) {
                        continue;
                    }
                    e.4 += day.requested;
                    e.5 += day.requested_secs;
                    let mut active = false;
                    for (cid, v) in &day.channels {
                        e.2 += v[0];
                        e.3 += v[1];
                        let c = e.6.entry(cid.clone()).or_default();
                        c[0] += v[0];
                        c[1] += v[1];
                        active |= v[0] > 0;
                    }
                    if active {
                        e.7.insert(k.clone());
                    }
                }
            }
            for (url, t) in &g.tracks {
                let plays: u64 = t.days.iter().filter(|(k, _)| in_range(k)).map(|(_, v)| v).sum();
                if plays == 0 {
                    continue;
                }
                let e = tracks.entry(url.clone()).or_insert_with(|| (t.title.clone(), t.author.clone(), t.youtube_id.clone(), 0, 0));
                e.3 += plays;
                e.4 += t.secs;
            }
        }
        // Lücken auffüllen
        let start = first_day.or_else(|| daily.keys().next().and_then(|k| NaiveDate::parse_from_str(k, "%Y-%m-%d").ok()));
        if let Some(mut day) = start {
            let limit = if days.is_none() { 400 } else { 366 };
            let mut n = 0;
            while day <= today && n < limit {
                daily.entry(day.format("%Y-%m-%d").to_string()).or_default();
                day += ChronoDuration::days(1);
                n += 1;
            }
        }
        let daily_json: Vec<Value> = daily
            .iter()
            .map(|(k, v)| json!({"date": k, "connected": v.connected_secs, "playing": v.playing_secs, "listener": v.listener_secs, "songs": v.songs, "peak": v.peak_listeners}))
            .collect();
        let mut users_json: Vec<Value> = users
            .into_iter()
            .filter(|(_, u)| u.2 > 0 || u.4 > 0)
            .map(|(id, (name, avatar, present, listen, req, req_secs, chans, active_days))| {
                let mut ch: Vec<Value> = chans
                    .into_iter()
                    .map(|(cid, v)| json!({"id": cid, "name": channel_names.get(&cid).cloned().unwrap_or_default(), "present": v[0], "listen": v[1]}))
                    .collect();
                ch.sort_by_key(|c| std::cmp::Reverse(c["present"].as_u64().unwrap_or(0)));
                json!({"id": id, "name": name, "avatar": avatar, "present": present, "listen": listen, "requested": req, "requested_secs": req_secs, "active_days": active_days.len(), "channels": ch})
            })
            .collect();
        users_json.sort_by_key(|u| std::cmp::Reverse(u["present"].as_u64().unwrap_or(0)));
        let mut channels_json: Vec<Value> = channels
            .into_iter()
            .filter(|(_, c)| c.2[0] > 0)
            .map(|(id, (name, guild, v))| json!({"id": id, "name": name, "guild": guild, "connected": v[0], "playing": v[1], "listener": v[2]}))
            .collect();
        channels_json.sort_by_key(|c| std::cmp::Reverse(c["connected"].as_u64().unwrap_or(0)));
        let mut tracks_json: Vec<Value> = tracks
            .into_iter()
            .map(|(url, (title, author, yid, plays, secs))| json!({"url": url, "title": title, "author": author, "youtube_id": yid, "plays": plays, "secs": secs}))
            .collect();
        tracks_json.sort_by_key(|t| std::cmp::Reverse((t["plays"].as_u64().unwrap_or(0), t["secs"].as_u64().unwrap_or(0))));
        let unique_tracks = tracks_json.len();
        tracks_json.truncate(50);
        let sum = |f: fn(&DayStat) -> u64| daily.values().map(f).sum::<u64>();
        json!({
            "since": d.since,
            "range_days": days,
            "totals": {
                "connected": sum(|d| d.connected_secs),
                "playing": sum(|d| d.playing_secs),
                "listener": sum(|d| d.listener_secs),
                "songs": sum(|d| d.songs),
                "peak": daily.values().map(|d| d.peak_listeners).max().unwrap_or(0),
                "users": users_json.len(),
                "unique_tracks": unique_tracks,
            },
            "daily": daily_json,
            "hours": hours,
            "weekdays": weekdays,
            "users": users_json,
            "channels": channels_json,
            "tracks": tracks_json,
            "guilds": d.guilds.iter().map(|(id, g)| json!({"id": id, "name": g.name})).collect::<Vec<_>>(),
        })
    }

    pub fn reset(&self, guild: Option<u64>) {
        let mut d = self.data.lock();
        match guild {
            Some(g) => {
                d.guilds.remove(&g.to_string());
            }
            None => *d = StatsData::default(),
        }
        self.dirty.store(true, Ordering::Relaxed);
    }
}
