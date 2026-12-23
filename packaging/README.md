# MusicBot 🎶

Discord-Musikbot (Rust-Neuschreibung von JMusicBot) mit Slash-Commands, funktionierender
YouTube-Wiedergabe (yt-dlp) und Web-Dashboard fürs lokale Netzwerk.

## Installation (Linux, x86_64 oder ARM64)

```bash
unzip MusicBot-vX.Y.Z.zip
cd MusicBot
sudo ./install.sh
```

Der Installer
1. installiert ffmpeg, yt-dlp und deno,
2. richtet das passende Programm ein (oder kompiliert es, falls nötig),
3. fragt nach dem Bot-Token (oder nimmt `token.env`, falls du sie in den Ordner legst: `token = DEIN_TOKEN`),
4. testet YouTube vom Server aus,
5. startet den Bot als systemd-Dienst und zeigt Dashboard-Adresse, Passwort und Einladungslink.

## Update

- **Im Dashboard:** Tab „Bot“ → „Update“ → neue ZIP hochladen. Der Bot startet automatisch neu.
- **Oder per Konsole:** neue ZIP über den alten Ordner entpacken und `sudo ./install.sh` erneut ausführen.

Einstellungen, Token, Playlists und Cookies bleiben in beiden Fällen erhalten.

## Benutzung in Discord

`/play query:<Songname oder Link>` – danach alles über das **Player-Panel** (Buttons unter der Nachricht).
Außerdem: `/search` (Auswahlmenü), `/queue`, `/player`, `/playlist` (eigene Playlists; Unterfunktionen über `action`), `/history`,
`/lyrics`, `/settings`, Rechtsklick auf eine Nachricht → Apps → „▶ Abspielen“. `/help` zeigt alles.

## Wenn YouTube nicht geht

Meldung „Sign in to confirm you're not a bot“ → YouTube blockiert die Server-IP.
Im Dashboard unter „YouTube“ eine `cookies.txt` (Netscape-Format) hochladen.

## Nützliche Befehle

```bash
journalctl -u musicbot -f        # Logs
sudo systemctl restart musicbot  # Neustart
./musicbot selftest              # YouTube-Test ohne Discord
sudo ./uninstall.sh              # Dienst entfernen
```
