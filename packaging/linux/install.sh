#!/bin/sh
# Installs Isotherm for the current user: program, start menu entries, icon.
# With --system: for all users (/usr/local, needs sudo), plus camera access rule.
set -eu
here=$(cd "$(dirname "$0")" && pwd)

if [ "${1:-}" = "--system" ]; then
  sudo install -Dm755 "$here/isotherm" /usr/local/bin/isotherm
  sudo install -Dm644 "$here/isotherm.desktop" /usr/local/share/applications/isotherm.desktop
  sudo install -Dm644 "$here/isotherm-game.desktop" /usr/local/share/applications/isotherm-game.desktop
  sudo install -Dm644 "$here/isotherm.svg" /usr/local/share/icons/hicolor/scalable/apps/isotherm.svg
  sudo install -Dm644 "$here/60-isotherm.rules" /etc/udev/rules.d/60-isotherm.rules
  sudo udevadm control --reload-rules 2>/dev/null || true
  sudo udevadm trigger 2>/dev/null || true
  echo "Installiert für alle Benutzer. Kamera neu einstecken."
  exit 0
fi

bin="$HOME/.local/bin"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
icons="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
mkdir -p "$bin" "$apps" "$icons"
install -m755 "$here/isotherm" "$bin/isotherm"
# Absolute path: ~/.local/bin is not always on the PATH of the desktop session.
sed "s|^Exec=isotherm|Exec=$bin/isotherm|" "$here/isotherm.desktop" > "$apps/isotherm.desktop"
sed "s|^Exec=isotherm|Exec=$bin/isotherm|" "$here/isotherm-game.desktop" > "$apps/isotherm-game.desktop"
install -m644 "$here/isotherm.svg" "$icons/isotherm.svg"
command -v update-desktop-database >/dev/null && update-desktop-database "$apps" 2>/dev/null || true

echo "Installiert: $bin/isotherm"
echo "Im Startmenü: „Isotherm“ (Messen) und „Wärmespiel“."
if ! groups | grep -qw video; then
  echo
  echo "Hinweis: Für den Kamerazugriff einmalig ausführen:  ./install.sh --system"
  echo "         (oder den Benutzer zur Gruppe 'video' hinzufügen)"
fi
