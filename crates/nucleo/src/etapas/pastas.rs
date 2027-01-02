//! Reagrupamento seguro de subpastas JSON antes da geracao de `.brarchive`.
//!
//! No formato `.brarchive` oficial do Bedrock, cada subpasta vira um arquivo separado.
//! Em categorias cujo carregamento e recursivo e independente do caminho (identificadas
//! pelo `identifier` interno do JSON), mover `.json` de subpastas para a raiz da
//! categoria consolida centenas de `.brarchive` em um unico arquivo por categoria,
//! permitindo ao Deflate do zip aproveitar muito mais repeticao entre JSONs.
//!
//! Pastas referenciadas por caminho (`textures`, `sounds`, `loot_tables`, `trading`,
//! `functions`, `structures`, `features`, `feature_rules`, `ui`, `scripts`, `materials`,
//! `texts`, `manifest.json`, `pack_icon.png`) NUNCA sao tocadas.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::pacote::{EstruturaPacote, carregar_manifestos, construir_inventario};
use crate::{ErroNucleo, ResultadoEtapa, StatusEtapa};

const CATEGORIAS_SEGURAS_BP: &[&str] = &[
    "blocks",
    "items",
    "entities",
    "recipes",
    "spawn_rules",
    "biomes",
    "animations",
    "animation_controllers",
    "aim_assist/categories",
    "aim_assist/presets",
    "worldgen/processors",
    "worldgen/structure_sets",
    "worldgen/structures",
    "worldgen/template_pools",
    "cameras/presets",
    "dialogue",
];

const CATEGORIAS_SEGURAS_RP: &[&str] = &[
    "models/blocks",
    "models/entity",
    "animations",
    "animation_controllers",
    "render_controllers",
    "entity",
    "attachables",
    "particles",
    "block_culling",
    "fogs",
    "biomes",
    "items",
];

const MAX_BYTES_NOME_ACHATADO: usize = 72;
const MAX_PREFIXO_CURTO: usize = 48;

type MovimentoArquivo = (PathBuf, PathBuf, u64);

