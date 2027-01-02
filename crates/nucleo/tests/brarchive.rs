//! Testes unitarios e de integracao do formato `.brarchive` (Secao 4.4).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nucleo::etapas::brarchive::{
    MAGIC_BRARCHIVE, VERSAO_BRARCHIVE, aplicar_brarchive_nativo, escrever_brarchive, ler_brarchive,
    limpar_brarchives_vazios, verificar_brarchive_pack,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct DirTemp(PathBuf);

impl DirTemp {
    fn novo(nome: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "optishit-test-br-{nome}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("criar dir temp");
        Self(p)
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

fn escrever(caminho: &Path, conteudo: &[u8]) {
    if let Some(pai) = caminho.parent() {
        fs::create_dir_all(pai).expect("criar pai");
    }
    fs::write(caminho, conteudo).expect("gravar arquivo");
}

#[test]
fn roundtrip_formato_oficial_brarchive() {
    let bytes = escrever_brarchive(&[
        ("zeta.json", br#"{"z":0.0}"#),
        ("alpha.json", br#"{"a":1}"#),
        ("solto.lang", b""),
    ])
    .expect("escrever brarchive");

    // Confere cabecalho oficial
    assert_eq!(&bytes[..8], &MAGIC_BRARCHIVE);
    assert_eq!(
        u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
        3
    );
    assert_eq!(
        u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
        VERSAO_BRARCHIVE
    );

    // Confere ordenacao e placeholder zero-size na tabela
    let ent0_len = bytes[16] as usize;
    assert_eq!(&bytes[17..17 + ent0_len], b"alpha.json");
    let ent1_len = bytes[16 + 256] as usize;
    assert_eq!(&bytes[17 + 256..17 + 256 + ent1_len], b"solto.lang");
    let ent1_sz = u32::from_le_bytes([
        bytes[16 + 256 + 252],
        bytes[16 + 256 + 253],
        bytes[16 + 256 + 254],
        bytes[16 + 256 + 255],
    ]);
    assert_eq!(ent1_sz, 0);

    // Leitura ignora entradas de tamanho zero
    let lidas = ler_brarchive(&bytes).expect("ler brarchive");
    assert_eq!(lidas.len(), 2);
    assert_eq!(lidas[0].0, "alpha.json");
    assert_eq!(lidas[0].1, br#"{"a":1}"#);
    assert_eq!(lidas[1].0, "zeta.json");
    assert_eq!(lidas[1].1, br#"{"z":0.0}"#);
}

#[test]
fn aplicar_brarchive_nativo_e_verificar_detecta_corrupcao_e_duplicata() {
    let tmp = DirTemp::novo("nativo");
    let orig = tmp.path().join("orig");
    let opt = tmp.path().join("opt");

    let manifest = br#"{"format_version":2,"header":{"name":"Teste","uuid":"11111111-1111-4111-8111-111111111111","version":[1,0,0]},"modules":[{"type":"data","uuid":"22222222-2222-4222-8222-222222222222","version":[1,0,0]}]}"#;
    let ent1 = br#"{"format_version":"1.21.0","default":0.0}"#;
    let ent2 = br#"{"format_version":"1.21.0","scale":1.5}"#;
    let lang = b"item.teste=Item\n";
    let script = b"console.warn('ok');\n";

    escrever(&orig.join("manifest.json"), manifest);
    escrever(&orig.join("entities/a.json"), ent1);
    escrever(&orig.join("entities/b.json"), ent2);
    escrever(&orig.join("texts/pt_BR.lang"), lang);
    escrever(&orig.join("texts/languages.json"), br#"["pt_BR"]"#);
    escrever(&orig.join("scripts/main.js"), script);

    nucleo::copiar_diretorio(&orig, &opt).expect("copiar orig -> opt");

    let res = aplicar_brarchive_nativo(&opt, 64).expect("aplicar nativo");
    assert_eq!(res.archives_criados, 1);
    assert_eq!(res.arquivos_arquivados, 2);
    assert!(opt.join("__brarchive/entities.brarchive").is_file());
    assert!(!opt.join("entities/a.json").exists());
    // Scripts e textos soltos preservados
    assert!(opt.join("scripts/main.js").is_file());
    assert!(opt.join("texts/pt_BR.lang").is_file());
    assert!(opt.join("texts/languages.json").is_file());

    // Verificacao completa deve passar
    let v = verificar_brarchive_pack(&orig, &opt, 64).expect("verificar");
    assert_eq!(v.arquivos_originais, 6);
    assert_eq!(v.arquivos_arquivados, 2);
    assert!(v.duplicatas_detectadas.is_empty());

    // Duplicata identica solta + arquivada deve ser registrada
    escrever(&opt.join("entities/a.json"), ent1);
    let v_dup = verificar_brarchive_pack(&orig, &opt, 64).expect("verificar com dup identica");
    assert_eq!(v_dup.duplicatas_detectadas, vec!["entities/a.json"]);

    // Duplicata divergente deve falhar
    escrever(&opt.join("entities/a.json"), br#"{"alterado":true}"#);
    assert!(verificar_brarchive_pack(&orig, &opt, 64).is_err());
    fs::remove_file(opt.join("entities/a.json")).expect("remover dup");

    // Alterar UUID no manifest deve falhar
    let manifest_ruim = fs::read_to_string(opt.join("manifest.json"))
        .expect("ler manifest")
        .replace(
            "11111111-1111-4111-8111-111111111111",
            "99999999-9999-4999-8999-999999999999",
        );
    fs::write(opt.join("manifest.json"), manifest_ruim).expect("gravar manifest ruim");
    assert!(verificar_brarchive_pack(&orig, &opt, 64).is_err());
}

#[test]
fn achatar_pastas_seguras_consolida_subpastas_e_preserva_pastas_por_caminho() {
    let tmp = DirTemp::novo("achatar");
    let bp = tmp.0.join("bp");
    let rp = tmp.0.join("rp");

    escrever(
        &bp.join("manifest.json"),
        br#"{"format_version":2,"header":{"name":"BP","uuid":"11111111-1111-4111-8111-111111111111","version":[1,0,0]},"modules":[{"type":"data","uuid":"22222222-2222-4222-8222-222222222222","version":[1,0,0]}]}"#,
    );
    escrever(
        &rp.join("manifest.json"),
        br#"{"format_version":2,"header":{"name":"RP","uuid":"33333333-3333-4333-8333-333333333333","version":[1,0,0]},"modules":[{"type":"resources","uuid":"44444444-4444-4444-8444-444444444444","version":[1,0,0]}]}"#,
    );

    // Pastas seguras que devem ser achatadas (incluindo colisao de nome)
    escrever(&bp.join("blocks/a/b/foo.json"), br#"{"id":"a:foo"}"#);
    escrever(&bp.join("blocks/c/foo.json"), br#"{"id":"c:foo"}"#);
    escrever(&bp.join("blocks/a__b__foo.json"), br#"{"id":"raiz"}"#);
    escrever(
        &bp.join("worldgen/processors/sub/p.json"),
        br#"{"format_version":"1.26.10"}"#,
    );
    escrever(
        &bp.join("worldgen/structure_sets/sub/ss.json"),
        br#"{"format_version":"1.26.10"}"#,
    );
    escrever(
        &bp.join("worldgen/structures/sub/s.json"),
        br#"{"format_version":"1.26.10"}"#,
    );
    escrever(
        &bp.join("worldgen/template_pools/sub/tp.json"),
        br#"{"format_version":"1.26.10"}"#,
    );
    escrever(
        &bp.join("animations/sub/a.json"),
        br#"{"format_version":"1.10.0"}"#,
    );
    escrever(
        &bp.join("animation_controllers/sub/ac.json"),
        br#"{"format_version":"1.10.0"}"#,
    );
    escrever(
        &bp.join("aim_assist/presets/sub/p.json"),
        br#"{"format_version":"1.21.50"}"#,
    );
    escrever(
        &rp.join("models/blocks/sub/m.geo.json"),
        br#"{"geo":"model"}"#,
    );
    escrever(
        &rp.join("animations/sub/a.animation.json"),
        br#"{"anim":"a"}"#,
    );
    escrever(
        &rp.join("block_culling/sub/glass.json"),
        br#"{"format_version":"1.21.80"}"#,
    );
    escrever(
        &rp.join("biomes/sub/b.client_biome.json"),
        br#"{"format_version":"1.21.40"}"#,
    );
    escrever(
        &rp.join("items/sub/i.json"),
        br#"{"format_version":"1.10.0"}"#,
    );

    // Pastas que NUNCA devem ser tocadas
    escrever(&bp.join("loot_tables/sub/l.json"), br#"{"pools":[]}"#);
    escrever(&bp.join("functions/sub/f.mcfunction"), b"say hi");
    escrever(&bp.join("features/sub/feat.json"), br#"{}"#);
    escrever(&bp.join("structures/sub/a.mcstructure"), b"NBT");
    escrever(&rp.join("textures/blocks/sub/t.png"), b"\x89PNG");

    let estrutura = nucleo::pacote::EstruturaPacote::McaddonPastas {
        pastas_pack: vec!["bp".to_string(), "rp".to_string()],
    };
    let res = nucleo::etapas::pastas::achatar_pastas_seguras(&tmp.0, &estrutura, 64)
        .expect("achatar pastas");
    assert_eq!(res.status, nucleo::StatusEtapa::Aplicada);
    assert_eq!(res.arquivos_alterados, 14);
    assert_eq!(res.bytes_antes, res.bytes_depois);

    // Subpastas seguras vazias foram removidas e colisao preservada
    assert!(!bp.join("blocks/a").exists());
    assert!(!bp.join("blocks/c").exists());
    assert!(bp.join("blocks/a__b__foo.json").is_file());
    assert!(bp.join("blocks/a__b__foo_1.json").is_file());
    assert!(bp.join("blocks/c__foo.json").is_file());
    assert!(bp.join("worldgen/processors/sub__p.json").is_file());
    assert!(bp.join("worldgen/structure_sets/sub__ss.json").is_file());
    assert!(bp.join("worldgen/structures/sub__s.json").is_file());
    assert!(bp.join("worldgen/template_pools/sub__tp.json").is_file());
    assert!(!bp.join("worldgen/processors/sub").exists());
    assert!(bp.join("animations/sub__a.json").is_file());
    assert!(!bp.join("animations/sub").exists());
    assert!(bp.join("animation_controllers/sub__ac.json").is_file());
    assert!(!bp.join("animation_controllers/sub").exists());
    assert!(bp.join("aim_assist/presets/sub__p.json").is_file());
    assert!(!bp.join("aim_assist/presets/sub").exists());
    assert!(rp.join("models/blocks/sub__m.geo.json").is_file());
    assert!(rp.join("animations/sub__a.animation.json").is_file());
    assert!(rp.join("block_culling/sub__glass.json").is_file());
    assert!(!rp.join("block_culling/sub").exists());
    assert!(rp.join("biomes/sub__b.client_biome.json").is_file());
    assert!(!rp.join("biomes/sub").exists());
    assert!(rp.join("items/sub__i.json").is_file());
    assert!(!rp.join("items/sub").exists());

    // Pastas sensiveis a caminho intactas
    assert!(bp.join("loot_tables/sub/l.json").is_file());
    assert!(bp.join("functions/sub/f.mcfunction").is_file());
    assert!(bp.join("features/sub/feat.json").is_file());
    assert!(bp.join("structures/sub/a.mcstructure").is_file());
    assert!(rp.join("textures/blocks/sub/t.png").is_file());

    // Consolidado em 1 unico blocks.brarchive e verificado com sucesso
    let bp_orig = tmp.0.join("bp_copy");
    nucleo::copiar_diretorio(&bp, &bp_orig).expect("copiar bp");
    let br = aplicar_brarchive_nativo(&bp, 64).expect("aplicar brarchive");
    assert!(bp.join("__brarchive/blocks.brarchive").is_file());
    assert!(!bp.join("__brarchive/blocks/a.brarchive").exists());
    assert!(br.archives_criados >= 1);
    verificar_brarchive_pack(&bp_orig, &bp, 64).expect("verificar brarchive pos-achatamento");
}

#[test]
fn limpar_brarchives_vazios_remove_vazios_e_placeholders_mantendo_verificacao() {
    let tmp = DirTemp::novo("limpar-vazios");
    let orig = tmp.path().join("orig");
    let opt = tmp.path().join("opt");

    let manifest = br#"{"format_version":2,"header":{"name":"Teste","uuid":"11111111-1111-4111-8111-111111111111","version":[1,0,0]},"modules":[{"type":"data","uuid":"22222222-2222-4222-8222-222222222222","version":[1,0,0]}]}"#;
    let bloco = br#"{"format_version":"1.21.0"}"#;
    let estr = b"NBT-DATA";

    escrever(&orig.join("manifest.json"), manifest);
    escrever(&orig.join("blocks/a.json"), bloco);
    escrever(&orig.join("structures/sub/s.mcstructure"), estr);

    escrever(&opt.join("manifest.json"), manifest);
    escrever(&opt.join("structures/sub/s.mcstructure"), estr);

    let util = escrever_brarchive(&[("a.json", bloco)]).expect("util");
    let vazio = escrever_brarchive(&[]).expect("vazio");
    let placeholder = escrever_brarchive(&[("s.mcstructure", &[])]).expect("placeholder");

    escrever(&opt.join("__brarchive/blocks.brarchive"), &util);
    escrever(&opt.join("__brarchive/worldgen.brarchive"), &vazio);
    escrever(
        &opt.join("__brarchive/structures/sub.brarchive"),
        &placeholder,
    );
    fs::create_dir_all(opt.join("blocks/vazia")).expect("criar pasta vazia");
    fs::create_dir_all(opt.join("__brarchive/pasta_vazia")).expect("criar dir brarchive vazio");

    let removidos = limpar_brarchives_vazios(&opt).expect("limpar vazios");
    assert_eq!(removidos, 2);
    assert!(opt.join("__brarchive/blocks.brarchive").is_file());
    assert!(!opt.join("__brarchive/worldgen.brarchive").exists());
    assert!(!opt.join("__brarchive/structures/sub.brarchive").exists());
    assert!(!opt.join("__brarchive/structures").exists());
    assert!(!opt.join("__brarchive/pasta_vazia").exists());
    assert!(!opt.join("blocks").exists());

    let ver = verificar_brarchive_pack(&orig, &opt, 64).expect("verificar pos-limpeza");
    assert_eq!(ver.archives_lidos, 1);
    assert_eq!(ver.arquivos_arquivados, 1);
    assert_eq!(ver.arquivos_soltos, 2);
}
