//! Testes obrigatorios da Etapa 1 para o nucleo (`crates/nucleo`).
//! Todos os addons usados aqui sao pequenos e criados integralmente por este teste.

use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nucleo::etapas::json::{TokenJson, serializar_tokens_minificado, tokenizar_json};
use nucleo::pacote::{EstruturaPacote, extrair_pacote};
use nucleo::relatorio::{renderizar_markdown, renderizar_resumo_discord};
use nucleo::verificar::decodificar_png_rgba8;
use nucleo::{AVISO_OBRIGATORIO, Compatibilidade, ErroNucleo, Limites, executar_pipeline_etapa1};
use png::{BitDepth, ColorType, Encoder};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

static SEQ_TEMP: AtomicU64 = AtomicU64::new(0);

struct DirTemp(PathBuf);

impl DirTemp {
    fn novo(nome: &str) -> Self {
        let id = SEQ_TEMP.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("optishit-test-nucleo-{nome}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("criar dir temp");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for DirTemp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn localizar_sete_zip() -> PathBuf {
    let candidatos = [
        r"C:\Users\Usuario\AppData\Local\Programs\Prime Files\7z.exe",
        r"C:\Program Files\7-Zip\7z.exe",
        "/usr/bin/7zz",
        "/usr/bin/7z",
        "7zz",
        "7z",
    ];
    for c in candidatos {
        let p = Path::new(c);
        if p.is_file() {
            return p.to_path_buf();
        }
    }
    panic!("7-Zip (7zz/7z.exe) não encontrado para executar os testes de empacotamento");
}

fn manifesto_bp(uuid_header: &str, uuid_mod: &str, com_script: bool) -> String {
    let mod_script = if com_script {
        r#",{
                "type": "script",
                "language": "javascript",
                "uuid": "00000000-0000-4000-8000-000000000099",
                "version": [1, 0, 0],
                "entry": "scripts/main.js"
            }"#
        .to_string()
    } else {
        String::new()
    };
    let deps = if com_script {
        r#","dependencies": [{"module_name": "@minecraft/server", "version": "1.17.0-beta"}]"#
    } else {
        ""
    };
    format!(
        r#"{{
  "format_version": 2,
  "header": {{
    "name": "Addon Teste",
    "description": "Criado para testes",
    "uuid": "{uuid_header}",
    "version": [1, 0, 0],
    "min_engine_version": [1, 21, 0]
  }},
  "modules": [
    {{
      "type": "data",
      "uuid": "{uuid_mod}",
      "version": [1, 0, 0]
    }}{mod_script}
  ]{deps}
}}"#
    )
}

fn escrever_zip(caminho: &Path, entradas: &[(&str, &[u8], CompressionMethod)]) {
    let file = File::create(caminho).expect("criar zip");
    let mut zw = ZipWriter::new(file);
    for (nome, dados, metodo) in entradas {
        let opts = SimpleFileOptions::default().compression_method(*metodo);
        zw.start_file(*nome, opts).expect("start_file");
        zw.write_all(dados).expect("write_all");
    }
    zw.finish().expect("finish zip");
}

fn gerar_zip_bytes(entradas: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        for (nome, dados, metodo) in entradas {
            let opts = SimpleFileOptions::default().compression_method(*metodo);
            zw.start_file(*nome, opts).expect("start_file");
            zw.write_all(dados).expect("write_all");
        }
        zw.finish().expect("finish zip");
    }
    buf.into_inner()
}

fn ler_entrada_zip(caminho: &Path, nome_alvo: &str) -> Vec<u8> {
    let file = File::open(caminho).expect("abrir zip");
    let mut archive = ZipArchive::new(file).expect("ZipArchive::new");
    let mut entry = archive.by_name(nome_alvo).expect("entrada no zip");
    let mut out = Vec::new();
    entry.read_to_end(&mut out).expect("ler entrada");
    out
}

fn criar_png_rgba_baixa_compressao(largura: u32, altura: u32, pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = Encoder::new(&mut out, largura, altura);
        enc.set_color(ColorType::Rgba);
        enc.set_depth(BitDepth::Eight);
        // Compressao rapida/padrao para que o oxipng encontre ganho real sem perda
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().expect("write_header");
        writer.write_image_data(pixels).expect("write_image_data");
    }
    out
}

