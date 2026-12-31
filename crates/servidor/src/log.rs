//! Analise e normalizacao de logs do BDS e comparacao de registros (Secao 8).

use std::collections::BTreeSet;

use nucleo::relatorio::ResumoTesteServidor;
use serde::{Deserialize, Serialize};

use crate::bds::ExecucaoBds;

pub const MARCADOR_REGISTRO: &str = "OPTISHIT_REGISTRO:";
pub const MARCADOR_RITMO: &str = "OPTISHIT_RITMO:";
pub const MARCADOR_RUNTIME: &str = "OPTISHIT_RUNTIME:";
pub const MARCADOR_CENARIO: &str = "OPTISHIT_CENARIO:";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistroJogo {
    pub entidades: Vec<String>,
    pub blocos: Vec<String>,
    pub itens: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RitmoTick {
    pub ticks: u64,
    pub media_ms: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenarioSimulado {
    pub jogador_simulado: bool,
    pub entidades_testadas: usize,
    pub blocos_testados: usize,
    pub itens_testados: usize,
    pub erros_capturados: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RuntimeStatsJs {
    #[serde(default, rename = "memoryUsedSize")]
    pub memory_used_size: f64,
    #[serde(default, rename = "memoryAllocatedSize")]
    pub memory_allocated_size: f64,
}

#[derive(Debug, Clone, Default)]
pub struct AnaliseLogBds {
    pub versao_servidor: Option<String>,
    pub iniciou_servidor: bool,
    pub versao_script_incompativel: Option<String>,
    pub erros: BTreeSet<String>,
    pub avisos: BTreeSet<String>,
    pub registro: Option<RegistroJogo>,
    pub ritmo: Option<RitmoTick>,
    pub cenario: Option<CenarioSimulado>,
    pub runtime_stats: Option<RuntimeStatsJs>,
}

/// Remove codigos ANSI (`\x1b[...m`) e caracteres de controle (exceto tab).
pub fn remover_ansi(texto: &str) -> String {
    let bytes = texto.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == 0x1B && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            i += 2;
            while i < bytes.len() && !(0x40..=0x7E).contains(&bytes[i]) {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        if bytes[i] < 0x20 && bytes[i] != b'\t' {
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Normaliza uma linha de log removendo ANSI, timestamps, Session IDs, UUIDs, enderecos hex e ms flutuantes.
pub fn normalizar_linha_log(linha: &str) -> String {
    let mut s = remover_ansi(linha).trim().to_string();
    // Remove prefixo `[YYYY-MM-DD HH:MM:SS:mmm LEVEL] ` ou `[YYYY-MM-DD HH:MM:SS:mmm]`
    if s.starts_with('[')
        && let Some(pos_fecha) = s.find(']')
        && pos_fecha >= 20
        && s.as_bytes().get(5) == Some(&b'-')
    {
        s = s[pos_fecha + 1..].trim_start().to_string();
    }
    // Remove UUIDs aleatorios, hex pointers e duracoes em ms (ex.: (188ms) -> (<ms>))
    let mut tokens_limpos: Vec<String> = Vec::new();
    for tok in s.split_whitespace() {
        let limpo = tok.trim_matches(|c: char| ",;:.()[]'\"".contains(c));
        if parece_uuid(limpo) {
            tokens_limpos.push("<uuid>".to_string());
        } else if let Some(hex) = tok.strip_prefix("0x")
            && hex.len() >= 6
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            tokens_limpos.push("<addr>".to_string());
        } else if let Some(num) = limpo.strip_suffix("ms")
            && !num.is_empty()
            && num.bytes().all(|b| b.is_ascii_digit())
        {
            tokens_limpos.push(if tok.starts_with('(') && tok.ends_with(')') {
                "(<ms>)".to_string()
            } else {
                "<ms>".to_string()
            });
        } else {
            tokens_limpos.push(tok.to_string());
        }
    }
    tokens_limpos.join(" ")
}

fn parece_uuid(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 36
        && b[8] == b'-'
        && b[13] == b'-'
        && b[18] == b'-'
        && b[23] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| matches!(i, 8 | 13 | 18 | 23) || c.is_ascii_hexdigit())
}

/// Extrai erros, avisos, versao do servidor e `OPTISHIT_REGISTRO:` da saida do BDS.
pub fn analisar_log_bds(stdout: &str, stderr: &str) -> AnaliseLogBds {
    let mut res = AnaliseLogBds::default();

    for linha_bruta in stdout.lines().chain(stderr.lines()) {
        let limpa = remover_ansi(linha_bruta);
        let trim = limpa.trim();
        if trim.is_empty() {
            continue;
        }
        if trim.contains("Server started.") {
            res.iniciou_servidor = true;
        }
        if let Some(pos) = trim.find("Version: ")
            && res.versao_servidor.is_none()
        {
            let v = trim[pos + 9..].trim();
            if !v.is_empty() {
                res.versao_servidor = Some(v.to_string());
            }
        }
        if let Some(pos) = trim.find(MARCADOR_REGISTRO) {
            let json_str = trim[pos + MARCADOR_REGISTRO.len()..].trim();
            if let Ok(mut reg) = serde_json::from_str::<RegistroJogo>(json_str) {
                reg.entidades.sort();
                reg.entidades.dedup();
                reg.blocos.sort();
                reg.blocos.dedup();
                reg.itens.sort();
                reg.itens.dedup();
                res.registro = Some(reg);
            }
            continue;
        }
        if let Some(pos) = trim.find(MARCADOR_RITMO) {
            let json_str = trim[pos + MARCADOR_RITMO.len()..].trim();
            if let Ok(ritmo) = serde_json::from_str::<RitmoTick>(json_str) {
                res.ritmo = Some(ritmo);
            }
            continue;
        }
        if let Some(pos) = trim.find(MARCADOR_CENARIO) {
            let json_str = trim[pos + MARCADOR_CENARIO.len()..].trim();
            if let Ok(cenario) = serde_json::from_str::<CenarioSimulado>(json_str) {
                res.cenario = Some(cenario);
            }
            continue;
        }
        if let Some(pos) = trim.find(MARCADOR_RUNTIME) {
            let json_str = trim[pos + MARCADOR_RUNTIME.len()..].trim();
            if let Ok(rt) = serde_json::from_str::<RuntimeStatsJs>(json_str) {
                res.runtime_stats = Some(rt);
            }
            continue;
        }

        let norm = normalizar_linha_log(trim);
        if norm.contains("No module matching")
            || (norm.contains("@minecraft/server") && norm.contains("not supported"))
            || (norm.contains("script module") && norm.contains("version"))
        {
            res.versao_script_incompativel = Some(norm.clone());
        }

        if eh_linha_erro(trim) {
            res.erros.insert(norm);
        } else if eh_linha_aviso(trim) {
            res.avisos.insert(norm);
        }
    }

    res
}

fn eh_linha_erro(linha: &str) -> bool {
    linha.contains(" ERROR]")
        || linha.contains("[ERROR]")
        || linha.contains("[ContentLog][error]")
        || linha.contains("[Scripting][error]")
        || linha.contains("ERR:")
        || linha.contains("Failed to load")
        || linha.contains("Error parsing")
        || linha.contains("Content error")
}

fn eh_linha_aviso(linha: &str) -> bool {
    if linha.contains(MARCADOR_REGISTRO)
        || linha.contains(MARCADOR_RITMO)
        || linha.contains(MARCADOR_CENARIO)
        || linha.contains(MARCADOR_RUNTIME)
    {
        return false;
    }
    // Ignora apenas avisos de spike/lentidao do nosso proprio pack auxiliar de medicao
    if linha.contains("[Watchdog]")
        && (linha.contains("Spike") || linha.contains("Slow"))
        && (linha.contains("Optishit Medição de Registro")
            || linha.contains("Optishit Medição de Desempenho"))
    {
        return false;
    }
    linha.contains(" WARN]")
        || linha.contains("[WARN]")
        || linha.contains("[ContentLog][warning]")
        || linha.contains("[Scripting][warning]")
}

/// Compara duas execucoes do original (para ignorar variacoes espontaneas) contra o otimizado.
pub fn comparar_execucoes(
    orig1: &ExecucaoBds,
    orig2: &ExecucaoBds,
    opt: &ExecucaoBds,
) -> ResumoTesteServidor {
    let mut erros_base = BTreeSet::new();
    erros_base.extend(orig1.analise.erros.iter().cloned());
    erros_base.extend(orig2.analise.erros.iter().cloned());

    let mut avisos_base = BTreeSet::new();
    avisos_base.extend(orig1.analise.avisos.iter().cloned());
    avisos_base.extend(orig2.analise.avisos.iter().cloned());

    let erros_novos: Vec<String> = opt
        .analise
        .erros
        .iter()
        .filter(|e| !erros_base.contains(*e))
        .cloned()
        .collect();
    let avisos_novos: Vec<String> = opt
        .analise
        .avisos
        .iter()
        .filter(|a| !avisos_base.contains(*a))
        .cloned()
        .collect();

    let mut diferencas_registro = Vec::new();
    let (mut ent_a, mut ent_d) = (0usize, 0usize);
    let (mut bl_a, mut bl_d) = (0usize, 0usize);
    let (mut it_a, mut it_d) = (0usize, 0usize);

    match (
        orig1
            .analise
            .registro
            .as_ref()
            .or(orig2.analise.registro.as_ref()),
        &opt.analise.registro,
    ) {
        (Some(ra), Some(rd)) => {
            ent_a = ra.entidades.len();
            ent_d = rd.entidades.len();
            bl_a = ra.blocos.len();
            bl_d = rd.blocos.len();
            it_a = ra.itens.len();
            it_d = rd.itens.len();
            comparar_lista(
                "entidade",
                &ra.entidades,
                &rd.entidades,
                &mut diferencas_registro,
            );
            comparar_lista("bloco", &ra.blocos, &rd.blocos, &mut diferencas_registro);
            comparar_lista("item", &ra.itens, &rd.itens, &mut diferencas_registro);
        }
        (Some(ra), None) => {
            ent_a = ra.entidades.len();
            bl_a = ra.blocos.len();
            it_a = ra.itens.len();
            diferencas_registro
                .push("pack de medição não emitiu registro na execução do otimizado".to_string());
        }
        _ => {}
    }

    let pico_memoria_bds_mb = [
        orig1.pico_memoria_mb,
        orig2.pico_memoria_mb,
        opt.pico_memoria_mb,
    ]
    .into_iter()
    .flatten()
    .reduce(f64::max);

    let aprovado = opt.analise.iniciou_servidor
        && erros_novos.is_empty()
        && avisos_novos.is_empty()
        && diferencas_registro.is_empty();

    let mut erros_pre = Vec::new();
    erros_pre.extend(erros_base);

    ResumoTesteServidor {
        executado: true,
        aprovado,
        motivo_nao_testado: if opt.analise.iniciou_servidor {
            None
        } else {
            Some("servidor otimizado não chegou a 'Server started.'".to_string())
        },
        versao_servidor: opt
            .analise
            .versao_servidor
            .clone()
            .or_else(|| orig1.analise.versao_servidor.clone()),
        erros_novos,
        avisos_novos,
        erros_preexistentes: erros_pre,
        entidades_antes: ent_a,
        entidades_depois: ent_d,
        blocos_antes: bl_a,
        blocos_depois: bl_d,
        itens_antes: it_a,
        itens_depois: it_d,
        diferencas_registro,
        pico_memoria_bds_mb,
        tempo_inicializacao_ms: opt.tempo_inicio_ms,
    }
}

fn comparar_lista(rotulo: &str, antes: &[String], depois: &[String], saida: &mut Vec<String>) {
    let set_a: BTreeSet<&str> = antes.iter().map(String::as_str).collect();
    let set_d: BTreeSet<&str> = depois.iter().map(String::as_str).collect();
    for id in set_a.difference(&set_d) {
        saida.push(format!("{rotulo} ausente no otimizado: {id}"));
    }
    for id in set_d.difference(&set_a) {
        saida.push(format!("{rotulo} extra no otimizado: {id}"));
    }
}
