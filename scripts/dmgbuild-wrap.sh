#!/bin/bash
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REAL_DMGBUILD="${ARCTRI_REAL_DMGBUILD:-}"
if [ -z "$REAL_DMGBUILD" ]; then
  REAL_DMGBUILD="$(find "$HOME/Library/Caches/electron-builder" -path '*/dmgbuild-bundle-*/dmgbuild' -type f 2>/dev/null | head -1)"
fi
if [ -z "$REAL_DMGBUILD" ] || [ ! -x "$REAL_DMGBUILD" ]; then
  echo "dmgbuild-wrap: could not locate cached dmgbuild binary" >&2
  exit 1
fi
ROOT="$(cd "$(dirname "$REAL_DMGBUILD")" && pwd)"
export PYTHONPATH="$ROOT/python/lib"
exec "$ROOT/python/bin/python3" "$SCRIPT_DIR/dmgbuild-polish.py" "$@"
