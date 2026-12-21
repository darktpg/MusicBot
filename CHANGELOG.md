# Changelog

## v2.0.0 – 2026-12-21
Neues Bedienkonzept: weniger Befehle, ein Player-Panel, alles mit Buttons und Menüs.

**Neu**
- **Player-Panel**: eine live aktualisierte Nachricht pro Server (Song, Fortschritt, nächste 5 Titel) mit
  Buttons ⏮ ⏯ ⏭ ⏹ 🔀 · 🔁 🔉 🔊 📜 ⭐ · 📻 Autoplay, 🎤 Lyrics, 🕘 Verlauf. Wird neu unten gepostet, wenn andere
  Nachrichten darunter stehen; nach einem Neustart wird das alte Panel weiterverwendet.
- **Antworten nur für dich** (ephemeral) – öffentlich ist nur das Panel.
- **/search mit Auswahlmenü**, mehrere Treffer auf einmal (mit Kanal und Dauer).
- **Rechtsklick auf eine Nachricht → Apps**: „▶ Abspielen“ (DJ: sofort) und „➕ In die Queue“ – Links aus Text,
  Embeds und Audio-Anhängen, sonst wird der Text gesucht.
- **📻 Autoplay**: Ist die Queue leer, laufen ähnliche Songs (YouTube-Mix, Fallback: Suche) weiter.
- **Verlauf** (`/history`, 🕘): die letzten 50 Songs, per Menü nochmal spielen; ⏮ spielt den vorherigen Song.
- **Persönliche Playlists** pro Nutzer (`/playlist create|add|remove|show|list|delete|savequeue|play`).
- **⭐ Song speichern**: Link per DM.
- **/settings** als interaktives Menü (Kanal-/Rollen-Auswahl, Queue-Typ, Repeat, Autoplay, Skip-Quote).
- **Dashboard komplett neu** (React + shadcn/ui): Live-Updates per Server-Sent Events, Drag-and-Drop-Queue,
  Suche mit Video-Vorschau und „als Nächstes“, Verlauf mit „nochmal spielen“, Autoplay/Repeat/Zurück,
  helles/dunkles Design, Handy-Ansicht.
- `MUSICBOT_DEV_GUILD=<id>`: Befehle nur auf einem Testserver registrieren.

**Befehle alt → neu**
| v1 | v2 |
|----|----|
| `/play`, `/playnext` | `/play` (Option `next`) |
| `/play playlist`, `/playlists` | `/play playlist:` / `/playlist play`, `/playlist list` |
| `/search`, `/scsearch` | `/search` (Option `source`) |
| `/queue`, `/remove`, `/movetrack`, `/shuffle`, `/skipto`, `/forceremove` | `/queue show|remove|move|shuffle|skipto|removeuser`, neu `/queue clear` |
| `/nowplaying` | Player-Panel bzw. `/player panel` |
| `/pause`, `/resume`, `/stop`, `/forceskip`, `/seek`, `/volume`, `/repeat` | `/player pause|resume|stop|forceskip|seek|volume|repeat`, neu `/player autoplay` |
| `/settings`, `/settc`, `/setvc`, `/setdj`, `/setskip`, `/queuetype` | `/settings` (Menü) |
| `/autoplaylist`, `/playlist …` (Owner), `/setgame`, `/setname`, `/setstatus`, `/setavatar`, `/debug`, `/eval`, `/shutdown` | `/owner autoplaylist|serverplaylist …|setgame|setname|setstatus|setavatar|debug|eval|shutdown` |

**Behoben**
- Neustart nach einem ZIP-Update nutzt den beim Start gemerkten Programmpfad (unter Linux zeigt
  `current_exe` nach dem Ersetzen auf „(deleted)“).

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
