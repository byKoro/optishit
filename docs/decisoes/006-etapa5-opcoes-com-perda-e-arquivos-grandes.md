# Decisão 006 — Etapa 5: Opções com perda, modo máximo e arquivos grandes

- **Data:** 2026-12-31
- **Status:** Aceita

## Decisões
1. **Zero crates novas:**
   - Quantização para paleta de 256 cores implementada em Rust puro (Median Cut em espaço RGBA pré-multiplicado, 3 baldes disjuntos `A==0`, `1..=254`, `A==255`, **sem pontilhado**).
   - Redimensionamento de `pack_icon.png` para até `128×128` implementado em Rust puro (média de área pré-multiplicada preservando proporção).
   - Conversão de áudio `.ogg` usa `ffmpeg` externo com `-ac 1 -c:a libvorbis -q:a 2 -map_metadata -1 -threads 1` (e pula graciosamente se `ffmpeg` não existir).
   - Token imprevisível de 32 hex chars para `[arquivos_grandes]` usa dois `RandomState` da `std` + timestamp/PID/contador atômico.
2. **Sem perda por padrão:** todas as opções com perda (`paleta_256`, `icone_128`, `audio_ogg_mono`) e o modo `maximo` (`oxipng::Options::max_compression()` + 7-Zip `-mfb=258 -mpass=15 -mmt=off`) vêm **desligados** por padrão e exigem ativação explícita do usuário.
3. **Amostras obrigatórias antes/depois:** quando uma etapa com perda reduz pelo menos um arquivo, a maior economia de cada categoria grava um par `amostra_*_antes.*` / `amostra_*_depois.*` para inspeção visual/auditiva antes de publicar.
4. **Agregação por nome de API na comparação de chamadas/tick:** `comparar_chamadas_por_tick` soma chamadas por nome de função nativa (`::`) em cada execução antes de comparar, eliminando o falso positivo quando 40 módulos `.js` são reunidos em um único `index.js`.

## Descartado
- Ativar perda automaticamente ou usar pontilhado na quantização (viola Seção 4.3).
- Adicionar crates de quantização/imagem/RNG ao `Cargo.lock`.
