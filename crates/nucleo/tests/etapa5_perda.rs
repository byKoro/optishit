//! Testes das opcoes com perda e modo maximo da Etapa 5.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use nucleo::etapas::perda::{otimizar_audio_ogg, otimizar_icones_128, otimizar_paleta_256};
use nucleo::pacote::EstruturaPacote;
use nucleo::problemas::audio::ler_cabecalho_ogg_vorbis;
use nucleo::relatorio::{Relatorio, renderizar_markdown, renderizar_resumo_discord};
use nucleo::verificar::decodificar_png_rgba8;
use nucleo::{AVISO_OBRIGATORIO, Compatibilidade, Limites, OpcoesPerda, StatusEtapa};
use png::{ColorType, Encoder};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct DirTemp(PathBuf);

impl DirTemp {
    fn novo(nome: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "optishit-test-e5-{nome}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("criar dir temp");
        Self(p)
    }
}

impl Drop for DirTemp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn salvar_png_rgba(caminho: &Path, w: u32, h: u32, rgba: &[u8]) {
    if let Some(p) = caminho.parent() {
        fs::create_dir_all(p).unwrap();
    }
    let mut bytes = Vec::new();
    let mut enc = Encoder::new(&mut bytes, w, h);
    enc.set_color(ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().unwrap();
    wr.write_image_data(rgba).unwrap();
    drop(wr);
    fs::write(caminho, bytes).unwrap();
}

#[test]
fn paleta_256_separa_alpha_gera_amostra_e_reduz_tamanho() {
    let tmp = DirTemp::novo("paleta");
    let pack = tmp.0.join("pack");
    let am = tmp.0.join("amostras");
    let (w, h) = (128u32, 128u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let mut seed: u32 = 0x1234_5678;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed >> 24
    };
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let n1 = (next() % 12) as u8;
            let n2 = (next() % 12) as u8;
            let n3 = (next() % 12) as u8;
            let (r, g, b, a) = if x < 32 {
                // Transparente com cor escondida
                (200, 10, 10, 0)
            } else if x < 64 {
                // Translucido com textura ruidosa
                (120 + n1, 80 + n2, 180 + n3, 128)
            } else {
                // Opaco com >500 cores agrupadas em 4 regioes (parecido com textura realista)
                let base_r = if y < 64 { 60 } else { 150 };
                let base_g = if x < 96 { 80 } else { 170 };
                (base_r + n1, base_g + n2, 100 + n3, 255)
            };
            rgba[i..i + 4].copy_from_slice(&[r, g, b, a]);
        }
    }
    let arq = pack.join("textures/gradiente.png");
    salvar_png_rgba(&arq, w, h, &rgba);

    let (res, amostra) = otimizar_paleta_256(&pack, Some(&am), &Limites::default()).unwrap();
    assert_eq!(
        res.status,
        StatusEtapa::Aplicada,
        "obs={:?}",
        res.observacoes
    );
    assert!(res.bytes_depois < res.bytes_antes);
    let a = amostra.expect("amostra deve ser gerada");
    assert!(am.join(&a.arquivo_amostra_antes).is_file());
    assert!(am.join(&a.arquivo_amostra_depois).is_file());

    let novo = fs::read(&arq).unwrap();
    let (_, _, novo_rgba) = decodificar_png_rgba8(&novo, 1024, 1024).unwrap();
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let na = novo_rgba[i + 3];
            if x < 32 {
                assert_eq!(na, 0, "pixel transparente deve continuar A==0");
            } else if x < 64 {
                assert!(
                    (1..=254).contains(&na),
                    "pixel translucido deve ficar no balde translucido"
                );
            } else {
                assert_eq!(na, 255, "pixel opaco deve continuar A==255");
            }
        }
    }
}

#[test]
fn icone_128_redimensiona_e_gera_amostra() {
    let tmp = DirTemp::novo("icone");
    let pack = tmp.0.join("pack");
    let am = tmp.0.join("amostras");
    let (w, h) = (256u32, 256u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            rgba[i] = ((x * 3 + y) % 256) as u8;
            rgba[i + 1] = ((x + y * 5) % 256) as u8;
            rgba[i + 2] = ((x ^ y) % 256) as u8;
            rgba[i + 3] = 255;
        }
    }
    let arq = pack.join("pack_icon.png");
    salvar_png_rgba(&arq, w, h, &rgba);

    let (res, amostra) = otimizar_icones_128(&pack, Some(&am), &Limites::default()).unwrap();
    assert_eq!(res.status, StatusEtapa::Aplicada);
    assert!(res.bytes_depois < res.bytes_antes);
    let a = amostra.expect("amostra de icone gerada");
    assert!(am.join(&a.arquivo_amostra_antes).is_file());
    assert!(am.join(&a.arquivo_amostra_depois).is_file());

    let novo = fs::read(&arq).unwrap();
    let (nw, nh, _) = decodificar_png_rgba8(&novo, 1024, 1024).unwrap();
    assert_eq!((nw, nh), (128, 128));
}

