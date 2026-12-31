//! Testes de integracao e unidade da Etapa 1 para o crate `app` (CLI, executor, config, fila e bot).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use app::bot::download::validar_url_anexo_discord;
use app::config::Config;
use app::fila::{ContadorFila, LimitadorTaxa};
use nucleo::relatorio::escapar_discord;
use nucleo::{AVISO_OBRIGATORIO, Limites};

static SEQ_TEMP: AtomicU64 = AtomicU64::new(0);

struct DirTemp(PathBuf);

impl DirTemp {
    fn novo(nome: &str) -> Self {
        let id = SEQ_TEMP.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("optishit-test-app-{nome}-{pid}-{id}"));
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

fn localizar_sete_zip() -> String {
    let candidatos = [
        r"C:\Users\Usuario\AppData\Local\Programs\Prime Files\7z.exe",
        r"C:\Program Files\7-Zip\7z.exe",
        "/usr/bin/7zz",
        "/usr/bin/7z",
        "7zz",
        "7z",
    ];
    for c in candidatos {
        if Path::new(c).is_file() {
            return c.to_string();
        }
    }
    panic!("7-Zip (7zz/7z.exe) não encontrado para teste ponta a ponta da CLI");
}

fn escapar_toml_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[test]
fn parser_toml_aceita_config_exemplo_e_rejeita_invalido() {
    let exemplo = include_str!("../../../config.exemplo.toml");
    let cfg = Config::parsear_toml(exemplo).expect("config.exemplo.toml deve ser válido");
    assert_eq!(cfg.limites.max_bytes_descompactados, 314_572_800);
    assert_eq!(cfg.limites.max_arquivos, 20_000);
    assert_eq!(cfg.limites.max_proporcao_zip, 100);
    assert_eq!(cfg.limites.max_profundidade_mcpack, 1);
    assert_eq!(cfg.bot.limite_requisicao_discord_bytes, 25_165_824);

    // Aceita BOM UTF-8 (comum ao editar config.toml no PowerShell/Windows)
    let com_bom = format!("\u{FEFF}{exemplo}");
    assert!(Config::parsear_toml(&com_bom).is_ok());

    assert!(Config::parsear_toml("[secao_inexistente]\nx = 1\n").is_err());
    assert!(Config::parsear_toml("[limites]\nmax_arquivos = \"texto\"\n").is_err());
    assert!(Config::parsear_toml("[limites]\nsem_igual\n").is_err());
}

#[test]
fn fila_e_limitador_de_taxa() {
    let mut fila = ContadorFila::default();
    assert_eq!(fila.enfileirar(), 1);
    assert_eq!(fila.enfileirar(), 2);
    assert_eq!(fila.enfileirar(), 3);
    assert_eq!(fila.tamanho(), 3);
    fila.concluir();
    assert_eq!(fila.tamanho(), 2);

    let mut lim = LimitadorTaxa::new(2, 3);
    let t0 = Instant::now();
    assert!(lim.tentar_registrar(10, Some(99), t0).is_ok());
    assert!(lim.tentar_registrar(10, Some(99), t0).is_ok());
    // 3o pedido do mesmo usuario falha
    assert!(lim.tentar_registrar(10, Some(99), t0).is_err());
    // outro usuario ainda cabe no limite do servidor (3/h)
    assert!(lim.tentar_registrar(11, Some(99), t0).is_ok());
    // 4o pedido do mesmo servidor falha
    assert!(lim.tentar_registrar(12, Some(99), t0).is_err());
    // Apos 1 hora, janela limpa e aceita de novo
    let t1 = t0 + Duration::from_secs(3601);
    assert!(lim.tentar_registrar(10, Some(99), t1).is_ok());
}

#[test]
fn escape_discord_neutraliza_mencoes_e_markdown() {
    let hostil = "@everyone <@123> **negrito** `codigo` _italico_\nnova_linha";
    let seguro = escapar_discord(hostil);
    assert!(!seguro.contains("@everyone"));
    assert!(!seguro.contains("<@123>"));
    assert!(seguro.contains("@\u{200B}everyone"));
    assert!(seguro.contains("<\u{200B}@\u{200B}123\\>"));
    assert!(!seguro.contains('\n'));
    assert!(seguro.contains("\\*\\*negrito\\*\\*"));
}

#[test]
fn allowlist_url_cdn_discord_bloqueia_ssrf() {
    assert!(
        validar_url_anexo_discord("https://cdn.discordapp.com/attachments/1/2/addon.mcaddon")
            .is_ok()
    );
    assert!(
        validar_url_anexo_discord("https://media.discordapp.net/attachments/1/2/addon.mcpack")
            .is_ok()
    );

    assert!(
        validar_url_anexo_discord("http://cdn.discordapp.com/attachments/1/2/addon.mcaddon")
            .is_err()
    );
    assert!(validar_url_anexo_discord("https://127.0.0.1/secret").is_err());
    assert!(validar_url_anexo_discord("https://169.254.169.254/latest/meta-data/").is_err());
    assert!(validar_url_anexo_discord("https://exemplo.com/evil.mcaddon").is_err());
}

#[test]
fn cli_otimizar_ponta_a_ponta_via_executor_e_limpeza_temp() {
    let tmp = DirTemp::novo("cli-e2e");
    let dir_temp_jobs = tmp.path().join("jobs");
    fs::create_dir_all(&dir_temp_jobs).expect("criar dir jobs");

    let sete_zip = localizar_sete_zip();
    let cfg_path = tmp.path().join("config.toml");
    let cfg_toml = format!(
        "[caminhos]\nsete_zip = \"{}\"\ndir_temporario = \"{}\"\n",
        escapar_toml_str(&sete_zip),
        escapar_toml_str(&dir_temp_jobs.display().to_string()),
    );
    fs::write(&cfg_path, cfg_toml).expect("gravar config.toml");

    let entrada = tmp.path().join("meu_addon.mcaddon");
    let saida = tmp.path().join("meu_addon_otim.mcaddon");
    let relatorio_md = tmp.path().join("relatorio.md");

    // Cria um .mcaddon pequeno (via 7-Zip -mx=0 para garantir reducao mensuravel)
    // com comentarios JSON e 0.0, respeitando que o crate `app` nao depende de `zip`.
    let staging = tmp.path().join("staging");
    fs::create_dir_all(staging.join("bp/entities")).expect("criar staging");
    fs::write(
        staging.join("bp/manifest.json"),
        br#"{
  "format_version": 2,
  "header": {
    "name": "CLI Teste",
    "uuid": "55555555-5555-4555-8555-555555555555",
    "version": [1, 0, 0]
  },
  "modules": [
    { "type": "data", "uuid": "66666666-6666-4666-8666-666666666666", "version": [1, 0, 0] }
  ]
}"#,
    )
    .expect("write manifest");
    fs::write(
        staging.join("bp/entities/mob.json"),
        b"{\n  // comentario que deve sair\n  \"peso\": 0.0,\n  \"pad\": \"                                        \"\n}\n",
    )
    .expect("write mob");