fn criar_png_16bit(largura: u32, altura: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = Encoder::new(&mut out, largura, altura);
        enc.set_color(ColorType::Rgba);
        enc.set_depth(BitDepth::Sixteen);
        let mut writer = enc.write_header().expect("write_header 16-bit");
        let pixels = vec![0x12u8; (largura * altura * 8) as usize];
        writer
            .write_image_data(&pixels)
            .expect("write_image_data 16-bit");
    }
    out
}

fn crc32_png(tipo: &[u8; 4], dados: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in tipo.iter().chain(dados.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn criar_png_com_iccp(largura: u32, altura: u32) -> Vec<u8> {
    let mut pixels = vec![0u8; (largura * altura * 4) as usize];
    for (idx, chunk) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        chunk[0] = (idx % 256) as u8;
        chunk[1] = 100;
        chunk[2] = 200;
        chunk[3] = 255;
    }
    let base = criar_png_rgba_baixa_compressao(largura, altura, &pixels);
    // Assinatura (8 bytes) + IHDR (4 len + 4 type + 13 data + 4 crc = 25 bytes) = 33 bytes
    let pos_insercao = 33;
    let mut iccp_data = b"PerfilTeste\0\0".to_vec();
    // Bloco zlib valido minimo (payload dummy comprimido? Vamos usar deflate valido via png)
    iccp_data.extend_from_slice(&[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]);
    let tipo = b"iCCP";
    let crc = crc32_png(tipo, &iccp_data);

    let mut out = Vec::with_capacity(base.len() + 12 + iccp_data.len());
    out.extend_from_slice(&base[..pos_insercao]);
    out.extend_from_slice(&(iccp_data.len() as u32).to_be_bytes());
    out.extend_from_slice(tipo);
    out.extend_from_slice(&iccp_data);
    out.extend_from_slice(&crc.to_be_bytes());
    out.extend_from_slice(&base[pos_insercao..]);
    out
}

#[test]
fn tokenizador_preserva_ponto_zero_comentarios_strings_e_bom() {
    let entrada = "\u{FEFF}{\n  // comentario de linha\n  \"padrao\": 0.0,\n  /* comentario\n     em bloco */\n  \"url\": \"https://exemplo.com/a//b/*nao*/\",\n  \"neg\": -0.0,\n  \"sci\": 1.50e+2,\n  \"inteiro\": 0\n}";
    let tok = tokenizar_json(entrada, 64).expect("tokenizar");
    assert!(tok.tinha_bom);
    assert!(tok.tokens.contains(&TokenJson::Numero("0.0".to_string())));
    assert!(tok.tokens.contains(&TokenJson::Numero("-0.0".to_string())));
    assert!(
        tok.tokens
            .contains(&TokenJson::Numero("1.50e+2".to_string()))
    );
    assert!(tok.tokens.contains(&TokenJson::Numero("0".to_string())));

    let min = serializar_tokens_minificado(&tok.tokens);
    assert!(!min.starts_with('\u{FEFF}'));
    assert!(min.contains("\"padrao\":0.0"));
    assert!(min.contains("\"url\":\"https://exemplo.com/a//b/*nao*/\""));
    assert!(!min.contains("comentario de linha"));
    assert!(!min.contains("em bloco"));
}

#[test]
fn pipeline_completo_json_png_protegidos_e_relatorio() {
    let tmp = DirTemp::novo("pipeline-completo");
    let entrada = tmp.path().join("addon_completo.mcpack");
    let saida = tmp.path().join("addon_otimizado.mcpack");
    let sete_zip = localizar_sete_zip();

    let manifest = manifesto_bp(
        "11111111-1111-4111-8111-111111111111",
        "22222222-2222-4222-8222-222222222222",
        false,
    );

    let json_entidade = "\u{FEFF}{\n  // propriedade float critica no Bedrock\n  \"format_version\": \"1.21.0\",\n  \"minecraft:entity\": {\n    /* bloco de comentario */\n    \"description\": {\n      \"identifier\": \"teste:cubo\",\n      \"url\": \"https://exemplo.org//manter\",\n      \"default\": 0.0\n    },\n    \"extra\": \"                                                                \"\n  }\n}\n";
    let json_invalido = b"{ \"quebrado\": [1, 2, , ] }";
    let script_js = b"// deve ficar intacto na Etapa 1\nconst x = 0.0;\n";
    let lang = b"tile.teste.name=Bloco de Teste // nao mexer\n";
    let mcfunc = b"say ola   mundo   // nao mexer\n";
    let mcstruct = b"\x00\x01\x02BINARIO_MCSTRUCTURE\xff";

    // PNG 64x64 com pixels transparentes contendo RGB escondido [123, 45, 67, 0]
    let mut pixels_alpha = vec![0u8; 64 * 64 * 4];
    for (idx, px) in pixels_alpha.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if idx % 3 == 0 {
            *px = [123, 45, 67, 0];
        } else {
            *px = [((idx / 64) * 3) as u8, ((idx % 64) * 3) as u8, 80, 255];
        }
    }
    let png_alpha_orig = criar_png_rgba_baixa_compressao(64, 64, &pixels_alpha);
    let png_16_orig = criar_png_16bit(16, 16);
    let png_iccp_orig = criar_png_com_iccp(16, 16);

    escrever_zip(
        &entrada,
        &[
            (
                "manifest.json",
                manifest.as_bytes(),
                CompressionMethod::Stored,
            ),
            (
                "entities/cubo.json",
                json_entidade.as_bytes(),
                CompressionMethod::Stored,
            ),
            (
                "entities/quebrado.json",
                json_invalido,
                CompressionMethod::Stored,
            ),
            ("scripts/nao_mexer.js", script_js, CompressionMethod::Stored),
            ("texts/pt_BR.lang", lang, CompressionMethod::Stored),
            (
                "functions/teste.mcfunction",
                mcfunc,
                CompressionMethod::Stored,
            ),
            (
                "structures/a.mcstructure",
                mcstruct,
                CompressionMethod::Stored,
            ),
            (
                "textures/alpha_escondido.png",
                &png_alpha_orig,
                CompressionMethod::Stored,
            ),
            (
                "textures/de16bits.png",
                &png_16_orig,
                CompressionMethod::Stored,
            ),
            (
                "textures/com_iccp.png",
                &png_iccp_orig,
                CompressionMethod::Stored,
            ),
        ],
    );

    let limites = Limites::default();
    let rel = executar_pipeline_etapa1(
        &entrada,
        &saida,
        &limites,
        &sete_zip,
        Compatibilidade::Compativel,
    )
    .expect("pipeline deve passar");

    assert!(!rel.devolveu_original, "esperava reduzir tamanho do zip");
    assert!(rel.tamanho_saida_bytes < rel.tamanho_entrada_bytes);
    assert_eq!(rel.arquivos_antes, rel.arquivos_depois);

    // 1) JSON com 0.0, comentarios, // em string e BOM
    let ent_out = ler_entrada_zip(&saida, "entities/cubo.json");
    let ent_str = std::str::from_utf8(&ent_out).expect("utf-8");
    assert!(!ent_str.starts_with('\u{FEFF}'), "BOM deve ser removido");
    assert!(
        ent_str.contains("\"default\":0.0"),
        "0.0 deve ser preservado"
    );
    assert!(
        ent_str.contains("\"url\":\"https://exemplo.org//manter\""),
        "// dentro de string deve ficar intacto"
    );
    assert!(!ent_str.contains("propriedade float critica"));
    assert!(!ent_str.contains("bloco de comentario"));

    // 2) Problemas reportados para BOM e JSON invalido
    assert!(
        rel.problemas
            .iter()
            .any(|p| p.arquivo.contains("cubo.json") && p.detalhe.contains("BOM")),
        "BOM deve constar no relatório"
    );
    assert!(
        rel.problemas
            .iter()
            .any(|p| p.arquivo.contains("quebrado.json")),
        "JSON inválido deve constar no relatório"
    );

    // 3) JSON invalido intacto byte a byte
    assert_eq!(
        ler_entrada_zip(&saida, "entities/quebrado.json"),
        json_invalido
    );

    // 4) Arquivos protegidos intactos byte a byte
    assert_eq!(ler_entrada_zip(&saida, "scripts/nao_mexer.js"), script_js);
    assert_eq!(ler_entrada_zip(&saida, "texts/pt_BR.lang"), lang);
    assert_eq!(
        ler_entrada_zip(&saida, "functions/teste.mcfunction"),
        mcfunc
    );
    assert_eq!(
        ler_entrada_zip(&saida, "structures/a.mcstructure"),
        mcstruct
    );

    // 5) PNG com cor escondida em A==0: RGBA identico byte a byte
    let png_alpha_out = ler_entrada_zip(&saida, "textures/alpha_escondido.png");
    let rgba_orig = decodificar_png_rgba8(&png_alpha_orig, 1024, 1024).expect("rgba orig");
    let rgba_out = decodificar_png_rgba8(&png_alpha_out, 1024, 1024).expect("rgba out");
    assert_eq!(
        rgba_orig, rgba_out,
        "pixels RGBA (inclusive RGB de A=0) devem ser idênticos"
    );
    assert_eq!(&rgba_out.2[..4], &[123, 45, 67, 0]);

    // 6) PNG 16-bit e PNG com iCCP intactos byte a byte
    assert_eq!(
        ler_entrada_zip(&saida, "textures/de16bits.png"),
        png_16_orig
    );
    assert_eq!(
        ler_entrada_zip(&saida, "textures/com_iccp.png"),
        png_iccp_orig
    );

    // 7) Aviso obrigatorio da Secao 8 presente no resumo e no .md
    let resumo = renderizar_resumo_discord(&rel);
    let md = renderizar_markdown(&rel);
    assert!(resumo.contains(AVISO_OBRIGATORIO));
    assert!(md.contains(AVISO_OBRIGATORIO));
}

