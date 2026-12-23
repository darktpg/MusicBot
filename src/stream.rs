//! Gepufferter PCM-Stream zwischen ffmpeg und songbird.
//!
//! **Warum?** songbird liest Live-Inputs im Mixer-Thread, der alle 20 ms ein Opus-Paket senden muss.
//! Liest er direkt aus der ffmpeg-Pipe (nur 64 KB ≈ 0,17 s Audio), blockiert jede kleine Download-Pause
//! oder CPU-Spitze (z.B. deno beim Vorladen des nächsten Songs) den Mixer → Pakete kommen unregelmäßig →
//! Discords Jitter-Buffer streckt/staucht das Audio → hörbare Schwankungen von Tonhöhe und Tempo.
//!
//! Hier liest ein eigener Thread ffmpeg so schnell wie möglich in einen Puffer (bis 30 s Audio),
//! songbird liest nur noch aus dem Speicher. Zusätzlich kann vor dem Abspielen gewartet werden, bis
//! die ersten Daten da sind (`wait_ready`) – Fehler (403, Video weg) werden so erkannt, bevor der Track
//! in songbird landet, und der nächste Versuch startet sofort.

use std::collections::VecDeque;
use std::io::Read;
use std::process::Child;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

/// Bytes pro Sekunde: 48 kHz × 2 Kanäle × f32
pub const BYTES_PER_SEC: usize = 48_000 * 2 * 4;
/// Maximal gepuffertes Audio (danach bremst der Lese-Thread ffmpeg aus)
const MAX_BUFFER: usize = BYTES_PER_SEC * 30;

#[derive(Default)]
struct State {
    buf: VecDeque<u8>,
    /// ffmpeg hat stdout geschlossen
    eof: bool,
    /// Konsument (songbird) ist weg → Lese-Thread beenden
    closed: bool,
    /// Insgesamt empfangene Bytes
    received: u64,
}

#[derive(Default)]
pub struct Shared {
    state: Mutex<State>,
    cv: Condvar,
}

impl Shared {
    /// Blockiert, bis `min_bytes` empfangen wurden (Ok), der Stream ohne Daten endet (Err) oder die
    /// Zeit abläuft (Err). Endet der Stream mit wenig Daten (sehr kurzer Clip), zählt das als Ok.
    pub fn wait_ready(&self, min_bytes: u64, timeout: Duration) -> Result<(), &'static str> {
        let deadline = Instant::now() + timeout;
        let mut st = self.state.lock();
        loop {
            if st.received >= min_bytes || (st.eof && st.received > 0) {
                return Ok(());
            }
            if st.eof {
                return Err("Stream endete ohne Audio");
            }
            if self.cv.wait_until(&mut st, deadline).timed_out() {
                return Err("Timeout beim Starten des Streams");
            }
        }
    }

    /// Gepuffertes Audio in Millisekunden (für Debug/Dashboard).
    pub fn buffered_ms(&self) -> u64 {
        (self.state.lock().buf.len() as u64 * 1000) / BYTES_PER_SEC as u64
    }
}

/// Lesbarer PCM-Stream; beim Drop werden alle Prozesse beendet.
pub struct PcmStream {
    shared: Arc<Shared>,
    children: Vec<Child>,
}

impl PcmStream {
    /// Übernimmt die Prozesskette; stdout des **letzten** Prozesses liefert das PCM.
    pub fn new(mut children: Vec<Child>) -> std::io::Result<Self> {
        let mut stdout = children
            .last_mut()
            .and_then(|c| c.stdout.take())
            .ok_or_else(|| std::io::Error::other("kein stdout"))?;
        let shared = Arc::new(Shared::default());
        let sh = shared.clone();
        std::thread::Builder::new().name("pcm-reader".into()).spawn(move || {
            let mut chunk = vec![0u8; 64 * 1024];
            loop {
                // Gegendruck: nicht mehr als MAX_BUFFER vorhalten
                {
                    let mut st = sh.state.lock();
                    while st.buf.len() >= MAX_BUFFER && !st.closed {
                        sh.cv.wait(&mut st);
                    }
                    if st.closed {
                        return;
                    }
                }
                let n = match stdout.read(&mut chunk) {
                    Ok(0) | Err(_) => 0,
                    Ok(n) => n,
                };
                let mut st = sh.state.lock();
                if n == 0 {
                    st.eof = true;
                    sh.cv.notify_all();
                    return;
                }
                st.buf.extend(&chunk[..n]);
                st.received += n as u64;
                sh.cv.notify_all();
            }
        })?;
        Ok(Self { shared, children })
    }

    pub fn shared(&self) -> Arc<Shared> {
        self.shared.clone()
    }
}

impl Read for PcmStream {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let mut st = self.shared.state.lock();
        loop {
            if !st.buf.is_empty() {
                let n = out.len().min(st.buf.len());
                let (a, b) = st.buf.as_slices();
                if n <= a.len() {
                    out[..n].copy_from_slice(&a[..n]);
                } else {
                    out[..a.len()].copy_from_slice(a);
                    out[a.len()..n].copy_from_slice(&b[..n - a.len()]);
                }
                st.buf.drain(..n);
                self.shared.cv.notify_all();
                return Ok(n);
            }
            if st.eof {
                return Ok(0);
            }
            self.shared.cv.wait(&mut st);
        }
    }
}

impl Drop for PcmStream {
    fn drop(&mut self) {
        {
            let mut st = self.shared.state.lock();
            st.closed = true;
            st.buf = VecDeque::new();
        }
        self.shared.cv.notify_all();
        let mut children = std::mem::take(&mut self.children);
        for c in children.iter_mut() {
            let _ = c.kill();
        }
        // Zombies einsammeln, ohne den Aufrufer (evtl. Mixer-Thread) zu blockieren
        std::thread::spawn(move || {
            for mut c in children {
                let _ = c.wait();
            }
        });
    }
}
