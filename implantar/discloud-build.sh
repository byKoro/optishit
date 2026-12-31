#!/bin/sh
set -eu

DEPS_ONLY=0
if [ "${1:-}" = "--deps-only" ]; then
    DEPS_ONLY=1
fi

echo "[discloud-deps] Ambiente:"
uname -a || true
echo "[discloud-deps] ACCEPT_MOJANG_EULA=${ACCEPT_MOJANG_EULA:-<vazio>}"
if [ "$DEPS_ONLY" -eq 0 ]; then
    rustc --version
    cargo --version
fi

mkdir -p ./bin ./tmp ./tmp_cache_base

# Instala 7zz standalone Linux x86-64 (se nao existir)
if [ ! -x ./bin/7zz ]; then
    if command -v 7zz >/dev/null 2>&1; then
        ln -sf "$(command -v 7zz)" ./bin/7zz
    elif command -v 7z >/dev/null 2>&1; then
        ln -sf "$(command -v 7z)" ./bin/7zz
    else
        echo "[discloud-deps] Baixando 7-Zip 26.07 Linux x86-64..."
        tmp7z=$(mktemp -d)
        curl -fsSL "https://github.com/ip7z/7zip/releases/download/26.07/7z2607-linux-x64.tar.xz" -o "$tmp7z/7z.tar.xz"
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
        echo "[discloud-deps] Baixando esbuild 0.28.2 Linux x86-64..."
        tmpesb=$(mktemp -d)
        curl -fsSL "https://registry.npmjs.org/@esbuild/linux-x64/-/linux-x64-0.28.2.tgz" -o "$tmpesb/esb.tgz"
        tar -xzf "$tmpesb/esb.tgz" -C "$tmpesb" package/bin/esbuild
        mv "$tmpesb/package/bin/esbuild" ./bin/esbuild
        chmod +x ./bin/esbuild
        rm -rf "$tmpesb"
    fi
fi

./bin/7zz --help >/dev/null
echo "[discloud-deps] 7zz=ok esbuild=$(./bin/esbuild --version)"

# Baixa o Bedrock Dedicated Server oficial Linux (somente se ACCEPT_MOJANG_EULA=true)
if [ "${ACCEPT_MOJANG_EULA:-}" = "true" ] && [ ! -x ./bds/bedrock_server ]; then
    instalar_bds() {
        BDS_URL="${BDS_DOWNLOAD_URL:-}"
        if [ -z "$BDS_URL" ]; then
            echo "[discloud-deps] Consultando link oficial do Bedrock Dedicated Server (Linux)..."
            LINKS_JSON=$(curl -fsSL -A "Mozilla/5.0" "https://net-secondary.web.minecraft-services.net/api/v1.0/download/links") || return 1
            BDS_URL=$(printf '%s' "$LINKS_JSON" | grep -o '"downloadType":"serverBedrockLinux","downloadUrl":"[^"]*"' | sed 's/.*"downloadUrl":"\([^"]*\)".*/\1/') || return 1
        fi
        case "$BDS_URL" in
            https://www.minecraft.net/bedrockdedicatedserver/bin-linux/*.zip) ;;
            *)
                echo "[discloud-deps] ERRO: URL do BDS invalida ou nao oficial: '$BDS_URL'" >&2
                return 1
                ;;
        esac
        echo "[discloud-deps] Baixando BDS oficial Linux: $BDS_URL"
        tmpbds=$(mktemp -d) || return 1
        if ! (curl -fsSL -A "Mozilla/5.0" "$BDS_URL" -o "$tmpbds/bds.zip" && mkdir -p ./bds && ./bin/7zz x -y -o./bds "$tmpbds/bds.zip" >/dev/null && chmod +x ./bds/bedrock_server); then
            rm -rf "$tmpbds"
            return 1
        fi
        rm -rf "$tmpbds"
        echo "[discloud-deps] BDS extraido em ./bds. Verificando bibliotecas compartilhadas:"
        ldd ./bds/bedrock_server || true
    }

    if ! instalar_bds; then
        echo "[discloud-deps] AVISO: falha ao baixar/extrair BDS; bot continuara sem BDS." >&2
    fi
elif [ -x ./bds/bedrock_server ]; then
    echo "[discloud-deps] BDS Linux ja presente em ./bds/bedrock_server."
    ldd ./bds/bedrock_server || true
fi

if [ "$DEPS_ONLY" -eq 1 ]; then
    echo "[discloud-deps] Dependencias prontas."
    exit 0
fi

echo "[discloud-build] Compilando bot-otimizador (release)..."
CARGO_BUILD_JOBS=2 cargo build --release --bin bot-otimizador
cp ./target/release/bot-otimizador ./bin/bot-otimizador
chmod +x ./bin/bot-otimizador
rm -rf ./target
echo "[discloud-build] Concluido."