#[test]
fn mcpack_aninhado_dentro_de_mcaddon_preserva_estrutura() {
    let tmp = DirTemp::novo("mcaddon-aninhado");
    let entrada = tmp.path().join("combo.mcaddon");
    let saida = tmp.path().join("combo_otimizado.mcaddon");
    let sete_zip = localizar_sete_zip();

    let man_bp = manifesto_bp(
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        false,
    );
    let man_rp = manifesto_bp(
        "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
        "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
        false,
    );
    let json_grande = "{\n  // espacos para reduzir\n  \"valor\": 0.0,\n  \"texto\": \"ok\"\n}\n";

    let bp_bytes = gerar_zip_bytes(&[
        (
            "manifest.json",
            man_bp.as_bytes(),
            CompressionMethod::Stored,
        ),
        (
            "items/espada.json",
            json_grande.as_bytes(),
            CompressionMethod::Stored,
        ),
    ]);
    let rp_bytes = gerar_zip_bytes(&[
        (
            "manifest.json",
            man_rp.as_bytes(),
            CompressionMethod::Stored,
        ),
        (
            "textures/a.json",
            json_grande.as_bytes(),
            CompressionMethod::Stored,
        ),
    ]);

    escrever_zip(
        &entrada,
        &[
            ("meu_bp.mcpack", &bp_bytes, CompressionMethod::Stored),
            ("packs/meu_rp.mcpack", &rp_bytes, CompressionMethod::Stored),
        ],
    );

    let limites = Limites::default();
    let rel = executar_pipeline_etapa1(
        &entrada,
        &saida,
        &limites,
        &sete_zip,
        Compatibilidade::Compativel,
    )
    .expect("addon com .mcpack aninhado deve passar");

    assert!(matches!(
        rel.estrutura,
        EstruturaPacote::McaddonComMcpacks { ref subpacks } if subpacks.len() == 2
    ));

    // Reabre e verifica que os .mcpack internos foram preservados nos caminhos originais
    let bp_reaberto = ler_entrada_zip(&saida, "meu_bp.mcpack");
    let mut za_bp = ZipArchive::new(Cursor::new(bp_reaberto)).expect("abrir bp interno");
    let mut item_json = String::new();
    za_bp
        .by_name("items/espada.json")
        .expect("espada.json")
        .read_to_string(&mut item_json)
        .expect("ler espada.json");
    assert!(item_json.contains("\"valor\":0.0"));

    let rp_reaberto = ler_entrada_zip(&saida, "packs/meu_rp.mcpack");
    let mut za_rp = ZipArchive::new(Cursor::new(rp_reaberto)).expect("abrir rp interno");
    assert!(za_rp.by_name("manifest.json").is_ok());
}

