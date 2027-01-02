//! Leitor, verificador e gravador nativo de arquivos `.brarchive` (Secao 4.4).
//!
//! Formato oficial verificado nas 382 amostras do MiniaTuria Furniture Add-On (1.26.60):
//! - Cabecalho de 16 bytes:
//!   - `[0..8]`: assinatura `[0x7D, 0x27, 0x25, 0xB1, 0xA0, 0x52, 0x70, 0x26]`
//!   - `[8..12]`: quantidade de entradas (`u32` little-endian)
//!   - `[12..16]`: versao (`u32` little-endian = `1`)
//! - Tabela de entradas (256 bytes cada, ordenadas lexicograficamente pelo nome):
//!   - `[0]`: tamanho do nome em bytes (`u8`, max 247)
//!   - `[1..1+len]`: nome do arquivo em UTF-8 (apenas nome base, sem barras)
//!   - `[1+len..248]`: preenchido com zeros
//!   - `[248..252]`: deslocamento do conteudo relativo ao fim da tabela (`u32` LE)
//!   - `[252..256]`: tamanho do conteudo (`u32` LE; `0` indica placeholder para arquivo solto)
//! - Dados contiguos logo apos a tabela.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::etapas::json::{
    TokenJson, limpar_json_para_leitura, serializar_tokens_minificado, tokenizar_json,
};
use crate::pacote::{construir_inventario, extracao::validar_caminho_entrada};
use crate::{ErroNucleo, PastaGuard, copiar_diretorio, criar_pasta_trabalho_interna};

pub const MAGIC_BRARCHIVE: [u8; 8] = [0x7D, 0x27, 0x25, 0xB1, 0xA0, 0x52, 0x70, 0x26];
pub const VERSAO_BRARCHIVE: u32 = 1;
pub const TAM_CABECALHO: usize = 16;
pub const TAM_ENTRADA: usize = 256;
pub const MAX_NOME_ENTRADA: usize = 247;

/// Resultado resumido da verificacao logica de um pack com `.brarchive`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResumoVerificacaoBrarchive {
    pub arquivos_originais: usize,
    pub arquivos_soltos: usize,
    pub arquivos_arquivados: usize,
    pub archives_lidos: usize,
    pub duplicatas_detectadas: Vec<String>,
}

/// Resultado da aplicacao do gravador nativo de `.brarchive` em um pack.
#[derive(Debug, Clone)]
pub struct ResultadoBrarchivePack {
    pub archives_criados: usize,
    pub arquivos_arquivados: usize,
    pub bytes_antes: u64,
    pub bytes_depois: u64,
    pub pulado_motivo: Option<String>,
    pub verificacao: Option<ResumoVerificacaoBrarchive>,
}

