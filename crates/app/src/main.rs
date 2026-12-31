//! Binario unico com subcomandos: `bot`, `otimizar <arquivo>` e `executor`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use app::config::Config;
use app::executor::{TrabalhoTemp, executar_isolado, rodar_modo_executor};
use nucleo::relatorio::{ModoExecucao, renderizar_markdown, renderizar_resumo_discord};
use nucleo::{Compatibilidade, OpcoesPerda};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        imprimir_ajuda();
        return ExitCode::SUCCESS;
    }

    let resultado = match args[0].as_str() {
        "bot" => cmd_bot(&args[1..]),
        "otimizar" => cmd_otimizar_ou_analisar(&args[1..], ModoExecucao::Otimizar),
        "analisar" => cmd_otimizar_ou_analisar(&args[1..], ModoExecucao::Analisar),
        "executor" => cmd_executor(&args[1..]),
        outro => Err(format!(
            "subcomando desconhecido '{outro}'. Use --help para ver as opções."
        )),
    };

    match resultado {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("erro: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn imprimir_ajuda() {
    println!(
        "bot-otimizador — otimizador e analisador para addons Minecraft Bedrock

Uso:
  bot-otimizador bot [--config <caminho.toml>]
      Inicia o bot Discord (lê DISCORD_TOKEN da variável de ambiente).

  bot-otimizador otimizar <arquivo.mcaddon|.mcpack> [opções]
      Executa otimização local através do subprocesso isolado `executor`.

  bot-otimizador analisar <arquivo.mcaddon|.mcpack> [opções]
      Executa otimização + análise completa de desempenho (pares alternados, .cpuprofile, .mcstats e jogador simulado).

      Opções comuns:
        --saida <caminho>                  Arquivo de saída
        --relatorio <caminho.md>           Relatório Markdown
        --compatibilidade compativel|1.26.40+
        --config <caminho.toml>
        --maximo                           Compressão máxima sem perda (mais lenta)
        --perda-paleta                     Reduz PNGs para 256 cores (com perda, gera amostra)
        --perda-icone                      Reduz pack_icon.png para 128x128 (com perda, gera amostra)
        --perda-audio                      Converte .ogg para mono q2 via ffmpeg (com perda, gera amostra)
        --perda-tudo                       Ativa --perda-paleta, --perda-icone e --perda-audio
        --amostras <pasta>                 Onde salvar amostras antes/depois (opções com perda)

  bot-otimizador executor --entrada <arq> --saida <arq> --relatorio-json <arq> [opções]
      Subcomando interno usado pelo processo isolado (não recebe DISCORD_TOKEN)."
    );
}

fn resolver_config_path(flag: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(p) = flag {
        return Some(p);
    }
    if let Ok(env_p) = std::env::var("BOT_CONFIG")
        && !env_p.trim().is_empty()
    {
        return Some(PathBuf::from(env_p));
    }
    let padrao = Path::new("config.toml");
    if padrao.is_file() {
        return Some(padrao.to_path_buf());
    }
    None
}

fn parse_compatibilidade(valor: &str) -> Result<Compatibilidade, String> {
    match valor {
        "compativel" | "compatível" => Ok(Compatibilidade::Compativel),
        "1.26.40+" | "min12640" => Ok(Compatibilidade::Min12640),
        outro => Err(format!(
            "valor inválido para --compatibilidade: '{outro}' (use 'compativel' ou '1.26.40+')"
        )),
    }
}

fn cmd_bot(args: &[String]) -> Result<(), String> {
    let mut cfg_flag = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| "faltou o caminho após --config".to_string())?;
                cfg_flag = Some(PathBuf::from(v));
            }
            outro => return Err(format!("opção desconhecida para `bot`: '{outro}'")),
        }
        i += 1;
    }

    let cfg_path = resolver_config_path(cfg_flag);
    let config = Config::carregar(cfg_path.as_deref()).map_err(|e| e.to_string())?;
    let token = std::env::var("DISCORD_TOKEN")
        .map_err(|_| "variável de ambiente DISCORD_TOKEN não definida".to_string())?;
    if token.trim().is_empty() {
        return Err("variável de ambiente DISCORD_TOKEN está vazia".to_string());
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("falha ao iniciar runtime tokio single-thread: {e}"))?;

    rt.block_on(app::bot::iniciar_bot(token, config, cfg_path))
}

