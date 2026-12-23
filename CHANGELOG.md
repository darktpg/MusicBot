# Changelog

## v2.2.0 – 2026-12-23
Aufgeräumte Befehle, YouTube-Treffer direkt in `/play`.

- **Nur noch 11 Befehle im Discord-Menü statt ~45 Einträgen.** Discord listete jeden Unterbefehl
  (`/queue show`, `/queue remove`, `/player pause` …) einzeln. `/queue`, `/player`, `/playlist` und `/owner`
  sind jetzt je **ein** Befehl mit der Auswahl `action`; alle Funktionen bleiben erhalten.
  - `/queue` → Warteschlange, `/player` → Player-Panel, `/playlist` → Übersicht (ohne `action`).
  - `/player action:… value:…` schlägt passende Werte vor (Lautstärke, Wiederholen, Autoplay an/aus, ±30 s).
  - `/queue` `position` zeigt die Songs der Warteschlange zur Auswahl.
- **`/play`: YouTube-Treffer beim Tippen.** Kurz warten → die Liste über dem Chatfeld zeigt echte Videos
  (Titel — Kanal (Dauer)), auswählen spielt genau dieses Video. Einfach abschicken sucht wie bisher.
  Ohne Eingabe: zuletzt gespielte Songs und der aktuelle Autoplay-Mix statt „Keine Optionen“.
  Gilt auch für `/playlist action:add query:`.

## v2.1.1 – 2026-12-23
Repo öffentlich vorbereitet.
- Neues README (Features, Installation, Discord-Setup, Konfiguration, Bauen aus dem Quellcode).
- Lizenz: Apache-2.0 (`LICENSE`, `NOTICE` mit Danksagung an JMusicBot von jagrosh), liegen jetzt auch in der Release-ZIP.
- Dashboard-README statt Vite-Vorlage.

## v2.1.0 – 2026-12-23
Schneller, stabiler Klang, neues Dashboard mit Statistik.

**Schneller**
- **Start ~2,5 s statt ~10 s**: Beim ersten Abspielen fragt der Bot zwei YouTube-Clients gleichzeitig ab
  (Schnellstart `visionos` ohne Werbe-Wartezeit + Standard als Absicherung). YouTube erzwang beim
  Standard-Client ~4 s Pause („Werbung“), die yt-dlp abwartet – das entfällt meistens.
- **Suche ~0,5 s statt 2–3 s** (`/play`, `/search`, Dashboard) direkt über YouTubes Web-API, Fallback yt-dlp.
- Voice-Beitritt und Suche laufen **parallel**.
- **Autoplay ohne Pause**: Der nächste Vorschlag wird schon beim Songstart berechnet (Mix über die Web-API:
  1 s statt 23 s), vorab aufgelöst und ~12 s vor Songende **vorgestartet** → Übergang ohne Lücke.
  Gilt auch für den nächsten Song in der Queue.
- Eigener yt-dlp-Cache-Ordner (`cache/`) – Player-Daten bleiben auch unter systemd erhalten.
- Installer nutzt bei Python ≥ 3.10 die schnell startende yt-dlp-Version (statt sich bei jedem Aufruf
  entpackender Einzeldatei).

**Klang**
- **Keine Schwankungen von Tonhöhe/Tempo mehr**: Audio wird in einem 30-s-Puffer zwischengespeichert,
  der Audio-Mixer wartet nie mehr auf Download oder Dekoder. yt-dlp/ffmpeg/deno laufen mit niedriger
  CPU-Priorität, damit das Vorladen des nächsten Songs die Wiedergabe nicht stört.
- Fehler (z.B. 403) werden erkannt, bevor ein Song startet – der zweite Weg übernimmt sofort.

**Autoplay**
- „Als Nächstes“ zeigt den Autoplay-Vorschlag im **Player-Panel** und im **Dashboard** (mit Status
  „vorgeladen“/„startbereit“), Button **🔄 Anderer Vorschlag**; im Dashboard zusätzlich „In die Queue“.
- Keine Doppelten mehr als Live-/Remix-/Lyrics-Version desselben Songs.

**Dashboard (komplett neu)**
- Nutzt die volle Bildschirmfläche: Seitenleiste mit allen Servern (inkl. „spielt gerade“), Player in bis
  zu 3 Spalten (Läuft gerade · Warteschlange · Suche), Spalten scrollen einzeln.
- **Handy**: Navigation unten, Menü mit Server-Liste, Mini-Player, Suche/Queue/Verlauf als Tabs.
- Zuhörer im Sprachkanal, „Jetzt spielen“ für Queue-Einträge, Verlauf „als Nächstes“.
- **Statistik**: Wer war wie lange mit dem Bot in welchem Sprachkanal (anwesend/zugehört), Songs pro
  Nutzer, Musik pro Tag, Sprachkanäle, meistgespielte Songs, Tageszeit, Wochentage; Zeitraum 7/30/90/365
  Tage oder alles, pro Server oder gesamt, **CSV-Export**. Gespeichert in `stats.json`.
- Systemanzeige: Laufzeit, Speicher, CPU-Last.

**Neue Einstellungen** (`config.toml` → `[ytdlp]`): `fast_client` (Standard `visionos`, leer = aus),
`fast_search` (Web-API für Suche/Autoplay), `low_priority`.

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
