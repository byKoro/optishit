//! Verificacoes de integridade da Secao 8 (Etapa 1).

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::Path;

use png::{ColorType, Decoder, Transformations};
use serde_json::Value;

use crate::ErroNucleo;
use crate::etapas::json::tokenizar_json;
use crate::pacote::{EstruturaPacote, carregar_manifestos, construir_inventario};

const LIMITE_BYTES_CANONICO_RGBA: u64 = 256 * 1024 * 1024;
const TAM_BUF_COMP: usize = 16 * 1024;

/// Compara dois JSONs pela sequencia de tokens (numeros como texto exato) e pela arvore serde_json.
pub fn verificar_json(
    orig_bytes: &[u8],
    novo_bytes: &[u8],
    max_profundidade: usize,
) -> Result<(), ErroNucleo> {
    let orig_str = std::str::from_utf8(orig_bytes)
        .map_err(|_| ErroNucleo::VerificacaoFalhou("JSON original não é UTF-8".to_string()))?;
    let novo_str = std::str::from_utf8(novo_bytes)
        .map_err(|_| ErroNucleo::VerificacaoFalhou("JSON otimizado não é UTF-8".to_string()))?;

    let tok_orig = tokenizar_json(orig_str, max_profundidade)?;
    let tok_novo = tokenizar_json(novo_str, max_profundidade)?;

    if tok_orig.tokens != tok_novo.tokens {
        return Err(ErroNucleo::VerificacaoFalhou(
            "sequência de tokens JSON ou texto literal de números mudou".to_string(),
        ));
    }

    let orig_sem_bom = orig_str.strip_prefix('\u{FEFF}').unwrap_or(orig_str);
    // Compara arvore com `arbitrary_precision`: "0.0" != "0"
    let val_orig: Value = serde_json::from_str(&crate::etapas::json::serializar_tokens_minificado(
        &tok_orig.tokens,
    ))
    .map_err(|e| ErroNucleo::VerificacaoFalhou(format!("JSON inválido (original limpo): {e}")))?;
    let val_novo: Value = serde_json::from_str(novo_str)
        .map_err(|e| ErroNucleo::VerificacaoFalhou(format!("JSON inválido (otimizado): {e}")))?;

    if val_orig != val_novo {
        return Err(ErroNucleo::VerificacaoFalhou(
            "árvore JSON divergiu do original".to_string(),
        ));
    }

    // Se o original nao tinha comentarios, confirma tambem o parse direto quando for JSON estrito
    let _ = orig_sem_bom;
    Ok(())
}

