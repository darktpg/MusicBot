//! Update per ZIP-Upload im Dashboard und Neustart.
//!
//! Erwartet eine Release-ZIP von `package.sh` (Ordner `MusicBot/` mit `musicbot-x86_64`,
//! `musicbot-aarch64`, `install.sh`, `source/` …). Config, Token, Playlists, Settings und `bin/`
//! (yt-dlp, deno) bleiben unangetastet.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Dateien/Ordner aus der Release-ZIP, die beim Update übernommen werden.
const COPY: &[&str] = &["install.sh", "uninstall.sh", "README.md", "CHANGELOG.md", "musicbot-x86_64", "musicbot-aarch64"];

pub struct UpdateResult {
    pub old_version: String,
    pub new_version: String,
}

/// Entpackt und installiert eine Release-ZIP. Startet NICHT neu.
pub fn apply_zip(base: &Path, data: &[u8]) -> Result<UpdateResult, String> {
    if std::env::consts::OS != "linux" {
        return Err("Updates per ZIP gehen nur auf dem Linux-Server.".into());
    }
    let arch = std::env::consts::ARCH; // "x86_64" | "aarch64"
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| format!("Keine gültige ZIP-Datei: {e}"))?;

    let staging = base.join(".update");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
        // enclosed_name verhindert Pfade wie ../../etc/passwd
        let Some(rel) = file.enclosed_name() else { continue };
        let out = staging.join(rel);
        if file.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut buf = Vec::new();
        file.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        std::fs::write(&out, buf).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if let Some(mode) = file.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode & 0o777));
        }
    }

    let root = find_root(&staging).ok_or("In der ZIP fehlt install.sh – ist das eine MusicBot-Release-ZIP?")?;
    let new_bin = root.join(format!("musicbot-{arch}"));
    if !new_bin.exists() {
        return Err(format!("Die ZIP enthält kein Programm für diese Architektur ({arch})."));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&new_bin, std::fs::Permissions::from_mode(0o755));
    }
    // Neues Programm muss hier lauffähig sein
    let out = Command::new(&new_bin).arg("version").output().map_err(|e| format!("Neues Programm startet nicht: {e}"))?;
    if !out.status.success() {
        return Err("Neues Programm startet nicht (version-Check fehlgeschlagen).".into());
    }
    let new_version = String::from_utf8_lossy(&out.stdout).trim().to_string();

    // Dateien übernehmen
    for name in COPY {
        let src = root.join(name);
        if src.exists() {
            std::fs::copy(&src, base.join(name)).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    let src_dir = root.join("source");
    if src_dir.is_dir() {
        let dst = base.join("source");
        let _ = std::fs::remove_dir_all(&dst);
        copy_dir(&src_dir, &dst).map_err(|e| format!("source/: {e}"))?;
    }
    // Laufendes Programm ersetzen (unter Linux darf eine laufende Datei per rename ersetzt werden)
    let exe = exe_path().ok_or("Programmpfad unbekannt")?;
    let tmp = exe.with_extension("new");
    std::fs::copy(&new_bin, &tmp).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::rename(&tmp, &exe).map_err(|e| format!("Programm konnte nicht ersetzt werden: {e}"))?;
    let _ = std::fs::remove_dir_all(&staging);
    tracing::info!("Update installiert: {} → {}", version_string(), new_version);
    Ok(UpdateResult { old_version: version_string(), new_version })
}

fn find_root(staging: &Path) -> Option<PathBuf> {
    if staging.join("install.sh").exists() {
        return Some(staging.to_path_buf());
    }
    std::fs::read_dir(staging)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.is_dir() && p.join("install.sh").exists())
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

pub fn version_string() -> String {
    format!("MusicBot {}", env!("CARGO_PKG_VERSION"))
}

/// Startet den Bot neu, indem sich der Prozess durch das (ggf. neue) Programm ersetzt.
/// Funktioniert mit und ohne systemd (gleiche PID, gleiche Argumente/Umgebung).
pub fn restart_self() -> ! {
    tracing::info!("Neustart…");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        if let Some(exe) = exe_path() {
            let err = Command::new(exe).args(std::env::args().skip(1)).exec();
            tracing::error!("Neustart per exec fehlgeschlagen: {err}");
        }
    }
    // Fallback: beenden – systemd (Restart=on-failure) startet neu
    std::process::exit(75);
}

static EXE: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();

/// Programmpfad, beim Start gemerkt: nach einem Update zeigt `current_exe` unter Linux auf
/// „… (deleted)“, der gespeicherte Pfad dagegen auf die neue Datei.
pub fn exe_path() -> Option<std::path::PathBuf> {
    EXE.get_or_init(|| std::env::current_exe().ok().map(|p| {
        let s = p.to_string_lossy();
        std::path::PathBuf::from(s.strip_suffix(" (deleted)").unwrap_or(&s).to_string())
    }))
    .clone()
}
