# AGENTS.md — Regras do Bot Otimizador de Addons (Minecraft Bedrock)

Releia este arquivo no início de cada tarefa. Estas regras são obrigatórias.

## 1. Regras que valem sempre

1. **Não quebrar vale mais do que diminuir.** Toda etapa tem uma verificação. Se ela falhar, desfaça só aquela etapa. Se nada passar, devolva o original e explique.
2. **O addon é de um desconhecido.** Trate zip, JSON, imagens e scripts como hostis. Nada dele roda fora do isolamento da seção 6.
3. **Sem perda por padrão.** O que muda pixel, som ou número só acontece se o usuário pedir.
4. **Não adivinhar.** Sem o código-fonte, mudança de lógica vira sugestão no relatório, nunca edição automática.
5. **Não prometer o que não foi testado.** O relatório diz o que o servidor não consegue provar.
6. **O executável da Mojang não é alterado nem redistribuído.**
7. **Leveza é requisito.** O bot vai rodar em uma máquina bem barata (meta: < 30 MB parado, 2 GB RAM total no host). Toda escolha considera memória, disco e processador, e o consumo é medido em cada etapa.
8. **Não desviar da arquitetura.** A linguagem, as ferramentas, as pastas e as dependências abaixo são fixas. Para mudar ou acrescentar algo, pare, explique o motivo e o custo, e espere aprovação.
9. **Trabalhe em etapas.** Ao fim de cada uma, rode os testes, mostre o resultado e espere aprovação.

## 2. Arquitetura, ferramentas e pastas

### Fluxo
1. Usuário usa `/otimizar` com anexo `.mcaddon` ou `.mcpack` e escolhe a compatibilidade.
2. Bot responde em até 3 s com a posição na fila e processa **um addon por vez**.
3. Processo `executor` isolado extrai com limites, valida e faz o inventário.
4. Etapas de otimização rodam uma a uma, cada uma com sua verificação e rollback individual.
5. Na Etapa 2+: testa original e otimizado no servidor Bedrock isolado.
6. Devolve o arquivo, resumo curto e relatório `.md` em anexo (separados se perto de 25 MiB).
7. Tudo é apagado (inclusive em erro).

### Ferramentas fixas (Etapa 1+)
- **Binário único em Rust** com subcomandos: `bot`, `otimizar <arquivo>` e `executor`.
- **Discord:** `twilight-gateway`, `twilight-http` e `twilight-model` `0.18.0`, sem cache e sem intents extras (`Intents::empty()`).
- **Assíncrono:** `tokio` `1.55.1` em **uma thread só** (proibido `rt-multi-thread`).
- **Leitura de zip:** `zip` `9.10.1` (`default-features = false`, somente `deflate-flate2-zlib-rs`).
- **Gravação do zip final:** 7-Zip CLI (`7zz` no Linux, `7z.exe` no Windows) com `-tzip -mm=Deflate -mx=9`.
- **PNG:** `oxipng` `10.2.1` (`default-features = false`, biblioteca pura) e `png` `0.18.1` (`zlib-rs`).
- **JSON:** tokenizador próprio + `serde_json` `1.0.158` (`arbitrary_precision`) apenas para verificação.
- **Scripts (Etapa 3):** `oxc_parser` (só leitura) + `esbuild` (só quando necessário).
- **Isolamento (produção):** `bubblewrap` + limites do `systemd`.
- **Perfil release:** `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = true`.
- **Download de anexos:** reaproveitar `hyper`/`hyper-util`/`hyper-rustls`/`http`/`http-body-util` já presentes no grafo (proibido `reqwest`).
- **Configuração:** parser TOML próprio sem dependência extra.

### Mapa de pastas
```
AGENTS.md              regras deste projeto, lidas antes de cada tarefa
Cargo.toml
config.exemplo.toml    limites e caminhos, sem segredos
crates/
  nucleo/src/          biblioteca pura: não conhece Discord nem servidor
    pacote/            extração segura, manifesto, inventário, zip final
    etapas/            json.rs, png.rs (futuro: scripts.rs, brarchive.rs)
    verificar/         comparações de integridade
    problemas/         uma regra por arquivo
    relatorio/         dados, texto do Discord e .md
  servidor/src/        (Etapa 2+) BDS isolado, mundo, log, perfil e .mcstats
  app/src/             main.rs, config.rs, bot/, fila.rs, executor.rs
testes/addons/         addons pequenos criados por nós, bons e quebrados
docs/decisoes/         notas das decisões
implantar/             serviço do systemd e instruções de instalação
```

### Limites entre as partes
- `app` usa `servidor` e `nucleo`. `servidor` usa `nucleo`. `nucleo` não usa nenhum dos dois.
- Só `app/bot` fala com o Discord. Só `servidor` abre o BDS.
- O bot nunca abre o addon: passa o caminho ao `executor` e recebe JSON validado como não confiável.
- **O token nunca chega ao `executor`.**
- Toda otimização implementa `EtapaOtimizacao`: recebe pasta, aplica, verifica e devolve ganho ou motivo de reversão.
- Todo problema implementa `RegraProblema`: recebe inventário/medidas e devolve itens.
- Limites e caminhos vêm da configuração, nunca soltos no código.

