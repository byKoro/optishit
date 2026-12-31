//! Opcoes explicitas com perda da Etapa 5 (somente executadas quando o usuario pedir):
//! - `otimizar_paleta_256`: quantizacao sem pontilhado para ate 256 cores em espaco RGBA
//!   pre-multiplicado, separando opacos (`A==255`), translucidos (`1..=254`) e transparentes (`A==0`).
//! - `otimizar_icones_128`: reduz `pack_icon.png` maiores que `128x128` preservando proporcao.
//! - `otimizar_audio_ogg`: converte `.ogg` para mono, Vorbis qualidade 2, sem metadados, via `ffmpeg`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use oxipng::{Options, StripChunks, optimize_from_memory};
use png::{ColorType, Encoder};

use crate::etapas::png::inspecionar_cabecalho_png;
use crate::pacote::{TipoArquivo, construir_inventario};
use crate::problemas::audio::ler_cabecalho_ogg_vorbis;
use crate::relatorio::AmostraPerda;
use crate::verificar::decodificar_png_rgba8;
use crate::{ErroNucleo, Limites, ResultadoEtapa, StatusEtapa};

const ERRO_MEDIO_MAX_PALETA: f64 = 6.0;
const DIM_MAX_ICONE: u32 = 128;

struct CandidataAmostra {
    economia: u64,
    caminho: String,
    bytes_antes: u64,
    bytes_depois: u64,
    detalhe: String,
    antes: Vec<u8>,
    depois: Vec<u8>,
}

/// Reduz texturas PNG com mais de 256 cores para paleta indexada de 8 bits (sem pontilhado).
pub fn otimizar_paleta_256(
    pasta_trabalho: &Path,
    pasta_amostras: Option<&Path>,
    limites: &Limites,
) -> Result<(ResultadoEtapa, Option<AmostraPerda>), ErroNucleo> {
    let inventario = construir_inventario(pasta_trabalho)?;
    let mut bytes_antes = 0u64;
    let mut bytes_depois = 0u64;
    let mut alterados = 0usize;
    let mut pulados = 0usize;
    let mut observacoes = Vec::new();
    let mut melhor_amostra: Option<CandidataAmostra> = None;

    let mut oxipng_opts = Options::from_preset(4);
    oxipng_opts.optimize_alpha = false;
    oxipng_opts.strip = StripChunks::None;

    for item in inventario
        .itens
        .iter()
        .filter(|i| i.tipo == TipoArquivo::Png)
    {
        let nome_baixo = item.caminho.to_ascii_lowercase();
        if nome_baixo.ends_with("/pack_icon.png") || nome_baixo == "pack_icon.png" {
            continue;
        }
        let caminho = pasta_trabalho.join(&item.caminho);
        let orig_len = item.tamanho_bytes;
        bytes_antes = bytes_antes.saturating_add(orig_len);

        if !matches!(inspecionar_cabecalho_png(&caminho, limites), Ok(None)) {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        }

        let orig_bytes =
            fs::read(&caminho).map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
        let Ok((w, h, rgba)) = decodificar_png_rgba8(
            &orig_bytes,
            limites.max_largura_imagem,
            limites.max_altura_imagem,
        ) else {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        };

        // Ignora imagens que ja cabem em <= 256 cores unicas
        let mut unicas: HashSet<[u8; 4]> = HashSet::new();
        let mut mais_que_256 = false;
        for px in rgba.as_chunks::<4>().0 {
            unicas.insert(*px);
            if unicas.len() > 256 {
                mais_que_256 = true;
                break;
            }
        }
        if !mais_que_256 {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        }

        let Some((paleta, indices, erro_medio)) = quantizar_premult_disjunto(&rgba) else {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        };
        if erro_medio > ERRO_MEDIO_MAX_PALETA {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        }

        let Ok(codificado) = codificar_png_indexado(w, h, &paleta, &indices) else {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        };
        let final_bytes = optimize_from_memory(&codificado, &oxipng_opts)
            .ok()
            .filter(|b| b.len() < codificado.len())
            .unwrap_or(codificado);

        if final_bytes.len() as u64 >= orig_len {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        }

        fs::write(&caminho, &final_bytes)
            .map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
        let novo_len = final_bytes.len() as u64;
        let economia = orig_len.saturating_sub(novo_len);
        bytes_depois = bytes_depois.saturating_add(novo_len);
        alterados += 1;

        let atualizar = melhor_amostra
            .as_ref()
            .is_none_or(|m| economia > m.economia);
        if atualizar && pasta_amostras.is_some() {
            melhor_amostra = Some(CandidataAmostra {
                economia,
                caminho: item.caminho.clone(),
                bytes_antes: orig_len,
                bytes_depois: novo_len,
                detalhe: format!(
                    "Paleta 256 cores sem pontilhado (erro médio pré-multiplicado: {erro_medio:.2}/255)"
                ),
                antes: orig_bytes,
                depois: final_bytes,
            });
        }
    }

    let amostra = if let (Some(dir_am), Some(m)) = (pasta_amostras, melhor_amostra) {
        fs::create_dir_all(dir_am).map_err(|e| ErroNucleo::io(dir_am.display().to_string(), e))?;
        let n_antes = "amostra_paleta_antes.png";
        let n_depois = "amostra_paleta_depois.png";
        fs::write(dir_am.join(n_antes), &m.antes)
            .map_err(|e| ErroNucleo::io("amostra_paleta_antes.png", e))?;
        fs::write(dir_am.join(n_depois), &m.depois)
            .map_err(|e| ErroNucleo::io("amostra_paleta_depois.png", e))?;
        Some(AmostraPerda {
            categoria: "paleta_256".to_string(),
            arquivo_origem: m.caminho,
            bytes_antes: m.bytes_antes,
            bytes_depois: m.bytes_depois,
            detalhe: m.detalhe,
            arquivo_amostra_antes: n_antes.to_string(),
            arquivo_amostra_depois: n_depois.to_string(),
        })
    } else {
        None
    };

    if alterados == 0 {
        observacoes.push("Nenhuma textura PNG elegível reduziu com paleta 256 cores.".to_string());
    }

    Ok((
        ResultadoEtapa {
            nome: "paleta_256_perda".to_string(),
            status: if alterados > 0 {
                StatusEtapa::Aplicada
            } else {
                StatusEtapa::Pulada
            },
            bytes_antes,
            bytes_depois,
            arquivos_alterados: alterados,
            arquivos_pulados: pulados,
            observacoes,
        },
        amostra,
    ))
}

