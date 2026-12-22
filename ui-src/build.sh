#!/bin/sh
# Build ui/index.html (one self-contained file) from these sources.
#   sh build.sh          npm install (first time) + vite build, in this folder
#   sh build.sh check    + svelte-check (types, a11y) first
# Set PHASE_UI_WORK=/some/dir to build in a copy (e.g. when this folder is on a noexec mount).
set -e
HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="$HERE/../ui"
WORK="${PHASE_UI_WORK:-$HERE}"
if [ "$WORK" != "$HERE" ]; then
  mkdir -p "$WORK"
  cp "$HERE/package.json" "$WORK/"
  rm -rf "$WORK/src" "$WORK/tests"
  cp -r "$HERE/src" "$HERE/tests" "$HERE/index.html" "$HERE/vite.config.ts" "$HERE/tsconfig.json" "$HERE/svelte.config.js" "$WORK/"
fi
cd "$WORK"
[ -d node_modules ] || npm install --no-audit --no-fund
if [ "$1" = "check" ]; then npx svelte-check --tsconfig ./tsconfig.json --threshold error; fi
PHASE_UI_OUT="$OUT" npx vite build --logLevel warn
ls -la "$OUT/index.html"
