# Decisão 005 — Etapa 4: Desempenho (`.cpuprofile`, `.mcstats`, Beta APIs e `/analisar`)

- **Data:** 2026-12-31
- **Status:** Aceita

## Decisões
1. **Reaproveitar `flate2` já presente no `Cargo.lock`:** o `zip 9.10.1` (`deflate-flate2-zlib-rs`) já traz `flate2 1.2.0` com `zlib-rs`. Referenciá-lo em `crates/servidor/Cargo.toml` adiciona **0 crates novas**. Base64 foi implementado em ~30 linhas de Rust puro em `crates/servidor/src/mcstats.rs`.
2. **Dois packs de medição separados (`pack_medicao/registro` e `pack_medicao/desempenho`):**
   - `registro` (`__optishit_registro.js`, sem APIs beta) roda em mundo limpo sem experimentos, provando que o addon carrega como o jogador usa e medindo ritmo via `Date.now()`.
   - `desempenho` (`__optishit_medicao.js`, com `@minecraft/debug-utilities` e `@minecraft/server-gametest` beta) roda apenas no cenário beta do `/analisar` com `SimulatedPlayer` (`OptishitSim`), até 4 entidades/blocos/itens customizados e `collectRuntimeStats()`.
3. **Patch NBT mínimo em `level.dat`:** para habilitar `gametest` (APIs beta) no mundo de cenário, inserimos `TAG_Byte("gametest") = 1` em `experiments`, marcamos `experiments_ever_used = 1` e `saved_with_toggled_experiments = 1`, e atualizamos o tamanho LE em `level.dat[4..8]`.
4. **Filtro rigoroso no `.cpuprofile`:** frames internos (`__optishit_registro.js`, `__optishit_medicao.js`, `(idle)`, `<anonymous>`) são ignorados e lacunas `timeDelta > 20 ms` são contabilizadas separadamente como tempo ocioso (nunca atribuídas à função seguinte).
5. **Leitura tolerante de `.mcstats`:** linhas truncadas/corrompidas (comuns no último bloco ao encerrar o BDS) são ignoradas silenciosamente sem falhar a análise.
6. **Cache numérico da base sem addon:** por versão do BDS, gravamos apenas métricas numéricas (`level_tick`, `script_tick`, `pico_memoria_mb`) em `dir_cache_base`, evitando repetir o mundo vazio a cada pedido.
7. **Separação `/otimizar` × `/analisar`:**
   - `/otimizar`: janela curta (`ticks_otimizar = 200`), original ×2 e otimizado ×1, compara chamadas/tick e inscrições de eventos sem julgar tempo.
   - `/analisar`: janela longa (`ticks_analisar = 600`), pares alternados (`pares_analisar = 3`), julga piora apenas acima de `15%` na média ou `25%` no `p99` (com piso de ruído de `100 µs`) e executa o cenário com jogador simulado.

## Descartado
- Adicionar crate externa de base64 ou parser NBT completo (desnecessário para um único campo `gametest`).
- Usar o mesmo mundo com experimentos beta para validar carregamento padrão do addon (mascararia erros de addon sem experimento).