/// Redimensiona `pack_icon.png` maiores que `128x128` preservando proporcao (media de area pre-multiplicada).
pub fn otimizar_icones_128(
    pasta_trabalho: &Path,
    pasta_amostras: Option<&Path>,
    limites: &Limites,
) -> Result<(ResultadoEtapa, Option<AmostraPerda>), ErroNucleo> {
    let inventario = construir_inventario(pasta_trabalho)?;
    let mut bytes_antes = 0u64;
    let mut bytes_depois = 0u64;
    let mut alterados = 0usize;
    let mut pulados = 0usize;
    let mut observacoes = Vec::new();
    let mut melhor_amostra: Option<CandidataAmostra> = None;

    let mut oxipng_opts = Options::from_preset(4);
    oxipng_opts.optimize_alpha = false;
    oxipng_opts.strip = StripChunks::None;

    for item in inventario.itens.iter().filter(|i| {
        i.tipo == TipoArquivo::Png && {
            let low = i.caminho.to_ascii_lowercase();
            low == "pack_icon.png" || low.ends_with("/pack_icon.png")
        }
    }) {
        let caminho = pasta_trabalho.join(&item.caminho);
        let orig_len = item.tamanho_bytes;
        bytes_antes = bytes_antes.saturating_add(orig_len);

        if !matches!(inspecionar_cabecalho_png(&caminho, limites), Ok(None)) {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        }
        let orig_bytes =
            fs::read(&caminho).map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
        let Ok((w, h, rgba)) = decodificar_png_rgba8(
            &orig_bytes,
            limites.max_largura_imagem,
            limites.max_altura_imagem,
        ) else {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        };

        if w <= DIM_MAX_ICONE && h <= DIM_MAX_ICONE {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        }

        let (nw, nh) = if w >= h {
            (
                DIM_MAX_ICONE,
                ((h as f64 * DIM_MAX_ICONE as f64) / w as f64)
                    .round()
                    .max(1.0) as u32,
            )
        } else {
            (
                ((w as f64 * DIM_MAX_ICONE as f64) / h as f64)
                    .round()
                    .max(1.0) as u32,
                DIM_MAX_ICONE,
            )
        };

        let redim = redimensionar_area_premult(&rgba, w, h, nw, nh);
        let Ok(codificado) = codificar_png_rgba(nw, nh, &redim) else {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        };
        let final_bytes = optimize_from_memory(&codificado, &oxipng_opts)
            .ok()
            .filter(|b| b.len() < codificado.len())
            .unwrap_or(codificado);

        if final_bytes.len() as u64 >= orig_len {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        }

        fs::write(&caminho, &final_bytes)
            .map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
        let novo_len = final_bytes.len() as u64;
        let economia = orig_len.saturating_sub(novo_len);
        bytes_depois = bytes_depois.saturating_add(novo_len);
        alterados += 1;

        let atualizar = melhor_amostra
            .as_ref()
            .is_none_or(|m| economia > m.economia);
        if atualizar && pasta_amostras.is_some() {
            melhor_amostra = Some(CandidataAmostra {
                economia,
                caminho: item.caminho.clone(),
                bytes_antes: orig_len,
                bytes_depois: novo_len,
                detalhe: format!("Redimensionado {w}x{h} → {nw}x{nh}"),
                antes: orig_bytes,
                depois: final_bytes,
            });
        }
    }

    let amostra = if let (Some(dir_am), Some(m)) = (pasta_amostras, melhor_amostra) {
        fs::create_dir_all(dir_am).map_err(|e| ErroNucleo::io(dir_am.display().to_string(), e))?;
        let n_antes = "amostra_icone_antes.png";
        let n_depois = "amostra_icone_depois.png";
        fs::write(dir_am.join(n_antes), &m.antes)
            .map_err(|e| ErroNucleo::io("amostra_icone_antes.png", e))?;
        fs::write(dir_am.join(n_depois), &m.depois)
            .map_err(|e| ErroNucleo::io("amostra_icone_depois.png", e))?;
        Some(AmostraPerda {
            categoria: "icone_128".to_string(),
            arquivo_origem: m.caminho,
            bytes_antes: m.bytes_antes,
            bytes_depois: m.bytes_depois,
            detalhe: m.detalhe,
            arquivo_amostra_antes: n_antes.to_string(),
            arquivo_amostra_depois: n_depois.to_string(),
        })
    } else {
        None
    };

    if alterados == 0 {
        observacoes.push("Nenhum `pack_icon.png` acima de 128x128 precisou redução.".to_string());
    }

    Ok((
        ResultadoEtapa {
            nome: "icone_128_perda".to_string(),
            status: if alterados > 0 {
                StatusEtapa::Aplicada
            } else {
                StatusEtapa::Pulada
            },
            bytes_antes,
            bytes_depois,
            arquivos_alterados: alterados,
            arquivos_pulados: pulados,
            observacoes,
        },
        amostra,
    ))
}

