//! Regras estaticas de deteccao de imagens PNG e modelos JSON duplicados (Secao 9).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::pacote::{Inventario, ManifestoInfo, TipoArquivo};
use crate::{Gravidade, Limites, Problema, RegraProblema, TipoEvidencia};

const MIN_BYTES_DUPLICATA: u64 = 64;
const MAX_ITENS_DUPLICATAS: usize = 15;

/// Detecta texturas PNG ou modelos de geometria JSON com conteudo identico em caminhos diferentes.
pub struct RegraArquivosDuplicados;

impl RegraProblema for RegraArquivosDuplicados {
    fn analisar(
        &self,
        inventario: &Inventario,
        _manifestos: &[ManifestoInfo],
        pasta: &Path,
        _limites: &Limites,
    ) -> Vec<Problema> {
        let mut por_tamanho: BTreeMap<u64, Vec<&str>> = BTreeMap::new();
        for item in &inventario.itens {
            if item.tamanho_bytes < MIN_BYTES_DUPLICATA {
                continue;
            }
            let eh_modelo = item.tipo == TipoArquivo::Json
                && (item.caminho.contains("/models/") || item.caminho.starts_with("models/"));
            if item.tipo == TipoArquivo::Png || eh_modelo {
                por_tamanho
                    .entry(item.tamanho_bytes)
                    .or_default()
                    .push(&item.caminho);
            }
        }

        let mut out = Vec::new();
        let mut total_grupos = 0usize;

        for (tamanho, caminhos) in por_tamanho {
            if caminhos.len() < 2 {
                continue;
            }
            let mut por_hash: BTreeMap<u64, Vec<(&str, Vec<u8>)>> = BTreeMap::new();
            for cam in caminhos {
                let Ok(bytes) = fs::read(pasta.join(cam)) else {
                    continue;
                };
                let h = fnv1a_64(&bytes);
                por_hash.entry(h).or_default().push((cam, bytes));
            }
            for (_, lista) in por_hash {
                if lista.len() < 2 {
                    continue;
                }
                let mut grupos: Vec<Vec<&str>> = Vec::new();
                for (cam, bytes) in &lista {
                    let mut encaixou = false;
                    for g in &mut grupos {
                        if let Some(ref_cam) = g.first()
                            && let Some((_, ref_bytes)) = lista.iter().find(|(c, _)| c == ref_cam)
                            && ref_bytes == bytes
                        {
                            g.push(cam);
                            encaixou = true;
                            break;
                        }
                    }
                    if !encaixou {
                        grupos.push(vec![cam]);
                    }
                }
                for mut g in grupos {
                    if g.len() < 2 {
                        continue;
                    }
                    g.sort();
                    total_grupos += 1;
                    if out.len() < MAX_ITENS_DUPLICATAS {
                        let primeiro = g[0];
                        let outros = g[1..].join(", ");
                        let tipo_str = if primeiro.ends_with(".png") {
                            "Imagem PNG"
                        } else {
                            "Modelo JSON"
                        };
                        out.push(Problema {
                            gravidade: Gravidade::Info,
                            arquivo: primeiro.to_string(),
                            evidencia: TipoEvidencia::Estatica,
                            detalhe: format!(
                                "{tipo_str} duplicada ({} B) idêntica a: {outros}",
                                tamanho
                            ),
                            motivo: "Arquivos idênticos em caminhos diferentes aumentam o tamanho do pacote e o uso de recursos."
                                .to_string(),
                            sugestao: "Reutilize o mesmo arquivo/identificador se os usos forem equivalentes (não removemos automaticamente)."
                                .to_string(),
                        });
                    }
                }
            }
        }

        if total_grupos > MAX_ITENS_DUPLICATAS {
            out.push(Problema {
                gravidade: Gravidade::Info,
                arquivo: "pacote".to_string(),
                evidencia: TipoEvidencia::Estatica,
                detalhe: format!(
                    "Mais {} grupo(s) de arquivos duplicados (PNG/modelos) omitidos para manter o relatório enxuto.",
                    total_grupos - MAX_ITENS_DUPLICATAS
                ),
                motivo: "Múltiplas duplicatas reduzem o ganho de compressão e aumentam a manutenção.".to_string(),
                sugestao: "Consolide texturas e modelos idênticos manualmente.".to_string(),
            });
        }

        out
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
