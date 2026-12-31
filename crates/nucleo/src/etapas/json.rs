//! Tokenizador JSON/JSONC proprio e etapa de remocao de espacos, comentarios e BOM.
//!
//! NUNCA usa `serde_json::Value` para regravar o JSON (isso converteria `0.0` em `0`
//! e quebraria propriedades de entidade no Bedrock). Os tokens numericos sao mantidos
//! exatamente como texto literal.

use std::fs;
use std::path::Path;

use crate::pacote::{TipoArquivo, construir_inventario};
use crate::verificar::verificar_json;
use crate::{
    ContextoEtapa, ErroNucleo, EtapaOtimizacao, Gravidade, Problema, ResultadoEtapa, StatusEtapa,
    TipoEvidencia,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenJson {
    AbreObj,
    FechaObj,
    AbreArr,
    FechaArr,
    DoisPontos,
    Virgula,
    String(String),
    Numero(String),
    True,
    False,
    Null,
}

#[derive(Debug, Clone)]
pub struct TokenizacaoJson {
    pub tinha_bom: bool,
    pub tokens: Vec<TokenJson>,
}

/// Remove BOM e comentarios para leitura de manifestos sem perder precisao de numeros.
pub fn limpar_json_para_leitura(
    texto: &str,
    max_profundidade: usize,
) -> Result<String, ErroNucleo> {
    let tok = tokenizar_json(texto, max_profundidade)?;
    Ok(serializar_tokens_minificado(&tok.tokens))
}

/// Tokeniza JSON ou JSONC (aceita BOM, `//` e `/* */`), respeitando strings e limite de profundidade.
pub fn tokenizar_json(texto: &str, max_profundidade: usize) -> Result<TokenizacaoJson, ErroNucleo> {
    let (tinha_bom, sem_bom) = match texto.strip_prefix('\u{FEFF}') {
        Some(resto) => (true, resto),
        None => (false, texto),
    };

    let bytes = sem_bom.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut profundidade = 0usize;
    let mut tokens = Vec::new();

    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' | b'\n' => {
                i += 1;
            }
            b'/' => {
                if i + 1 >= len {
                    return Err(ErroNucleo::Json(
                        "barra '/' inesperada no final".to_string(),
                    ));
                }
                match bytes[i + 1] {
                    b'/' => {
                        i += 2;
                        while i < len && bytes[i] != b'\n' {
                            i += 1;
                        }
                    }
                    b'*' => {
                        i += 2;
                        let mut fechou = false;
                        while i + 1 < len {
                            if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                                i += 2;
                                fechou = true;
                                break;
                            }
                            i += 1;
                        }
                        if !fechou {
                            return Err(ErroNucleo::Json(
                                "comentário '/*' sem fechamento".to_string(),
                            ));
                        }
                    }
                    _ => {
                        return Err(ErroNucleo::Json(format!(
                            "caractere '/' inválido na posição {i}"
                        )));
                    }
                }
            }
            b'{' => {
                profundidade += 1;
                if profundidade > max_profundidade {
                    return Err(ErroNucleo::LimiteExcedido(format!(
                        "profundidade JSON excedeu o limite ({max_profundidade})"
                    )));
                }
                tokens.push(TokenJson::AbreObj);
                i += 1;
            }
            b'}' => {
                profundidade = profundidade
                    .checked_sub(1)
                    .ok_or_else(|| ErroNucleo::Json("chave '}' sem abertura".to_string()))?;
                tokens.push(TokenJson::FechaObj);
                i += 1;
            }
            b'[' => {
                profundidade += 1;
                if profundidade > max_profundidade {
                    return Err(ErroNucleo::LimiteExcedido(format!(
                        "profundidade JSON excedeu o limite ({max_profundidade})"
                    )));
                }
                tokens.push(TokenJson::AbreArr);
                i += 1;
            }
            b']' => {
                profundidade = profundidade
                    .checked_sub(1)
                    .ok_or_else(|| ErroNucleo::Json("colchete ']' sem abertura".to_string()))?;
                tokens.push(TokenJson::FechaArr);
                i += 1;
            }
            b':' => {
                tokens.push(TokenJson::DoisPontos);
                i += 1;
            }
            b',' => {
                tokens.push(TokenJson::Virgula);
                i += 1;
            }
            b'"' => {
                let inicio = i;
                i += 1;
                let mut fechou = false;
                while i < len {
                    let c = bytes[i];
                    if c == b'\\' {
                        if i + 1 >= len {
                            return Err(ErroNucleo::Json(
                                "escape incompleto em string".to_string(),
                            ));
                        }
                        i += 2;
                    } else if c == b'"' {
                        i += 1;
                        fechou = true;
                        break;
                    } else if c < 0x20 {
                        return Err(ErroNucleo::Json(format!(
                            "caractere de controle em string na posição {i}"
                        )));
                    } else {
                        i += 1;
                    }
                }
                if !fechou {
                    return Err(ErroNucleo::Json("string sem fechamento".to_string()));
                }
                tokens.push(TokenJson::String(sem_bom[inicio..i].to_string()));
            }
            b'-' | b'0'..=b'9' => {
                let inicio = i;
                if bytes[i] == b'-' {
                    i += 1;
                    if i >= len || !bytes[i].is_ascii_digit() {
                        return Err(ErroNucleo::Json(format!(
                            "número inválido na posição {inicio}"
                        )));
                    }
                }
                if bytes[i] == b'0' {
                    i += 1;
                } else {
                    while i < len && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < len && bytes[i] == b'.' {
                    i += 1;
                    if i >= len || !bytes[i].is_ascii_digit() {
                        return Err(ErroNucleo::Json(format!(
                            "fração numérica inválida na posição {inicio}"
                        )));
                    }
                    while i < len && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
                    i += 1;
                    if i < len && (bytes[i] == b'+' || bytes[i] == b'-') {
                        i += 1;
                    }
                    if i >= len || !bytes[i].is_ascii_digit() {
                        return Err(ErroNucleo::Json(format!(
                            "expoente numérico inválido na posição {inicio}"
                        )));
                    }
                    while i < len && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                // Preserva o texto literal exato (ex.: "0.0" permanece "0.0")
                tokens.push(TokenJson::Numero(sem_bom[inicio..i].to_string()));
            }
            b't' => {
                if sem_bom[i..].starts_with("true") {
                    tokens.push(TokenJson::True);
                    i += 4;
                } else {
                    return Err(ErroNucleo::Json(format!("token inválido na posição {i}")));
                }
            }
            b'f' => {
                if sem_bom[i..].starts_with("false") {
                    tokens.push(TokenJson::False);
                    i += 5;
                } else {
                    return Err(ErroNucleo::Json(format!("token inválido na posição {i}")));
                }
            }
            b'n' => {
                if sem_bom[i..].starts_with("null") {
                    tokens.push(TokenJson::Null);
                    i += 4;
                } else {
                    return Err(ErroNucleo::Json(format!("token inválido na posição {i}")));
                }
            }
            _ => {
                return Err(ErroNucleo::Json(format!(
                    "caractere inesperado 0x{b:02X} na posição {i}"
                )));
            }
        }
    }

    if profundidade != 0 {
        return Err(ErroNucleo::Json(
            "chaves ou colchetes sem fechamento".to_string(),
        ));
    }

    Ok(TokenizacaoJson { tinha_bom, tokens })
}

