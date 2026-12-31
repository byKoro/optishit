//! Leitor tolerante de arquivos `.mcstats` gerados por `diagnostics-capture-auto-start=true`.
//!
//! Formato verificado no BDS 1.26.71.1:
//! - Bloco inicial JSON (`{"encoding":"base64-gzip","session_timestamp":"..."}`).
//! - Linhas subsequentes em base64 contendo gzip de `{ "tick": u64, "stats": [...] }`.
//! - A ultima linha pode vir cortada: linhas invalidas sao ignoradas silenciosamente.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;

use flate2::read::GzDecoder;
use nucleo::relatorio::MetricasTempoTick;
use serde::Deserialize;

#[derive(Debug, Clone, Default)]
pub struct ResumoMcstats {
    pub blocos_validos: usize,
    pub blocos_invalidos_ignorados: usize,
    pub ultimo_tick: u64,
    pub level_tick: Option<MetricasTempoTick>,
    pub script_tick: Option<MetricasTempoTick>,
    pub script_job_tick: Option<MetricasTempoTick>,
    pub comandos_por_tick: Option<f64>,
    pub memoria_script_usada_kb: Option<f64>,
    pub memoria_script_alocada_kb: Option<f64>,
    pub memoria_app_usada_mb: Option<f64>,
    /// Mapa `pack/Evento -> ultimo valor de inscritos` (exclui packs `Optishit *`).
    pub inscricoes_eventos: BTreeMap<String, u64>,
}

#[derive(Debug, Deserialize)]
struct ChunkMcstats {
    #[serde(default)]
    tick: u64,
    #[serde(default)]
    stats: Vec<NoStat>,
}

#[derive(Debug, Deserialize)]
struct NoStat {
    name: String,
    #[serde(default)]
    values: Vec<f64>,
    #[serde(default)]
    children: Vec<NoStat>,
}

/// Faz o parse de um arquivo `.mcstats` no disco.
pub fn ler_mcstats_arquivo(caminho: &Path) -> Result<ResumoMcstats, String> {
    let texto = fs::read_to_string(caminho)
        .map_err(|e| format!("falha ao ler .mcstats '{}': {e}", caminho.display()))?;
    Ok(parsear_mcstats(&texto))
}

