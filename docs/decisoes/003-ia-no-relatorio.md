# 003 — Resumo opcional por IA usando apenas resultados estruturados

- **Data:** 31/12/2026
- **Status:** Aceita (aprovada pelo usuário)

## Decisão
Adicionar suporte opcional em `crates/app/src/ia.rs` (seção `[ia]` em `config.toml`) para chamar uma API **OpenAI-compatível** (`POST {base_url}/chat/completions`) após o término do `executor`, usando apenas um JSON enxuto de métricas/resultados extraído de `Relatorio`.

## Motivo e garantias
1. **Nenhum arquivo do addon sai da máquina:** scripts, JSONs, imagens, sons e o `.mcaddon`/`.mcpack` nunca são lidos pelo módulo `ia.rs`.
2. **Privacidade por padrão:** `enviar_nomes_arquivos = false` envia somente contagens, tamanhos, status das etapas e números do BDS.
3. **Zero novas dependências:** reutiliza `hyper`, `hyper-util`, `hyper-rustls`, `http`, `http-body-util`, `rustls` e `serde_json` já presentes no grafo.
4. **Defesa contra *prompt injection* e segurança:**
   - Chave lida apenas de `AI_API_KEY` no ambiente (nunca do `config.toml`, nunca passada ao `executor`).
   - O relatório técnico determinístico (tabelas, verificações, resultado do BDS e aviso obrigatório da Seção 8) permanece imutável; a IA escreve apenas uma seção complementar.
   - A saída da IA passa por higienização e `escapar_discord` antes de ser enviada com `AllowedMentions::default()`.
   - Falha, timeout ou ausência de chave fazem fallback automático para o relatório normal.
