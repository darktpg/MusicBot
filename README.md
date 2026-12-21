# MusicBot 🎶

Discord-Musikbot in Rust – Neuschreibung von [JMusicBot](https://github.com/jagrosh/MusicBot), dessen
YouTube-Wiedergabe nicht mehr funktioniert.

- **Player-Panel** in Discord: eine live aktualisierte Nachricht mit allen Steuer-Buttons
- Gruppierte Slash-Commands (`/play`, `/search`, `/queue …`, `/player …`, `/playlist …`, `/settings`),
  YouTube-Vorschläge in der Autovervollständigung, Rechtsklick „▶ Abspielen“ / „➕ In die Queue“
- Autoplay ähnlicher Songs, Verlauf, persönliche Playlists, ⭐ Songs per DM speichern
- YouTube, SoundCloud, Livestreams & mehr über **yt-dlp + ffmpeg** (aktualisiert sich selbst)
- Discord-Voice mit DAVE-Verschlüsselung (songbird)
- Web-Dashboard im lokalen Netzwerk (shadcn/ui): Live-Player, Drag-and-Drop-Queue, Suche mit Vorschau,
  Einstellungen, Playlists, Cookies, Logs, Update per ZIP – auch fürs Handy
- Linux-Installer mit systemd-Dienst

## Installation

Neueste ZIP unter [Releases](../../releases) herunterladen, auf den Server laden und:

```bash
unzip MusicBot-vX.Y.Z.zip && cd MusicBot && sudo ./install.sh
```

Details: [packaging/README.md](packaging/README.md).

## Entwicklung

- Bot: `cargo build` / `cargo test`, Start mit `MUSICBOT_HOME=<ordner>`;
  `MUSICBOT_DEV_GUILD=<server-id>` registriert die Befehle nur auf einem Testserver.
- Dashboard: `web/` (Vite + React + shadcn/ui). `cd web && npm install && npm run dev` (leitet `/api` an
  `127.0.0.1:8099` weiter). `npm run build` schreibt eine einzelne `static/index.html`, die in die Binary
  eingebettet wird.
- Release: `./package.sh` → `releases/MusicBot-vX.Y.Z.zip`.

## Entwicklung

```bash
cargo test                      # Unit-Tests
cargo run -- selftest           # YouTube-Pfad ohne Discord testen
./package.sh                    # Release-ZIP bauen (braucht zig + cargo-zigbuild)
```

