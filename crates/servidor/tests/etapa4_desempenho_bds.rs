//! Teste obrigatorio da Etapa 4 em BDS real:
//! addon sintetico com quantidade conhecida de chamadas/tick (1x getDimension, 3x getEntities).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nucleo::pacote::EstruturaPacote;
use servidor::{ConfigExecucaoBds, ModoMedicaoBds, executar_bds_com_modo};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct DirTemp(PathBuf);

impl DirTemp {
    fn novo(nome: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "optishit-test-e4-bds-{nome}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("criar temp");
        Self(p)
    }
}

impl Drop for DirTemp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn localizar_bds() -> Option<PathBuf> {
    if let Ok(env_p) = std::env::var("BDS_DIR") {
        let p = PathBuf::from(env_p);
        if p.is_dir() {
            return Some(p);
        }
    }
    let padrao = Path::new(r"D:\Lifeboat Addons\bds-test\server");
    if padrao.join("bedrock_server.exe").is_file() {
        Some(padrao.to_path_buf())
    } else {
        None
    }
}

#[test]
fn addon_conhecido_mede_chamadas_por_tick_mcstats_e_jogador_simulado() {
    let Some(bds_dir) = localizar_bds() else {
        eprintln!("BDS nao encontrado; ignorando teste real local.");
        return;
    };

    let tmp = DirTemp::novo("conhecido");
    let addon = tmp.0.join("addon");
    fs::create_dir_all(addon.join("scripts")).unwrap();
    fs::write(
        addon.join("manifest.json"),
        br#"{
            "format_version": 2,
            "header": {
                "name": "Addon Medicao Conhecida",
                "uuid": "77777777-1111-4111-8111-111111111111",
                "version": [1, 0, 0],
                "min_engine_version": [1, 21, 0]
            },
            "modules": [
                {"type": "data", "uuid": "77777777-2222-4222-8222-222222222222", "version": [1, 0, 0]},
                {"type": "script", "language": "javascript", "uuid": "77777777-3333-4333-8333-333333333333", "version": [1, 0, 0], "entry": "scripts/main.js"}
            ],
            "dependencies": [
                {"module_name": "@minecraft/server", "version": "2.0.0"}
            ]
        }"#,
    )
    .unwrap();
    fs::write(
        addon.join("scripts/main.js"),
        br#"import { system, world } from "@minecraft/server";
system.runInterval(() => {
    const dim = world.getDimension("overworld");
    dim.getEntities({ maxDistance: 16, location: { x: 0, y: 0, z: 0 } });
    dim.getEntities({ maxDistance: 16, location: { x: 0, y: 0, z: 0 } });
    dim.getEntities({ maxDistance: 16, location: { x: 0, y: 0, z: 0 } });
}, 1);
"#,
    )
    .unwrap();

    let pack_medicao = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("pack_medicao")
        .join("desempenho");
    let exec_base = tmp.0.join("exec");
    fs::create_dir_all(&exec_base).unwrap();

    let cfg = ConfigExecucaoBds {
        bds_dir: &bds_dir,
        dir_exec_base: &exec_base,
        estrutura: &EstruturaPacote::McpackUnico,
        pack_medicao_dir: Some(&pack_medicao),
        bwrap: None,
        timeout_seg: 90,
        max_prof_json: 64,
    };

    let res = executar_bds_com_modo(
        &cfg,
        "etapa4-conhecido",
        &addon,
        ModoMedicaoBds::Perfil {
            ticks_janela: 80,
            habilitar_mcstats: true,
            usar_beta_cenario: true,
        },
        None,
    )
    .expect("executar BDS com profiler e mcstats");

    assert!(res.analise.iniciou_servidor, "BDS deve iniciar");
    let prof = res.perfil_cpu.expect(".cpuprofile deve ser coletado");
    let get_dim = prof
        .chamadas
        .iter()
        .find(|c| c.funcao == "World::getDimension")
        .expect("World::getDimension deve aparecer no profiler");
    let get_ent = prof
        .chamadas
        .iter()
        .find(|c| c.funcao == "Dimension::getEntities")
        .expect("Dimension::getEntities deve aparecer no profiler");

    let razao = get_ent.chamadas_total as f64 / get_dim.chamadas_total.max(1) as f64;
    assert!(
        (2.8..=3.2).contains(&razao),
        "razao esperada ~3.0x (getEntities={}, getDimension={}, razao={razao:.2})",
        get_ent.chamadas_total,
        get_dim.chamadas_total
    );

    let mc = res.mcstats.expect(".mcstats deve ser coletado");
    assert!(mc.blocos_validos > 0, ".mcstats deve ter blocos validos");
    assert!(
        mc.level_tick.is_some() && mc.script_tick.is_some(),
        "level_tick e script_tick devem estar presentes"
    );

    let rt = res
        .analise
        .runtime_stats
        .expect("collectRuntimeStats deve emitir memoria");
    assert!(rt.memory_used_size > 0.0);

    let cen = res
        .analise
        .cenario
        .unwrap_or_else(|| panic!("OPTISHIT_CENARIO ausente! STDOUT:\n{}", res.stdout));
    assert!(cen.jogador_simulado, "SimulatedPlayer deve nascer");
}
