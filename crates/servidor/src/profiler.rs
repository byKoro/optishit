//! Leitor de arquivos `.cpuprofile` gerados por `script profiler start/stop` do BDS (Secao 7).
//!
//! Cuidados obrigatorios:
//! - Separa lacunas de espera ociosa (`timeDelta > 20_000 us`) do tempo ativo de cada funcao.
//! - Ignora frames dos nossos proprios packs de medicao (`__optishit_registro.js`, `__optishit_medicao.js`).
//! - Agrega chamadas por `(funcao, arquivo)` e calcula `chamadas_por_tick`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use nucleo::relatorio::ChamadaApiMedida;
use serde::Deserialize;

const LIMIAR_LACUNA_OCIOSA_US: u64 = 20_000;

#[derive(Debug, Clone, Default)]
pub struct PerfilCpu {
    pub chamadas: Vec<ChamadaApiMedida>,
    pub tempo_ativo_total_us: u64,
    pub tempo_ocioso_us: u64,
    pub duracao_total_us: u64,
    pub total_amostras: usize,
}

#[derive(Debug, Deserialize)]
struct CpuProfileJson {
    #[serde(default)]
    nodes: Vec<CpuNode>,
    #[serde(default)]
    samples: Vec<u32>,
    #[serde(default, rename = "timeDeltas")]
    time_deltas: Vec<u64>,
    #[serde(default, rename = "startTime")]
    start_time: u64,
    #[serde(default, rename = "endTime")]
    end_time: u64,
}

#[derive(Debug, Deserialize)]
struct CpuNode {
    id: u32,
    #[serde(default, rename = "hitCount")]
    hit_count: u64,
    #[serde(rename = "callFrame")]
    call_frame: CallFrame,
}

#[derive(Debug, Deserialize)]
struct CallFrame {
    #[serde(default, rename = "functionName")]
    function_name: String,
    #[serde(default)]
    url: String,
}

/// Faz o parse de um arquivo `.cpuprofile` no disco.
pub fn ler_cpuprofile_arquivo(caminho: &Path, ticks_medidos: u64) -> Result<PerfilCpu, String> {
    let texto = fs::read_to_string(caminho)
        .map_err(|e| format!("falha ao ler .cpuprofile '{}': {e}", caminho.display()))?;
    parsear_cpuprofile(&texto, ticks_medidos)
}

/// Faz o parse do JSON de um `.cpuprofile` filtrando frames internos e lacunas de espera.
pub fn parsear_cpuprofile(json_str: &str, ticks_medidos: u64) -> Result<PerfilCpu, String> {
    let raw: CpuProfileJson =
        serde_json::from_str(json_str).map_err(|e| format!("JSON inválido em .cpuprofile: {e}"))?;

    let mut mapa_nodes: BTreeMap<u32, (String, String, u64)> = BTreeMap::new();
    for node in raw.nodes {
        let fn_nome = node.call_frame.function_name.trim().to_string();
        let url_norm = normalizar_url_frame(&node.call_frame.url);
        mapa_nodes.insert(node.id, (fn_nome, url_norm, node.hit_count));
    }

    let mut tempo_ativo_por_node: BTreeMap<u32, u64> = BTreeMap::new();
    let mut tempo_ocioso_us = 0u64;
    let mut tempo_ativo_total_us = 0u64;

    for (idx, node_id) in raw.samples.iter().enumerate() {
        let delta = raw.time_deltas.get(idx).copied().unwrap_or(0);
        if delta > LIMIAR_LACUNA_OCIOSA_US {
            tempo_ocioso_us = tempo_ocioso_us.saturating_add(delta);
            continue;
        }
        *tempo_ativo_por_node.entry(*node_id).or_insert(0) += delta;
        tempo_ativo_total_us = tempo_ativo_total_us.saturating_add(delta);
    }

    let mut agregado: BTreeMap<(String, String), (u64, u64)> = BTreeMap::new();
    for (id, (fn_nome, url_norm, hits)) in mapa_nodes {
        if deve_ignorar_frame(&fn_nome, &url_norm) {
            continue;
        }
        let ativo = tempo_ativo_por_node.get(&id).copied().unwrap_or(0);
        let entry = agregado.entry((fn_nome, url_norm)).or_insert((0, 0));
        entry.0 = entry.0.saturating_add(hits);
        entry.1 = entry.1.saturating_add(ativo);
    }

    let denom = ticks_medidos.max(1) as f64;
    let mut chamadas: Vec<ChamadaApiMedida> = agregado
        .into_iter()
        .filter(|(_, (hits, _))| *hits > 0)
        .map(
            |((funcao, arquivo), (hits, tempo_ativo_us))| ChamadaApiMedida {
                funcao,
                arquivo,
                chamadas_total: hits,
                chamadas_por_tick: hits as f64 / denom,
                tempo_ativo_us,
            },
        )
        .collect();

    chamadas.sort_by(|a, b| {
        b.chamadas_total
            .cmp(&a.chamadas_total)
            .then_with(|| b.tempo_ativo_us.cmp(&a.tempo_ativo_us))
    });

    Ok(PerfilCpu {
        chamadas,
        tempo_ativo_total_us,
        tempo_ocioso_us,
        duracao_total_us: raw.end_time.saturating_sub(raw.start_time),
        total_amostras: raw.samples.len(),
    })
}

fn deve_ignorar_frame(funcao: &str, url: &str) -> bool {
    let f_low = funcao.to_ascii_lowercase();
    if f_low.is_empty()
        || matches!(
            f_low.as_str(),
            "(idle)" | "(root)" | "(program)" | "(garbage collector)" | "<anonymous>"
        )
    {
        return true;
    }
    let u_low = url.to_ascii_lowercase();
    u_low.contains("__optishit_registro.js")
        || u_low.contains("__optishit_medicao.js")
        || u_low.contains("optishit_medicao")
}

fn normalizar_url_frame(url: &str) -> String {
    let limpo = url.replace('\\', "/");
    if let Some((_, tail)) = limpo.rsplit_once("/scripts/") {
        return format!("scripts/{tail}");
    }
    if let Some((_, tail)) = limpo.rsplit_once('/') {
        return tail.to_string();
    }
    limpo
}