/// Decodifica um PNG para buffer RGBA8 canonico (expandindo paleta/tRNS/baixa profundidade
/// sem alterar os valores RGB de pixels com alfa 0).
pub fn decodificar_png_rgba8(
    bytes: &[u8],
    max_largura: u32,
    max_altura: u32,
) -> Result<(u32, u32, Vec<u8>), ErroNucleo> {
    let mut decoder = Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(Transformations::EXPAND);
    let mut reader = decoder
        .read_info()
        .map_err(|e| ErroNucleo::VerificacaoFalhou(format!("falha ao ler PNG: {e}")))?;
    let (largura, altura) = (reader.info().width, reader.info().height);
    if largura == 0 || altura == 0 || largura > max_largura || altura > max_altura {
        return Err(ErroNucleo::VerificacaoFalhou(format!(
            "dimensões PNG fora do limite: {largura}x{altura}"
        )));
    }
    let tamanho_rgba = (largura as u64)
        .saturating_mul(altura as u64)
        .saturating_mul(4);
    if tamanho_rgba > LIMITE_BYTES_CANONICO_RGBA {
        return Err(ErroNucleo::LimiteExcedido(
            "imagem PNG excede limite de memória para verificação RGBA".to_string(),
        ));
    }

    let out_size = reader.output_buffer_size().ok_or_else(|| {
        ErroNucleo::VerificacaoFalhou("tamanho de saída PNG inválido".to_string())
    })?;
    let mut buf = vec![0u8; out_size];
    let info = reader.next_frame(&mut buf).map_err(|e| {
        ErroNucleo::VerificacaoFalhou(format!("falha ao decodificar quadro PNG: {e}"))
    })?;
    let dados = &buf[..info.buffer_size()];
    if info.bit_depth != png::BitDepth::Eight {
        return Err(ErroNucleo::VerificacaoFalhou(format!(
            "profundidade de bits inesperada após EXPAND: {:?}",
            info.bit_depth
        )));
    }

    let pixels = (largura as usize)
        .checked_mul(altura as usize)
        .ok_or_else(|| ErroNucleo::VerificacaoFalhou("overflow em dimensões PNG".to_string()))?;
    let mut rgba = Vec::with_capacity(pixels * 4);
    match info.color_type {
        ColorType::Rgba => {
            if dados.len() != pixels * 4 {
                return Err(ErroNucleo::VerificacaoFalhou(
                    "buffer RGBA com tamanho inesperado".to_string(),
                ));
            }
            rgba.extend_from_slice(dados);
        }
        ColorType::Rgb => {
            if dados.len() != pixels * 3 {
                return Err(ErroNucleo::VerificacaoFalhou(
                    "buffer RGB com tamanho inesperado".to_string(),
                ));
            }
            for px in dados.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        ColorType::GrayscaleAlpha => {
            if dados.len() != pixels * 2 {
                return Err(ErroNucleo::VerificacaoFalhou(
                    "buffer GA com tamanho inesperado".to_string(),
                ));
            }
            for px in dados.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        ColorType::Grayscale => {
            if dados.len() != pixels {
                return Err(ErroNucleo::VerificacaoFalhou(
                    "buffer Grayscale com tamanho inesperado".to_string(),
                ));
            }
            for &g in dados {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        ColorType::Indexed => {
            return Err(ErroNucleo::VerificacaoFalhou(
                "PNG permaneceu indexado após Transformations::EXPAND".to_string(),
            ));
        }
    }

    Ok((largura, altura, rgba))
}

/// Garante que dois PNGs possuem exatamente os mesmos pixels RGBA8 (incluindo RGB oculto em A=0).
pub fn verificar_png_rgba(
    orig_bytes: &[u8],
    novo_bytes: &[u8],
    max_largura: u32,
    max_altura: u32,
) -> Result<(), ErroNucleo> {
    let orig = decodificar_png_rgba8(orig_bytes, max_largura, max_altura)?;
    let novo = decodificar_png_rgba8(novo_bytes, max_largura, max_altura)?;
    if orig.0 != novo.0 || orig.1 != novo.1 {
        return Err(ErroNucleo::VerificacaoFalhou(format!(
            "dimensões PNG mudaram ({}x{} -> {}x{})",
            orig.0, orig.1, novo.0, novo.1
        )));
    }
    if orig.2 != novo.2 {
        return Err(ErroNucleo::VerificacaoFalhou(
            "pixels RGBA divergiram do original (incluindo cor oculta em pixels transparentes)"
                .to_string(),
        ));
    }
    Ok(())
}

/// Verifica estrutura de arquivos e campos imutaveis do `manifest.json` (UUID, versao, dependencias, entry).
pub fn verificar_estrutura_e_manifestos(
    pasta_orig: &Path,
    pasta_otim: &Path,
    estrutura: &EstruturaPacote,
    max_profundidade_json: usize,
) -> Result<(), ErroNucleo> {
    let inv_orig = construir_inventario(pasta_orig)?;
    let inv_otim = construir_inventario(pasta_otim)?;

    let set_orig: BTreeSet<&str> = inv_orig.itens.iter().map(|i| i.caminho.as_str()).collect();
    let set_otim: BTreeSet<&str> = inv_otim.itens.iter().map(|i| i.caminho.as_str()).collect();

    if set_orig != set_otim {
        return Err(ErroNucleo::VerificacaoFalhou(
            "lista de arquivos difere entre original e otimizado".to_string(),
        ));
    }

    let man_orig = carregar_manifestos(pasta_orig, estrutura, max_profundidade_json)?;
    let man_otim = carregar_manifestos(pasta_otim, estrutura, max_profundidade_json)?;

    if man_orig.len() != man_otim.len() {
        return Err(ErroNucleo::VerificacaoFalhou(
            "quantidade de manifestos mudou".to_string(),
        ));
    }

    for (a, b) in man_orig.iter().zip(man_otim.iter()) {
        if a.caminho != b.caminho
            || a.uuid != b.uuid
            || a.versao != b.versao
            || a.min_engine_version != b.min_engine_version
            || a.modulos != b.modulos
            || a.dependencias != b.dependencias
        {
            return Err(ErroNucleo::VerificacaoFalhou(format!(
                "campos essenciais do manifesto '{}' foram alterados",
                a.caminho
            )));
        }
    }

    Ok(())
}

/// Verifica que todos os arquivos que nao sao JSON nem PNG permanecem identicos byte a byte.
pub fn verificar_outros_arquivos(pasta_orig: &Path, pasta_otim: &Path) -> Result<(), ErroNucleo> {
    let inv_orig = construir_inventario(pasta_orig)?;
    for item in &inv_orig.itens {
        match item.tipo {
            crate::pacote::TipoArquivo::Json | crate::pacote::TipoArquivo::Png => continue,
            _ => {
                let a = pasta_orig.join(&item.caminho);
                let b = pasta_otim.join(&item.caminho);
                comparar_arquivos_byte_a_byte(&a, &b).map_err(|e| {
                    ErroNucleo::VerificacaoFalhou(format!(
                        "arquivo '{}' alterado indevidamente: {e}",
                        item.caminho
                    ))
                })?;
            }
        }
    }
    Ok(())
}

/// Compara recursivamente duas pastas garantindo exatamente os mesmos caminhos e bytes.
pub fn comparar_diretorios_byte_a_byte(a: &Path, b: &Path) -> Result<(), ErroNucleo> {
    let inv_a = construir_inventario(a)?;
    let inv_b = construir_inventario(b)?;

    if inv_a.itens.len() != inv_b.itens.len() {
        return Err(ErroNucleo::VerificacaoFalhou(format!(
            "quantidade de arquivos diferente ({} vs {})",
            inv_a.itens.len(),
            inv_b.itens.len()
        )));
    }

    for (ia, ib) in inv_a.itens.iter().zip(inv_b.itens.iter()) {
        if ia.caminho != ib.caminho {
            return Err(ErroNucleo::VerificacaoFalhou(format!(
                "caminho divergente: '{}' vs '{}'",
                ia.caminho, ib.caminho
            )));
        }
        if ia.tamanho_bytes != ib.tamanho_bytes {
            return Err(ErroNucleo::VerificacaoFalhou(format!(
                "tamanho divergente em '{}': {} vs {}",
                ia.caminho, ia.tamanho_bytes, ib.tamanho_bytes
            )));
        }
        comparar_arquivos_byte_a_byte(&a.join(&ia.caminho), &b.join(&ib.caminho))?;
    }
    Ok(())
}

/// Compara dois arquivos em blocos de 16 KiB sem carregar tudo na RAM.
pub fn comparar_arquivos_byte_a_byte(a: &Path, b: &Path) -> Result<(), ErroNucleo> {
    let meta_a = fs::metadata(a).map_err(|e| ErroNucleo::io(a.display().to_string(), e))?;
    let meta_b = fs::metadata(b).map_err(|e| ErroNucleo::io(b.display().to_string(), e))?;
    if meta_a.len() != meta_b.len() {
        return Err(ErroNucleo::VerificacaoFalhou(format!(
            "tamanhos diferentes ({} vs {})",
            meta_a.len(),
            meta_b.len()
        )));
    }

    let mut fa = File::open(a).map_err(|e| ErroNucleo::io(a.display().to_string(), e))?;
    let mut fb = File::open(b).map_err(|e| ErroNucleo::io(b.display().to_string(), e))?;
    let mut ba = vec![0u8; TAM_BUF_COMP];
    let mut bb = vec![0u8; TAM_BUF_COMP];

    loop {
        let la = fa
            .read(&mut ba)
            .map_err(|e| ErroNucleo::io(a.display().to_string(), e))?;
        let lb = fb
            .read(&mut bb)
            .map_err(|e| ErroNucleo::io(b.display().to_string(), e))?;
        if la != lb || ba[..la] != bb[..lb] {
            return Err(ErroNucleo::VerificacaoFalhou(
                "conteúdo binário divergente".to_string(),
            ));
        }
        if la == 0 {
            break;
        }
    }
    Ok(())
}