/// Converte arquivos `.ogg` para Ogg Vorbis mono, qualidade 2, sem metadados, usando `ffmpeg`.
pub fn otimizar_audio_ogg(
    pasta_trabalho: &Path,
    pasta_amostras: Option<&Path>,
    ffmpeg_bin: &Path,
    bwrap: Option<&Path>,
    timeout_seg: u64,
) -> Result<(ResultadoEtapa, Option<AmostraPerda>), ErroNucleo> {
    let inventario = construir_inventario(pasta_trabalho)?;
    let oggs: Vec<_> = inventario
        .itens
        .iter()
        .filter(|i| {
            i.tipo == TipoArquivo::Audio && i.caminho.to_ascii_lowercase().ends_with(".ogg")
        })
        .collect();
    if oggs.is_empty() {
        return Ok((
            ResultadoEtapa {
                nome: "audio_ogg_perda".to_string(),
                status: StatusEtapa::Pulada,
                bytes_antes: 0,
                bytes_depois: 0,
                arquivos_alterados: 0,
                arquivos_pulados: 0,
                observacoes: vec!["Nenhum arquivo `.ogg` encontrado.".to_string()],
            },
            None,
        ));
    }

    if !ffmpeg_disponivel(ffmpeg_bin) {
        let total = oggs.iter().map(|i| i.tamanho_bytes).sum();
        return Ok((
            ResultadoEtapa {
                nome: "audio_ogg_perda".to_string(),
                status: StatusEtapa::Pulada,
                bytes_antes: total,
                bytes_depois: total,
                arquivos_alterados: 0,
                arquivos_pulados: oggs.len(),
                observacoes: vec![format!(
                    "ffmpeg ('{}') não encontrado; arquivos `.ogg` mantidos intactos.",
                    ffmpeg_bin.display()
                )],
            },
            None,
        ));
    }

    let mut bytes_antes = 0u64;
    let mut bytes_depois = 0u64;
    let mut alterados = 0usize;
    let mut pulados = 0usize;
    let mut observacoes = Vec::new();
    let mut melhor_amostra: Option<CandidataAmostra> = None;

    let tmp_dir = pasta_trabalho
        .parent()
        .unwrap_or(pasta_trabalho)
        .join("__tmp_audio_ogg");
    fs::create_dir_all(&tmp_dir).map_err(|e| ErroNucleo::io(tmp_dir.display().to_string(), e))?;
    let _guard = crate::PastaGuard(tmp_dir.clone());
    let out_tmp = tmp_dir.join("convertido.ogg");

    for item in oggs {
        let orig_path = pasta_trabalho.join(&item.caminho);
        let orig_len = item.tamanho_bytes;
        bytes_antes = bytes_antes.saturating_add(orig_len);
        let _ = fs::remove_file(&out_tmp);

        let ok = executar_ffmpeg_vorbis(&orig_path, &out_tmp, ffmpeg_bin, bwrap, timeout_seg);
        if !ok || !out_tmp.is_file() {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        }

        let novo_bytes = match fs::read(&out_tmp) {
            Ok(b) => b,
            Err(_) => {
                bytes_depois = bytes_depois.saturating_add(orig_len);
                pulados += 1;
                continue;
            }
        };
        let cab_ok = ler_cabecalho_ogg_vorbis(&novo_bytes)
            .is_some_and(|info| info.canais == 1 && info.taxa_amostragem_hz > 0);
        if !cab_ok || novo_bytes.len() as u64 >= orig_len {
            bytes_depois = bytes_depois.saturating_add(orig_len);
            pulados += 1;
            continue;
        }

        let orig_bytes =
            fs::read(&orig_path).map_err(|e| ErroNucleo::io(orig_path.display().to_string(), e))?;
        fs::write(&orig_path, &novo_bytes)
            .map_err(|e| ErroNucleo::io(orig_path.display().to_string(), e))?;
        let novo_len = novo_bytes.len() as u64;
        let economia = orig_len.saturating_sub(novo_len);
        bytes_depois = bytes_depois.saturating_add(novo_len);
        alterados += 1;

        let atualizar = melhor_amostra
            .as_ref()
            .is_none_or(|m| economia > m.economia);
        if atualizar && pasta_amostras.is_some() {
            melhor_amostra = Some(CandidataAmostra {
                economia,
                caminho: item.caminho.clone(),
                bytes_antes: orig_len,
                bytes_depois: novo_len,
                detalhe: "Ogg Vorbis mono, qualidade 2, sem metadados".to_string(),
                antes: orig_bytes,
                depois: novo_bytes,
            });
        }
    }

    let amostra = if let (Some(dir_am), Some(m)) = (pasta_amostras, melhor_amostra) {
        fs::create_dir_all(dir_am).map_err(|e| ErroNucleo::io(dir_am.display().to_string(), e))?;
        let n_antes = "amostra_audio_antes.ogg";
        let n_depois = "amostra_audio_depois.ogg";
        fs::write(dir_am.join(n_antes), &m.antes)
            .map_err(|e| ErroNucleo::io("amostra_audio_antes.ogg", e))?;
        fs::write(dir_am.join(n_depois), &m.depois)
            .map_err(|e| ErroNucleo::io("amostra_audio_depois.ogg", e))?;
        Some(AmostraPerda {
            categoria: "audio_ogg".to_string(),
            arquivo_origem: m.caminho,
            bytes_antes: m.bytes_antes,
            bytes_depois: m.bytes_depois,
            detalhe: m.detalhe,
            arquivo_amostra_antes: n_antes.to_string(),
            arquivo_amostra_depois: n_depois.to_string(),
        })
    } else {
        None
    };

    if alterados == 0 {
        observacoes.push("Nenhum arquivo `.ogg` ficou menor após conversão.".to_string());
    }

    Ok((
        ResultadoEtapa {
            nome: "audio_ogg_perda".to_string(),
            status: if alterados > 0 {
                StatusEtapa::Aplicada
            } else {
                StatusEtapa::Pulada
            },
            bytes_antes,
            bytes_depois,
            arquivos_alterados: alterados,
            arquivos_pulados: pulados,
            observacoes,
        },
        amostra,
    ))
}

