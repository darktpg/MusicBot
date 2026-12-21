# Changelog

## v1.0.0 – 2026-12-21
Erste Version der Rust-Neuschreibung von JMusicBot.

- Alle Funktionen des Originals als **Slash-Commands** (Musik, DJ, Admin, Owner), zusätzlich `/resume`.
- YouTube/SoundCloud/Livestreams über **yt-dlp + ffmpeg** (statt des kaputten Lavaplayer-YouTube-Codes),
  gecachtes Info-JSON für schnellen Start, Vorladen des nächsten Tracks, automatischer Wiederholversuch.
- YouTube-Suchvorschläge in der Autovervollständigung von `/play` und `/search`.
- Buttons statt Reaktionen (Suche, Queue-Seiten, Playlist laden, Now-Playing-Steuerung).
- Discord-Voice mit DAVE-Verschlüsselung (songbird 0.6).
- Web-Dashboard: Player-Steuerung, Server- und Bot-Einstellungen, Playlists, yt-dlp/Cookies, Logs,
  **Update per ZIP-Upload**.
- Linux-Installer (`install.sh`) mit systemd-Dienst, automatischer yt-dlp-Aktualisierung.
