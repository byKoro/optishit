//! Inventario deterministico dos arquivos de um pacote extraido.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ErroNucleo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TipoArquivo {
    Json,
    Png,
    Script,
    Audio,
    ImagemOutro,
    Lang,
    Mcfunction,
    Mcstructure,
    Outro,
}

impl TipoArquivo {
    pub fn detectar(caminho_rel: &str) -> Self {
        let lower = caminho_rel.to_ascii_lowercase();
        if lower.ends_with(".json") {
            Self::Json
        } else if lower.ends_with(".png") {
            Self::Png
        } else if lower.ends_with(".js") || lower.ends_with(".mjs") || lower.ends_with(".ts") {
            Self::Script
        } else if lower.ends_with(".ogg") || lower.ends_with(".wav") || lower.ends_with(".fsb") {
            Self::Audio
        } else if lower.ends_with(".tga") || lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
            Self::ImagemOutro
        } else if lower.ends_with(".lang") {
            Self::Lang
        } else if lower.ends_with(".mcfunction") {
            Self::Mcfunction
        } else if lower.ends_with(".mcstructure") {
            Self::Mcstructure
        } else {
            Self::Outro
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemArquivo {
    pub caminho: String,
    pub tamanho_bytes: u64,
    pub tipo: TipoArquivo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Inventario {
    pub itens: Vec<ItemArquivo>,
    pub total_bytes: u64,
}

impl Inventario {
    pub fn total_arquivos(&self) -> usize {
        self.itens.len()
    }
}

/// Constroi o inventario ordenado de todos os arquivos regulares dentro de `raiz`.
pub fn construir_inventario(raiz: &Path) -> Result<Inventario, ErroNucleo> {
    let mut itens = Vec::new();
    let mut total_bytes = 0u64;
    coletar_rec(raiz, raiz, &mut itens, &mut total_bytes)?;
    itens.sort_by(|a, b| a.caminho.cmp(&b.caminho));
    Ok(Inventario { itens, total_bytes })
}

fn coletar_rec(
    raiz: &Path,
    atual: &Path,
    itens: &mut Vec<ItemArquivo>,
    total_bytes: &mut u64,
) -> Result<(), ErroNucleo> {
    let entradas =
        fs::read_dir(atual).map_err(|e| ErroNucleo::io(atual.display().to_string(), e))?;
    for item in entradas {
        let item = item.map_err(|e| ErroNucleo::io(atual.display().to_string(), e))?;
        let tipo = item
            .file_type()
            .map_err(|e| ErroNucleo::io(item.path().display().to_string(), e))?;
        let caminho = item.path();
        if tipo.is_dir() {
            coletar_rec(raiz, &caminho, itens, total_bytes)?;
        } else if tipo.is_file() {
            let meta = item
                .metadata()
                .map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
            let tam = meta.len();
            let rel = caminho
                .strip_prefix(raiz)
                .map_err(|_| {
                    ErroNucleo::FormatoInvalido("falha ao calcular caminho relativo".to_string())
                })?
                .to_string_lossy()
                .replace('\\', "/");
            let tipo_arq = TipoArquivo::detectar(&rel);
            *total_bytes = total_bytes.saturating_add(tam);
            itens.push(ItemArquivo {
                caminho: rel,
                tamanho_bytes: tam,
                tipo: tipo_arq,
            });
        }
    }
    Ok(())
}