/// Achata subpastas seguras contendo arquivos `.json` dentro dos packs que ainda nao possuem
/// `__brarchive/`, validando que quantidade de arquivos e total de bytes permaneçam identicos.
pub fn achatar_pastas_seguras(
    pasta_trabalho: &Path,
    estrutura: &EstruturaPacote,
    max_prof_json: usize,
) -> Result<ResultadoEtapa, ErroNucleo> {
    let inv_antes = construir_inventario(pasta_trabalho)?;
    let manifestos = carregar_manifestos(pasta_trabalho, estrutura, max_prof_json)?;

    // Mapeia cada pasta de pack para (eh_bp, eh_rp)
    let mut tipos_por_pack: BTreeMap<String, (bool, bool)> = BTreeMap::new();
    for m in &manifestos {
        let prefixo = m
            .caminho
            .rsplit_once('/')
            .map(|(dir, _)| dir.to_string())
            .unwrap_or_default();
        let entry = tipos_por_pack.entry(prefixo).or_insert((false, false));
        for md in &m.modulos {
            match md.tipo.as_str() {
                "data" => entry.0 = true,
                "resources" => entry.1 = true,
                _ => {}
            }
        }
    }

    let mut movimentos_realizados: Vec<(PathBuf, PathBuf, u64)> = Vec::new();
    let mut pastas_removidas = 0usize;
    let mut pulados = 0usize;

    let resultado_exec = (|| -> Result<(), ErroNucleo> {
        for (pack_rel, (eh_bp, eh_rp)) in &tipos_por_pack {
            let pack_dir = if pack_rel.is_empty() {
                pasta_trabalho.to_path_buf()
            } else {
                pasta_trabalho.join(pack_rel)
            };
            if !pack_dir.is_dir() {
                continue;
            }
            if pack_dir.join("__brarchive").exists() {
                pulados += 1;
                continue;
            }

            let mut categorias: Vec<&str> = Vec::new();
            if *eh_bp {
                categorias.extend_from_slice(CATEGORIAS_SEGURAS_BP);
            }
            if *eh_rp {
                categorias.extend_from_slice(CATEGORIAS_SEGURAS_RP);
            }

            for cat in categorias {
                let cat_dir = pack_dir.join(cat);
                if !cat_dir.is_dir() {
                    continue;
                }
                let (movs, rems) = achatar_categoria(&cat_dir)?;
                movimentos_realizados.extend(movs);
                pastas_removidas += rems;
            }
        }
        Ok(())
    })();

    if let Err(err) = resultado_exec {
        reverter_movimentos(&movimentos_realizados);
        return Err(err);
    }

    if movimentos_realizados.is_empty() {
        return Ok(ResultadoEtapa {
            nome: "achatar_pastas".to_string(),
            status: StatusEtapa::Pulada,
            bytes_antes: inv_antes.total_bytes,
            bytes_depois: inv_antes.total_bytes,
            arquivos_alterados: 0,
            arquivos_pulados: pulados,
            observacoes: vec![
                "Nenhuma subpasta elegível com arquivos JSON precisou ser reagrupada.".to_string(),
            ],
        });
    }

    // Verificacao de integridade: nenhum byte nem arquivo pode sumir ou mudar de tamanho
    let verificacao = (|| -> Result<u64, ErroNucleo> {
        for (_orig, dst, tam_esperado) in &movimentos_realizados {
            let meta = fs::metadata(dst).map_err(|e| {
                ErroNucleo::VerificacaoFalhou(format!(
                    "arquivo reagrupado ausente '{}': {e}",
                    dst.display()
                ))
            })?;
            if meta.len() != *tam_esperado {
                return Err(ErroNucleo::VerificacaoFalhou(format!(
                    "tamanho divergente em '{}' ({} != {tam_esperado})",
                    dst.display(),
                    meta.len()
                )));
            }
        }
        let inv_depois = construir_inventario(pasta_trabalho)?;
        if inv_depois.itens.len() != inv_antes.itens.len()
            || inv_depois.total_bytes != inv_antes.total_bytes
        {
            return Err(ErroNucleo::VerificacaoFalhou(format!(
                "inventário divergiu após achatar pastas ({} arq / {} B -> {} arq / {} B)",
                inv_antes.itens.len(),
                inv_antes.total_bytes,
                inv_depois.itens.len(),
                inv_depois.total_bytes
            )));
        }
        Ok(inv_depois.total_bytes)
    })();

    let bytes_depois = match verificacao {
        Ok(b) => b,
        Err(e) => {
            reverter_movimentos(&movimentos_realizados);
            return Err(e);
        }
    };

    let movidos = movimentos_realizados.len();
    Ok(ResultadoEtapa {
        nome: "achatar_pastas".to_string(),
        status: StatusEtapa::Aplicada,
        bytes_antes: inv_antes.total_bytes,
        bytes_depois,
        arquivos_alterados: movidos,
        arquivos_pulados: pulados,
        observacoes: vec![format!(
            "{movidos} arquivo(s) JSON reagrupado(s) em pastas seguras ({pastas_removidas} subpasta(s) removida(s)) para consolidar .brarchive."
        )],
    })
}

