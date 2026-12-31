# Addons de exemplo (Etapa 1)

Todos os arquivos desta pasta foram criados por nós exclusivamente para testes locais. Não há conteúdo de terceiros nem arquivos da Mojang.

- `exemplo_basico.mcpack`: pack simples (sem scripts) com comentários JSON, BOM UTF-8, `0.0` float, `//` dentro de string e PNG com transparência e RGB oculto.
- `exemplo_aninhado.mcaddon`: addon com dois `.mcpack` internos para testar preservação da estrutura aninhada.

Exemplo de uso local:

```powershell
.\target\release\bot-otimizador.exe otimizar testes\addons\exemplo_basico.mcpack --saida saida\exemplo_otim.mcpack --relatorio saida\relatorio.md --config config.toml
```
