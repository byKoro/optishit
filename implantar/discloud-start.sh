#!/bin/sh
set -eu

if [ -n "${BOT_CONFIG:-}" ] && [ -f "$BOT_CONFIG" ]; then
    CFG="$BOT_CONFIG"
else
    CFG="implantar/config.discloud.toml"
fi

BIN="./bin/bot-otimizador"
if [ ! -x "$BIN" ]; then
    BIN="./target/release/bot-otimizador"
fi

if [ -x ./bds/bedrock_server ]; then
    echo "[discloud-start] Usando config=$CFG (BDS Linux detectado em ./bds)"
else
    echo "[discloud-start] Usando config=$CFG (sem BDS em ./bds)"
fi

exec "$BIN" bot --config "$CFG"