/// Le um arquivo `.brarchive` em memoria, validando limites e ignorando entradas de tamanho zero.
pub fn ler_brarchive(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, ErroNucleo> {
    if bytes.len() < TAM_CABECALHO {
        return Err(ErroNucleo::FormatoInvalido(
            ".brarchive menor que o cabeçalho de 16 bytes".to_string(),
        ));
    }
    if bytes[..8] != MAGIC_BRARCHIVE {
        return Err(ErroNucleo::FormatoInvalido(
            "assinatura mágica de .brarchive inválida".to_string(),
        ));
    }
    let qtd = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    let versao = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
    if versao != VERSAO_BRARCHIVE {
        return Err(ErroNucleo::FormatoInvalido(format!(
            "versão de .brarchive não suportada: {versao}"
        )));
    }

    let tam_tabela = qtd
        .checked_mul(TAM_ENTRADA)
        .and_then(|t| t.checked_add(TAM_CABECALHO))
        .ok_or_else(|| {
            ErroNucleo::FormatoInvalido("overflow na tabela de .brarchive".to_string())
        })?;
    if bytes.len() < tam_tabela {
        return Err(ErroNucleo::FormatoInvalido(
            ".brarchive truncado antes do fim da tabela de entradas".to_string(),
        ));
    }

    let payload = &bytes[tam_tabela..];
    let mut saida = Vec::with_capacity(qtd);
    let mut nomes_vistos = BTreeSet::new();

    for i in 0..qtd {
        let off_ent = TAM_CABECALHO + i * TAM_ENTRADA;
        let ent = &bytes[off_ent..off_ent + TAM_ENTRADA];
        let nome_len = ent[0] as usize;
        if nome_len == 0 || nome_len > MAX_NOME_ENTRADA {
            return Err(ErroNucleo::FormatoInvalido(format!(
                "tamanho de nome inválido ({nome_len}) na entrada #{i} de .brarchive"
            )));
        }
        let nome = std::str::from_utf8(&ent[1..1 + nome_len]).map_err(|_| {
            ErroNucleo::FormatoInvalido(format!("nome não-UTF-8 na entrada #{i} de .brarchive"))
        })?;
        if nome.contains('/') || nome.contains('\\') || nome == ".." || nome == "." {
            return Err(ErroNucleo::Seguranca(format!(
                "nome inseguro em .brarchive: '{nome}'"
            )));
        }
        validar_caminho_entrada(nome, false)?;

        if !nomes_vistos.insert(nome.to_ascii_lowercase()) {
            return Err(ErroNucleo::FormatoInvalido(format!(
                "entrada duplicada em .brarchive: '{nome}'"
            )));
        }

        let pos = u32::from_le_bytes([ent[248], ent[249], ent[250], ent[251]]) as usize;
        let tam = u32::from_le_bytes([ent[252], ent[253], ent[254], ent[255]]) as usize;
        if tam == 0 {
            continue;
        }
        let fim = pos.checked_add(tam).ok_or_else(|| {
            ErroNucleo::FormatoInvalido(format!("overflow de offset/tamanho em '{nome}'"))
        })?;
        if fim > payload.len() {
            return Err(ErroNucleo::FormatoInvalido(format!(
                "entrada '{nome}' aponta para fora dos limites do .brarchive"
            )));
        }
        saida.push((nome.to_string(), payload[pos..fim].to_vec()));
    }

    Ok(saida)
}

/// Grava um arquivo `.brarchive` no formato oficial (entradas ordenadas, versao 1, dados contiguos).
/// Entradas com slice vazio (`&[]`) viram placeholders de tamanho zero (como o otimizador oficial).
pub fn escrever_brarchive(entradas: &[(&str, &[u8])]) -> Result<Vec<u8>, ErroNucleo> {
    let mut ordenadas: Vec<(&str, &[u8])> = entradas.to_vec();
    ordenadas.sort_by(|a, b| a.0.cmp(b.0));

    let mut total_payload = 0usize;
    let mut nomes_vistos = BTreeSet::new();
    for (nome, dados) in &ordenadas {
        if nome.is_empty() || nome.len() > MAX_NOME_ENTRADA {
            return Err(ErroNucleo::FormatoInvalido(format!(
                "nome fora do limite (1..={MAX_NOME_ENTRADA} bytes) para .brarchive: '{nome}'"
            )));
        }
        if nome.contains('/') || nome.contains('\\') || *nome == ".." || *nome == "." {
            return Err(ErroNucleo::Seguranca(format!(
                "nome inválido para entrada .brarchive: '{nome}'"
            )));
        }
        if !nomes_vistos.insert(nome.to_ascii_lowercase()) {
            return Err(ErroNucleo::FormatoInvalido(format!(
                "colisão de nomes em .brarchive: '{nome}'"
            )));
        }
        total_payload = total_payload
            .checked_add(dados.len())
            .ok_or_else(|| ErroNucleo::LimiteExcedido("payload de .brarchive excede u32".into()))?;
    }
    if total_payload > u32::MAX as usize {
        return Err(ErroNucleo::LimiteExcedido(
            "payload de .brarchive excede 4 GiB".to_string(),
        ));
    }

    let qtd = u32::try_from(ordenadas.len())
        .map_err(|_| ErroNucleo::LimiteExcedido("entradas demais em .brarchive".into()))?;
    let tam_tabela = TAM_CABECALHO + ordenadas.len() * TAM_ENTRADA;
    let mut out = Vec::with_capacity(tam_tabela + total_payload);

    // Cabecalho oficial (16 bytes)
    out.extend_from_slice(&MAGIC_BRARCHIVE);
    out.extend_from_slice(&qtd.to_le_bytes());
    out.extend_from_slice(&VERSAO_BRARCHIVE.to_le_bytes());

    let mut cursor = 0u32;
    for (nome, dados) in &ordenadas {
        let mut ent = [0u8; TAM_ENTRADA];
        let nb = nome.as_bytes();
        ent[0] = nb.len() as u8;
        ent[1..1 + nb.len()].copy_from_slice(nb);

        let pos = if dados.is_empty() { 0 } else { cursor };
        let tam = dados.len() as u32;
        ent[248..252].copy_from_slice(&pos.to_le_bytes());
        ent[252..256].copy_from_slice(&tam.to_le_bytes());
        out.extend_from_slice(&ent);

        if !dados.is_empty() {
            cursor = cursor.checked_add(tam).ok_or_else(|| {
                ErroNucleo::LimiteExcedido("offset de .brarchive excede u32".to_string())
            })?;
        }
    }

    for (_, dados) in &ordenadas {
        if !dados.is_empty() {
            out.extend_from_slice(dados);
        }
    }

    Ok(out)
}

/// Verifica se o conteudo logico de `pasta_opt` (arquivos soltos + `__brarchive/*.brarchive`)
/// corresponde fielmente a `pasta_orig`. Permite apenas a adicao de `header.pack_optimization_version`
/// em `manifest.json` e detecta duplicatas entre arquivos soltos e arquivados.
pub fn verificar_brarchive_pack(
    pasta_orig: &Path,
    pasta_opt: &Path,
    max_prof_json: usize,
) -> Result<ResumoVerificacaoBrarchive, ErroNucleo> {
    let inv_orig = construir_inventario(pasta_orig)?;
    let inv_opt = construir_inventario(pasta_opt)?;

    let mut soltos: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut arquivados: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut archives_lidos = 0usize;
    let mut duplicatas_detectadas = Vec::new();

    for item in &inv_opt.itens {
        let abs = pasta_opt.join(&item.caminho);
        let bytes = fs::read(&abs).map_err(|e| ErroNucleo::io(&item.caminho, e))?;

        if let Some(sub) = item.caminho.strip_prefix("__brarchive/") {
            if let Some(dir_sem_ext) = sub.strip_suffix(".brarchive") {
                archives_lidos += 1;
                let entradas = ler_brarchive(&bytes)?;
                for (nome, conteudo) in entradas {
                    let logical = if dir_sem_ext.is_empty() {
                        nome
                    } else {
                        format!("{dir_sem_ext}/{nome}")
                    };
                    if let Some(anterior) = arquivados.insert(logical.clone(), conteudo.clone())
                        && anterior != conteudo
                    {
                        return Err(ErroNucleo::VerificacaoFalhou(format!(
                            "duas entradas diferentes para '{logical}' em .brarchive"
                        )));
                    }
                }
                continue;
            }
            return Err(ErroNucleo::VerificacaoFalhou(format!(
                "arquivo inesperado dentro de __brarchive/: '{}'",
                item.caminho
            )));
        }

        soltos.insert(item.caminho.clone(), bytes);
    }

    // Detecta arquivos presentes simultaneamente soltos e com tamanho > 0 no .brarchive
    for (cam, b_solto) in &soltos {
        if let Some(b_arq) = arquivados.get(cam) {
            if !conteudos_equivalentes(cam, b_solto, b_arq, max_prof_json)? {
                return Err(ErroNucleo::VerificacaoFalhou(format!(
                    "arquivo '{cam}' difere entre versão solta e versão dentro de .brarchive"
                )));
            }
            duplicatas_detectadas.push(cam.clone());
        }
    }

    let mut mapa_opt: BTreeMap<String, &Vec<u8>> = BTreeMap::new();
    for (k, v) in &arquivados {
        mapa_opt.insert(k.clone(), v);
    }
    for (k, v) in &soltos {
        mapa_opt.entry(k.clone()).or_insert(v);
    }

    if mapa_opt.len() != inv_orig.itens.len() {
        let orig_set: BTreeSet<&str> = inv_orig.itens.iter().map(|i| i.caminho.as_str()).collect();
        let extras: Vec<&String> = mapa_opt
            .keys()
            .filter(|k| !orig_set.contains(k.as_str()))
            .collect();
        let faltantes: Vec<&str> = orig_set
            .iter()
            .copied()
            .filter(|k| !mapa_opt.contains_key(*k))
            .collect();
        return Err(ErroNucleo::VerificacaoFalhou(format!(
            "lista lógica difere após .brarchive (faltando={}, extras={}; ex.: {:?} / {:?})",
            faltantes.len(),
            extras.len(),
            faltantes.into_iter().take(3).collect::<Vec<_>>(),
            extras.into_iter().take(3).collect::<Vec<_>>()
        )));
    }

    for item in &inv_orig.itens {
        let orig_bytes = fs::read(pasta_orig.join(&item.caminho))
            .map_err(|e| ErroNucleo::io(&item.caminho, e))?;
        let opt_bytes = mapa_opt.get(&item.caminho).ok_or_else(|| {
            ErroNucleo::VerificacaoFalhou(format!(
                "arquivo '{}' ausente após .brarchive",
                item.caminho
            ))
        })?;

        if item.caminho == "manifest.json" {
            verificar_manifesto_brarchive(&orig_bytes, opt_bytes, max_prof_json)?;
        } else if !conteudos_equivalentes(&item.caminho, &orig_bytes, opt_bytes, max_prof_json)? {
            return Err(ErroNucleo::VerificacaoFalhou(format!(
                "conteúdo divergiu após .brarchive em '{}'",
                item.caminho
            )));
        }
    }

    Ok(ResumoVerificacaoBrarchive {
        arquivos_originais: inv_orig.itens.len(),
        arquivos_soltos: soltos.len(),
        arquivos_arquivados: arquivados.len(),
        archives_lidos,
        duplicatas_detectadas,
    })
}

fn conteudos_equivalentes(
    caminho: &str,
    orig: &[u8],
    novo: &[u8],
    max_prof_json: usize,
) -> Result<bool, ErroNucleo> {
    if orig == novo {
        return Ok(true);
    }
    if !caminho.to_ascii_lowercase().ends_with(".json") {
        return Ok(false);
    }
    // O Pack Optimizer oficial pode minificar JSON ligeiramente; ainda exigimos
    // mesma sequencia de tokens com numeros preservados como texto literal.
    let (Ok(s_orig), Ok(s_novo)) = (std::str::from_utf8(orig), std::str::from_utf8(novo)) else {
        return Ok(false);
    };
    let (Ok(t_orig), Ok(t_novo)) = (
        tokenizar_json(s_orig, max_prof_json),
        tokenizar_json(s_novo, max_prof_json),
    ) else {
        return Ok(false);
    };
    Ok(t_orig.tokens == t_novo.tokens)
}

fn verificar_manifesto_brarchive(
    orig: &[u8],
    novo: &[u8],
    max_prof_json: usize,
) -> Result<(), ErroNucleo> {
    if orig == novo {
        return Ok(true).map(|_| ());
    }
    let s_orig = std::str::from_utf8(orig)
        .map_err(|_| ErroNucleo::VerificacaoFalhou("manifest.json original não-UTF-8".into()))?;
    let s_novo = std::str::from_utf8(novo)
        .map_err(|_| ErroNucleo::VerificacaoFalhou("manifest.json otimizado não-UTF-8".into()))?;

    let l_orig = limpar_json_para_leitura(s_orig, max_prof_json)?;
    let l_novo = limpar_json_para_leitura(s_novo, max_prof_json)?;

    let mut v_orig: Value = serde_json::from_str(&l_orig)
        .map_err(|e| ErroNucleo::VerificacaoFalhou(format!("manifest original inválido: {e}")))?;
    let mut v_novo: Value = serde_json::from_str(&l_novo)
        .map_err(|e| ErroNucleo::VerificacaoFalhou(format!("manifest otimizado inválido: {e}")))?;

    // Unica diferenca esperada: `header.pack_optimization_version` adicionado pelo otimizador
    if let Some(h) = v_orig.get_mut("header").and_then(Value::as_object_mut) {
        h.remove("pack_optimization_version");
    }
    if let Some(h) = v_novo.get_mut("header").and_then(Value::as_object_mut) {
        h.remove("pack_optimization_version");
    }

    if v_orig != v_novo {
        return Err(ErroNucleo::VerificacaoFalhou(
            "manifest.json sofreu alteração além de header.pack_optimization_version".to_string(),
        ));
    }
    Ok(())
}

/// Decide se um caminho relativo dentro de um pack deve permanecer solto no modo `.brarchive` nativo,
/// espelhando o comportamento observado nos pacotes otimizados oficiais (1.26.60).
fn deve_manter_solto(caminho_rel: &str) -> bool {
    // Arquivos na raiz (manifest.json, pack_icon.png, blocks.json, contents.json, etc.)
    if !caminho_rel.contains('/') {
        return true;
    }
    let lower = caminho_rel.to_ascii_lowercase();
    // Scripts ficam soltos ate a Etapa 3
    if lower.starts_with("scripts/") {
        return true;
    }
    // Arquivos soltos exigidos pelo carregamento do jogo
    if matches!(
        lower.as_str(),
        "texts/languages.json"
            | "textures/flipbook_textures.json"
            | "textures/terrain_texture.json"
    ) {
        return true;
    }
    if lower.ends_with(".lang")
        || lower.ends_with(".mcstructure")
        || lower.ends_with(".ogg")
        || lower.ends_with(".wav")
        || lower.ends_with(".fsb")
        || lower.ends_with(".material")
    {
        return true;
    }
    let nome_base = caminho_rel.rsplit('/').next().unwrap_or(caminho_rel);
    nome_base.len() > MAX_NOME_ENTRADA
}

/// Aplica empacotamento `.brarchive` nativo em Rust em uma unica pasta de pack.
/// Utilizado como fallback quando o otimizador oficial do BDS nao esta disponivel (ex.: Linux).
/// Se ja existir `__brarchive/`, pula intacto. Faz rollback se a verificacao falhar.
pub fn aplicar_brarchive_nativo(
    pasta_pack: &Path,
    max_prof_json: usize,
) -> Result<ResultadoBrarchivePack, ErroNucleo> {
    if pasta_pack.join("__brarchive").exists() {
        let inv = construir_inventario(pasta_pack)?;
        return Ok(ResultadoBrarchivePack {
            archives_criados: 0,
            arquivos_arquivados: 0,
            bytes_antes: inv.total_bytes,
            bytes_depois: inv.total_bytes,
            pulado_motivo: Some("pack já contém __brarchive/".to_string()),
            verificacao: None,
        });
    }

    let inv_antes = construir_inventario(pasta_pack)?;
    let pai_temp = pasta_pack.parent().unwrap_or_else(|| Path::new("."));
    let backup = criar_pasta_trabalho_interna(pai_temp, "backup-brarchive")?;
    let _guard_backup = PastaGuard(backup.clone());
    copiar_diretorio(pasta_pack, &backup)?;

    // Agrupa arquivos por pasta relativa
    let mut por_pasta: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
    for item in &inv_antes.itens {
        if let Some((dir, nome)) = item.caminho.rsplit_once('/') {
            let solto = deve_manter_solto(&item.caminho);
            por_pasta
                .entry(dir.to_string())
                .or_default()
                .push((nome.to_string(), solto));
        }
    }

    let mut archives_criados = 0usize;
    let mut arquivos_arquivados = 0usize;
    let br_root = pasta_pack.join("__brarchive");

    for (dir_rel, arquivos) in &por_pasta {
        let tem_arquivavel = arquivos.iter().any(|(_, solto)| !*solto);
        if !tem_arquivavel {
            continue;
        }

        let mut buffers: Vec<(String, Vec<u8>)> = Vec::with_capacity(arquivos.len());
        let mut caminhos_remover = Vec::new();
        for (nome, solto) in arquivos {
            if *solto {
                // Placeholder de tamanho zero como o otimizador oficial
                buffers.push((nome.clone(), Vec::new()));
            } else {
                let rel = format!("{dir_rel}/{nome}");
                let abs = pasta_pack.join(&rel);
                let dados = fs::read(&abs).map_err(|e| ErroNucleo::io(&rel, e))?;
                buffers.push((nome.clone(), dados));
                caminhos_remover.push(abs);
            }
        }

        let refs: Vec<(&str, &[u8])> = buffers
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_slice()))
            .collect();
        let bytes_archive = escrever_brarchive(&refs)?;

        let destino_br = br_root.join(format!("{dir_rel}.brarchive"));
        if let Some(pai) = destino_br.parent() {
            fs::create_dir_all(pai).map_err(|e| ErroNucleo::io(pai.display().to_string(), e))?;
        }
        fs::write(&destino_br, &bytes_archive)
            .map_err(|e| ErroNucleo::io(destino_br.display().to_string(), e))?;

        for abs in caminhos_remover {
            fs::remove_file(&abs).map_err(|e| ErroNucleo::io(abs.display().to_string(), e))?;
            arquivos_arquivados += 1;
        }
        archives_criados += 1;
    }

    if archives_criados == 0 {
        return Ok(ResultadoBrarchivePack {
            archives_criados: 0,
            arquivos_arquivados: 0,
            bytes_antes: inv_antes.total_bytes,
            bytes_depois: inv_antes.total_bytes,
            pulado_motivo: Some("nenhuma subpasta elegível para .brarchive".to_string()),
            verificacao: None,
        });
    }

    // Remove pastas que ficaram vazias apos arquivar
    remover_dirs_vazios(pasta_pack)?;

    // Atualiza header.pack_optimization_version preservando literalmente todos os numeros
    let caminho_manifest = pasta_pack.join("manifest.json");
    if let Err(err) = inserir_pack_optimization_version(&caminho_manifest, "0.1.0", max_prof_json) {
        restaurar_dir(&backup, pasta_pack)?;
        return Err(err);
    }

    // Verificacao obrigatoria comparando com o backup original
    let verificacao = match verificar_brarchive_pack(&backup, pasta_pack, max_prof_json) {
        Ok(v) => v,
        Err(err) => {
            restaurar_dir(&backup, pasta_pack)?;
            return Err(err);
        }
    };

    let inv_depois = construir_inventario(pasta_pack)?;
    Ok(ResultadoBrarchivePack {
        archives_criados,
        arquivos_arquivados,
        bytes_antes: inv_antes.total_bytes,
        bytes_depois: inv_depois.total_bytes,
        pulado_motivo: None,
        verificacao: Some(verificacao),
    })
}