#[test]
fn audio_ogg_pula_sem_ffmpeg_e_converte_estereo_quando_disponivel() {
    let tmp = DirTemp::novo("audio");
    let pack = tmp.0.join("pack");
    let am = tmp.0.join("amostras");
    fs::create_dir_all(pack.join("sounds")).unwrap();
    let arq = pack.join("sounds/teste.ogg");

    // 1. Sem ffmpeg -> pula com seguranca
    fs::write(&arq, b"OggSfake").unwrap();
    let (res_skip, am_skip) = otimizar_audio_ogg(
        &pack,
        Some(&am),
        Path::new("ffmpeg_inexistente_xyz"),
        None,
        10,
    )
    .unwrap();
    assert_eq!(res_skip.status, StatusEtapa::Pulada);
    assert!(am_skip.is_none());

    // 2. Com ffmpeg local (se instalado) -> gera .ogg estereo e converte para mono q2
    let ff = Path::new(
        r"C:\Users\Usuario\AppData\Local\Microsoft\WinGet\Packages\Gyan.FFmpeg_Microsoft.Winget.Source_8wekyb3d8bbwe\ffmpeg-9.0.2-full_build\bin\ffmpeg.exe",
    );
    if !ff.is_file() {
        return;
    }
    let st = Command::new(ff)
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-ac",
            "2",
            "-ar",
            "48000",
            "-c:a",
            "libvorbis",
            "-q:a",
            "6",
        ])
        .arg(&arq)
        .status()
        .expect("gerar ogg teste");
    assert!(st.success());

    let (res_ok, am_ok) = otimizar_audio_ogg(&pack, Some(&am), ff, None, 30).unwrap();
    assert_eq!(res_ok.status, StatusEtapa::Aplicada);
    assert!(res_ok.bytes_depois < res_ok.bytes_antes);
    let novo_bytes = fs::read(&arq).unwrap();
    let info = ler_cabecalho_ogg_vorbis(&novo_bytes).expect("cabecalho vorbis valido");
    assert_eq!(info.canais, 1);
    let a = am_ok.expect("amostra de audio gerada");
    assert!(am.join(&a.arquivo_amostra_antes).is_file());
    assert!(am.join(&a.arquivo_amostra_depois).is_file());
}

#[test]
fn relatorio_etapa5_exibe_amostras_e_aviso_obrigatorio() {
    let rel = Relatorio {
        nome_entrada: "media.mcaddon".to_string(),
        compatibilidade: Compatibilidade::Min12640,
        estrutura: EstruturaPacote::McpackUnico,
        tamanho_entrada_bytes: 10_000,
        tamanho_saida_bytes: 4_000,
        arquivos_antes: 10,
        arquivos_depois: 10,
        etapas: Vec::new(),
        verificacoes_ok: Vec::new(),
        devolveu_original: false,
        motivo_original: None,
        problemas: Vec::new(),
        teste_servidor: None,
        desempenho: None,
        opcoes_perda: OpcoesPerda {
            audio_ogg_mono: true,
            ..Default::default()
        },
        amostras_perda: vec![nucleo::relatorio::AmostraPerda {
            categoria: "audio_ogg".to_string(),
            arquivo_origem: "sounds/musica.ogg".to_string(),
            bytes_antes: 5000,
            bytes_depois: 1500,
            detalhe: "Ogg Vorbis mono, qualidade 2".to_string(),
            arquivo_amostra_antes: "amostra_audio_antes.ogg".to_string(),
            arquivo_amostra_depois: "amostra_audio_depois.ogg".to_string(),
        }],
        resumo_ia: None,
        aviso_obrigatorio: AVISO_OBRIGATORIO.to_string(),
    };
    let md = renderizar_markdown(&rel);
    assert!(md.contains("Amostras antes/depois"));
    assert!(md.contains("amostra_audio_antes.ogg"));
    assert!(md.contains(AVISO_OBRIGATORIO));
    let dc = renderizar_resumo_discord(&rel);
    assert!(dc.contains("com perda"));
    assert!(dc.contains(AVISO_OBRIGATORIO));
}
