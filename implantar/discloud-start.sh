#!/bin/sh
set -eu

sh implantar/discloud-build.sh --deps-only

if [ -n "${BOT_CONFIG:-}" ] && [ -f "$BOT_CONFIG" ]; then
    CFG="$BOT_CONFIG"
else
    CFG="implantar/config.discloud.toml"
fi

BIN="./bin/bot-otimizador"
if [ ! -x "$BIN" ]; then
    BIN="./target/release/bot-otimizador"
fi

STATUS_7ZZ="ausente"
[ -x ./bin/7zz ] && STATUS_7ZZ="ok"
STATUS_ESB="ausente"
[ -x ./bin/esbuild ] && STATUS_ESB="ok"
STATUS_FF="ausente"
command -v ffmpeg >/dev/null 2>&1 && STATUS_FF="ok"
STATUS_BDS="ausente"
[ -x ./bds/bedrock_server ] && STATUS_BDS="ok"

echo "[discloud-start] config=$CFG 7zz=$STATUS_7ZZ esbuild=$STATUS_ESB ffmpeg=$STATUS_FF bds=$STATUS_BDS"

exec "$BIN" bot --config "$CFG"
