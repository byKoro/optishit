//! Recomprime PNG sem perda, uma imagem por vez, com `optimize_alpha = false`.
//!
//! Mantem intactos TGA, JPG, PNG 16-bit, PNG com perfil de cor (`iCCP`), APNG,
//! imagens acima do limite de dimensao e qualquer arquivo que o decodificador nao leia com certeza.

use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;

use oxipng::{Options, StripChunks, optimize_from_memory};
use png::{BitDepth, Decoder};

use crate::pacote::{TipoArquivo, construir_inventario};
use crate::verificar::decodificar_png_rgba8;
use crate::{
    ContextoEtapa, ErroNucleo, EtapaOtimizacao, Gravidade, Problema, ResultadoEtapa, StatusEtapa,
    TipoEvidencia,
};

pub struct EtapaPng;

/// Variante de recompressao PNG sem perda com suporte ao modo `maximo` (Etapa 5).
pub struct EtapaPngComOpcoes {
    pub maximo: bool,
}

impl EtapaOtimizacao for EtapaPng {
    fn nome(&self) -> &'static str {
        "png_sem_perda"
    }

    fn executar(&self, ctx: &mut ContextoEtapa<'_>) -> Result<ResultadoEtapa, ErroNucleo> {
        EtapaPngComOpcoes { maximo: false }.executar(ctx)
    }
}

