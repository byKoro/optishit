# 002 — Etapa 2: Servidor Bedrock isolado e `.brarchive`

- **Data:** 31/12/2026
- **Status:** Aceita

## Decisões
1. **Formato `.brarchive` verificado nas 382 amostras oficiais (MiniaTuria 1.26.60):**
   - Cabeçalho de 16 bytes: magic `7D 27 25 B1 A0 52 70 26`, `entry_count: u32 LE`, `version: u32 LE = 1`.
   - Entradas ordenadas de 256 bytes: `name_len: u8`, nome UTF-8 (max 247 bytes), padding zeros, `offset: u32 LE` (relativo ao fim da tabela), `size: u32 LE` (`0` = placeholder para arquivo solto).
   - Única mudança aceita em `manifest.json`: adição de `header.pack_optimization_version`.
2. **Estratégia `.brarchive` em duas camadas:**
   - Quando `bds_dir` está configurado, usa o otimizador oficial (`PackOptimizerConfigPath`, `mode: "brarchive"`).
   - Nunca confia no código de saída `0`: reabre todos os `.brarchive` e compara logicamente contra a entrada, removendo duplicatas idênticas soltas (ex.: `materials/`).
   - Se o otimizador oficial não estiver disponível (ex.: Linux), recorre ao gravador nativo em Rust verificado pela mesma rotina.
3. **Execução isolada do BDS (`crates/servidor`):**
   - Compartilha `definitions/`, `data/`, `behavior_packs/` e `resource_packs/` em modo somente leitura (junctions no Windows com remoção segura antes do `remove_dir_all`; symlinks + `bwrap --unshare-net` no Linux).
   - Endurece `config/default/permissions.json` removendo `@minecraft/server-admin` e nunca permitindo `@minecraft/server-net`.
   - Isola `APPDATA`/`LOCALAPPDATA`/`USERPROFILE`/`HOME` por execução.
   - Roda sempre em sequência: original 2× (descarta ruído espontâneo) e otimizado 1×.
   - Se o teste reprovar, desativa etapas uma a uma (`.brarchive` → `png` → `json`) até encontrar a melhor versão aprovada ou devolver o original.
4. **Zero novas dependências externas:** `crates/servidor` usa apenas `nucleo`, `serde` e `serde_json` já presentes no `Cargo.lock`.
