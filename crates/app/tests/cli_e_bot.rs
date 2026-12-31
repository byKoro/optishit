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

#[test]
fn ia_config_payload_privado_url_e_escape() {
    use app::ia::{montar_payload_resultados, validar_url_ia};
    use nucleo::pacote::EstruturaPacote;
    use nucleo::relatorio::{Relatorio, renderizar_markdown, renderizar_resumo_discord};
    use nucleo::{Compatibilidade, Gravidade, Problema, TipoEvidencia};

    let cfg = Config::parsear_toml(
        "[ia]\nhabilitada = true\nbase_url = \"https://api.exemplo.com/v1\"\nmodelo = \"modelo-x\"\nenviar_nomes_arquivos = false\ntimeout_seg = 12\nmax_tokens = 400\n",
    )
    .expect("parsear secao [ia]");
    assert!(cfg.ia.habilitada);
    assert_eq!(cfg.ia.base_url, "https://api.exemplo.com/v1");
    assert_eq!(cfg.ia.modelo, "modelo-x");
    assert!(!cfg.ia.enviar_nomes_arquivos);
    assert_eq!(cfg.ia.timeout_seg, 12);
    assert_eq!(cfg.ia.max_tokens, 400);

    assert!(validar_url_ia("https://generativelanguage.googleapis.com/v1beta/openai").is_ok());
    assert!(validar_url_ia("https://aiplatform.googleapis.com/v1/publishers/google").is_ok());
    assert!(validar_url_ia("http://127.0.0.1:8080/v1").is_ok());
    assert!(validar_url_ia("http://api.exemplo.com/v1").is_err());
    let (v_uri, eh_vertex) = app::ia::construir_uri_ia(
        "https://aiplatform.googleapis.com/v1/publishers/google",
        "gemini-2.5-flash",
    )
    .expect("vertex uri");
    assert!(eh_vertex);
    assert_eq!(
        v_uri.to_string(),
        "https://aiplatform.googleapis.com/v1/publishers/google/models/gemini-2.5-flash:generateContent"
    );
    let discloud_cfg_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("implantar")
        .join("config.discloud.toml");
    let discloud_cfg = Config::carregar(Some(&discloud_cfg_path)).expect("config.discloud.toml");
    assert!(discloud_cfg.ia.habilitada);
    assert!(discloud_cfg.caminhos.bwrap.as_os_str().is_empty());

    let mut rel = Relatorio {
        nome_entrada: "secreto_addon.mcaddon".to_string(),
        compatibilidade: Compatibilidade::Min12640,
        estrutura: EstruturaPacote::McpackUnico,
        tamanho_entrada_bytes: 1000,
        tamanho_saida_bytes: 700,
        arquivos_antes: 10,
        arquivos_depois: 10,
        etapas: Vec::new(),
        verificacoes_ok: vec!["ok".to_string()],
        devolveu_original: false,
        motivo_original: None,
        problemas: vec![Problema {
            gravidade: Gravidade::Media,
            arquivo: "entities/segredo_interno.json".to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: "erro secreto".to_string(),
            motivo: "m".to_string(),
            sugestao: "s".to_string(),
        }],
        teste_servidor: None,
        desempenho: None,
        opcoes_perda: Default::default(),
        amostras_perda: Vec::new(),
        resumo_ia: Some("Verifique @everyone e <@123>.".to_string()),
        aviso_obrigatorio: AVISO_OBRIGATORIO.to_string(),
    };

    // Modo estrito nao vaza nomes de arquivos nem detalhes crus
    let payload_estrito = montar_payload_resultados(&rel, false).to_string();
    assert!(!payload_estrito.contains("segredo_interno"));
    assert!(!payload_estrito.contains("erro secreto"));
    assert!(!payload_estrito.contains("secreto_addon"));

    // Modo completo inclui nomes sanitizados
    let payload_nomes = montar_payload_resultados(&rel, true).to_string();
    assert!(payload_nomes.contains("segredo_interno.json"));

    let resumo_discord = renderizar_resumo_discord(&rel);
    assert!(resumo_discord.contains(AVISO_OBRIGATORIO));
    assert!(!resumo_discord.contains("@everyone"));
    assert!(resumo_discord.contains("@\u{200B}everyone"));

    rel.resumo_ia = Some("Resumo seguro.".to_string());
    let md = renderizar_markdown(&rel);
    assert!(md.contains("Resumo e próximos passos (gerado por IA)"));
    assert!(md.contains("Resumo seguro."));
    assert!(md.contains(AVISO_OBRIGATORIO));
}

#[test]
fn arquivos_grandes_valida_https_gera_token_e_limpa_expirados() {
    use app::arquivos_grandes::{publicar_arquivo_temporario, varrer_arquivos_grandes_expirados};
    use app::config::ArquivosGrandesConfig;

    let tmp = DirTemp::novo("grandes");
    let origem = tmp.path().join("addon.mcaddon");
    fs::write(&origem, b"PK\x03\x04conteudo").unwrap();
    let pub_dir = tmp.path().join("pub");

    let cfg_http = ArquivosGrandesConfig {
        habilitado: true,
        dir_publico: pub_dir.to_string_lossy().into_owned(),
        url_base: "http://inseguro.local".to_string(),
        validade_horas: 24,
    };
    assert!(publicar_arquivo_temporario(&cfg_http, &origem, "a.mcaddon").is_err());

    let cfg_ok = ArquivosGrandesConfig {
        habilitado: true,
        dir_publico: pub_dir.to_string_lossy().into_owned(),
        url_base: "https://arquivos.exemplo.com/opt".to_string(),
        validade_horas: 24,
    };
    let url = publicar_arquivo_temporario(&cfg_ok, &origem, "meu addon!.mcaddon").unwrap();
    assert!(url.starts_with("https://arquivos.exemplo.com/opt/"));
    assert!(url.ends_with("/meu_addon_.mcaddon"));

    let mut cfg_exp = cfg_ok.clone();
    cfg_exp.validade_horas = 1;
    varrer_arquivos_grandes_expirados(&cfg_exp);
    assert_eq!(fs::read_dir(&pub_dir).unwrap().count(), 1);
}
