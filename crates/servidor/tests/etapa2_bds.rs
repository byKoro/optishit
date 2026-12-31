//! Testes unitarios e de integracao da Etapa 2 (`crates/servidor`).
//!
//! Os testes de integracao usam o BDS local em `D:\Lifeboat Addons\bds-test\server`
//! (somente leitura, nunca alterado) e verificam tambem um addon quebrado de proposito.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nucleo::Limites;
use nucleo::pacote::EstruturaPacote;
use servidor::bds::{ConfigExecucaoBds, ExecucaoBds, executar_bds_uma_vez};
use servidor::brarchive::otimizar_pasta_com_brarchive;
use servidor::log::{analisar_log_bds, comparar_execucoes, normalizar_linha_log};
use servidor::mundo::{MODULOS_PERMITIDOS_SEGUROS, MODULOS_PROIBIDOS, gerar_server_properties};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct DirTemp(PathBuf);

impl DirTemp {
    fn novo(nome: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "optishit-test-srv-{nome}-{}-{id}",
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
    fs::write(caminho, conteudo).expect("gravar");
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

#[test]
fn seguranca_permissions_e_server_properties() {
    for proibido in MODULOS_PROIBIDOS {
        assert!(
            !MODULOS_PERMITIDOS_SEGUROS.contains(proibido),
            "módulo proibido '{proibido}' não pode estar em MODULOS_PERMITIDOS_SEGUROS"
        );
    }
    let props = gerar_server_properties(19200, 19201);
    assert!(props.contains("server-ip=127.0.0.1"));
    assert!(props.contains("emit-server-telemetry=false"));
    assert!(props.contains("content-log-console-output-enabled=true"));
    assert!(props.contains("enable-lan-visibility=false"));
    assert!(props.contains("script-watchdog-enable=true"));
    assert!(props.contains("script-watchdog-memory-limit=250"));
}

#[test]
fn normalizacao_e_comparacao_de_log_e_registro() {
    let l1 = "[2026-12-31 14:00:01:123 ERROR] Session 11111111-2222-3333-4444-555555555555 ptr 0x7ffabc1234";
    let l2 = "[2026-12-31 14:05:59:999 ERROR] Session aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee ptr 0x12345678";
    assert_eq!(normalizar_linha_log(l1), normalizar_linha_log(l2));

    // Limpa codigos ANSI e normaliza tempos em ms flutuantes
    let ansi1 = "\x1b[33m [2026-12-31 14:24:48:402 WARN] [Scripting] [Watchdog] Spike from 'User Pack' (112ms)\x1b[0m";
    let ansi2 = "\x1b[33m [2026-12-31 14:25:01:900 WARN] [Scripting] [Watchdog] Spike from 'User Pack' (188ms)\x1b[0m";
    let n1 = normalizar_linha_log(ansi1);
    let n2 = normalizar_linha_log(ansi2);
    assert!(!n1.contains('\x1b'));
    assert_eq!(n1, n2);
    assert!(n1.contains("(<ms>)"));

    // Aviso de spike do nosso proprio pack auxiliar de medicao deve ser ignorado
    let analise_self = analisar_log_bds(
        "\x1b[33m [2026-12-31 14:24:48:402 WARN] [Scripting] [Watchdog] Spike from 'Optishit Medição de Registro' (188ms)\x1b[0m\n",
        "",
    );
    assert!(analise_self.avisos.is_empty());

    let mk = |extra: &str, entidades: &str| ExecucaoBds {
        stdout: format!(
            "[2026-12-31 14:00:00:001 INFO] Version: 1.26.71.1\n\
             [2026-12-31 14:00:01:000 ERROR] Erro pre-existente no original\n\
             {extra}\n\
             [2026-12-31 14:00:02:000 INFO] Server started.\n\
             [2026-12-31 14:00:03:000 WARN] OPTISHIT_REGISTRO:{{\"entidades\":[{entidades}],\"blocos\":[\"minecraft:stone\"],\"itens\":[\"minecraft:stick\"]}}\n"
        ),
        stderr: String::new(),
        analise: analisar_log_bds(
            &format!(
                "[2026-12-31 14:00:00:001 INFO] Version: 1.26.71.1\n\
                 [2026-12-31 14:00:01:000 ERROR] Erro pre-existente no original\n\
                 {extra}\n\
                 [2026-12-31 14:00:02:000 INFO] Server started.\n\
                 [2026-12-31 14:00:03:000 WARN] OPTISHIT_REGISTRO:{{\"entidades\":[{entidades}],\"blocos\":[\"minecraft:stone\"],\"itens\":[\"minecraft:stick\"]}}\n"
            ),
            "",
        ),
        tempo_inicio_ms: Some(1800),
        pico_memoria_mb: Some(360.0),
        perfil_cpu: None,
        mcstats: None,
        ticks_janela: 0,
    };

    // Erro espontaneo que aparece apenas em orig2 nao deve reprovar opt
    let orig1 = mk("", "\"minecraft:pig\",\"teste:mob\"");
    let orig2 = mk(
        "[2026-12-31 14:00:01:500 WARN] Aviso intermitente",
        "\"minecraft:pig\",\"teste:mob\"",
    );
    let opt_ok = mk(
        "[2026-12-31 14:00:01:500 WARN] Aviso intermitente",
        "\"minecraft:pig\",\"teste:mob\"",
    );
    let res_ok = comparar_execucoes(&orig1, &orig2, &opt_ok);
    assert!(res_ok.aprovado);
    assert_eq!(res_ok.erros_preexistentes.len(), 1);

    // Erro novo deve reprovar
    let opt_erro = mk(
        "[2026-12-31 14:00:01:500 ERROR] Falha nova ao carregar entidade",
        "\"minecraft:pig\",\"teste:mob\"",
    );
    let res_erro = comparar_execucoes(&orig1, &orig2, &opt_erro);
    assert!(!res_erro.aprovado);
    assert_eq!(res_erro.erros_novos.len(), 1);

    // Entidade ausente no registro deve reprovar
    let opt_reg = mk("", "\"minecraft:pig\"");
    let res_reg = comparar_execucoes(&orig1, &orig2, &opt_reg);
    assert!(!res_reg.aprovado);
    assert!(
        res_reg
            .diferencas_registro
            .iter()
            .any(|d| d.contains("teste:mob"))
    );
}

#[test]
fn bds_isolado_aprova_brarchive_e_reprova_addon_quebrado() {
    let Some(bds_dir) = localizar_bds_local() else {
        // Ambiente sem BDS instalado (ex.: CI sem binario da Mojang)
        return;
    };

    let tmp = DirTemp::novo("bds_real");
    let orig = tmp.path().join("addon_orig");
    let opt_br = tmp.path().join("addon_opt_br");
    let opt_quebrado = tmp.path().join("addon_quebrado");
    let exec_base = tmp.path().join("exec");
    fs::create_dir_all(&exec_base).expect("criar exec_base");

    let manifest = br#"{"format_version":2,"header":{"name":"Teste Etapa 2","uuid":"aaaaaaaa-1111-4111-8111-111111111111","version":[1,0,0],"min_engine_version":[1,21,0]},"modules":[{"type":"data","uuid":"bbbbbbbb-2222-4222-8222-222222222222","version":[1,0,0]}]}"#;
    let ent_boa = br#"{"format_version":"1.21.0","minecraft:entity":{"description":{"identifier":"optishit:cubo_bom","is_spawnable":true,"is_summonable":true},"components":{"minecraft:health":{"value":10,"max":10}}}}"#;
    let ent_quebrada = br#"{ "format_version": "1.21.0", INVALIDO_QUEBRADO"#;

    escrever(&orig.join("manifest.json"), manifest);
    escrever(&orig.join("entities/cubo_bom.json"), ent_boa);

    // 1. Versao otimizada com .brarchive oficial (via PackOptimizerConfigPath)
    nucleo::copiar_diretorio(&orig, &opt_br).expect("copiar orig -> opt_br");
    let limites = Limites::default();
    let res_br = otimizar_pasta_com_brarchive(
        &opt_br,
        &EstruturaPacote::McpackUnico,
        Some(&bds_dir),
        None,
        true,
        45,
        &limites,
    )
    .expect("aplicar brarchive");
    assert_eq!(res_br.status, nucleo::StatusEtapa::Aplicada);
    assert!(opt_br.join("__brarchive/entities.brarchive").is_file());

    // 2. Versao quebrada de proposito
    nucleo::copiar_diretorio(&orig, &opt_quebrado).expect("copiar orig -> quebrado");
    escrever(&opt_quebrado.join("entities/cubo_bom.json"), ent_quebrada);

    let pack_medicao =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../pack_medicao/registro");
    let cfg = ConfigExecucaoBds {
        bds_dir: &bds_dir,
        dir_exec_base: &exec_base,
        estrutura: &EstruturaPacote::McpackUnico,
        pack_medicao_dir: Some(&pack_medicao),
        bwrap: None,
        timeout_seg: 45,
        max_prof_json: 64,
    };

    let orig1 = executar_bds_uma_vez(&cfg, "orig1", &orig).expect("orig1");
    assert!(
        orig1.analise.iniciou_servidor,
        "BDS nao iniciou com original.\nSTDOUT:\n{}\nSTDERR:\n{}",
        orig1.stdout, orig1.stderr
    );
    let reg_orig = orig1
        .analise
        .registro
        .as_ref()
        .expect("pack_medicao deve emitir OPTISHIT_REGISTRO");
    assert!(
        reg_orig.entidades.iter().any(|e| e == "optishit:cubo_bom"),
        "entidade customizada nao encontrada no registro: {:?}",
        reg_orig.entidades
    );

    let orig2 = executar_bds_uma_vez(&cfg, "orig2", &orig).expect("orig2");
    let opt_ok = executar_bds_uma_vez(&cfg, "opt_br", &opt_br).expect("opt_br");
    let cmp_ok = comparar_execucoes(&orig1, &orig2, &opt_ok);
    assert!(
        cmp_ok.aprovado,
        "versão com .brarchive deveria passar: erros_novos={:?} avisos_novos={:?} diff_reg={:?}",
        cmp_ok.erros_novos, cmp_ok.avisos_novos, cmp_ok.diferencas_registro
    );

    // Addon quebrado de proposito DEVE ser detectado
    let opt_bad = executar_bds_uma_vez(&cfg, "opt_bad", &opt_quebrado).expect("opt_bad");
    let cmp_bad = comparar_execucoes(&orig1, &orig2, &opt_bad);
    assert!(
        !cmp_bad.aprovado,
        "addon quebrado de propósito deveria ter sido reprovado pelo BDS!"
    );
    assert!(
        !cmp_bad.erros_novos.is_empty() || !cmp_bad.diferencas_registro.is_empty(),
        "deve apontar erro novo ou diferença no registro: {:?}",
        cmp_bad
    );
}
