//! Testes obrigatorios da Etapa 3: analise AST (`oxc_parser`) e bundle seguro (`esbuild`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nucleo::Limites;
use nucleo::StatusEtapa;
use nucleo::etapas::scripts::{
    DecisaoScripts, ModoMinificacaoScript, analisar_codigo_js, analisar_modulo_script,
    otimizar_scripts_pasta,
};
use nucleo::pacote::EstruturaPacote;

static SEQ: AtomicU64 = AtomicU64::new(0);

struct DirTemp(PathBuf);

impl DirTemp {
    fn novo(nome: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "optishit-test-js-{nome}-{}-{id}",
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
    panic!("esbuild nao encontrado para executar os testes da Etapa 3");
}

fn escrever(caminho: &Path, conteudo: &[u8]) {
    if let Some(pai) = caminho.parent() {
        fs::create_dir_all(pai).expect("criar pai");
    }
    fs::write(caminho, conteudo).expect("gravar");
}

fn manifesto_script(entry: &str) -> &'static [u8] {
    match entry {
        "scripts/main.js" => br#"{"format_version":2,"header":{"name":"S","uuid":"11111111-1111-4111-8111-111111111111","version":[1,0,0]},"modules":[{"type":"data","uuid":"22222222-2222-4222-8222-222222222222","version":[1,0,0]},{"type":"script","language":"javascript","uuid":"33333333-3333-4333-8333-333333333333","version":[1,0,0],"entry":"scripts/main.js"}],"dependencies":[{"module_name":"@minecraft/server","version":"2.0.0"}]}"#,
        _ => unreachable!(),
    }
}

#[test]
fn reconhece_casos_proibidos_e_restricoes_ast() {
    // 1. import() dinamico variavel -> nao juntar
    let a1 = analisar_codigo_js("const p = './a.js'; import(p);");
    assert!(!a1.proibicoes_bundle.is_empty());

    // 2. import() estatico literal -> permitido
    let a1_ok = analisar_codigo_js("import('./a.js');");
    assert!(a1_ok.proibicoes_bundle.is_empty());

    // 3. import.meta -> nao juntar
    let a2 = analisar_codigo_js("export const u = import.meta.url;");
    assert!(!a2.proibicoes_bundle.is_empty());

    // 4. eval e new Function -> nao juntar
    let a3 = analisar_codigo_js("eval('1+1');");
    assert!(!a3.proibicoes_bundle.is_empty());
    let a4 = analisar_codigo_js("const f = new Function('return 1');");
    assert!(!a4.proibicoes_bundle.is_empty());

    // 5. Function.name / constructor.name / toString() -> so espacos
    let a5 = analisar_codigo_js("function MinhaFunc() {} console.warn(MinhaFunc.name);");
    assert!(a5.proibicoes_bundle.is_empty());
    assert!(!a5.exigir_so_espacos.is_empty());

    let a6 = analisar_codigo_js("class Foo {} console.warn(new Foo().constructor.name);");
    assert!(a6.proibicoes_bundle.is_empty());
    assert!(!a6.exigir_so_espacos.is_empty());

    let a7 = analisar_codigo_js("function x() { return 1; } console.warn(x.toString());");
    assert!(a7.proibicoes_bundle.is_empty());
    assert!(!a7.exigir_so_espacos.is_empty());

    // 6. @minecraft/vanilla-data -> aviso
    let a8 = analisar_codigo_js("import { MinecraftBlockTypes } from '@minecraft/vanilla-data';");
    assert!(a8.usa_vanilla_data);
}

#[test]
fn detecta_diferenca_de_caixa_em_import_relativo() {
    let tmp = DirTemp::novo("caixa");
    escrever(
        &tmp.path().join("manifest.json"),
        manifesto_script("scripts/main.js"),
    );
    escrever(
        &tmp.path().join("scripts/main.js"),
        b"import { x } from './Helper.js';\nconsole.warn(x);\n",
    );
    escrever(
        &tmp.path().join("scripts/helper.js"),
        b"export const x = 1;\n",
    );

    let analise = analisar_modulo_script(tmp.path(), "scripts/main.js").expect("analisar");
    // No Windows o fs encontra helper.js e detecta divergencia de caixa
    if cfg!(windows) {
        assert!(!analise.incompatibilidade_caixa.is_empty());
        assert!(matches!(analise.decisao, DecisaoScripts::NaoJuntar(_)));
    }
}

