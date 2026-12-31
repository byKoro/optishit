//! Regra estatica para audio Ogg Vorbis (canais estereo e taxa de amostragem alta, Secao 9).

use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::pacote::{Inventario, ManifestoInfo, TipoArquivo};
use crate::{Gravidade, Limites, Problema, RegraProblema, TipoEvidencia};

const MAX_BYTES_CABECALHO_OGG: usize = 4096;
const LIMIAR_BYTES_TAXA_ALTA: u64 = 100 * 1024;
const MAX_ITENS_AUDIO: usize = 15;

/// Informacoes basicas lidas do cabecalho de identificacao Ogg Vorbis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InfoOggVorbis {
    pub canais: u8,
    pub taxa_amostragem_hz: u32,
}

/// Le o cabecalho de identificacao Vorbis (`OggS` + `\x01vorbis`) sem dependencias extras.
pub fn ler_cabecalho_ogg_vorbis(bytes: &[u8]) -> Option<InfoOggVorbis> {
    if bytes.len() < 32 || &bytes[0..4] != b"OggS" {
        return None;
    }
    let marcador = b"\x01vorbis";
    let pos = bytes.windows(marcador.len()).position(|w| w == marcador)?;
    let base = pos + marcador.len();
    // Estrutura Vorbis I identification header apos "\x01vorbis":
    // version: u32 LE (4 bytes), audio_channels: u8 (1 byte), audio_sample_rate: u32 LE (4 bytes)
    if base + 9 > bytes.len() {
        return None;
    }
    let version = u32::from_le_bytes(bytes[base..base + 4].try_into().ok()?);
    if version != 0 {
        return None;
    }
    let canais = bytes[base + 4];
    let taxa_amostragem_hz = u32::from_le_bytes(bytes[base + 5..base + 9].try_into().ok()?);
    if canais == 0 || taxa_amostragem_hz == 0 {
        return None;
    }
    Some(InfoOggVorbis {
        canais,
        taxa_amostragem_hz,
    })
}

/// Detecta arquivos `.ogg` em estereo ou com taxa de amostragem acima do necessario.
pub struct RegraAudioOgg;

impl RegraProblema for RegraAudioOgg {
    fn analisar(
        &self,
        inventario: &Inventario,
        _manifestos: &[ManifestoInfo],
        pasta: &Path,
        _limites: &Limites,
    ) -> Vec<Problema> {
        let mut oggs: Vec<_> = inventario
            .itens
            .iter()
            .filter(|i| {
                i.tipo == TipoArquivo::Audio && i.caminho.to_ascii_lowercase().ends_with(".ogg")
            })
            .collect();
        oggs.sort_by_key(|a| std::cmp::Reverse(a.tamanho_bytes));

        let mut encontrados = Vec::new();
        let mut buf = vec![0u8; MAX_BYTES_CABECALHO_OGG];

        for item in oggs {
            let Ok(mut f) = File::open(pasta.join(&item.caminho)) else {
                continue;
            };
            let Ok(n) = f.read(&mut buf) else {
                continue;
            };
            let Some(info) = ler_cabecalho_ogg_vorbis(&buf[..n]) else {
                continue;
            };
            let estereo = info.canais > 1;
            let taxa_alta = info.taxa_amostragem_hz > 44_100
                || (item.tamanho_bytes >= LIMIAR_BYTES_TAXA_ALTA
                    && info.taxa_amostragem_hz > 24_000);
            if estereo || taxa_alta {
                let mut motivos = Vec::new();
                if estereo {
                    motivos.push(format!("{} canais (estéreo)", info.canais));
                }
                if taxa_alta {
                    motivos.push(format!("{} Hz", info.taxa_amostragem_hz));
                }
                encontrados.push(Problema {
                    gravidade: Gravidade::Info,
                    arquivo: item.caminho.clone(),
                    evidencia: TipoEvidencia::Estatica,
                    detalhe: format!(
                        "Áudio Ogg Vorbis possivelmente superdimensionado: {} ({:.1} KB)",
                        motivos.join(", "),
                        item.tamanho_bytes as f64 / 1024.0
                    ),
                    motivo: "Sons em estéreo ou taxa alta ocupam muito mais espaço no pacote (não medido pelo servidor)."
                        .to_string(),
                    sugestao: "Para efeitos curtos, converta para mono e taxa menor (opção com perda na Etapa 5, ouvindo antes de aprovar)."
                        .to_string(),
                });
            }
        }

        if encontrados.len() > MAX_ITENS_AUDIO {
            let extras = encontrados.len() - MAX_ITENS_AUDIO;
            encontrados.truncate(MAX_ITENS_AUDIO);
            encontrados.push(Problema {
                gravidade: Gravidade::Info,
                arquivo: "sounds/".to_string(),
                evidencia: TipoEvidencia::Estatica,
                detalhe: format!(
                    "Mais {extras} arquivo(s) `.ogg` em estéreo ou taxa alta omitidos."
                ),
                motivo: "Lista limitada aos maiores arquivos para manter o relatório legível."
                    .to_string(),
                sugestao: "Revise os arquivos `.ogg` com conversão opcional (Etapa 5).".to_string(),
            });
        }

        encontrados
    }
}