impl EtapaOtimizacao for EtapaPngComOpcoes {
    fn nome(&self) -> &'static str {
        "png_sem_perda"
    }

    fn executar(&self, ctx: &mut ContextoEtapa<'_>) -> Result<ResultadoEtapa, ErroNucleo> {
        let inventario = construir_inventario(ctx.pasta_trabalho)?;
        let mut bytes_antes = 0u64;
        let mut bytes_depois = 0u64;
        let mut alterados = 0usize;
        let mut pulados = 0usize;
        let mut observacoes = Vec::new();
        let mut modificados_caminhos = Vec::new();

        // Sem perda, sem Zopfli e preservando TODOS os metadados e RGB oculto.
        let mut opts = if self.maximo {
            Options::max_compression()
        } else {
            Options::from_preset(4)
        };
        opts.optimize_alpha = false;
        opts.strip = StripChunks::None;

        for item in inventario
            .itens
            .iter()
            .filter(|i| i.tipo == TipoArquivo::Png)
        {
            let caminho = ctx.pasta_trabalho.join(&item.caminho);
            let orig_len = item.tamanho_bytes;
            bytes_antes = bytes_antes.saturating_add(orig_len);

            // 1. Le apenas o cabecalho antes de alocar buffer de pixels
            let cabecalho_ok = inspecionar_cabecalho_png(&caminho, ctx.limites);
            let deve_pular_motivo = match cabecalho_ok {
                Ok(None) => None,
                Ok(Some(motivo)) => Some(motivo),
                Err(msg) => {
                    ctx.problemas.push(Problema {
                        gravidade: Gravidade::Baixa,
                        arquivo: item.caminho.clone(),
                        evidencia: TipoEvidencia::Estatica,
                        detalhe: format!("PNG não pôde ser lido com segurança: {msg}"),
                        motivo: "A imagem foi mantida intacta para evitar erro visual.".to_string(),
                        sugestao:
                            "Verifique se o arquivo não está corrompido ou em formato inesperado."
                                .to_string(),
                    });
                    Some("cabeçalho inválido".to_string())
                }
            };

            if let Some(motivo) = deve_pular_motivo {
                bytes_depois = bytes_depois.saturating_add(orig_len);
                pulados += 1;
                if motivo.contains("dimensões") {
                    ctx.problemas.push(Problema {
                        gravidade: Gravidade::Media,
                        arquivo: item.caminho.clone(),
                        evidencia: TipoEvidencia::Estatica,
                        detalhe: motivo,
                        motivo: "Imagem acima do limite configurado; não foi decodificada."
                            .to_string(),
                        sugestao: "Redimensione a textura se não precisar de resolução tão alta."
                            .to_string(),
                    });
                }
                continue;
            }

            // 2. Processa estritamente uma imagem por vez
            let orig_bytes =
                fs::read(&caminho).map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
            let orig_rgba = match decodificar_png_rgba8(
                &orig_bytes,
                ctx.limites.max_largura_imagem,
                ctx.limites.max_altura_imagem,
            ) {
                Ok(px) => px,
                Err(e) => {
                    bytes_depois = bytes_depois.saturating_add(orig_len);
                    pulados += 1;
                    ctx.problemas.push(Problema {
                        gravidade: Gravidade::Baixa,
                        arquivo: item.caminho.clone(),
                        evidencia: TipoEvidencia::Estatica,
                        detalhe: format!("Falha ao decodificar PNG original: {e}"),
                        motivo: "A imagem foi mantida intacta.".to_string(),
                        sugestao: "Reexporte a textura em PNG 8-bit padrão.".to_string(),
                    });
                    continue;
                }
            };

            let opt_bytes = match optimize_from_memory(&orig_bytes, &opts) {
                Ok(b) => b,
                Err(e) => {
                    bytes_depois = bytes_depois.saturating_add(orig_len);
                    pulados += 1;
                    observacoes.push(format!("PNG '{}' ignorado pelo oxipng: {e}", item.caminho));
                    continue;
                }
            };

            if opt_bytes.len() >= orig_bytes.len() {
                bytes_depois = bytes_depois.saturating_add(orig_len);
                pulados += 1;
                continue;
            }

            // 3. Verifica igualdade byte a byte dos pixels RGBA (incluindo RGB oculto onde A == 0)
            let opt_rgba = match decodificar_png_rgba8(
                &opt_bytes,
                ctx.limites.max_largura_imagem,
                ctx.limites.max_altura_imagem,
            ) {
                Ok(px) => px,
                Err(e) => {
                    bytes_depois = bytes_depois.saturating_add(orig_len);
                    pulados += 1;
                    observacoes.push(format!(
                        "PNG '{}' revertido: saída não pôde ser decodificada ({e})",
                        item.caminho
                    ));
                    continue;
                }
            };

            if orig_rgba != opt_rgba {
                bytes_depois = bytes_depois.saturating_add(orig_len);
                pulados += 1;
                observacoes.push(format!(
                    "PNG '{}' revertido: pixels RGBA divergiram do original",
                    item.caminho
                ));
                continue;
            }

            fs::write(&caminho, &opt_bytes)
                .map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
            bytes_depois = bytes_depois.saturating_add(opt_bytes.len() as u64);
            alterados += 1;
            modificados_caminhos.push(item.caminho.clone());
        }

        // Re-verificacao final da etapa contra o original imutavel
        for rel in &modificados_caminhos {
            let orig = fs::read(ctx.pasta_original.join(rel))
                .map_err(|e| ErroNucleo::io(format!("original {rel}"), e))?;
            let novo = fs::read(ctx.pasta_trabalho.join(rel))
                .map_err(|e| ErroNucleo::io(format!("trabalho {rel}"), e))?;
            if let Err(e) = crate::verificar::verificar_png_rgba(
                &orig,
                &novo,
                ctx.limites.max_largura_imagem,
                ctx.limites.max_altura_imagem,
            ) {
                for r in &modificados_caminhos {
                    let _ = fs::copy(ctx.pasta_original.join(r), ctx.pasta_trabalho.join(r));
                }
                observacoes.push(format!("Etapa revertida: falha em '{rel}': {e}"));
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

        if alterados == 0 && pulados == 0 {
            observacoes.push("Nenhum arquivo PNG encontrado.".to_string());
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

pub(crate) fn inspecionar_cabecalho_png(
    caminho: &Path,
    limites: &crate::Limites,
) -> Result<Option<String>, String> {
    let file = File::open(caminho).map_err(|e| e.to_string())?;
    let decoder = Decoder::new(BufReader::new(file));
    let reader = decoder.read_info().map_err(|e| e.to_string())?;
    let info = reader.info();

    if info.width == 0 || info.height == 0 {
        return Err("dimensões zero".to_string());
    }
    if info.width > limites.max_largura_imagem || info.height > limites.max_altura_imagem {
        return Ok(Some(format!(
            "dimensões {}x{} excedem o limite {}x{}",
            info.width, info.height, limites.max_largura_imagem, limites.max_altura_imagem
        )));
    }
    if info.bit_depth == BitDepth::Sixteen {
        return Ok(Some("PNG de 16 bits mantido intacto".to_string()));
    }
    if info.icc_profile.is_some() {
        return Ok(Some(
            "PNG com perfil de cor (iCCP) mantido intacto".to_string(),
        ));
    }
    if info.animation_control().is_some() {
        return Ok(Some("PNG animado (APNG) mantido intacto".to_string()));
    }
    Ok(None)
}
