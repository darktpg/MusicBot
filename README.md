# MusicBot 🎶

Discord-Musikbot in Rust – Neuschreibung von [JMusicBot](https://github.com/jagrosh/MusicBot), dessen
YouTube-Wiedergabe nicht mehr funktioniert.

- Slash-Commands mit YouTube-Vorschlägen in der Autovervollständigung
- YouTube, SoundCloud, Livestreams & mehr über **yt-dlp + ffmpeg** (aktualisiert sich selbst)
- Discord-Voice mit DAVE-Verschlüsselung (songbird)
- Web-Dashboard im lokalen Netzwerk (Player, Einstellungen, Playlists, Cookies, Logs, Update per ZIP)
- Linux-Installer mit systemd-Dienst

## Installation

Neueste ZIP unter [Releases](../../releases) herunterladen, auf den Server laden und:

```bash
unzip MusicBot-vX.Y.Z.zip && cd MusicBot && sudo ./install.sh
```

Details: [packaging/README.md](packaging/README.md).

## Entwicklung

```bash
cargo test                      # Unit-Tests
cargo run -- selftest           # YouTube-Pfad ohne Discord testen
./package.sh                    # Release-ZIP bauen (braucht zig + cargo-zigbuild)
```

