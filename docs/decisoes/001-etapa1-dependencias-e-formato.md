# 001 — Dependências e decisões da Etapa 1

- **Data:** 31/12/2026
- **Status:** Aceita

## Decisão
Fixar as versões estáveis conferidas no crates.io para a Etapa 1 com features mínimas:
- `twilight-gateway`, `twilight-http`, `twilight-model` = `0.18.0` (sem cache, `Intents::empty()`).
- `tokio` = `1.55.1` (`default-features = false`, sem `rt-multi-thread`).
- `zip` = `9.10.1` (`default-features = false`, apenas `deflate-flate2-zlib-rs`).
- `oxipng` = `10.2.1` (`default-features = false`, biblioteca pura, sem `rayon`/`clap`/`zopfli`).
- `png` = `0.18.1` (`zlib-rs`).
- `serde` = `1.0.230` (`derive`) e `serde_json` = `1.0.158` (`arbitrary_precision`).
- Download de anexos do Discord reaproveitando `hyper`/`hyper-util`/`hyper-rustls`/`http`/`http-body-util` já presentes transitivamente via `twilight-http`.
- Parser TOML pequeno e próprio em `crates/app/src/config.rs` (zero dependências extras).
- CLI, erros tipados e logs feitos com `std` puro.

## Motivo
Manter o executável enxuto, compilação rápida, menor superfície de ataque (zip aceita apenas Store/Deflate) e aderência às metas de memória (< 30 MB parado).

## Descartado
- `reqwest`, `clap`, `anyhow`, `thiserror`, `tracing-subscriber`, `toml`: acrescentariam dependências desnecessárias para a Etapa 1.
- `oxc_parser` e `esbuild`: adiados para a Etapa 3, quando os scripts forem analisados/agrupados.
- `zip` com default features: incluiria AES, bzip2, lzma, ppmd, zstd e xz sem necessidade.
- `oxipng` com default features: incluiria `clap`, `rayon` e `zopfli`, aumentando memória e binário.