fn parse_modo(valor: &str) -> Result<ModoExecucao, String> {
    match valor {
        "otimizar" => Ok(ModoExecucao::Otimizar),
        "analisar" => Ok(ModoExecucao::Analisar),
        outro => Err(format!(
            "valor inválido para --modo: '{outro}' (use 'otimizar' ou 'analisar')"
        )),
    }
}

fn cmd_otimizar_ou_analisar(args: &[String], modo: ModoExecucao) -> Result<(), String> {
    if args.is_empty() {
        return Err(format!(
            "uso: bot-otimizador {} <arquivo> [opções]",
            modo.como_texto()
        ));
    }

    let entrada = PathBuf::from(&args[0]);
    if !entrada.is_file() {
        return Err(format!("arquivo não encontrado: '{}'", entrada.display()));
    }

    let mut saida_opt: Option<PathBuf> = None;
    let mut relatorio_opt: Option<PathBuf> = None;
    let mut amostras_opt: Option<PathBuf> = None;
    let mut cfg_flag: Option<PathBuf> = None;
    let mut compat = Compatibilidade::Compativel;
    let mut opcoes_perda = OpcoesPerda::default();

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--saida" => {
                i += 1;
                saida_opt = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| "faltou caminho após --saida".to_string())?,
                ));
            }
            "--relatorio" => {
                i += 1;
                relatorio_opt =
                    Some(PathBuf::from(args.get(i).ok_or_else(|| {
                        "faltou caminho após --relatorio".to_string()
                    })?));
            }
            "--amostras" => {
                i += 1;
                amostras_opt =
                    Some(PathBuf::from(args.get(i).ok_or_else(|| {
                        "faltou caminho após --amostras".to_string()
                    })?));
            }
            "--compatibilidade" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| "faltou valor após --compatibilidade".to_string())?;
                compat = parse_compatibilidade(v)?;
            }
            "--config" => {
                i += 1;
                cfg_flag = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| "faltou caminho após --config".to_string())?,
                ));
            }
            "--maximo" => opcoes_perda.modo_maximo = true,
            "--perda-paleta" => opcoes_perda.paleta_256 = true,
            "--perda-icone" => opcoes_perda.icone_128 = true,
            "--perda-audio" => opcoes_perda.audio_ogg_mono = true,
            "--perda-tudo" => {
                opcoes_perda.paleta_256 = true;
                opcoes_perda.icone_128 = true;
                opcoes_perda.audio_ogg_mono = true;
            }
            outro => return Err(format!("opção desconhecida para `otimizar`: '{outro}'")),
        }
        i += 1;
    }

    let cfg_path = resolver_config_path(cfg_flag);
    let config = Config::carregar(cfg_path.as_deref()).map_err(|e| e.to_string())?;

    let ext = entrada
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mcaddon");
    let stem = entrada
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("addon");
    let dir_pai = entrada
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let saida_final = saida_opt.unwrap_or_else(|| dir_pai.join(format!("{stem}.otimizado.{ext}")));
    let relatorio_final =
        relatorio_opt.unwrap_or_else(|| dir_pai.join(format!("{stem}.relatorio.md")));

    let entrada_abs = std::fs::canonicalize(&entrada)
        .map_err(|e| format!("falha ao resolver caminho de entrada: {e}"))?;
    let cfg_abs = match cfg_path {
        Some(p) => Some(
            std::fs::canonicalize(&p)
                .map_err(|e| format!("falha ao resolver caminho de configuração: {e}"))?,
        ),
        None => None,
    };

    let trabalho = TrabalhoTemp::criar(&config.caminhos.dir_temporario)?;
    let saida_temp = trabalho.dir.join(format!("saida.{ext}"));
    let amostras_final = if opcoes_perda.tem_alguma_perda() {
        let p = amostras_opt.unwrap_or_else(|| dir_pai.join(format!("{stem}.amostras")));
        std::fs::create_dir_all(&p).map_err(|e| format!("erro ao criar pasta de amostras: {e}"))?;
        Some(std::fs::canonicalize(&p).unwrap_or(p))
    } else {
        None
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("falha ao iniciar runtime tokio single-thread: {e}"))?;

    let mut rel = rt.block_on(executar_isolado(
        &config,
        cfg_abs.as_deref(),
        &trabalho.dir,
        &entrada_abs,
        &saida_temp,
        compat,
        modo,
        opcoes_perda,
        amostras_final.as_deref(),
    ))?;
    rt.block_on(app::ia::enriquecer_relatorio_com_ia_se_ativo(
        &mut rel, &config.ia,
    ));

    if let Some(pai) = saida_final.parent()
        && !pai.as_os_str().is_empty()
    {
        std::fs::create_dir_all(pai).map_err(|e| format!("erro ao criar pasta de saída: {e}"))?;
    }
    std::fs::copy(&saida_temp, &saida_final)
        .map_err(|e| format!("erro ao gravar arquivo de saída: {e}"))?;

    let md = renderizar_markdown(&rel);
    if let Some(pai) = relatorio_final.parent()
        && !pai.as_os_str().is_empty()
    {
        std::fs::create_dir_all(pai)
            .map_err(|e| format!("erro ao criar pasta de relatório: {e}"))?;
    }
    std::fs::write(&relatorio_final, md)
        .map_err(|e| format!("erro ao gravar relatório Markdown: {e}"))?;

    println!("{}", renderizar_resumo_discord(&rel));
    println!("Arquivo gerado: {}", saida_final.display());
    println!("Relatório gerado: {}", relatorio_final.display());
    if let Some(am_dir) = &amostras_final
        && !rel.amostras_perda.is_empty()
    {
        println!("Amostras antes/depois: {}", am_dir.display());
    }
    Ok(())
}

