#!/bin/sh
# Fetches Isotherm into the current folder and starts it. Nothing is installed:
#   ./isotherm         the program (one file)
#   ./isotherm-daten   the measurements
# Run it again to update (measurements stay). Arguments go to Isotherm, e.g. `game`.
#   curl -fsSL https://raw.githubusercontent.com/tna76874/isotherm/main/packaging/portable.sh | sh
set -eu
repo=https://github.com/tna76874/isotherm

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64 | Linux-amd64) arch=x86_64 ;;
  Linux-aarch64 | Linux-arm64) arch=arm64 ;;
  *) echo "Kein fertiges Paket für $(uname -s) $(uname -m), siehe $repo/releases" >&2; exit 1 ;;
esac
if [ -d isotherm ]; then
  echo "Hier gibt es schon einen Ordner „isotherm“. Bitte in einem anderen Ordner starten." >&2
  exit 1
fi

# …/releases/latest leads to …/releases/tag/<version>
version=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$repo/releases/latest" 2>/dev/null | sed -n 's|.*/tag/||p') || true
have=$(cat .isotherm-version 2>/dev/null || true)
if [ -z "$version" ]; then
  [ -x isotherm ] || { echo "GitHub ist nicht erreichbar." >&2; exit 1; }
  echo "GitHub ist nicht erreichbar, starte die vorhandene Version."
elif [ ! -x isotherm ] || [ "$version" != "$have" ]; then
  name="isotherm-$version-linux-$arch"
  echo "Lade Isotherm $version …"
  tmp=$(mktemp -d ./.isotherm-XXXXXX)
  trap 'rm -rf "$tmp"' EXIT
  curl -fL --progress-bar -o "$tmp/p.tar.gz" "$repo/releases/download/$version/$name.tar.gz"
  tar xzf "$tmp/p.tar.gz" -C "$tmp" "$name/isotherm"
  mv -f "$tmp/$name/isotherm" ./isotherm
  chmod +x isotherm
  echo "$version" > .isotherm-version
  rm -rf "$tmp"
  trap - EXIT
fi

case "${1:-}" in
  app | game | serve) mode=$1; shift ;;
  *) mode=app ;;
esac
echo "Ohne Internet starten: ./isotherm $mode --data isotherm-daten   (Beenden: Strg+C)"
exec ./isotherm "$mode" --data isotherm-daten "$@"
