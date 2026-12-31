//! Testes unitarios dos parsers e comparadores da Etapa 4 (sem abrir BDS).

use std::io::Write;

use flate2::Compression;
use flate2::write::GzEncoder;
use nucleo::relatorio::{ChamadaApiMedida, MetricasTempoTick};
use servidor::{
    AnaliseLogBds, ExecucaoBds, PerfilCpu, avaliar_veredito_tempo, comparar_chamadas_por_tick,
    habilitar_beta_apis_em_level_dat, parsear_cpuprofile, parsear_mcstats,
};

fn b64_encode(input: &[u8]) -> String {
    const TAB: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TAB[((n >> 18) & 63) as usize] as char);
        out.push(TAB[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TAB[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TAB[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn gzip_b64(json: &str) -> String {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(json.as_bytes()).unwrap();
    b64_encode(&enc.finish().unwrap())
}

#[test]
fn cpuprofile_separa_lacuna_ociosa_e_filtra_pack_interno() {
    let raw = r#"{
        "startTime": 1000,
        "endTime": 8000000,
        "nodes": [
            {"id": 1, "hitCount": 80, "callFrame": {"functionName": "World::getDimension", "url": "scripts/main.js"}},
            {"id": 2, "hitCount": 240, "callFrame": {"functionName": "Dimension::getEntities", "url": "scripts/main.js"}},
            {"id": 3, "hitCount": 5, "callFrame": {"functionName": "System::currentTick", "url": "scripts/main.js"}},
            {"id": 4, "hitCount": 10, "callFrame": {"functionName": "World::getDimension", "url": "scripts/__optishit_medicao.js"}}
        ],
        "samples": [1, 2, 3, 2],
        "timeDeltas": [500, 1200, 7700000, 800]
    }"#;
    let p = parsear_cpuprofile(raw, 80).expect("parsear cpuprofile");
    assert_eq!(p.tempo_ocioso_us, 7_700_000);
    assert_eq!(p.tempo_ativo_total_us, 2_500);
    assert!(
        !p.chamadas
            .iter()
            .any(|c| c.arquivo.contains("__optishit_medicao.js"))
    );
    let get_ent = p
        .chamadas
        .iter()
        .find(|c| c.funcao == "Dimension::getEntities")
        .expect("getEntities presente");
    assert_eq!(get_ent.chamadas_total, 240);
    assert!((get_ent.chamadas_por_tick - 3.0).abs() < 0.01);
    assert_eq!(get_ent.tempo_ativo_us, 2_000);
}

#[test]
fn mcstats_tolera_ultima_linha_truncada_e_extrai_metricas() {
    let c1 = gzip_b64(
        r#"{
        "tick": 10,
        "stats": [
            {"name": "server_tick_timings", "children": [
                {"name": "level_tick", "values": [800.0, 0.0]},
                {"name": "script_tick", "values": [200.0, 0.0]}
            ]},
            {"name": "commands", "children": [{"name": "Scripting", "values": [1.0]}]},
            {"name": "runtime_memory", "children": [{"name": "used", "values": [1024000.0]}]},
            {"name": "fine_grained_subscribers", "children": [
                {"name": "MeuAddon", "children": [{"name": "ItemUseBeforeEvent", "values": [1.0]}]},
                {"name": "Optishit Medição de Desempenho", "children": [{"name": "ItemUseBeforeEvent", "values": [5.0]}]}
            ]}
        ]
    }"#,
    );
    let c2 = gzip_b64(
        r#"{
        "tick": 20,
        "stats": [
            {"name": "server_tick_timings", "children": [
                {"name": "level_tick", "values": [1200.0, 0.0]},
                {"name": "script_tick", "values": [400.0, 0.0]}
            ]}
        ]
    }"#,
    );
    let conteudo =
        format!("{{\n  \"encoding\": \"base64-gzip\"\n}}\n{c1}\n{c2}\nH4sIAAAAAAAACu2dTRUNCADO===");
    let res = parsear_mcstats(&conteudo);
    assert_eq!(res.blocos_validos, 2);
    assert_eq!(res.blocos_invalidos_ignorados, 1);
    assert_eq!(res.ultimo_tick, 20);
    assert!((res.level_tick.unwrap().media_us - 1000.0).abs() < 0.01);
    assert!((res.script_tick.unwrap().media_us - 300.0).abs() < 0.01);
    assert_eq!(res.comandos_por_tick, Some(1.0));
    assert!((res.memoria_script_usada_kb.unwrap() - 1000.0).abs() < 0.01);
    assert_eq!(
        res.inscricoes_eventos.get("MeuAddon/ItemUseBeforeEvent"),
        Some(&1)
    );
    assert!(
        !res.inscricoes_eventos
            .keys()
            .any(|k| k.starts_with("Optishit "))
    );
}

#[test]
fn patch_level_dat_habilita_gametest_de_forma_idempotente() {
    let mut ld = vec![10, 0, 0, 0, 0, 0, 0, 0]; // header version=10 + payload len
    ld.extend_from_slice(&[0x0A, 0x0B, 0x00]);
    ld.extend_from_slice(b"experiments");
    ld.extend_from_slice(&[0x01, 0x15, 0x00]);
    ld.extend_from_slice(b"experiments_ever_used");
    ld.push(0x00);
    ld.extend_from_slice(&[0x01, 0x1E, 0x00]);
    ld.extend_from_slice(b"saved_with_toggled_experiments");
    ld.push(0x00);
    ld.push(0x00); // TAG_End
    let len0 = (ld.len() - 8) as u32;
    ld[4..8].copy_from_slice(&len0.to_le_bytes());

    let p1 = habilitar_beta_apis_em_level_dat(&ld).expect("patch 1");
    let p2 = habilitar_beta_apis_em_level_dat(&p1).expect("patch 2");
    assert_eq!(p1, p2, "patch deve ser idempotente");
    let payload_lido = u32::from_le_bytes(p1[4..8].try_into().unwrap()) as usize;
    assert_eq!(payload_lido, p1.len() - 8);
    assert!(p1.windows(8).any(|w| w == b"gametest"));
}

#[test]
fn avaliar_veredito_tempo_respeita_limites_secao_7() {
    let a = MetricasTempoTick {
        amostras: 50,
        media_us: 1000.0,
        p95_us: 1500.0,
        p99_us: 2000.0,
    };
    let ok = MetricasTempoTick {
        amostras: 50,
        media_us: 1100.0,
        p95_us: 1600.0,
        p99_us: 2300.0,
    };
    let ruim = MetricasTempoTick {
        amostras: 50,
        media_us: 1300.0,
        p95_us: 2000.0,
        p99_us: 2800.0,
    };
    assert_eq!(
        avaliar_veredito_tempo(Some(&a), Some(&ok), None, None),
        "sem mudança clara"
    );
    assert!(
        avaliar_veredito_tempo(Some(&a), Some(&ruim), None, None).starts_with("piora detectada:")
    );
}

#[test]
fn comparar_chamadas_agrega_multiplos_modulos_no_bundle() {
    let mk_exec = |chamadas: Vec<ChamadaApiMedida>| ExecucaoBds {
        stdout: String::new(),
        stderr: String::new(),
        analise: AnaliseLogBds::default(),
        tempo_inicio_ms: None,
        pico_memoria_mb: None,
        perfil_cpu: Some(PerfilCpu {
            chamadas,
            ..Default::default()
        }),
        mcstats: None,
        ticks_janela: 200,
    };

    let orig = mk_exec(vec![
        ChamadaApiMedida {
            funcao: "Dimension::getEntities".to_string(),
            arquivo: "a.js".to_string(),
            chamadas_total: 400,
            chamadas_por_tick: 2.0,
            tempo_ativo_us: 100,
        },
        ChamadaApiMedida {
            funcao: "Dimension::getEntities".to_string(),
            arquivo: "b.js".to_string(),
            chamadas_total: 500,
            chamadas_por_tick: 2.5,
            tempo_ativo_us: 100,
        },
        ChamadaApiMedida {
            funcao: "Dimension::getEntities".to_string(),
            arquivo: "c.js".to_string(),
            chamadas_total: 300,
            chamadas_por_tick: 1.5,
            tempo_ativo_us: 100,
        },
    ]);

    let opt_ok = mk_exec(vec![ChamadaApiMedida {
        funcao: "Dimension::getEntities".to_string(),
        arquivo: "index.js".to_string(),
        chamadas_total: 1220,
        chamadas_por_tick: 6.1,
        tempo_ativo_us: 300,
    }]);
    let opt_ruim = mk_exec(vec![ChamadaApiMedida {
        funcao: "Dimension::getEntities".to_string(),
        arquivo: "index.js".to_string(),
        chamadas_total: 1900,
        chamadas_por_tick: 9.5,
        tempo_ativo_us: 500,
    }]);

    assert!(comparar_chamadas_por_tick(std::slice::from_ref(&orig), &[opt_ok]).is_empty());
    assert!(!comparar_chamadas_por_tick(&[orig], &[opt_ruim]).is_empty());
}