/// Faz o parse tolerante do conteudo textual de um `.mcstats`.
pub fn parsear_mcstats(conteudo: &str) -> ResumoMcstats {
    let mut resumo = ResumoMcstats::default();
    let mut level_samples = Vec::new();
    let mut script_samples = Vec::new();
    let mut script_job_samples = Vec::new();
    let mut comandos_samples = Vec::new();

    for linha_bruta in conteudo.lines() {
        let linha = linha_bruta.trim();
        if linha.is_empty()
            || linha.starts_with('{')
            || linha.starts_with('}')
            || linha.starts_with('"')
            || linha.len() < 16
        {
            continue;
        }
        let Some(gz_bytes) = decodificar_base64(linha) else {
            resumo.blocos_invalidos_ignorados += 1;
            continue;
        };
        let mut decoder = GzDecoder::new(gz_bytes.as_slice());
        let mut json_bytes = Vec::new();
        if decoder.read_to_end(&mut json_bytes).is_err() {
            resumo.blocos_invalidos_ignorados += 1;
            continue;
        }
        let Ok(chunk) = serde_json::from_slice::<ChunkMcstats>(&json_bytes) else {
            resumo.blocos_invalidos_ignorados += 1;
            continue;
        };
        resumo.blocos_validos += 1;
        resumo.ultimo_tick = resumo.ultimo_tick.max(chunk.tick);

        let mut soma_comandos_chunk = 0.0f64;
        let mut viu_comandos = false;

        for no in &chunk.stats {
            match no.name.as_str() {
                "server_tick_timings" => {
                    for filho in &no.children {
                        let Some(val) = filho.values.first().copied() else {
                            continue;
                        };
                        if !val.is_finite() || val < 0.0 {
                            continue;
                        }
                        match filho.name.as_str() {
                            "level_tick" => level_samples.push(val),
                            "script_tick" => script_samples.push(val),
                            "script_job_tick" => script_job_samples.push(val),
                            _ => {}
                        }
                    }
                }
                "commands" => {
                    for filho in &no.children {
                        if let Some(val) = filho.values.first().copied()
                            && val.is_finite()
                            && val >= 0.0
                        {
                            soma_comandos_chunk += val;
                            viu_comandos = true;
                        }
                    }
                }
                "runtime_memory" => {
                    for filho in &no.children {
                        let Some(val) = filho.values.first().copied() else {
                            continue;
                        };
                        if !val.is_finite() || val < 0.0 {
                            continue;
                        }
                        let kb = val / 1024.0;
                        match filho.name.as_str() {
                            "used" => {
                                resumo.memoria_script_usada_kb = Some(
                                    resumo
                                        .memoria_script_usada_kb
                                        .map_or(kb, |prev| prev.max(kb)),
                                );
                            }
                            "allocated" => {
                                resumo.memoria_script_alocada_kb = Some(
                                    resumo
                                        .memoria_script_alocada_kb
                                        .map_or(kb, |prev| prev.max(kb)),
                                );
                            }
                            _ => {}
                        }
                    }
                }
                "app_memory" => {
                    for filho in &no.children {
                        if filho.name == "used"
                            && let Some(val) = filho.values.first().copied()
                            && val.is_finite()
                            && val >= 0.0
                        {
                            let mb = val / (1024.0 * 1024.0);
                            resumo.memoria_app_usada_mb =
                                Some(resumo.memoria_app_usada_mb.map_or(mb, |prev| prev.max(mb)));
                        }
                    }
                }
                "fine_grained_subscribers" => {
                    for pack in &no.children {
                        if pack.name.starts_with("Optishit ") {
                            continue;
                        }
                        for ev in &pack.children {
                            if let Some(val) = ev.values.first().copied()
                                && val.is_finite()
                                && val >= 0.0
                            {
                                let chave = format!("{}/{}", pack.name, ev.name);
                                resumo.inscricoes_eventos.insert(chave, val.round() as u64);
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        if viu_comandos {
            comandos_samples.push(soma_comandos_chunk);
        }
    }

    resumo.level_tick = calcular_metricas(&mut level_samples);
    resumo.script_tick = calcular_metricas(&mut script_samples);
    resumo.script_job_tick = calcular_metricas(&mut script_job_samples);
    if !comandos_samples.is_empty() {
        let soma: f64 = comandos_samples.iter().sum();
        resumo.comandos_por_tick = Some(soma / comandos_samples.len() as f64);
    }

    resumo
}

fn calcular_metricas(amostras: &mut [f64]) -> Option<MetricasTempoTick> {
    if amostras.is_empty() {
        return None;
    }
    amostras.sort_by(|a, b| a.total_cmp(b));
    let n = amostras.len();
    let media_us = amostras.iter().sum::<f64>() / n as f64;
    let p95_us = percentil(amostras, 0.95);
    let p99_us = percentil(amostras, 0.99);
    Some(MetricasTempoTick {
        amostras: n,
        media_us,
        p95_us,
        p99_us,
    })
}

fn percentil(ordenado: &[f64], p: f64) -> f64 {
    if ordenado.is_empty() {
        return 0.0;
    }
    let idx = ((ordenado.len() - 1) as f64 * p).round() as usize;
    ordenado[idx.min(ordenado.len() - 1)]
}

/// Decodificador base64 minimo em Rust puro (sem adicionar crate extra ao `Cargo.toml`).
pub fn decodificar_base64(input: &str) -> Option<Vec<u8>> {
    let limpo: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if limpo.is_empty() || !limpo.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity((limpo.len() / 4) * 3);
    for chunk in limpo.as_chunks::<4>().0 {
        let a = val_b64(chunk[0])?;
        let b = val_b64(chunk[1])?;
        let c = if chunk[2] == b'=' {
            None
        } else {
            Some(val_b64(chunk[2])?)
        };
        let d = if chunk[3] == b'=' {
            None
        } else {
            Some(val_b64(chunk[3])?)
        };

        out.push((a << 2) | (b >> 4));
        if let Some(cv) = c {
            out.push((b << 4) | (cv >> 2));
            if let Some(dv) = d {
                out.push((cv << 6) | dv);
            } else if chunk[3] != b'=' {
                return None;
            }
        } else if chunk[3] != b'=' {
            return None;
        }
    }
    Some(out)
}

fn val_b64(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}
