//! Testes unitarios das regras de problemas e relatorio da Etapa 4.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use nucleo::etapas::scripts::analisar_codigo_js;
use nucleo::pacote::{
    EstruturaPacote, Inventario, ManifestoInfo, ModuloManifesto, construir_inventario,
};
use nucleo::problemas::{
    analisar_desempenho_medido, audio::ler_cabecalho_ogg_vorbis, executar_regras_etapa4,
    scripts_padroes::analisar_padroes_codigo_js,
};
use nucleo::relatorio::{
    ChamadaApiMedida, MetricasTempoTick, ModoExecucao, Relatorio, ResumoDesempenho,
    renderizar_markdown, renderizar_resumo_discord,
};
use nucleo::{AVISO_OBRIGATORIO, Compatibilidade, Limites, TipoEvidencia};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct DirTemp(PathBuf);

impl DirTemp {
    fn novo(nome: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "optishit-test-p4-{nome}-{}-{id}",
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

fn criar_ogg_vorbis_fake(canais: u8, taxa_hz: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"OggS");
    b.resize(28, 0);
    b.extend_from_slice(b"\x01vorbis");
    b.extend_from_slice(&0u32.to_le_bytes()); // version
    b.push(canais);
    b.extend_from_slice(&taxa_hz.to_le_bytes());
    b.resize(64, 0);
    b
}

#[test]
fn detecta_vanilla_data_inline_com_tres_marcadores() {
    let mut codigo =
        String::from("const a = 'MinecraftBlockTypes MinecraftItemTypes MinecraftEntityTypes';\n");
    codigo.push_str(&"const x = 1;\n".repeat(12_000));
    let analise = analisar_codigo_js(&codigo);
    assert!(analise.usa_vanilla_data);
}

#[test]
fn leitor_ogg_vorbis_identifica_canais_e_taxa() {
    let ogg = criar_ogg_vorbis_fake(2, 48_000);
    let info = ler_cabecalho_ogg_vorbis(&ogg).expect("ler ogg");
    assert_eq!(info.canais, 2);
    assert_eq!(info.taxa_amostragem_hz, 48_000);
    assert!(ler_cabecalho_ogg_vorbis(b"not an ogg").is_none());
}

#[test]
fn regras_padroes_scripts_identificam_todos_os_padroes_secao_9() {
    let js = r#"
import { system, world } from "@minecraft/server";
system.runInterval(() => {
    const ents = world.getDimension("overworld").getEntities();
    for (const e of ents) {
        const d1 = e.dimension;
        const d2 = e.dimension;
        d1.getBlock({ x: 0, y: 0, z: 0 });
        d2.runCommand("say hi");
        d1.setBlockType({ x: 0, y: 0, z: 0 }, "minecraft:air");
        d1.playSound("mob.pig.say", { x: 0, y: 0, z: 0 });
    }
}, 1);
system.runInterval(() => {}, 1);
"#;
    let probs = analisar_padroes_codigo_js("scripts/main.js", js);
    assert!(
        probs
            .iter()
            .any(|p| p.detalhe.contains("runInterval(..., 1)"))
    );
    assert!(probs.iter().any(|p| p.detalhe.contains("getEntities()")));
    assert!(probs.iter().any(|p| p.detalhe.contains("getBlock")));
    assert!(probs.iter().any(|p| p.detalhe.contains("runCommand")));
    assert!(probs.iter().any(|p| p.detalhe.contains(".dimension")));
    assert!(probs.iter().any(|p| p.detalhe.contains("Gravação")));
    assert!(
        probs
            .iter()
            .any(|p| p.detalhe.contains("sem checar jogadores"))
    );
    assert!(probs.iter().any(|p| p.detalhe.contains("try/catch")));
    assert!(
        probs
            .iter()
            .any(|p| p.detalhe.contains("Som, partícula ou animação"))
    );
    assert!(probs.iter().all(|p| p.evidencia == TipoEvidencia::Estatica));
}

#[test]
fn regras_etapa4_duplicatas_audio_referencias_e_unused() {
    let tmp = DirTemp::novo("packs");
    let rp = tmp.0.join("rp");
    fs::create_dir_all(rp.join("textures")).unwrap();
    fs::create_dir_all(rp.join("sounds")).unwrap();
    fs::create_dir_all(rp.join("models/entity")).unwrap();

    let png_dup = vec![0x89u8; 128];
    fs::write(rp.join("textures/a.png"), &png_dup).unwrap();
    fs::write(rp.join("textures/b.png"), &png_dup).unwrap();
    fs::write(rp.join("textures/orfa_xyz.png"), vec![0x42u8; 96]).unwrap();

    let modelo = br#"{"format_version":"1.16.0","minecraft:geometry":[{"description":{"identifier":"geometry.x"}}]}"#;
    fs::write(rp.join("models/entity/m1.geo.json"), modelo).unwrap();
    fs::write(rp.join("models/entity/m2.geo.json"), modelo).unwrap();

    fs::write(
        rp.join("textures/item_texture.json"),
        br#"{"texture_data":{"ok":{"textures":"textures/a"},"faltando":{"textures":"textures/nao_existe"}}}"#,
    )
    .unwrap();
    fs::write(
        rp.join("sounds/big_stereo.ogg"),
        criar_ogg_vorbis_fake(2, 48_000),
    )
    .unwrap();
    fs::write(
        rp.join("sounds/sound_definitions.json"),
        br#"{"sound_definitions":{"s1":{"sounds":["sounds/sumiu"]}}}"#,
    )
    .unwrap();

    let inv: Inventario = construir_inventario(&tmp.0).expect("inventario");
    let manifestos = vec![ManifestoInfo {
        caminho: "rp/manifest.json".to_string(),
        nome: "RP".to_string(),
        uuid: "11111111-1111-4111-8111-111111111111".to_string(),
        versao: serde_json::json!([1, 0, 0]),
        min_engine_version: None,
        modulos: vec![ModuloManifesto {
            tipo: "resources".to_string(),
            uuid: "22222222-2222-4222-8222-222222222222".to_string(),
            versao: serde_json::json!([1, 0, 0]),
            entry: None,
        }],
        dependencias: Vec::new(),
    }];

    let probs = executar_regras_etapa4(&inv, &manifestos, &tmp.0, &Limites::default());
    assert!(
        probs
            .iter()
            .any(|p| p.detalhe.contains("textures_list.json"))
    );
    assert!(
        probs
            .iter()
            .any(|p| p.detalhe.contains("Imagem PNG duplicada"))
    );
    assert!(
        probs
            .iter()
            .any(|p| p.detalhe.contains("Modelo JSON duplicada"))
    );
    assert!(
        probs
            .iter()
            .any(|p| p.detalhe.contains("textura inexistente"))
    );
    assert!(probs.iter().any(|p| p.detalhe.contains("som inexistente")));
    assert!(
        probs
            .iter()
            .any(|p| p.detalhe.contains("Possível arquivo sem uso"))
    );
    assert!(probs.iter().any(|p| p.detalhe.contains("Ogg Vorbis")));
}

#[test]
fn analisar_desempenho_medido_e_renderizacao_etapa4() {
    let d = ResumoDesempenho {
        modo: ModoExecucao::Analisar,
        ticks_medidos: 600,
        ritmo_tick_ms_medio: Some(50.1),
        memoria_script_usada_kb: Some(1500.0),
        memoria_script_alocada_kb: Some(2000.0),
        base_mundo_sem_addon_level_tick_us: Some(600.0),
        level_tick_antes: Some(MetricasTempoTick {
            amostras: 100,
            media_us: 1500.0,
            p95_us: 2500.0,
            p99_us: 4000.0,
        }),
        level_tick_depois: Some(MetricasTempoTick {
            amostras: 100,
            media_us: 1480.0,
            p95_us: 2450.0,
            p99_us: 3900.0,
        }),
        script_tick_antes: Some(MetricasTempoTick {
            amostras: 100,
            media_us: 2500.0,
            p95_us: 4000.0,
            p99_us: 12_000.0,
        }),
        script_tick_depois: None,
        script_job_tick_antes: None,
        script_job_tick_depois: None,
        comandos_por_tick_antes: Some(0.5),
        comandos_por_tick_depois: Some(0.5),
        chamadas_antes: vec![ChamadaApiMedida {
            funcao: "Dimension::getEntities".to_string(),
            arquivo: "scripts/main.js".to_string(),
            chamadas_total: 1800,
            chamadas_por_tick: 3.0,
            tempo_ativo_us: 45_000,
        }],
        chamadas_depois: Vec::new(),
        diferencas_chamadas: Vec::new(),
        diferencas_inscricoes: Vec::new(),
        veredito_tempo: "sem mudança clara".to_string(),
        cenario_executado: vec!["jogador simulado OptishitSim".to_string()],
        observacoes: Vec::new(),
    };

    let probs = analisar_desempenho_medido(&d);
    assert!(
        probs
            .iter()
            .any(|p| p.evidencia == TipoEvidencia::Medida && p.detalhe.contains("getEntities"))
    );
    assert!(
        probs
            .iter()
            .any(|p| p.evidencia == TipoEvidencia::Medida && p.detalhe.contains("script_tick"))
    );

    let rel = Relatorio {
        nome_entrada: "teste.mcaddon".to_string(),
        compatibilidade: Compatibilidade::Min12640,
        estrutura: EstruturaPacote::McpackUnico,
        tamanho_entrada_bytes: 1000,
        tamanho_saida_bytes: 800,
        arquivos_antes: 10,
        arquivos_depois: 10,
        etapas: Vec::new(),
        verificacoes_ok: Vec::new(),
        devolveu_original: false,
        motivo_original: None,
        problemas: probs,
        teste_servidor: None,
        desempenho: Some(d),
        opcoes_perda: Default::default(),
        amostras_perda: Vec::new(),
        resumo_ia: None,
        aviso_obrigatorio: AVISO_OBRIGATORIO.to_string(),
    };
    let md = renderizar_markdown(&rel);
    assert!(md.contains("Análise de Desempenho"));
    assert!(md.contains("Dimension::getEntities"));
    assert!(md.contains("3.00"));
    assert!(md.contains(AVISO_OBRIGATORIO));
    let dc = renderizar_resumo_discord(&rel);
    assert!(dc.contains("Dimension::getEntities"));
    assert!(dc.contains(AVISO_OBRIGATORIO));
}

#[test]
fn referencias_ignora_recursos_vanilla_e_mantem_custom_ausentes() {
    let tmp = DirTemp::novo("vanilla_refs");
    let rp = tmp.0.join("rp");
    fs::create_dir_all(rp.join("textures")).unwrap();
    fs::create_dir_all(rp.join("sounds")).unwrap();

    fs::write(
        rp.join("textures/terrain_texture.json"),
        br#"{"texture_data":{"v1":{"textures":"textures/entity/creeper/creeper"},"v2":{"textures":"textures/entity/steve"},"v3":{"textures":"textures/blocks/powder_snow"},"bad":{"textures":"textures/custom/faltando"}}}"#,
    )
    .unwrap();
    fs::write(
        rp.join("sounds/sound_definitions.json"),
        br#"{"sound_definitions":{"ok1":{"sounds":["sounds/note/bass","sounds/random/pop"]},"bad":{"sounds":["sounds/custom/sumiu"]}}}"#,
    )
    .unwrap();

    let inv: Inventario = construir_inventario(&tmp.0).expect("inventario");
    let manifestos = vec![ManifestoInfo {
        caminho: "rp/manifest.json".to_string(),
        nome: "RP".to_string(),
        uuid: "11111111-1111-4111-8111-111111111111".to_string(),
        versao: serde_json::json!([1, 0, 0]),
        min_engine_version: None,
        modulos: vec![ModuloManifesto {
            tipo: "resources".to_string(),
            uuid: "22222222-2222-4222-8222-222222222222".to_string(),
            versao: serde_json::json!([1, 0, 0]),
            entry: None,
        }],
        dependencias: Vec::new(),
    }];

    let probs = executar_regras_etapa4(&inv, &manifestos, &tmp.0, &Limites::default());
    assert!(!probs.iter().any(|p| p.detalhe.contains("creeper")));
    assert!(!probs.iter().any(|p| p.detalhe.contains("steve")));
    assert!(!probs.iter().any(|p| p.detalhe.contains("powder_snow")));
    assert!(!probs.iter().any(|p| p.detalhe.contains("note/bass")));
    assert!(!probs.iter().any(|p| p.detalhe.contains("random/pop")));
    assert!(
        probs
            .iter()
            .any(|p| p.detalhe.contains("textures/custom/faltando"))
    );
    assert!(
        probs
            .iter()
            .any(|p| p.detalhe.contains("sounds/custom/sumiu"))
    );
}
