#!/usr/bin/env bash
# Baut ein Release: Linux-Binaries (x86_64 + aarch64) + Installer + Quellcode → releases/MusicBot-vX.Y.Z.zip
# Voraussetzungen (macOS/Linux): rustup-Targets, zig, cargo-zigbuild
#   brew install zig && cargo install cargo-zigbuild
#   rustup target add x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu
set -euo pipefail
cd "$(dirname "$0")"

VERSION="$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)"
NAME="MusicBot-v$VERSION"
echo "==> Release $NAME"

# Dashboard bauen (web/ → static/index.html). Ohne npm wird die eingecheckte static/index.html verwendet.
if command -v npm >/dev/null; then
  echo "==> Baue Dashboard"
  (cd web && npm ci --silent && npm run build --silent)
fi

cargo test --quiet
for t in x86_64 aarch64; do
  echo "==> Baue $t"
  cargo zigbuild --release --quiet --target "$t-unknown-linux-gnu.2.31"
done

STAGE="dist/MusicBot"
rm -rf dist && mkdir -p "$STAGE/source" "$STAGE/Playlists" releases
cp target/x86_64-unknown-linux-gnu/release/musicbot  "$STAGE/musicbot-x86_64"
cp target/aarch64-unknown-linux-gnu/release/musicbot "$STAGE/musicbot-aarch64"
cp packaging/install.sh packaging/uninstall.sh "$STAGE/"
cp packaging/README.md CHANGELOG.md LICENSE NOTICE "$STAGE/"
chmod +x "$STAGE"/install.sh "$STAGE"/uninstall.sh "$STAGE"/musicbot-*
# Quellcode für den Fallback-Build auf dem Server
cp -R src static Cargo.toml Cargo.lock "$STAGE/source/"
printf '# Eine Zeile pro Song (Link oder Suchbegriff). #shuffle mischt.\nhttps://www.youtube.com/watch?v=dQw4w9WgXcQ\n' > "$STAGE/Playlists/beispiel.txt"

# Niemals Geheimnisse einpacken
find "$STAGE" -name 'token.env' -o -name 'config.toml' -o -name 'cookies.txt' | grep . && { echo "Geheimnis im Paket!"; exit 1; } || true

rm -f "releases/$NAME.zip"
(cd dist && zip -q -r -X "../releases/$NAME.zip" MusicBot)
echo "==> Fertig: releases/$NAME.zip ($(du -h "releases/$NAME.zip" | cut -f1))"