#[test]
fn recusa_zips_maliciosos_e_marketplace() {
    let tmp = DirTemp::novo("maliciosos");
    let limites = Limites::default();
    let manifest = manifesto_bp(
        "12345678-1234-4234-8234-123456789012",
        "12345678-1234-4234-8234-123456789013",
        false,
    );

    // 1. Travessia '..'
    let p_dotdot = tmp.path().join("dotdot.mcpack");
    escrever_zip(
        &p_dotdot,
        &[
            (
                "manifest.json",
                manifest.as_bytes(),
                CompressionMethod::Stored,
            ),
            ("../fora.json", b"{}", CompressionMethod::Stored),
        ],
    );
    assert!(matches!(
        extrair_pacote(&p_dotdot, &tmp.path().join("out_dotdot"), &limites),
        Err(ErroNucleo::Seguranca(_))
    ));

    // 2. Caminho absoluto
    let p_abs = tmp.path().join("abs.mcpack");
    escrever_zip(&p_abs, &[("/etc/passwd", b"x", CompressionMethod::Stored)]);
    assert!(matches!(
        extrair_pacote(&p_abs, &tmp.path().join("out_abs"), &limites),
        Err(ErroNucleo::Seguranca(_))
    ));

    // 3. Letra de unidade Windows
    let p_drive = tmp.path().join("drive.mcpack");
    escrever_zip(
        &p_drive,
        &[("C:\\Windows\\evil.json", b"{}", CompressionMethod::Stored)],
    );
    assert!(matches!(
        extrair_pacote(&p_drive, &tmp.path().join("out_drive"), &limites),
        Err(ErroNucleo::Seguranca(_))
    ));

    // 4. Nome reservado do Windows
    let p_res = tmp.path().join("reserved.mcpack");
    escrever_zip(
        &p_res,
        &[
            (
                "manifest.json",
                manifest.as_bytes(),
                CompressionMethod::Stored,
            ),
            ("sub/CON.json", b"{}", CompressionMethod::Stored),
        ],
    );
    assert!(matches!(
        extrair_pacote(&p_res, &tmp.path().join("out_res"), &limites),
        Err(ErroNucleo::Seguranca(_))
    ));

    // 5. Symlink Unix
    let p_sym = tmp.path().join("symlink.mcpack");
    {
        let file = File::create(&p_sym).expect("criar sym");
        let mut zw = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zw.add_symlink("link_malicioso", "/etc/passwd", opts)
            .expect("add_symlink");
        zw.finish().expect("finish sym");
    }
    assert!(matches!(
        extrair_pacote(&p_sym, &tmp.path().join("out_sym"), &limites),
        Err(ErroNucleo::Seguranca(_))
    ));

    // 6. Colisao case-insensitive
    let p_col = tmp.path().join("colisao.mcpack");
    escrever_zip(
        &p_col,
        &[
            (
                "manifest.json",
                manifest.as_bytes(),
                CompressionMethod::Stored,
            ),
            ("texts/a.json", b"{}", CompressionMethod::Stored),
            ("texts/A.json", b"{}", CompressionMethod::Stored),
        ],
    );
    assert!(matches!(
        extrair_pacote(&p_col, &tmp.path().join("out_col"), &limites),
        Err(ErroNucleo::Seguranca(_))
    ));

    // 7. Bomba de zip (zeros altamente comprimiveis > 100:1)
    let p_bomb = tmp.path().join("bomba.mcpack");
    let zeros = vec![0u8; 2 * 1024 * 1024]; // 2 MiB de zeros comprimem para ~2 KB (~1000:1)
    escrever_zip(
        &p_bomb,
        &[
            (
                "manifest.json",
                manifest.as_bytes(),
                CompressionMethod::Deflated,
            ),
            ("bomba.bin", &zeros, CompressionMethod::Deflated),
        ],
    );
    assert!(matches!(
        extrair_pacote(&p_bomb, &tmp.path().join("out_bomb"), &limites),
        Err(ErroNucleo::LimiteExcedido(_))
    ));

    // 8. Nao-zip renomeado para .mcpack
    let p_fake = tmp.path().join("falso.mcpack");
    fs::write(&p_fake, b"isto nao e um arquivo zip de verdade").expect("write fake");
    assert!(matches!(
        extrair_pacote(&p_fake, &tmp.path().join("out_fake"), &limites),
        Err(ErroNucleo::FormatoInvalido(_))
    ));

    // 9. Conteudo criptografado do Marketplace (contents.json com magic 0x9BCFB9FC LE em offset 4)
    let p_mkt = tmp.path().join("marketplace.mcpack");
    let mut contents_enc = vec![0u8; 32];
    contents_enc[4..8].copy_from_slice(&[0xFC, 0xB9, 0xCF, 0x9B]);
    escrever_zip(
        &p_mkt,
        &[
            (
                "manifest.json",
                manifest.as_bytes(),
                CompressionMethod::Stored,
            ),
            ("contents.json", &contents_enc, CompressionMethod::Stored),
        ],
    );
    let out_mkt = tmp.path().join("out_mkt");
    let ext = extrair_pacote(&p_mkt, &out_mkt, &limites).expect("extrai zip");
    let res_man = nucleo::pacote::carregar_manifestos(&ext.pasta_raiz, &ext.estrutura, 64);
    assert!(matches!(res_man, Err(ErroNucleo::MarketplaceDetectado(_))));
}