/// Concatena os tokens em JSON compacto sem espacos, preservando strings e numeros literais.
pub fn serializar_tokens_minificado(tokens: &[TokenJson]) -> String {
    let mut saida = String::new();
    for tok in tokens {
        match tok {
            TokenJson::AbreObj => saida.push('{'),
            TokenJson::FechaObj => saida.push('}'),
            TokenJson::AbreArr => saida.push('['),
            TokenJson::FechaArr => saida.push(']'),
            TokenJson::DoisPontos => saida.push(':'),
            TokenJson::Virgula => saida.push(','),
            TokenJson::String(s) | TokenJson::Numero(s) => saida.push_str(s),
            TokenJson::True => saida.push_str("true"),
            TokenJson::False => saida.push_str("false"),
            TokenJson::Null => saida.push_str("null"),
        }
    }
    saida
}

/// Etapa que remove espacos, comentarios e BOM de arquivos `.json` sem alterar dados nem numeros.
pub struct EtapaJson;

impl EtapaOtimizacao for EtapaJson {
    fn nome(&self) -> &'static str {
        "json_minificar"
    }

    fn executar(&self, ctx: &mut ContextoEtapa<'_>) -> Result<ResultadoEtapa, ErroNucleo> {
        let inventario = construir_inventario(ctx.pasta_trabalho)?;
        let mut bytes_antes = 0u64;
        let mut bytes_depois = 0u64;
        let mut alterados = 0usize;
        let mut pulados = 0usize;
        let mut observacoes = Vec::new();
        let mut modificados_caminhos = Vec::new();

        for item in inventario
            .itens
            .iter()
            .filter(|i| i.tipo == TipoArquivo::Json)
        {
            let caminho = ctx.pasta_trabalho.join(&item.caminho);
            let orig_bytes =
                fs::read(&caminho).map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
            let orig_len = orig_bytes.len() as u64;
            bytes_antes = bytes_antes.saturating_add(orig_len);

            let orig_str = match std::str::from_utf8(&orig_bytes) {
                Ok(s) => s,
                Err(_) => {
                    bytes_depois = bytes_depois.saturating_add(orig_len);
                    pulados += 1;
                    ctx.problemas.push(Problema {
                        gravidade: Gravidade::Media,
                        arquivo: item.caminho.clone(),
                        evidencia: TipoEvidencia::Estatica,
                        detalhe: "JSON não está em UTF-8 válido".to_string(),
                        motivo: "O arquivo foi mantido intacto para evitar corrupção.".to_string(),
                        sugestao: "Salve o arquivo em UTF-8 sem BOM.".to_string(),
                    });
                    continue;
                }
            };

            let tok = match tokenizar_json(orig_str, ctx.limites.max_profundidade_json) {
                Ok(t) => t,
                Err(e) => {
                    bytes_depois = bytes_depois.saturating_add(orig_len);
                    pulados += 1;
                    ctx.problemas.push(Problema {
                        gravidade: Gravidade::Media,
                        arquivo: item.caminho.clone(),
                        evidencia: TipoEvidencia::Estatica,
                        detalhe: format!("JSON inválido ou acima do limite: {e}"),
                        motivo: "O arquivo foi mantido intacto.".to_string(),
                        sugestao: "Revise a sintaxe do JSON antes de empacotar.".to_string(),
                    });
                    continue;
                }
            };

            if tok.tinha_bom {
                ctx.problemas.push(Problema {
                    gravidade: Gravidade::Baixa,
                    arquivo: item.caminho.clone(),
                    evidencia: TipoEvidencia::Estatica,
                    detalhe: "Arquivo JSON possui UTF-8 BOM".to_string(),
                    motivo: "Algumas ferramentas e versões do Bedrock podem falhar ao ler BOM."
                        .to_string(),
                    sugestao: "Salve os arquivos JSON em UTF-8 sem BOM.".to_string(),
                });
            }

            let minificado = serializar_tokens_minificado(&tok.tokens);
            let novo_bytes = minificado.as_bytes();

            // Valida com serde_json (arbitrary_precision) antes de gravar (recusa trailing commas etc.)
            if let Err(e) =
                verificar_json(&orig_bytes, novo_bytes, ctx.limites.max_profundidade_json)
            {
                bytes_depois = bytes_depois.saturating_add(orig_len);
                pulados += 1;
                ctx.problemas.push(Problema {
                    gravidade: Gravidade::Media,
                    arquivo: item.caminho.clone(),
                    evidencia: TipoEvidencia::Estatica,
                    detalhe: format!("JSON não pôde ser validado de forma estrita: {e}"),
                    motivo: "Pode conter vírgula sobrando (trailing comma) ou erro de sintaxe; mantido intacto.".to_string(),
                    sugestao: "Corrija o arquivo para JSON estrito (sem vírgula antes de '}' ou ']').".to_string(),
                });
                continue;
            }

            let deve_gravar = (novo_bytes.len() as u64) < orig_len;
            if deve_gravar {
                fs::write(&caminho, novo_bytes)
                    .map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
                bytes_depois = bytes_depois.saturating_add(novo_bytes.len() as u64);
                alterados += 1;
                modificados_caminhos.push(item.caminho.clone());
            } else {
                bytes_depois = bytes_depois.saturating_add(orig_len);
                pulados += 1;
            }
        }

        // Re-verificacao final da etapa contra a copia original imutavel
        for rel in &modificados_caminhos {
            let orig = fs::read(ctx.pasta_original.join(rel))
                .map_err(|e| ErroNucleo::io(format!("original {rel}"), e))?;
            let novo = fs::read(ctx.pasta_trabalho.join(rel))
                .map_err(|e| ErroNucleo::io(format!("trabalho {rel}"), e))?;
            if let Err(e) = verificar_json(&orig, &novo, ctx.limites.max_profundidade_json) {
                // Rollback completo da etapa
                restaurar_arquivos(
                    ctx.pasta_original,
                    ctx.pasta_trabalho,
                    &modificados_caminhos,
                )?;
                observacoes.push(format!(
                    "Etapa revertida: verificação falhou em '{rel}': {e}"
                ));
                return Ok(ResultadoEtapa {
                    nome: self.nome().to_string(),
                    status: StatusEtapa::Revertida,
                    bytes_antes,
                    bytes_depois: bytes_antes,
                    arquivos_alterados: 0,
                    arquivos_pulados: alterados + pulados,
                    observacoes,
                });
            }
        }

        if alterados == 0 && pulados > 0 {
            observacoes.push("Nenhum arquivo JSON pôde ser reduzido.".to_string());
        } else if alterados == 0 {
            observacoes.push("Nenhum arquivo JSON encontrado.".to_string());
        }

        Ok(ResultadoEtapa {
            nome: self.nome().to_string(),
            status: if alterados > 0 {
                StatusEtapa::Aplicada
            } else {
                StatusEtapa::Pulada
            },
            bytes_antes,
            bytes_depois,
            arquivos_alterados: alterados,
            arquivos_pulados: pulados,
            observacoes,
        })
    }
}

fn restaurar_arquivos(
    pasta_original: &Path,
    pasta_trabalho: &Path,
    caminhos: &[String],
) -> Result<(), ErroNucleo> {
    for rel in caminhos {
        let src = pasta_original.join(rel);
        let dst = pasta_trabalho.join(rel);
        fs::copy(&src, &dst).map_err(|e| ErroNucleo::io(format!("restaurar {rel}"), e))?;
    }
    Ok(())
}
