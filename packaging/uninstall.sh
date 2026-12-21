#!/usr/bin/env bash
# Entfernt den systemd-Dienst. Der Ordner (Config, Token, Playlists) bleibt erhalten.
set -euo pipefail
[ "$(id -u)" -eq 0 ] || { echo "Bitte mit sudo ausführen: sudo ./uninstall.sh"; exit 1; }
systemctl disable --now musicbot 2>/dev/null || true
rm -f /etc/systemd/system/musicbot.service
systemctl daemon-reload 2>/dev/null || true
echo "Dienst entfernt. Der Ordner $(cd "$(dirname "$0")" && pwd) kann jetzt gelöscht werden."