#[test]
fn mcstructure_esparso_comprimido_pelo_7z_nao_gera_falso_positivo() {
    let tmp = DirTemp::novo("mcstruct_esparso");
    let entrada = tmp.path().join("esparso.mcpack");
    let saida = tmp.path().join("esparso_opt.mcpack");
    let manifest = manifesto_bp(
        "55555555-5555-4555-8555-555555555555",
        "66666666-6666-4666-8666-666666666666",
        false,
    );

    // Arquivo .mcstructure legitimo (~800 KB de zeros) que comprime > 100:1 no 7-Zip -mx=9,
    // acompanhado de dados pseudo-aleatorios incompressiveis (~200 KB) para que o zip total fique < 100:1.
    let mcstruct = vec![0u8; 800 * 1024];
    let mut ruido = vec![0u8; 200 * 1024];
    let mut estado: u64 = 0x9E37_79B9_7F4A_7C15;
    for b in &mut ruido {
        estado = estado.wrapping_mul(6364136223846793005).wrapping_add(1);
        *b = (estado >> 33) as u8;
    }

    escrever_zip(
        &entrada,
        &[
            (
                "manifest.json",
                manifest.as_bytes(),
                CompressionMethod::Stored,
            ),
            (
                "structures/forja.mcstructure",
                &mcstruct,
                CompressionMethod::Stored,
            ),
            ("textures/ruido.bin", &ruido, CompressionMethod::Stored),
        ],
    );

    let limites = Limites::default();
    let sete_zip = localizar_sete_zip();
    let rel = executar_pipeline_etapa1(
        &entrada,
        &saida,
        &limites,
        &sete_zip,
        Compatibilidade::Compativel,
    )
    .expect("pipeline nao deve gerar falso positivo de bomba de zip");
    assert!(saida.is_file());
    assert!(rel.tamanho_saida_bytes < rel.tamanho_entrada_bytes);

    // Confirma que o proprio pacote otimizado tambem pode ser reenviado e extraido com limites padrao
    let re_dir = tmp.path().join("reextraido");
    let re = extrair_pacote(&saida, &re_dir, &limites)
        .expect("reupload do pacote otimizado deve passar nos limites padrao");
    assert_eq!(re.arquivos_extraidos, 3);
    assert_eq!(
        fs::read(re_dir.join("structures/forja.mcstructure")).expect("ler mcstructure"),
        mcstruct
    );
}