    let pack_status = Command::new(&sete_zip)
        .current_dir(&staging)
        .args([
            "a",
            "-tzip",
            "-mx=0",
            "--",
            &entrada.display().to_string(),
            ".",
        ])
        .output()
        .expect("empacotar addon de teste com 7-Zip");
    assert!(
        pack_status.status.success(),
        "7-Zip falhou ao criar fixture: {}",
        String::from_utf8_lossy(&pack_status.stderr)
    );

    let bin = env!("CARGO_BIN_EXE_bot-otimizador");
    let output = Command::new(bin)
        .env("DISCORD_TOKEN", "segredo-teste-nao-pode-vazar")
        .args([
            "otimizar",
            &entrada.display().to_string(),
            "--saida",
            &saida.display().to_string(),
            "--relatorio",
            &relatorio_md.display().to_string(),
            "--compatibilidade",
            "compativel",
            "--config",
            &cfg_path.display().to_string(),
        ])
        .output()
        .expect("executar bot-otimizador otimizar");

    assert!(
        output.status.success(),
        "CLI falhou: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(saida.is_file(), "arquivo de saída deve existir");
    assert!(relatorio_md.is_file(), "relatório .md deve existir");

    let tam_in = fs::metadata(&entrada).expect("meta in").len();
    let tam_out = fs::metadata(&saida).expect("meta out").len();
    assert!(
        tam_out < tam_in,
        "saída ({tam_out}) deve ser menor que entrada ({tam_in})"
    );

    let md = fs::read_to_string(&relatorio_md).expect("ler relatorio.md");
    assert!(md.contains(AVISO_OBRIGATORIO));
    assert!(!md.contains("segredo-teste-nao-pode-vazar"));

    let dir_verif = tmp.path().join("verif");
    nucleo::pacote::extrair_pacote(&saida, &dir_verif, &Limites::default())
        .expect("reabrir saida otimizada");
    let mob_json =
        fs::read_to_string(dir_verif.join("bp/entities/mob.json")).expect("ler mob.json");
    assert!(mob_json.contains("\"peso\":0.0"));

    // Nenhuma pasta temporaria job-* pode sobrar apos o fim
    let sobras: Vec<_> = fs::read_dir(&dir_temp_jobs)
        .expect("ler dir jobs")
        .flatten()
        .collect();
    assert!(sobras.is_empty(), "sobraram temporários: {sobras:?}");
}
