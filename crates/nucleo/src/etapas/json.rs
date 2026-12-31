//! Placeholder compilavel para o Commit 2; sera substituido pela implementacao completa no Commit 3.

use crate::ErroNucleo;

pub fn limpar_json_para_leitura(
    texto: &str,
    _max_profundidade: usize,
) -> Result<String, ErroNucleo> {
    Ok(texto.strip_prefix('\u{FEFF}').unwrap_or(texto).to_string())
}
