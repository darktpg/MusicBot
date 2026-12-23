#!/usr/bin/env bash
# MusicBot – Installer für Linux.
# Nutzung: ZIP hochladen, entpacken, im entpackten Ordner:  sudo ./install.sh
# Erneut ausführen = Update (config.toml, token.env, Playlists und Settings bleiben erhalten).
set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$DIR"
SERVICE=musicbot
PORT_DEFAULT=8080

c_green=$'\e[32m'; c_yellow=$'\e[33m'; c_red=$'\e[31m'; c_bold=$'\e[1m'; c_off=$'\e[0m'
step() { echo; echo "${c_bold}==> $*${c_off}"; }
ok()   { echo "${c_green}✔${c_off} $*"; }
warn() { echo "${c_yellow}!${c_off} $*"; }
die()  { echo "${c_red}✘ $*${c_off}" >&2; exit 1; }

[ "$(id -u)" -eq 0 ] || die "Bitte mit sudo ausführen:  sudo ./install.sh"
[ "$(uname -s)" = "Linux" ] || die "Dieser Installer ist für Linux."

# ---------------------------------------------------------------- Architektur
case "$(uname -m)" in
  x86_64|amd64)  ARCH=x86_64;  YTDLP_ASSET=yt-dlp_linux;         DENO_ASSET=deno-x86_64-unknown-linux-gnu.zip ;;
  aarch64|arm64) ARCH=aarch64; YTDLP_ASSET=yt-dlp_linux_aarch64; DENO_ASSET=deno-aarch64-unknown-linux-gnu.zip ;;
  *) die "Nicht unterstützte Architektur: $(uname -m) (unterstützt: x86_64, aarch64)" ;;
esac
ok "Architektur: $ARCH"

# ---------------------------------------------------------------- Pakete
step "Systempakete installieren (ffmpeg, curl, unzip)"
if command -v apt-get >/dev/null; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq
  apt-get install -y -qq ffmpeg curl unzip ca-certificates python3 >/dev/null
elif command -v dnf >/dev/null; then
  dnf install -y -q ffmpeg curl unzip ca-certificates python3 || dnf install -y -q ffmpeg-free curl unzip ca-certificates
elif command -v pacman >/dev/null; then
  pacman -Sy --noconfirm --needed ffmpeg curl unzip ca-certificates python >/dev/null
elif command -v zypper >/dev/null; then
  zypper -n install ffmpeg curl unzip ca-certificates
else
  warn "Unbekannter Paketmanager – bitte ffmpeg, curl und unzip selbst installieren."
fi
command -v ffmpeg >/dev/null || die "ffmpeg fehlt."
ok "$(ffmpeg -version | head -1)"

# ---------------------------------------------------------------- yt-dlp + deno
mkdir -p "$DIR/bin"
step "yt-dlp installieren (aktualisiert sich selbst)"
# Mit Python >= 3.10 die Zipapp-Version nehmen: startet in ~0,3 s. Die PyInstaller-Version
# (yt-dlp_linux) entpackt sich bei JEDEM Aufruf neu (+1–2 s pro Song auf kleinen Servern).
if command -v python3 >/dev/null && python3 -c 'import sys; sys.exit(0 if sys.version_info >= (3, 10) else 1)' 2>/dev/null; then
  YTDLP_ASSET=yt-dlp
  ok "Python $(python3 -c 'import platform; print(platform.python_version())') gefunden – nutze die schnelle Zipapp-Version"
fi
curl -fsSL -o "$DIR/bin/yt-dlp.new" "https://github.com/yt-dlp/yt-dlp/releases/latest/download/$YTDLP_ASSET"
chmod +x "$DIR/bin/yt-dlp.new" && mv "$DIR/bin/yt-dlp.new" "$DIR/bin/yt-dlp"
ok "yt-dlp $("$DIR/bin/yt-dlp" --version)"