fn inserir_pack_optimization_version(
    caminho_manifest: &Path,
    versao: &str,
    max_prof_json: usize,
) -> Result<(), ErroNucleo> {
    let bruto = fs::read_to_string(caminho_manifest)
        .map_err(|e| ErroNucleo::io(caminho_manifest.display().to_string(), e))?;
    let tok = tokenizar_json(&bruto, max_prof_json)?;
    let mut tokens = tok.tokens;

    // Encontra o objeto "header" no nivel raiz e verifica se ja existe "pack_optimization_version"
    let mut prof = 0usize;
    let mut i = 0usize;
    let mut fim_header: Option<(usize, bool)> = None;
    let mut ja_tem = false;

    while i < tokens.len() {
        match &tokens[i] {
            TokenJson::AbreObj => {
                prof += 1;
                i += 1;
            }
            TokenJson::FechaObj => {
                prof = prof.saturating_sub(1);
                i += 1;
            }
            TokenJson::AbreArr => {
                prof += 1;
                i += 1;
            }
            TokenJson::FechaArr => {
                prof = prof.saturating_sub(1);
                i += 1;
            }
            TokenJson::String(s) if prof == 1 && s == "\"header\"" => {
                if i + 2 < tokens.len()
                    && tokens[i + 1] == TokenJson::DoisPontos
                    && tokens[i + 2] == TokenJson::AbreObj
                {
                    let mut p_h = 1usize;
                    let mut j = i + 3;
                    let mut nao_vazio = false;
                    while j < tokens.len() && p_h > 0 {
                        match &tokens[j] {
                            TokenJson::AbreObj | TokenJson::AbreArr => {
                                p_h += 1;
                                nao_vazio = true;
                            }
                            TokenJson::FechaObj | TokenJson::FechaArr => {
                                p_h -= 1;
                                if p_h == 0 {
                                    fim_header = Some((j, nao_vazio));
                                    break;
                                }
                            }
                            TokenJson::String(k)
                                if p_h == 1 && k == "\"pack_optimization_version\"" =>
                            {
                                ja_tem = true;
                                nao_vazio = true;
                            }
                            _ => {
                                nao_vazio = true;
                            }
                        }
                        j += 1;
                    }
                    break;
                }
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    if ja_tem {
        return Ok(());
    }
    let Some((pos_fecha, nao_vazio)) = fim_header else {
        return Err(ErroNucleo::FormatoInvalido(
            "manifest.json sem objeto 'header' para inserir pack_optimization_version".to_string(),
        ));
    };

    let mut insercao = Vec::new();
    if nao_vazio {
        insercao.push(TokenJson::Virgula);
    }
    insercao.push(TokenJson::String(
        "\"pack_optimization_version\"".to_string(),
    ));
    insercao.push(TokenJson::DoisPontos);
    insercao.push(TokenJson::String(format!("\"{versao}\"")));

    tokens.splice(pos_fecha..pos_fecha, insercao);
    let saida = serializar_tokens_minificado(&tokens);
    fs::write(caminho_manifest, saida.as_bytes())
        .map_err(|e| ErroNucleo::io(caminho_manifest.display().to_string(), e))?;
    Ok(())
}

/// Remove arquivos `.brarchive` sem conteudo real (cabecalho de 16 bytes com 0 entradas ou
/// contendo apenas placeholders de tamanho 0) e apaga pastas vazias em todo o pack.
pub fn limpar_brarchives_vazios(pasta_pack: &Path) -> Result<usize, ErroNucleo> {
    let br_root = pasta_pack.join("__brarchive");
    let mut removidos = 0usize;
    if br_root.is_dir() {
        limpar_brarchives_vazios_rec(&br_root, &mut removidos)?;
    }
    remover_dirs_vazios(pasta_pack)?;
    Ok(removidos)
}

fn limpar_brarchives_vazios_rec(pasta: &Path, removidos: &mut usize) -> Result<(), ErroNucleo> {
    let entradas =
        fs::read_dir(pasta).map_err(|e| ErroNucleo::io(pasta.display().to_string(), e))?;
    for item in entradas {
        let item = item.map_err(|e| ErroNucleo::io(pasta.display().to_string(), e))?;
        let path = item.path();
        let tipo = item
            .file_type()
            .map_err(|e| ErroNucleo::io(path.display().to_string(), e))?;
        if tipo.is_dir() {
            limpar_brarchives_vazios_rec(&path, removidos)?;
        } else if tipo.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("brarchive"))
        {
            let bytes =
                fs::read(&path).map_err(|e| ErroNucleo::io(path.display().to_string(), e))?;
            if ler_brarchive(&bytes)?.is_empty() {
                fs::remove_file(&path)
                    .map_err(|e| ErroNucleo::io(path.display().to_string(), e))?;
                *removidos += 1;
            }
        }
    }
    Ok(())
}

/// Remove recursivamente subpastas vazias abaixo de `pasta`, preservando a propria `pasta`.
pub fn remover_dirs_vazios(pasta: &Path) -> Result<(), ErroNucleo> {
    remover_dirs_vazios_rec(pasta, true)
}

fn remover_dirs_vazios_rec(pasta: &Path, eh_raiz: bool) -> Result<(), ErroNucleo> {
    let entradas =
        fs::read_dir(pasta).map_err(|e| ErroNucleo::io(pasta.display().to_string(), e))?;
    for item in entradas {
        let item = item.map_err(|e| ErroNucleo::io(pasta.display().to_string(), e))?;
        let tipo = item
            .file_type()
            .map_err(|e| ErroNucleo::io(item.path().display().to_string(), e))?;
        if tipo.is_dir() {
            remover_dirs_vazios_rec(&item.path(), false)?;
        }
    }
    if !eh_raiz {
        let ainda_tem = fs::read_dir(pasta)
            .map_err(|e| ErroNucleo::io(pasta.display().to_string(), e))?
            .next()
            .is_some();
        if !ainda_tem {
            fs::remove_dir(pasta).map_err(|e| ErroNucleo::io(pasta.display().to_string(), e))?;
        }
    }
    Ok(())
}

fn restaurar_dir(backup: &Path, destino: &Path) -> Result<(), ErroNucleo> {
    if destino.exists() {
        fs::remove_dir_all(destino)
            .map_err(|e| ErroNucleo::io(destino.display().to_string(), e))?;
    }
    copiar_diretorio(backup, destino)
}