fn achatar_categoria(cat_dir: &Path) -> Result<(Vec<MovimentoArquivo>, usize), ErroNucleo> {
    let mut nomes_usados: HashSet<String> = HashSet::new();
    let mut subdirs: Vec<PathBuf> = Vec::new();

    for entrada in
        fs::read_dir(cat_dir).map_err(|e| ErroNucleo::io(cat_dir.display().to_string(), e))?
    {
        let item = entrada.map_err(|e| ErroNucleo::io(cat_dir.display().to_string(), e))?;
        let path = item.path();
        let meta = item
            .metadata()
            .map_err(|e| ErroNucleo::io(path.display().to_string(), e))?;
        if meta.is_file() {
            let nome = item.file_name().to_string_lossy().to_ascii_lowercase();
            nomes_usados.insert(nome);
        } else if meta.is_dir() {
            subdirs.push(path);
        }
    }

    if subdirs.is_empty() {
        return Ok((Vec::new(), 0));
    }
    subdirs.sort();

    let mut arquivos_aninhados: Vec<(String, PathBuf, u64)> = Vec::new();
    let mut todas_subpastas: Vec<PathBuf> = Vec::new();
    for sd in subdirs {
        coletar_jsons_aninhados(cat_dir, &sd, &mut arquivos_aninhados, &mut todas_subpastas)?;
    }

    arquivos_aninhados.sort_by(|a, b| a.0.cmp(&b.0));

    let mut movimentos: Vec<MovimentoArquivo> = Vec::new();
    for (rel, orig_path, tam) in arquivos_aninhados {
        let nome_base = gerar_nome_achatado(&rel);
        let nome_final = resolver_colisao(&nome_base, &mut nomes_usados);
        let dst_path = cat_dir.join(&nome_final);
        if let Err(e) = fs::rename(&orig_path, &dst_path) {
            reverter_movimentos(&movimentos);
            return Err(ErroNucleo::io(
                format!("rename {} -> {}", orig_path.display(), dst_path.display()),
                e,
            ));
        }
        movimentos.push((orig_path, dst_path, tam));
    }

    // Remove apenas subpastas completamente vazias (de baixo para cima)
    todas_subpastas.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    let mut removidas = 0usize;
    for dir in todas_subpastas {
        if fs::remove_dir(&dir).is_ok() {
            removidas += 1;
        }
    }

    Ok((movimentos, removidas))
}

fn coletar_jsons_aninhados(
    cat_dir: &Path,
    dir_atual: &Path,
    arquivos: &mut Vec<(String, PathBuf, u64)>,
    subpastas: &mut Vec<PathBuf>,
) -> Result<(), ErroNucleo> {
    subpastas.push(dir_atual.to_path_buf());
    let mut itens: Vec<_> = fs::read_dir(dir_atual)
        .map_err(|e| ErroNucleo::io(dir_atual.display().to_string(), e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ErroNucleo::io(dir_atual.display().to_string(), e))?;
    itens.sort_by_key(|e| e.file_name());

    for item in itens {
        let path = item.path();
        let meta = item
            .metadata()
            .map_err(|e| ErroNucleo::io(path.display().to_string(), e))?;
        if meta.is_dir() {
            coletar_jsons_aninhados(cat_dir, &path, arquivos, subpastas)?;
        } else if meta.is_file() {
            let eh_json = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"));
            if eh_json {
                let rel = path
                    .strip_prefix(cat_dir)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                arquivos.push((rel, path, meta.len()));
            }
        }
    }
    Ok(())
}

fn gerar_nome_achatado(rel: &str) -> String {
    let candidato = rel.replace('/', "__");
    if candidato.len() <= MAX_BYTES_NOME_ACHATADO {
        return candidato;
    }
    let hash = fnv1a_64(rel.as_bytes());
    let sem_ext = candidato
        .strip_suffix(".json")
        .or_else(|| candidato.strip_suffix(".JSON"))
        .unwrap_or(&candidato);
    let prefixo: String = sem_ext
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .take(MAX_PREFIXO_CURTO)
        .collect();
    let prefixo = if prefixo.is_empty() {
        "arq".to_string()
    } else {
        prefixo
    };
    format!("{prefixo}__{hash:016x}.json")
}

fn resolver_colisao(nome_base: &str, usados: &mut HashSet<String>) -> String {
    let chave_base = nome_base.to_ascii_lowercase();
    if usados.insert(chave_base) {
        return nome_base.to_string();
    }
    let (stem, ext) = match nome_base.rsplit_once('.') {
        Some((s, e)) => (s, format!(".{e}")),
        None => (nome_base, String::new()),
    };
    let mut i = 1usize;
    loop {
        let cand = format!("{stem}_{i}{ext}");
        let chave = cand.to_ascii_lowercase();
        if usados.insert(chave) {
            return cand;
        }
        i += 1;
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn reverter_movimentos(movimentos: &[MovimentoArquivo]) {
    for (orig, dst, _) in movimentos.iter().rev() {
        if let Some(pai) = orig.parent() {
            let _ = fs::create_dir_all(pai);
        }
        let _ = fs::rename(dst, orig);
    }
}