fn ffmpeg_disponivel(ffmpeg_bin: &Path) -> bool {
    Command::new(ffmpeg_bin)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn executar_ffmpeg_vorbis(
    entrada: &Path,
    saida: &Path,
    ffmpeg_bin: &Path,
    bwrap: Option<&Path>,
    timeout_seg: u64,
) -> bool {
    #[cfg(target_os = "linux")]
    let mut cmd = if let Some(bwrap_bin) = bwrap {
        let mut c = Command::new(bwrap_bin);
        c.args([
            "--unshare-net",
            "--die-with-parent",
            "--ro-bind",
            "/",
            "/",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--bind",
        ])
        .arg(saida.parent().unwrap_or(saida))
        .arg(saida.parent().unwrap_or(saida))
        .arg("--")
        .arg(ffmpeg_bin);
        c
    } else {
        Command::new(ffmpeg_bin)
    };
    #[cfg(not(target_os = "linux"))]
    let mut cmd = {
        let _ = bwrap;
        Command::new(ffmpeg_bin)
    };

    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(entrada)
        .args([
            "-vn",
            "-map_metadata",
            "-1",
            "-ac",
            "1",
            "-c:a",
            "libvorbis",
            "-q:a",
            "2",
            "-threads",
            "1",
        ])
        .arg(saida)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let limite = Duration::from_secs(timeout_seg.clamp(5, 120));
    let inicio = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return st.success(),
            Ok(None) => {
                if inicio.elapsed() >= limite {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[derive(Clone, Copy)]
struct CorConta {
    /// RGBA pre-multiplicado: `[r*a/255, g*a/255, b*a/255, a]`
    pr: u8,
    pg: u8,
    pb: u8,
    a: u8,
    peso: u64,
}

/// Quantiza em ate 256 entradas separando estritamente transparente (`a==0`),
/// translucido (`1..=254`) e opaco (`a==255`). Sem pontilhado.
fn quantizar_premult_disjunto(rgba: &[u8]) -> Option<(Vec<[u8; 4]>, Vec<u8>, f64)> {
    let mut map_trans = false;
    let mut map_transl: HashMap<[u8; 4], u64> = HashMap::new();
    let mut map_opaco: HashMap<[u8; 4], u64> = HashMap::new();

    for px in rgba.as_chunks::<4>().0 {
        match px[3] {
            0 => map_trans = true,
            255 => *map_opaco.entry(*px).or_insert(0) += 1,
            _ => *map_transl.entry(*px).or_insert(0) += 1,
        }
    }

    let slot_trans = usize::from(map_trans);
    let rest = 256usize.saturating_sub(slot_trans);
    if rest == 0 {
        return None;
    }

    let n_transl_u = map_transl.len();
    let n_opaco_u = map_opaco.len();
    let (k_transl, k_opaco) = if n_transl_u == 0 {
        (0, rest)
    } else if n_opaco_u == 0 {
        (rest, 0)
    } else {
        let total = n_transl_u + n_opaco_u;
        let kt = ((n_transl_u as f64 / total as f64) * rest as f64).round() as usize;
        let kt = kt.clamp(1, rest.saturating_sub(1)).min(n_transl_u);
        let ko = rest.saturating_sub(kt).min(n_opaco_u);
        let kt = (rest - ko).min(n_transl_u);
        (kt, ko)
    };

    let mut paleta: Vec<[u8; 4]> = Vec::with_capacity(256);
    let idx_trans = if map_trans {
        paleta.push([0, 0, 0, 0]);
        Some(0usize)
    } else {
        None
    };

    let pal_transl_start = paleta.len();
    let pal_transl = median_cut_bucket(map_transl, k_transl);
    paleta.extend_from_slice(&pal_transl);
    let pal_transl_end = paleta.len();

    let pal_opaco_start = paleta.len();
    let pal_opaco = median_cut_bucket(map_opaco, k_opaco);
    paleta.extend_from_slice(&pal_opaco);
    let pal_opaco_end = paleta.len();

    if paleta.is_empty() || paleta.len() > 256 {
        return None;
    }

    let pal_premult: Vec<[f64; 4]> = paleta.iter().map(|c| para_premult(*c)).collect();
    let mut indices = Vec::with_capacity(rgba.len() / 4);
    let mut soma_erro = 0.0f64;
    let total_canais = rgba.len() as f64;

    for px in rgba.as_chunks::<4>().0 {
        let pm = para_premult(*px);
        let chosen = match px[3] {
            0 => idx_trans?,
            255 => mais_proximo(&pal_premult, pal_opaco_start, pal_opaco_end, pm),
            _ => mais_proximo(&pal_premult, pal_transl_start, pal_transl_end, pm),
        };
        let cp = pal_premult[chosen];
        soma_erro += (pm[0] - cp[0]).abs()
            + (pm[1] - cp[1]).abs()
            + (pm[2] - cp[2]).abs()
            + (pm[3] - cp[3]).abs();
        indices.push(chosen as u8);
    }

    Some((paleta, indices, soma_erro / total_canais.max(1.0)))
}

fn para_premult(px: [u8; 4]) -> [f64; 4] {
    let a = px[3] as f64 / 255.0;
    [
        px[0] as f64 * a,
        px[1] as f64 * a,
        px[2] as f64 * a,
        px[3] as f64,
    ]
}

fn mais_proximo(pal_premult: &[[f64; 4]], inicio: usize, fim: usize, alvo: [f64; 4]) -> usize {
    let mut best_idx = inicio;
    let mut best_dist = f64::MAX;
    for (i, c) in pal_premult.iter().enumerate().take(fim).skip(inicio) {
        let dr = alvo[0] - c[0];
        let dg = alvo[1] - c[1];
        let db = alvo[2] - c[2];
        let da = alvo[3] - c[3];
        let dist = dr * dr + dg * dg + db * db + da * da;
        if dist < best_dist {
            best_dist = dist;
            best_idx = i;
        }
    }
    best_idx
}

fn median_cut_bucket(mapa: HashMap<[u8; 4], u64>, k: usize) -> Vec<[u8; 4]> {
    if k == 0 || mapa.is_empty() {
        return Vec::new();
    }
    if mapa.len() <= k {
        return mapa.into_keys().collect();
    }
    let itens: Vec<CorConta> = mapa
        .into_iter()
        .map(|(px, peso)| {
            let pm = para_premult(px);
            CorConta {
                pr: pm[0].round() as u8,
                pg: pm[1].round() as u8,
                pb: pm[2].round() as u8,
                a: px[3],
                peso,
            }
        })
        .collect();

    let mut caixas = vec![itens];
    while caixas.len() < k {
        let Some((pos, canal)) = caixas
            .iter()
            .enumerate()
            .filter(|(_, c)| c.len() > 1)
            .map(|(i, c)| {
                let (r_span, best_ch) = maior_amplitude(c);
                (i, best_ch, r_span)
            })
            .max_by_key(|(_, _, span)| *span)
            .map(|(i, ch, _)| (i, ch))
        else {
            break;
        };
        let mut caixa = caixas.swap_remove(pos);
        caixa.sort_by_key(|c| match canal {
            0 => c.pr,
            1 => c.pg,
            2 => c.pb,
            _ => c.a,
        });
        let total_peso: u64 = caixa.iter().map(|c| c.peso).sum();
        let metade = total_peso / 2;
        let mut acc = 0u64;
        let mut split = 1usize;
        for (i, c) in caixa.iter().enumerate() {
            acc += c.peso;
            if acc >= metade && i + 1 < caixa.len() {
                split = i + 1;
                break;
            }
        }
        let dir = caixa.split_off(split);
        caixas.push(caixa);
        caixas.push(dir);
    }

    caixas.into_iter().map(|c| media_caixa(&c)).collect()
}

fn maior_amplitude(c: &[CorConta]) -> (u8, usize) {
    let (mut min_r, mut max_r) = (255u8, 0u8);
    let (mut min_g, mut max_g) = (255u8, 0u8);
    let (mut min_b, mut max_b) = (255u8, 0u8);
    let (mut min_a, mut max_a) = (255u8, 0u8);
    for p in c {
        min_r = min_r.min(p.pr);
        max_r = max_r.max(p.pr);
        min_g = min_g.min(p.pg);
        max_g = max_g.max(p.pg);
        min_b = min_b.min(p.pb);
        max_b = max_b.max(p.pb);
        min_a = min_a.min(p.a);
        max_a = max_a.max(p.a);
    }
    let spans = [
        (max_r - min_r, 0),
        (max_g - min_g, 1),
        (max_b - min_b, 2),
        (max_a - min_a, 3),
    ];
    spans.into_iter().max_by_key(|(s, _)| *s).unwrap_or((0, 0))
}

fn media_caixa(c: &[CorConta]) -> [u8; 4] {
    let mut sr = 0.0f64;
    let mut sg = 0.0f64;
    let mut sb = 0.0f64;
    let mut sa = 0.0f64;
    let mut sw = 0.0f64;
    for p in c {
        let w = p.peso as f64;
        sr += p.pr as f64 * w;
        sg += p.pg as f64 * w;
        sb += p.pb as f64 * w;
        sa += p.a as f64 * w;
        sw += w;
    }
    let a_mean = (sa / sw.max(1.0)).clamp(1.0, 255.0);
    let a_norm = a_mean / 255.0;
    let r = ((sr / sw.max(1.0)) / a_norm).round().clamp(0.0, 255.0) as u8;
    let g = ((sg / sw.max(1.0)) / a_norm).round().clamp(0.0, 255.0) as u8;
    let b = ((sb / sw.max(1.0)) / a_norm).round().clamp(0.0, 255.0) as u8;
    [r, g, b, a_mean.round() as u8]
}

fn redimensionar_area_premult(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    for dy in 0..dh {
        let y0 = (dy as f64 * sh as f64) / dh as f64;
        let y1 = ((dy + 1) as f64 * sh as f64) / dh as f64;
        let sy_start = y0.floor() as u32;
        let sy_end = (y1.ceil() as u32).min(sh);
        for dx in 0..dw {
            let x0 = (dx as f64 * sw as f64) / dw as f64;
            let x1 = ((dx + 1) as f64 * sw as f64) / dw as f64;
            let sx_start = x0.floor() as u32;
            let sx_end = (x1.ceil() as u32).min(sw);

            let (mut sr, mut sg, mut sb, mut sa, mut sp) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for sy in sy_start..sy_end {
                let wy = (y1.min((sy + 1) as f64) - y0.max(sy as f64)).max(0.0);
                for sx in sx_start..sx_end {
                    let wx = (x1.min((sx + 1) as f64) - x0.max(sx as f64)).max(0.0);
                    let w = wx * wy;
                    let i = ((sy * sw + sx) * 4) as usize;
                    let a = src[i + 3] as f64 / 255.0;
                    sr += src[i] as f64 * a * w;
                    sg += src[i + 1] as f64 * a * w;
                    sb += src[i + 2] as f64 * a * w;
                    sa += src[i + 3] as f64 * w;
                    sp += w;
                }
            }
            let oi = ((dy * dw + dx) * 4) as usize;
            let a_mean = (sa / sp.max(1e-9)).clamp(0.0, 255.0);
            if a_mean <= 0.5 {
                out[oi..oi + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else {
                let a_norm = a_mean / 255.0;
                out[oi] = ((sr / sp) / a_norm).round().clamp(0.0, 255.0) as u8;
                out[oi + 1] = ((sg / sp) / a_norm).round().clamp(0.0, 255.0) as u8;
                out[oi + 2] = ((sb / sp) / a_norm).round().clamp(0.0, 255.0) as u8;
                out[oi + 3] = a_mean.round() as u8;
            }
        }
    }
    out
}

fn codificar_png_indexado(
    w: u32,
    h: u32,
    paleta: &[[u8; 4]],
    indices: &[u8],
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, w, h);
    enc.set_color(ColorType::Indexed);
    enc.set_depth(png::BitDepth::Eight);
    let mut plte = Vec::with_capacity(paleta.len() * 3);
    let mut trns = Vec::with_capacity(paleta.len());
    let mut tem_alpha = false;
    for c in paleta {
        plte.extend_from_slice(&[c[0], c[1], c[2]]);
        trns.push(c[3]);
        if c[3] < 255 {
            tem_alpha = true;
        }
    }
    enc.set_palette(plte);
    if tem_alpha {
        enc.set_trns(trns);
    }
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(indices)
        .map_err(|e| e.to_string())?;
    drop(writer);
    Ok(out)
}

fn codificar_png_rgba(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, w, h);
    enc.set_color(ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    drop(writer);
    Ok(out)
}