step "deno installieren (JavaScript-Runtime, braucht yt-dlp für YouTube)"
tmpzip="$(mktemp)"
curl -fsSL -o "$tmpzip" "https://github.com/denoland/deno/releases/latest/download/$DENO_ASSET"
unzip -o -q "$tmpzip" -d "$DIR/bin" && rm -f "$tmpzip"
chmod +x "$DIR/bin/deno"
ok "$("$DIR/bin/deno" --version | head -1)"

# ---------------------------------------------------------------- Bot-Binary
step "MusicBot-Programm einrichten"
if [ -f "$DIR/musicbot-$ARCH" ]; then
  cp "$DIR/musicbot-$ARCH" "$DIR/musicbot.new" && chmod +x "$DIR/musicbot.new"
fi
if [ -x "$DIR/musicbot.new" ] && "$DIR/musicbot.new" version >/dev/null 2>&1; then
  mv "$DIR/musicbot.new" "$DIR/musicbot"
  ok "Vorkompiliertes Programm passt ($("$DIR/musicbot" version))"
else
  rm -f "$DIR/musicbot.new"
  warn "Vorkompiliertes Programm läuft hier nicht – kompiliere aus dem Quellcode (dauert einige Minuten)…"
  if command -v apt-get >/dev/null; then apt-get install -y -qq build-essential cmake pkg-config >/dev/null
  elif command -v dnf >/dev/null; then dnf install -y -q gcc gcc-c++ make cmake pkgconf
  elif command -v pacman >/dev/null; then pacman -S --noconfirm --needed base-devel cmake >/dev/null; fi
  if ! command -v cargo >/dev/null && [ ! -x "$HOME/.cargo/bin/cargo" ]; then
    curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal >/dev/null
  fi
  # shellcheck disable=SC1091
  . "$HOME/.cargo/env"
  (cd "$DIR/source" && cargo build --release)
  cp "$DIR/source/target/release/musicbot" "$DIR/musicbot"
  ok "Kompiliert ($("$DIR/musicbot" version))"
fi

