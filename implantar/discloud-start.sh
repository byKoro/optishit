#!/bin/sh
set -eu

BOT_CONFIG="${BOT_CONFIG:-implantar/config.discloud.toml}"
exec ./target/release/bot-otimizador bot --config "$BOT_CONFIG"