#[test]
fn bundle_esbuild_preserva_external_licenca_e_remove_antigos() {
    let esbuild = localizar_esbuild();
    let tmp = DirTemp::novo("bundle");
    let pack = tmp.path().join("pack");
    escrever(
        &pack.join("manifest.json"),
        manifesto_script("scripts/main.js"),
    );
    escrever(
        &pack.join("scripts/main.js"),
        b"/*! Licenca MIT Exemplo */\nimport { world } from '@minecraft/server';\nimport { calcularSomaComNomeBemLongo } from './utils/matematica.js';\nconst resultadoFinalMuitoDescritivo = calcularSomaComNomeBemLongo(2, 3);\nconsole.warn(world, resultadoFinalMuitoDescritivo);\n",
    );
    escrever(
        &pack.join("scripts/utils/matematica.js"),
        b"// comentario removivel\nexport function calcularSomaComNomeBemLongo(primeiroValor, segundoValor) {\n    const somaTemporariaLocal = primeiroValor + segundoValor;\n    return somaTemporariaLocal;\n}\n",
    );

    let mut problemas = Vec::new();
    let res = otimizar_scripts_pasta(
        &pack,
        &EstruturaPacote::McpackUnico,
        &esbuild,
        None,
        30,
        &Limites::default(),
        &mut problemas,
    )
    .expect("executar otimizar_scripts_pasta");

    assert_eq!(res.status, StatusEtapa::Aplicada);
    assert!(res.bytes_depois < res.bytes_antes);
    assert!(pack.join("scripts/main.js").is_file());
    assert!(!pack.join("scripts/utils/matematica.js").exists());

    let out = fs::read_to_string(pack.join("scripts/main.js")).expect("ler bundle");
    assert!(
        out.contains("@minecraft/server"),
        "external deve ser mantido"
    );
    assert!(
        out.contains("Licenca MIT Exemplo"),
        "comentario de licenca deve ser mantido"
    );
}

#[test]
fn function_name_minifica_somente_espacos() {
    let esbuild = localizar_esbuild();
    let tmp = DirTemp::novo("fnname");
    let pack = tmp.path().join("pack");
    escrever(
        &pack.join("manifest.json"),
        manifesto_script("scripts/main.js"),
    );
    escrever(
        &pack.join("scripts/main.js"),
        b"import { minhaFuncaoComNomePreservado } from './fn.js';\nconsole.warn(minhaFuncaoComNomePreservado.name);\n",
    );
    escrever(
        &pack.join("scripts/fn.js"),
        b"export function minhaFuncaoComNomePreservado(parametroUm, parametroDois) {\n    return parametroUm + parametroDois;\n}\n",
    );

    let analise = analisar_modulo_script(&pack, "scripts/main.js").expect("analisar");
    assert_eq!(
        analise.decisao,
        DecisaoScripts::Juntar(ModoMinificacaoScript::SoEspacos)
    );

    let mut problemas = Vec::new();
    let res = otimizar_scripts_pasta(
        &pack,
        &EstruturaPacote::McpackUnico,
        &esbuild,
        None,
        30,
        &Limites::default(),
        &mut problemas,
    )
    .expect("otimizar");
    assert_eq!(res.status, StatusEtapa::Aplicada);
    let out = fs::read_to_string(pack.join("scripts/main.js")).expect("ler bundle");
    assert!(
        out.contains("minhaFuncaoComNomePreservado"),
        "nome da funcao deve ser preservado: {out}"
    );
}

#[test]
fn addon_sem_scripts_e_pulado() {
    let esbuild = localizar_esbuild();
    let tmp = DirTemp::novo("sem_scripts");
    let pack = tmp.path().join("pack");
    escrever(
        &pack.join("manifest.json"),
        br#"{"format_version":2,"header":{"name":"Sem JS","uuid":"44444444-4444-4444-8444-444444444444","version":[1,0,0]},"modules":[{"type":"data","uuid":"55555555-5555-4555-8555-555555555555","version":[1,0,0]}]}"#,
    );

    let mut problemas = Vec::new();
    let res = otimizar_scripts_pasta(
        &pack,
        &EstruturaPacote::McpackUnico,
        &esbuild,
        None,
        30,
        &Limites::default(),
        &mut problemas,
    )
    .expect("executar sem scripts");
    assert_eq!(res.status, StatusEtapa::Pulada);
    assert_eq!(res.arquivos_alterados, 0);
}