# ---------------------------------------------------------------- Token
step "Discord-Bot-Token"
read_token() { awk -F= 'tolower($1) ~ /token/ {v=$2; gsub(/[ \t\r"\x27]/,"",v); print v; exit}' "$DIR/token.env" 2>/dev/null || true; }
check_token() { curl -fsS -H "Authorization: Bot $1" https://discord.com/api/v10/users/@me 2>/dev/null | sed -n 's/.*"username": *"\([^"]*\)".*/\1/p'; }
TOKEN="$(read_token)"
BOTNAME=""
[ -n "$TOKEN" ] && BOTNAME="$(check_token "$TOKEN" || true)"
while [ -z "$BOTNAME" ]; do
  [ -n "$TOKEN" ] && warn "Der vorhandene Token wird von Discord abgelehnt."
  echo "Token findest du unter https://discord.com/developers/applications → deine App → Bot → Reset Token"
  read -r -s -p "Bot-Token eingeben: " TOKEN < /dev/tty; echo
  TOKEN="$(echo "$TOKEN" | tr -d ' \r\n"')"
  BOTNAME="$(check_token "$TOKEN" || true)"
done
printf 'token = %s\n' "$TOKEN" > "$DIR/token.env"
chmod 600 "$DIR/token.env"
ok "Token gültig – Bot: $BOTNAME"
APP_ID="$(curl -fsS -H "Authorization: Bot $TOKEN" https://discord.com/api/v10/oauth2/applications/@me | sed -n 's/^{"id": *"\([0-9]*\)".*/\1/p')"

# ---------------------------------------------------------------- Konfiguration
step "Konfiguration"
if [ ! -f "$DIR/config.toml" ]; then
  PW="$(tr -dc 'a-zA-Z0-9' < /dev/urandom | head -c 12)"
  cat > "$DIR/config.toml" <<EOF
# MusicBot Konfiguration – alles weitere im Web-Dashboard einstellbar.
[web]
enabled = true
bind = "0.0.0.0"
port = $PORT_DEFAULT
password = "$PW"
EOF
  ok "config.toml erstellt"
else
  ok "Bestehende config.toml wird beibehalten"
fi
PW="$(sed -n 's/^password *= *"\(.*\)"/\1/p' "$DIR/config.toml" | head -1)"
PORT="$(sed -n 's/^port *= *\([0-9]*\)/\1/p' "$DIR/config.toml" | head -1)"; PORT="${PORT:-$PORT_DEFAULT}"
mkdir -p "$DIR/Playlists" "$DIR/cache"

# ---------------------------------------------------------------- Benutzer & Rechte
RUN_USER="${SUDO_USER:-}"
if [ -z "$RUN_USER" ] || [ "$RUN_USER" = "root" ]; then
  RUN_USER=musicbot
  id musicbot >/dev/null 2>&1 || useradd --system --home-dir "$DIR" --shell /usr/sbin/nologin musicbot
fi
chown -R "$RUN_USER":"$(id -gn "$RUN_USER")" "$DIR"
ok "Läuft als Benutzer: $RUN_USER"

# ---------------------------------------------------------------- YouTube-Selbsttest
step "YouTube-Test von diesem Server aus"
if sudo -u "$RUN_USER" env MUSICBOT_HOME="$DIR" "$DIR/musicbot" selftest "never gonna give you up" 2>&1 | sed 's/^/   /'; then
  ok "YouTube funktioniert von diesem Server"
else
  warn "YouTube-Test fehlgeschlagen. Häufigste Ursache: YouTube blockiert die Server-IP."
  warn "Lösung: im Dashboard unter „YouTube“ eine cookies.txt hochladen."
fi

# ---------------------------------------------------------------- systemd
step "Dienst einrichten"
if command -v systemctl >/dev/null && [ -d /run/systemd/system ]; then
  cat > /etc/systemd/system/$SERVICE.service <<EOF
[Unit]
Description=MusicBot (Discord)
After=network-online.target
Wants=network-online.target

[Service]
User=$RUN_USER
WorkingDirectory=$DIR
Environment=MUSICBOT_HOME=$DIR
ExecStart=$DIR/musicbot
Restart=on-failure
RestartSec=5
NoNewPrivileges=true

[Install]
WantedBy=multi-user.target
EOF
  systemctl daemon-reload
  systemctl enable $SERVICE >/dev/null 2>&1
  systemctl restart $SERVICE
  sleep 3
  if systemctl is-active --quiet $SERVICE; then ok "Dienst läuft (startet automatisch beim Booten)"; else warn "Dienst läuft nicht – siehe: journalctl -u $SERVICE -n 50"; fi
else
  warn "Kein systemd gefunden. Starte manuell mit:  cd $DIR && ./musicbot"
fi

if command -v ufw >/dev/null && ufw status 2>/dev/null | grep -q "Status: active"; then
  ufw allow from 10.0.0.0/8 to any port "$PORT" proto tcp >/dev/null
  ufw allow from 172.16.0.0/12 to any port "$PORT" proto tcp >/dev/null
  ufw allow from 192.168.0.0/16 to any port "$PORT" proto tcp >/dev/null
  ok "Firewall (ufw): Port $PORT fürs lokale Netzwerk freigegeben"
fi

# ---------------------------------------------------------------- Fertig
IP="$(hostname -I 2>/dev/null | awk '{print $1}')"
echo
echo "${c_green}${c_bold}Fertig! 🎶${c_off}"
echo
echo "  Web-Dashboard:  ${c_bold}http://${IP:-<server-ip>}:$PORT${c_off}"
echo "  Passwort:       ${c_bold}$PW${c_off}"
[ -n "$APP_ID" ] && echo "  Bot einladen:   https://discord.com/oauth2/authorize?client_id=$APP_ID&scope=bot+applications.commands&permissions=3492864"
echo
echo "  Logs:           journalctl -u $SERVICE -f"
echo "  Neustart:       sudo systemctl restart $SERVICE"
echo "  Update:         neue ZIP entpacken (überschreiben) und erneut  sudo ./install.sh"
echo "  Deinstallation: sudo ./uninstall.sh"
echo
echo "  In Discord:     /play query:<Songname oder Link>"
