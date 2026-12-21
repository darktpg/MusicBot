//! `./musicbot selftest [eingaben…]` – prüft den YouTube-Pfad ohne Discord:
//! Laden/Suche → Stream-Auflösung → ffmpeg-Dekodierung (zählt PCM-Bytes).
//! Wird auch von install.sh nach der Installation ausgeführt.

use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use parking_lot::RwLock;

use crate::config::Config;
use crate::queue::TrackInfo;
use crate::ytdl::{LoadResult, Ytdl};

pub async fn run(base: PathBuf, inputs: Vec<String>) -> anyhow::Result<()> {
    let cfg = Config::load(&base.join("config.toml")).unwrap_or_default();
    let yt = Ytdl::new(base.clone(), Arc::new(RwLock::new(cfg)));
    println!("yt-dlp: {} ({})", yt.version().await, yt.binary().display());
    let inputs = if inputs.is_empty() {
        vec![
            "never gonna give you up".to_string(),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42".to_string(),
            "https://www.youtube.com/watch?v=jNQXAC9IVRw&list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI".to_string(),
        ]
    } else {
        inputs
    };
    let mut failed = 0;
    for input in &inputs {
        println!("\n▶ {input}");
        let t = Instant::now();
        let first: Option<TrackInfo> = match yt.load(input).await {
            Ok(LoadResult::Track(info)) => {
                println!("  Track: {} [{}] in {:?}", info.title, crate::util::format_time(info.duration_ms), t.elapsed());
                Some(info)
            }
            Ok(LoadResult::Playlist { name, tracks, selected }) => {
                println!(
                    "  Playlist {:?}: {} Tracks, ausgewählt {:?} in {:?}",
                    name.unwrap_or_default(),
                    tracks.len(),
                    selected,
                    t.elapsed()
                );
                tracks.get(selected.unwrap_or(0)).cloned()
            }
            Ok(LoadResult::NoMatches) => {
                println!("  Keine Treffer");
                None
            }
            Err(e) => {
                println!("  FEHLER: {e}");
                None
            }
        };
        let Some(info) = first else {
            failed += 1;
            continue;
        };
        let t = Instant::now();
        let start = crate::ytdl::start_time_from_url(input);
        match decode_seconds(&yt, &info, start, 5).await {
            Ok(bytes) => {
                let secs = bytes as f64 / (48000.0 * 2.0 * 4.0);
                let ok = secs >= 4.5;
                println!(
                    "  Audio: {bytes} Bytes PCM = {secs:.1}s (Start {start} ms) in {:?} {}",
                    t.elapsed(),
                    if ok { "✔" } else { "✘" }
                );
                if !ok {
                    failed += 1;
                }
            }
            Err(e) => {
                println!("  Audio FEHLER: {e}");
                failed += 1;
            }
        }
    }
    println!("\n🔎 Suche 'lofi hip hop' (5 Treffer):");
    match yt.search("ytsearch", "lofi hip hop", 5).await {
        Ok(r) => {
            for t in &r {
                println!("  - {} [{}] {}", t.title, crate::util::format_time(t.duration_ms), t.url);
            }
            if r.is_empty() {
                failed += 1;
            }
        }
        Err(e) => {
            println!("  FEHLER: {e}");
            failed += 1;
        }
    }
    if failed > 0 {
        println!("\n❌ {failed} Test(s) fehlgeschlagen");
        std::process::exit(1);
    }
    println!("\n✅ YouTube-Pfad funktioniert");
    Ok(())
}

/// Dekodiert `secs` Sekunden über dieselbe Prozesskette wie beim Abspielen.
async fn decode_seconds(yt: &Ytdl, info: &TrackInfo, start_ms: u64, secs: u64) -> Result<usize, String> {
    yt.prefetch(info).await?;
    let (mut children, log) = yt.spawn_pcm(info, start_ms, false).map_err(|e| e.to_string())?;
    let want = (secs * 48000 * 2 * 4) as usize;
    let mut stdout = children.last_mut().unwrap().stdout.take().unwrap();
    let n = tokio::task::spawn_blocking(move || {
        let mut buf = vec![0u8; 65536];
        let mut total = 0usize;
        while total < want {
            match stdout.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => total += n,
            }
        }
        total
    })
    .await
    .map_err(|e| e.to_string())?;
    for mut c in children {
        let _ = c.kill();
        let _ = c.wait();
    }
    if n == 0 {
        return Err(log.lock().join(" | "));
    }
    Ok(n.min(want))
}
