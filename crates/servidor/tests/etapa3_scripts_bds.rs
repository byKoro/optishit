//! Testes obrigatorios da Etapa 3 no BDS isolado:
//! - script com laco infinito (watchdog de trava/hang)
//! - script que consome memoria (watchdog de memoria 250 MB)
//! - bundle de scripts multi-arquivo aprovado no BDS 1.26.71.1

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nucleo::Limites;
use nucleo::StatusEtapa;
use nucleo::etapas::scripts::otimizar_scripts_pasta;
use nucleo::pacote::EstruturaPacote;
use servidor::bds::{ConfigExecucaoBds, executar_bds_uma_vez};
use servidor::log::comparar_execucoes;

static SEQ: AtomicU64 = AtomicU64::new(0);

struct DirTemp(PathBuf);

impl DirTemp {
    fn novo(nome: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "optishit-test-s3-{nome}-{}-{id}",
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

fn localizar_bds_local() -> Option<PathBuf> {
    if let Ok(env_p) = std::env::var("OPTISHIT_BDS_DIR") {
        let p = PathBuf::from(env_p);
        if p.join("bedrock_server.exe").is_file() || p.join("bedrock_server").is_file() {
            return Some(p);
        }
    }
    let padrao = PathBuf::from(r"D:\Lifeboat Addons\bds-test\server");
    if padrao.join("bedrock_server.exe").is_file() {
        Some(padrao)
    } else {
        None
    }
}

fn localizar_esbuild() -> PathBuf {
    let candidatos = [
        r"C:\Users\Usuario\AppData\Local\Programs\esbuild\esbuild.exe",
        "/usr/local/bin/esbuild",
        "/usr/bin/esbuild",
        "esbuild",
    ];
    for c in candidatos {
        let p = Path::new(c);
        if p.is_file() {
            return p.to_path_buf();
        }
    }
    panic!("esbuild nao encontrado para testes da Etapa 3");
}

fn escrever(caminho: &Path, conteudo: &[u8]) {
    if let Some(pai) = caminho.parent() {
        fs::create_dir_all(pai).expect("criar pai");
    }
    fs::write(caminho, conteudo).expect("gravar");
}

fn manifesto(nome: &str, u1: &str, u2: &str, u3: &str) -> String {
    format!(
        r#"{{"format_version":2,"header":{{"name":"{nome}","uuid":"{u1}","version":[1,0,0],"min_engine_version":[1,21,0]}},"modules":[{{"type":"data","uuid":"{u2}","version":[1,0,0]}},{{"type":"script","language":"javascript","uuid":"{u3}","version":[1,0,0],"entry":"scripts/main.js"}}],"dependencies":[{{"module_name":"@minecraft/server","version":"2.0.0"}}]}}"#
    )
}

#[test]
fn watchdog_contem_laco_infinito_e_consumo_de_memoria_e_aprova_bundle() {
    let Some(bds_dir) = localizar_bds_local() else {
        return;
    };
    let esbuild = localizar_esbuild();
    let pack_medicao =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../pack_medicao/registro");

    let tmp = DirTemp::novo("watchdog");
    let exec_base = tmp.path().join("exec");
    fs::create_dir_all(&exec_base).expect("criar exec_base");

    let cfg = ConfigExecucaoBds {
        bds_dir: &bds_dir,
        dir_exec_base: &exec_base,
        estrutura: &EstruturaPacote::McpackUnico,
        pack_medicao_dir: Some(&pack_medicao),
        bwrap: None,
        timeout_seg: 30,
        max_prof_json: 64,
    };

    // 1. Script com laco infinito -> watchdog do BDS deve atuar sem travar nosso runner
    let dir_loop = tmp.path().join("loop");
    escrever(
        &dir_loop.join("manifest.json"),
        manifesto(
            "Loop Hostil",
            "10101010-1111-4111-8111-111111111111",
            "10101010-2222-4222-8222-222222222222",
            "10101010-3333-4333-8333-333333333333",
        )
        .as_bytes(),
    );
    escrever(
        &dir_loop.join("scripts/main.js"),
        b"import { system } from '@minecraft/server';\nsystem.runTimeout(() => { while (true) {} }, 5);\n",
    );
    let exec_loop = executar_bds_uma_vez(&cfg, "loop", &dir_loop).expect("runner deve terminar");
    let log_loop = format!("{}\n{}", exec_loop.stdout, exec_loop.stderr);
    assert!(
        log_loop.contains("Watchdog")
            || log_loop.contains("Hang")
            || !exec_loop.analise.erros.is_empty()
            || !exec_loop.analise.avisos.is_empty(),
        "esperado alerta do watchdog para laco infinito; stdout={}",
        exec_loop.stdout
    );

    // 2. Script que consome memoria rapidamente -> nao deve derrubar nosso runner
    let dir_mem = tmp.path().join("mem");
    escrever(
        &dir_mem.join("manifest.json"),
        manifesto(
            "Mem Hostil",
            "20202020-1111-4111-8111-111111111111",
            "20202020-2222-4222-8222-222222222222",
            "20202020-3333-4333-8333-333333333333",
        )
        .as_bytes(),
    );
    escrever(
        &dir_mem.join("scripts/main.js"),
        b"import { system } from '@minecraft/server';\nconst lixo = [];\nsystem.runTimeout(() => { while (true) { lixo.push(new Uint8Array(1024 * 1024).fill(7)); } }, 5);\n",
    );
    let exec_mem = executar_bds_uma_vez(&cfg, "mem", &dir_mem).expect("runner deve terminar");
    let log_mem = format!("{}\n{}", exec_mem.stdout, exec_mem.stderr);
    assert!(
        log_mem.contains("Watchdog")
            || log_mem.contains("memory")
            || log_mem.contains("Memory")
            || log_mem.contains("out of memory")
            || !exec_mem.analise.erros.is_empty()
            || !exec_mem.analise.avisos.is_empty(),
        "esperado alerta do watchdog/memoria para script abusivo; stdout={}",
        exec_mem.stdout
    );

    // 3. Bundle multi-arquivo saudavel passa no BDS antes e depois
    let dir_orig = tmp.path().join("bundle_orig");
    let dir_opt = tmp.path().join("bundle_opt");
    escrever(
        &dir_orig.join("manifest.json"),
        manifesto(
            "Bundle OK",
            "30303030-1111-4111-8111-111111111111",
            "30303030-2222-4222-8222-222222222222",
            "30303030-3333-4333-8333-333333333333",
        )
        .as_bytes(),
    );
    escrever(
        &dir_orig.join("scripts/main.js"),
        b"import { system } from '@minecraft/server';\nimport { saudarComNomeBemLongo } from './mod.js';\nsystem.runTimeout(() => { saudarComNomeBemLongo(); }, 2);\n",
    );
    escrever(
        &dir_orig.join("scripts/mod.js"),
        b"export function saudarComNomeBemLongo() { return 'ok'; }\n",
    );

    nucleo::copiar_diretorio(&dir_orig, &dir_opt).expect("copiar");
    let mut probs = Vec::new();
    let res_sc = otimizar_scripts_pasta(
        &dir_opt,
        &EstruturaPacote::McpackUnico,
        &esbuild,
        None,
        30,
        &Limites::default(),
        &mut probs,
    )
    .expect("bundle");
    assert_eq!(res_sc.status, StatusEtapa::Aplicada);
    assert!(!dir_opt.join("scripts/mod.js").exists());

    let o1 = executar_bds_uma_vez(&cfg, "b_orig1", &dir_orig).expect("o1");
    let o2 = executar_bds_uma_vez(&cfg, "b_orig2", &dir_orig).expect("o2");
    let opt = executar_bds_uma_vez(&cfg, "b_opt", &dir_opt).expect("opt");
    let cmp = comparar_execucoes(&o1, &o2, &opt);
    assert!(
        cmp.aprovado,
        "bundle saudavel deveria passar no BDS: {:?}",
        cmp
    );
}
