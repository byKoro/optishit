#!/bin/sh
set -eu

echo "[discloud-build] Ambiente:"
rustc --version
cargo --version

mkdir -p ./bin ./tmp ./tmp_cache_base

# Instala 7zz standalone Linux x86-64 (se nao existir)
if [ ! -x ./bin/7zz ]; then
    if command -v 7zz >/dev/null 2>&1; then
        ln -sf "$(command -v 7zz)" ./bin/7zz
    elif command -v 7z >/dev/null 2>&1; then
        ln -sf "$(command -v 7z)" ./bin/7zz
    else
        echo "[discloud-build] Baixando 7-Zip 24.09 Linux x86-64..."
        tmp7z=$(mktemp -d)
        curl -fsSL "https://www.7-zip.org/a/7z2409-linux-x64.tar.xz" -o "$tmp7z/7z.tar.xz"
        tar -xf "$tmp7z/7z.tar.xz" -C "$tmp7z" 7zz
        mv "$tmp7z/7zz" ./bin/7zz
        chmod +x ./bin/7zz
        rm -rf "$tmp7z"
    fi
fi

# Instala esbuild standalone Linux x86-64 (se nao existir)
if [ ! -x ./bin/esbuild ]; then
    if command -v esbuild >/dev/null 2>&1; then
        ln -sf "$(command -v esbuild)" ./bin/esbuild
    else
        echo "[discloud-build] Baixando esbuild 0.28.2 Linux x86-64..."
        tmpesb=$(mktemp -d)
        curl -fsSL "https://registry.npmjs.org/@esbuild/linux-x64/-/linux-x64-0.28.2.tgz" -o "$tmpesb/esb.tgz"
        tar -xzf "$tmpesb/esb.tgz" -C "$tmpesb" package/bin/esbuild
        mv "$tmpesb/package/bin/esbuild" ./bin/esbuild
        chmod +x ./bin/esbuild
        rm -rf "$tmpesb"
    fi
fi

echo "[discloud-build] Compilando bot-otimizador (release)..."
CARGO_BUILD_JOBS=2 cargo build --release --bin bot-otimizador
echo "[discloud-build] Concluido."