## 3. Proibições técnicas (Seção 4)

- **Scripts (Etapa 3):**
  - Nunca use `--minify` nem `--minify-syntax` no `esbuild`.
  - Sempre mantenha `--external:@minecraft/*`.
  - Não junte se houver `import()` dinâmico variável, `import.meta`, `eval` ou `new Function`.
  - Se houver `.name` de função/classe, `constructor.name` ou `toString()` de função, minifique só espaços.
  - Nunca rode `npm install`, scripts de `package.json` nem código do usuário fora do isolamento.
  - Mantenha comentários de licença.
- **JSON:**
  - Nunca use `JSON.parse` seguido de `JSON.stringify` para gravar (`0.0` vira `0` e quebra entidades no Bedrock).
  - Respeite strings: `//` e `/* */` dentro de `"..."` não são comentários.
  - Aceite BOM e comentários na entrada; grave UTF-8 sem BOM.
  - Preserve exatamente o texto dos números.
  - JSON inválido ou que excede profundidade máxima fica **intacto** e entra no relatório.
  - Não altere `.lang`, `.mcfunction` nem `.mcstructure`.
- **PNG:**
  - **Desligue `optimize_alpha`** (`opts.optimize_alpha = false`): nunca altere a cor escondida de pixels transparentes (`A == 0`).
  - Decodifique **uma imagem por vez**.
  - Deixe intactos TGA, JPG, PNG de 16 bits, PNG com perfil de cor (`iCCP`), APNG e imagens ilegíveis.
  - Verifique dimensões antes de decodificar.
  - Mantenha o original se não diminuir ou se qualquer pixel RGBA mudar.
- **Zip / Empacotamento:**
  - Somente `Deflate` (nunca LZMA, Zstandard ou Brotli).
  - Não altere UUIDs, versões, dependências nem `entry`.
  - Preserve a estrutura (`.mcpack`, `.mcaddon` com pastas, `.mcaddon` com `.mcpack` interno).
  - Reabra e compare todos os arquivos do zip final.

## 4. Proibições de segurança (Seção 6)

- **Zip:** recuse caminho absoluto, `..`, letra de unidade (`C:`), symlink, nome reservado do Windows (`CON`, `PRN`, `AUX`, `NUL`, `COM1`-`9`, `LPT1`-`9`) e colisão case-insensitive.
- **Zip bomb:** conte bytes reais na extração (nunca confie no tamanho declarado). Respeite limites de bytes por arquivo, bytes totais, quantidade de arquivos, proporção e profundidade de `.mcpack` interno.
- **Formato:** confira o conteúdo (assinatura zip + `manifest.json`), não a extensão. Recuse conteúdo do Marketplace/criptografado.
- **Isolamento:** no Linux use `bubblewrap` sem rede externa, FS somente leitura exceto pasta de trabalho e limites do `systemd`. Nunca passe `DISCORD_TOKEN` ao `executor`.
- **Permissões BDS (Etapa 2+):** nunca permita `@minecraft/server-net` nem `@minecraft/server-admin`.
- **Discord:**
  - Escape markdown e menções em nomes de arquivos e logs vindos do addon.
  - Desative todas as menções (`AllowedMentions::default()`).
  - Valide URL de download do anexo (apenas `https` em `cdn.discordapp.com` ou `media.discordapp.net`, sem redirecionamentos fora dessa lista).
  - Respeite `attachment_size_limit` e o limite de 25 MiB por requisição (envie separado se necessário).
  - Responda em até 3 s e trate expiração do token de interação (15 min).
  - Peça confirmação de autoria/permissão.
  - Nunca envie arquivos, scripts, texturas, sons ou o `.mcaddon`/`.mcpack` a serviços externos nem modelos de IA. Opcionalmente, quando habilitado em `[ia]` com `AI_API_KEY` apenas no ambiente (nunca repassada ao `executor`), o `app` pode enviar somente um JSON enxuto de resultados/métricas para gerar uma seção complementar de resumo, mantendo sempre o relatório técnico determinístico, escape de menções e o aviso obrigatório.
  - Apague tudo ao terminar (inclusive em erro) e mantenha varredura periódica de temporários órfãos.

## 5. Aviso obrigatório em todo relatório (Seção 8)

> "O servidor de teste não vê o jogo. Aparência, animações, sons, telas e controles não foram testados. Abra o addon em um mundo de teste antes de publicar e guarde o original."

## 6. Verificações obrigatórias a cada mudança

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test` (zero falhas, zero ignorados)
- Mudanças pequenas, um commit por assunto.
- Antes de criar arquivo novo, confirme em qual pasta do mapa acima ele entra.
