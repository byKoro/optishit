//! Publicacao opcional de arquivos grandes (> limite do Discord) com token aleatorio
//! de 32 hex chars e expiracao automatica (Secao 11, zero crates extras).

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::config::ArquivosGrandesConfig;

static SEQ_TOKEN: AtomicU64 = AtomicU64::new(0);

/// Publica `origem` em `<dir_publico>/<token_32_hex>/<nome_seguro>` e devolve a URL HTTPS.
pub fn publicar_arquivo_temporario(
    cfg: &ArquivosGrandesConfig,
    origem: &Path,
    nome_arquivo: &str,
) -> Result<String, String> {
    if !cfg.habilitado {
        return Err("hospedagem de arquivos grandes não está habilitada".to_string());
    }
    let url_base = cfg.url_base.trim().trim_end_matches('/');
    if !url_base.starts_with("https://") {
        return Err("url_base de [arquivos_grandes] deve começar com https://".to_string());
    }
    let dir_publico = cfg.dir_publico.trim();
    if dir_publico.is_empty() {
        return Err("dir_publico de [arquivos_grandes] está vazio".to_string());
    }

    let token = gerar_token_32_hex();
    let pasta_token = Path::new(dir_publico).join(&token);
    fs::create_dir_all(&pasta_token)
        .map_err(|e| format!("falha ao criar pasta pública temporária: {e}"))?;

    let nome_seguro = sanitizar_nome_arquivo(nome_arquivo);
    let destino = pasta_token.join(&nome_seguro);
    fs::copy(origem, &destino)
        .map_err(|e| format!("falha ao copiar arquivo grande para pasta pública: {e}"))?;

    Ok(format!("{url_base}/{token}/{nome_seguro}"))
}

/// Remove pastas temporarias publicadas mais antigas que `validade_horas`.
pub fn varrer_arquivos_grandes_expirados(cfg: &ArquivosGrandesConfig) {
    if !cfg.habilitado || cfg.dir_publico.trim().is_empty() {
        return;
    }
    let max_idade = Duration::from_secs(cfg.validade_horas.max(1).saturating_mul(3600));
    let agora = SystemTime::now();
    let Ok(entradas) = fs::read_dir(cfg.dir_publico.trim()) else {
        return;
    };
    for item in entradas.flatten() {
        let caminho = item.path();
        if !caminho.is_dir() {
            continue;
        }
        let nome = item.file_name().to_string_lossy().into_owned();
        if nome.len() != 32 || !nome.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let expirado = item
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| agora.duration_since(m).ok())
            .is_some_and(|idade| idade >= max_idade);
        if expirado {
            let _ = fs::remove_dir_all(&caminho);
        }
    }
}

fn gerar_token_32_hex() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let pid = std::process::id() as u64;
    let seq = SEQ_TOKEN.fetch_add(1, Ordering::Relaxed);

    let mut h1 = RandomState::new().build_hasher();
    h1.write_u64(nanos);
    h1.write_u64(pid);
    h1.write_u64(seq);
    let a = h1.finish();

    let mut h2 = RandomState::new().build_hasher();
    h2.write_u64(a.rotate_left(17));
    h2.write_u64(nanos ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let b = h2.finish();

    format!("{a:016x}{b:016x}")
}

fn sanitizar_nome_arquivo(nome: &str) -> String {
    let limpo: String = nome
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if limpo.is_empty() {
        "addon.mcaddon".to_string()
    } else {
        limpo
    }
}
