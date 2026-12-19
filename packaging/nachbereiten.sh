#!/bin/sh
# Transcribes all Isotherm measurements in a folder, reads the text in their
# camera pictures and deletes the sound afterwards (--ton-behalten keeps it).
#   curl -fsSL https://raw.githubusercontent.com/tna76874/isotherm/main/packaging/nachbereiten.sh | sh -s -- ORDNER
# Nothing is installed: Node, packages and models go to ./isotherm-werkzeug
# (about 1 GB; ISOTHERM_WERKZEUG=… for another place). Measurements stay on the device.
set -eu
repo=tna76874/isotherm
node_version=v22.24.0

here=$(CDPATH= cd -- "$(dirname -- "$0")" 2>/dev/null && pwd) || here=
if [ -n "$here" ] && [ -f "$here/../batch/nachbereiten.ts" ]; then
  # Started from a copy of the project (or from the fetched one).
  src=$(cd "$here/.." && pwd)
  case "$src" in */isotherm-werkzeug/quelle) tools=${src%/quelle} ;; *) tools=${ISOTHERM_WERKZEUG:-$PWD/isotherm-werkzeug} ;; esac
else
  tools=${ISOTHERM_WERKZEUG:-$PWD/isotherm-werkzeug}
  src=
fi
mkdir -p "$tools"
tools=$(cd "$tools" && pwd)
tmp=$(mktemp -d "$tools/.tmp-XXXXXX")
trap 'rm -rf "$tmp"' EXIT
trap 'exit 130' INT TERM

if [ -z "$src" ]; then
  src=$tools/quelle
  if curl -fsSL -o "$tmp/q.tar.gz" "https://github.com/$repo/archive/refs/heads/main.tar.gz"; then
    mkdir "$tmp/q"
    tar xzf "$tmp/q.tar.gz" -C "$tmp/q" --strip-components=1
    # The installed packages stay.
    [ ! -d "$src/batch/node_modules" ] || mv "$src/batch/node_modules" "$tmp/q/batch/node_modules"
    rm -rf "$src"
    mv "$tmp/q" "$src"
  elif [ -f "$src/batch/nachbereiten.ts" ]; then
    echo "GitHub ist nicht erreichbar, nehme die vorhandene Fassung." >&2
  else
    echo "GitHub ist nicht erreichbar." >&2
    exit 1
  fi
fi

# Node 22.18 or newer runs the program as it is; else a copy of its own.
if ! node -e 'const [a,b]=process.versions.node.split(".").map(Number);process.exit(a>22||(a===22&&b>=18)?0:1)' 2>/dev/null; then
  PATH="$tools/node/bin:$PATH"
  export PATH
  if [ "$("$tools/node/bin/node" --version 2>/dev/null || true)" != "$node_version" ]; then
    case "$(uname -s)-$(uname -m)" in
      Linux-x86_64 | Linux-amd64) p=linux-x64 sum=041b90ba23e6cdf953295aa9eb437e4eba1e161eb492d52b63c1860ae428a463 ;;
      Linux-aarch64 | Linux-arm64) p=linux-arm64 sum=c43161714546e5d65752727747aa2cec49248b03429bc26d406a8c1b097cee85 ;;
      Darwin-arm64) p=darwin-arm64 sum=3c50870c74752340f1413be9b5005f1b1d71dbbe8e1a890a9425568614a75b5b ;;
      *) echo "Bitte Node 22.18 oder neuer installieren (https://nodejs.org)." >&2; exit 1 ;;
    esac
    echo "Lade Node $node_version …" >&2
    curl -fsSL -o "$tmp/node.tar.gz" "https://nodejs.org/dist/$node_version/node-$node_version-$p.tar.gz"
    have=$( (sha256sum "$tmp/node.tar.gz" 2>/dev/null || shasum -a 256 "$tmp/node.tar.gz") | cut -d' ' -f1)
    [ "$have" = "$sum" ] || { echo "Node: Prüfsumme stimmt nicht, abgebrochen." >&2; exit 1; }
    mkdir "$tmp/node"
    tar xzf "$tmp/node.tar.gz" -C "$tmp/node" --strip-components=1
    rm -rf "$tools/node"
    mv "$tmp/node" "$tools/node"
  fi
fi

if ! cmp -s "$src/batch/package-lock.json" "$src/batch/node_modules/.isotherm-lock"; then
  echo "Lade Programmteile (einmalig) …" >&2
  (cd "$src/batch" && npm ci --ignore-scripts --no-audit --no-fund --loglevel=error --cache "$tmp/npm" </dev/null >&2)
  cp "$src/batch/package-lock.json" "$src/batch/node_modules/.isotherm-lock"
fi
rm -rf "$tmp"
trap - EXIT INT TERM
ISOTHERM_MODELLE=${ISOTHERM_MODELLE:-$tools/modelle}
export ISOTHERM_MODELLE
exec node "$src/batch/nachbereiten.ts" "$@" </dev/null
