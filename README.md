# MusicBot 🎶

Selbst gehosteter Discord-Musikbot in **Rust** – eine Neuschreibung von
[JMusicBot](https://github.com/jagrosh/MusicBot), dessen YouTube-Wiedergabe seit Längerem nicht mehr
funktioniert. Gleicher Funktionsumfang, moderne Bedienung, schneller Start und ein Web-Dashboard fürs
lokale Netzwerk.

[![Release](https://img.shields.io/github/v/release/darktpg/MusicBot)](../../releases/latest)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
![Rust](https://img.shields.io/badge/rust-2021-orange)
![Platform](https://img.shields.io/badge/linux-x86__64%20%7C%20arm64-lightgrey)

## Features

**In Discord**
- **Player-Panel** – eine live aktualisierte Nachricht mit aktuellem Song, Fortschritt, den nächsten
  Titeln und Buttons (⏮ ⏯ ⏭ ⏹ 🔀 🔁 🔉 🔊 📜 ⭐ 📻)
- Nur 11 Slash-Commands: `/play`, `/search`, `/skip`, `/queue`, `/player`, `/playlist`, `/history`,
  `/lyrics`, `/settings`, `/help`, `/owner` – Unterfunktionen über die Auswahl `action`
- `/play` zeigt beim Tippen direkt **YouTube-Treffer** (Titel, Kanal, Dauer) zum Auswählen, ohne Eingabe
  die zuletzt gespielten Songs
- Rechtsklick auf eine Nachricht → Apps → „▶ Abspielen“ / „➕ In die Queue“
- **Autoplay** ähnlicher Songs (YouTube-Mix) mit Vorschau „Als Nächstes“ und „Anderer Vorschlag“
- Verlauf mit „nochmal spielen“, persönliche Playlists pro Nutzer, ⭐ Song per DM speichern
- Faire Queue (abwechselnd pro Nutzer) oder linear, Voteskip, DJ-Rolle, Wiederholen, Lautstärke, Seek,
  Lyrics (lrclib.net), Server-Playlists, Auto-Playlist
- Antworten sind nur für den Aufrufer sichtbar – im Kanal steht nur das Panel
- Läuft auf beliebig vielen Servern gleichzeitig (eigener Player pro Server)

**Wiedergabe**
- YouTube, YouTube-Music, Playlists, Mixe, SoundCloud, Livestreams und alles, was
  [yt-dlp](https://github.com/yt-dlp/yt-dlp) kann – yt-dlp aktualisiert sich automatisch
- Schneller Start (~2–3 s inkl. Voice-Join), nächster Song wird vorgeladen → nahtlose Übergänge
- Gepufferter Audio-Stream gegen Tonhöhen-/Tempo-Schwankungen
- Discord-Voice mit DAVE-Ende-zu-Ende-Verschlüsselung ([songbird](https://github.com/serenity-rs/songbird))

**Web-Dashboard** (lokales Netzwerk, passwortgeschützt)
- Live-Player pro Server, Drag-and-Drop-Queue, Suche mit Vorschau, Autoplay-Steuerung
- **Statistik:** wer wie lange in welchem Sprachkanal zugehört hat, Musik pro Tag, Top-Songs,
  Tageszeiten, CSV-Export
- Einstellungen, Playlists, `cookies.txt`, yt-dlp-Update, Logs, Bot-Update per ZIP-Upload
- Vollbild auf dem Desktop, eigene Ansicht fürs Handy

## Installation (Linux)

Voraussetzung: ein Linux-Server (x86_64 oder ARM64, z. B. Raspberry Pi 4/5) mit `sudo` und systemd.

1. **Discord-Bot anlegen** im [Developer Portal](https://discord.com/developers/applications):
   *New Application* → *Bot* → *Reset Token* → Token kopieren. Privilegierte Intents werden **nicht**
   gebraucht.
2. **Neueste ZIP** unter [Releases](../../releases/latest) herunterladen, auf den Server kopieren und:

   ```bash
   unzip MusicBot-vX.Y.Z.zip && cd MusicBot && sudo ./install.sh
   ```

   Der Installer richtet ffmpeg, yt-dlp und deno ein, fragt nach dem Token, testet YouTube vom Server aus
   und startet den Bot als systemd-Dienst. Am Ende zeigt er **Dashboard-Adresse, Passwort und
   Einladungslink** an.
3. Bot über den Einladungslink auf deinen Server holen, in einen Sprachkanal gehen, `/play` eingeben.

Details, Update und Problemlösung: [packaging/README.md](packaging/README.md).

## Konfiguration

Alles Wichtige ist im Dashboard einstellbar. Die Dateien liegen im Installationsordner:

| Datei | Inhalt |
|---|---|
| `config.toml` | Bot-Einstellungen (Status, Emojis, Limits, Dashboard-Port/-Passwort, yt-dlp-Optionen) |
| `token.env` | Bot-Token (`token = …`) – **niemals teilen oder einchecken** |
| `serversettings.json` | Einstellungen pro Server – kompatibel zum Original-JMusicBot |
| `Playlists/*.txt` | Server-Playlists (ein Link oder Suchbegriff pro Zeile) |
| `userplaylists.json` | persönliche Playlists der Nutzer |
| `stats.json` | Nutzungsstatistik |
| `cookies.txt` | optional, falls YouTube die Server-IP sperrt („Sign in to confirm you're not a bot“) |

Das Dashboard läuft standardmäßig auf Port **8080** und ist nur im lokalen Netz gedacht. Wer es von außen
erreichbar machen will, sollte einen Reverse-Proxy mit HTTPS davorsetzen.

## Aus dem Quellcode bauen

Benötigt: Rust (stable), `cmake`, ffmpeg und yt-dlp im `PATH` (für die Wiedergabe), optional Node.js 20+
fürs Dashboard.

```bash
cargo build --release
mkdir -p ~/musicbot && echo "token = DEIN_TOKEN" > ~/musicbot/token.env
MUSICBOT_HOME=~/musicbot ./target/release/musicbot
```

| Befehl | Zweck |
|---|---|
| `cargo test` | Unit-Tests |
| `musicbot selftest [links/suchbegriffe]` | YouTube-Pfad ohne Discord prüfen (laden, dekodieren, suchen) |
| `MUSICBOT_DEV_GUILD=<server-id>` | Slash-Commands nur auf einem Testserver registrieren |
| `cd web && npm install && npm run dev` | Dashboard entwickeln (leitet `/api` an `127.0.0.1:8099` weiter) |
| `cd web && npm run build` | baut `static/index.html` (wird in die Binary eingebettet) |
| `./package.sh` | Release-ZIP mit Linux-Binaries bauen (braucht `zig` + `cargo-zigbuild`) |

### Aufbau

```
src/main.rs        Start, Discord-Events, Hintergrund-Tasks
src/bot.rs         Player-Logik (Queue, Seek, Retry, Prefetch/Preload, Autoplay)
src/ytdl.rs        yt-dlp + ffmpeg: Laden, Suche, Prozesskette
src/innertube.rs   schnelle YouTube-Suche / Mix-Vorschläge
src/stream.rs      gepufferter PCM-Stream → songbird
src/commands/      Slash-Commands, Buttons, Kontextmenüs
src/panel.rs       Player-Panel
src/web.rs         Dashboard-API (axum, SSE)
src/stats.rs       Nutzungsstatistik
web/               Dashboard-Quellcode (Vite, React, shadcn/ui)
packaging/         install.sh, uninstall.sh
```

**Warum yt-dlp statt Lavaplayer?** YouTube ändert laufend Signaturen und Player-Clients; Lavaplayer
musste das selbst nachbauen und ist dadurch kaputtgegangen. yt-dlp wird täglich gepflegt und vom Bot
selbst aktualisiert. Abgespielt wird über `yt-dlp | ffmpeg → PCM-Puffer → songbird (Opus, DAVE)`.

## Danksagung & Lizenz

Funktionsumfang, Befehle und Server-Settings-Format orientieren sich an
[JMusicBot](https://github.com/jagrosh/MusicBot) von **John Grosh (jagrosh)**, Apache-2.0. Einzelne
Logikteile (z. B. die faire Queue und das Zeitformat) sind aus dem Original nach Rust portiert.

Dieses Projekt steht unter der [Apache License 2.0](LICENSE) – siehe auch [NOTICE](NOTICE).
Es ist nicht mit Discord, YouTube oder dem Original-Projekt verbunden.