fn cmd_executor(args: &[String]) -> Result<(), String> {
    let mut entrada: Option<PathBuf> = None;
    let mut saida: Option<PathBuf> = None;
    let mut relatorio_json: Option<PathBuf> = None;
    let mut cfg_flag: Option<PathBuf> = None;
    let mut compat = Compatibilidade::Compativel;
    let mut modo = ModoExecucao::Otimizar;
    let mut opcoes_perda = OpcoesPerda::default();
    let mut amostras_dir: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--entrada" => {
                i += 1;
                entrada =
                    Some(PathBuf::from(args.get(i).ok_or_else(|| {
                        "faltou caminho após --entrada".to_string()
                    })?));
            }
            "--saida" => {
                i += 1;
                saida = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| "faltou caminho após --saida".to_string())?,
                ));
            }
            "--relatorio-json" => {
                i += 1;
                relatorio_json =
                    Some(PathBuf::from(args.get(i).ok_or_else(|| {
                        "faltou caminho após --relatorio-json".to_string()
                    })?));
            }
            "--compatibilidade" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| "faltou valor após --compatibilidade".to_string())?;
                compat = parse_compatibilidade(v)?;
            }
            "--modo" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| "faltou valor após --modo".to_string())?;
                modo = parse_modo(v)?;
            }
            "--perda-paleta" => opcoes_perda.paleta_256 = true,
            "--perda-icone" => opcoes_perda.icone_128 = true,
            "--perda-audio" => opcoes_perda.audio_ogg_mono = true,
            "--maximo" => opcoes_perda.modo_maximo = true,
            "--amostras-dir" => {
                i += 1;
                amostras_dir =
                    Some(PathBuf::from(args.get(i).ok_or_else(|| {
                        "faltou caminho após --amostras-dir".to_string()
                    })?));
            }
            "--config" => {
                i += 1;
                cfg_flag = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| "faltou caminho após --config".to_string())?,
                ));
            }
            outro => return Err(format!("opção desconhecida para `executor`: '{outro}'")),
        }
        i += 1;
    }

    let entrada = entrada.ok_or_else(|| "parâmetro --entrada obrigatório".to_string())?;
    let saida = saida.ok_or_else(|| "parâmetro --saida obrigatório".to_string())?;
    let relatorio_json =
        relatorio_json.ok_or_else(|| "parâmetro --relatorio-json obrigatório".to_string())?;
    let config = Config::carregar(cfg_flag.as_deref()).map_err(|e| e.to_string())?;

    rodar_modo_executor(
        &entrada,
        &saida,
        &relatorio_json,
        &config,
        compat,
        modo,
        opcoes_perda,
        amostras_dir.as_deref(),
    )
}
