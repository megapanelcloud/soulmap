#!/usr/bin/env bash
# Builds the web app (webapp/) into assets/web, which the plugin has inside. Needs Node 20+.
set -euo pipefail
cd "$(dirname "$0")/../webapp"
[ -d node_modules ] || npm ci --no-audit --no-fund
npx vite build
out=../assets/web
rm -rf "$out"
mkdir -p "$out"
cp -r dist/. "$out"
# The source map is five times the size of the app; run "npm run dev" to debug.
find "$out" -name '*.map' -delete
sed -i '/^\/\/# sourceMappingURL=/d' "$out"/assets/*.js
