# 004 — Etapa 3: Análise AST (`oxc_parser`) e junção segura de scripts (`esbuild`)

- **Data:** 31/12/2026
- **Status:** Aceita

## Decisões
1. **Versões fixadas:**
   - `oxc_parser`, `oxc_ast`, `oxc_ast_visit`, `oxc_allocator`, `oxc_span` = `0.160.0` (MSRV `1.98.0`, compatível com `rustc 1.99.1`; a `0.165.1` exigia `rustc 1.100` via `smallvec 2.0.0`). Sem `rayon`.
   - `esbuild` = `0.28.2` (executável standalone, sem exigir Node na máquina; configurado via `[caminhos] esbuild`).
2. **Guardrails obrigatórios (Seção 4.1):**
   - Nunca usa `--minify` nem `--minify-syntax`.
   - Mantém `--external:@minecraft/*`, `--ignore-annotations`, `--legal-comments=inline` e `--tsconfig-raw={}`.
   - Bloqueia junção se houver `import()` dinâmico com caminho variável, `import.meta`, `eval`, `new Function`, `.constructor(...)`, erro de sintaxe ou divergência de maiúsculas/minúsculas em import relativo.
   - Usa apenas `--minify-whitespace` quando há `.name`, `constructor.name` ou `.toString()`.
   - Remove `.js` antigos somente quando `--metafile` confirma que **todos** entraram no bundle.
   - Detecta e reporta possível inclusão de `@minecraft/vanilla-data`.
3. **Regra da Seção 8 (rollback e BDS):**
   - A análise AST somente-leitura sempre roda e reporta problemas.
   - A modificação/junção de scripts só é aplicada quando o BDS está disponível para validar antes/depois, e no rollback a etapa de scripts é **a primeira** a ser desativada.
