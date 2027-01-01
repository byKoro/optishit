//! Bot Discord em `twilight-gateway` + `twilight-http` 0.18.0.
//!
//! - Sem cache e com `Intents::empty()` (apenas comandos slash).
//! - Fila sequencial: um addon por vez, com resposta imediata (< 3 s) e posicao na fila.
//! - Download imediato em streaming via `hyper`/`hyper-rustls` com lista branca de hosts.
//! - Escape seguro de nomes/logs e `AllowedMentions::default()` em todas as mensagens.

pub mod download;
pub mod progresso_gif;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nucleo::relatorio::{
    ModoExecucao, escapar_discord, formatar_bytes, renderizar_markdown, renderizar_resumo_discord,
};
use nucleo::{Compatibilidade, OpcoesPerda};
use tokio::sync::mpsc;
use twilight_gateway::{Event, EventTypeFlags, Intents, Shard, ShardId, StreamExt as _};
use twilight_http::Client as HttpClient;
use twilight_model::application::interaction::application_command::CommandOptionValue;
use twilight_model::application::interaction::modal::ModalInteractionComponent;
use twilight_model::application::interaction::{Interaction, InteractionData};
use twilight_model::channel::Attachment as DiscordAttachment;
use twilight_model::channel::message::component::{
    Component, FileUpload, Label, SelectMenu, SelectMenuOption, SelectMenuType,
};
use twilight_model::channel::message::embed::{Embed, EmbedImage};
use twilight_model::channel::message::{AllowedMentions, MessageFlags};
use twilight_model::http::attachment::Attachment;
use twilight_model::http::interaction::{
    InteractionResponse, InteractionResponseData, InteractionResponseType,
};
use twilight_model::id::Id;
use twilight_model::id::marker::{
    ApplicationMarker, AttachmentMarker, ChannelMarker, GuildMarker, UserMarker,
};

use crate::config::Config;
use crate::executor::{
    EstagioProgresso, TrabalhoTemp, executar_isolado_com_progresso, varrer_temporarios_orfaos,
};
use crate::fila::{ContadorFila, LimitadorTaxa};

const LIMITE_TOKEN_INTERACAO: Duration = Duration::from_secs(14 * 60);
const INTERVALO_VARREDURA_ORFAOS: Duration = Duration::from_secs(15 * 60);
const IDADE_MAX_ORFAOS: Duration = Duration::from_secs(60 * 60);
const INTERVALO_MIN_PROGRESSO: Duration = Duration::from_millis(1200);
const MAX_CONTEUDO_DISCORD: usize = 1950;

struct TrabalhoFila {
    trabalho: TrabalhoTemp,
    arquivo_entrada: PathBuf,
    nome_entrada: String,
    compatibilidade: Compatibilidade,
    modo: ModoExecucao,
    modo_rotulo: &'static str,
    opcoes_perda: OpcoesPerda,
    recebido_em: Instant,
    interaction_token: String,
    application_id: Id<ApplicationMarker>,
    user_id: Option<Id<UserMarker>>,
    guild_id: Option<Id<GuildMarker>>,
    channel_id: Option<Id<ChannelMarker>>,
    attachment_size_limit: u64,
}

pub async fn iniciar_bot(
    token: String,
    config: Config,
    config_path: Option<PathBuf>,
) -> Result<(), String> {
    // twilight-http / twilight-gateway 0.18 nao ativam um CryptoProvider automaticamente.
    // Mantemos `ring` (ja no Cargo.lock) para evitar dependencias de build como cmake/NASM.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let config = Arc::new(config);
    let config_path = Arc::new(config_path);

    let http = Arc::new(
        HttpClient::builder()
            .token(token.clone())
            .default_allowed_mentions(AllowedMentions::default())
            .build(),
    );

    let limitador = Arc::new(Mutex::new(LimitadorTaxa::new(
        config.bot.max_trabalhos_usuario_hora,
        config.bot.max_trabalhos_servidor_hora,
    )));
    let contador_fila = Arc::new(Mutex::new(ContadorFila::default()));

    // Varredura inicial de temporarios orfaos
    varrer_temporarios_orfaos(&config.caminhos.dir_temporario, IDADE_MAX_ORFAOS);

    // Canal FIFO para processar estritamente um addon por vez
    let (tx_fila, mut rx_fila) = mpsc::channel::<TrabalhoFila>(32);

    // Tarefa unica do trabalhador
    let http_worker = Arc::clone(&http);
    let cfg_worker = Arc::clone(&config);
    let cfg_path_worker = Arc::clone(&config_path);
    let contador_worker = Arc::clone(&contador_fila);
    tokio::spawn(async move {
        while let Some(job) = rx_fila.recv().await {
            processar_trabalho_fila(&http_worker, &cfg_worker, cfg_path_worker.as_deref(), job)
                .await;
            if let Ok(mut c) = contador_worker.lock() {
                c.concluir();
            }
        }
    });

    // Tarefa periodica de limpeza de temporarios orfaos, links expirados e janelas de rate limit
    let dir_temp_limpeza = config.caminhos.dir_temporario.clone();
    let cfg_grandes_limpeza = config.arquivos_grandes.clone();
    let limitador_limpeza = Arc::clone(&limitador);
    tokio::spawn(async move {
        let mut intervalo = tokio::time::interval(INTERVALO_VARREDURA_ORFAOS);
        intervalo.tick().await;
        loop {
            intervalo.tick().await;
            varrer_temporarios_orfaos(&dir_temp_limpeza, IDADE_MAX_ORFAOS);
            crate::arquivos_grandes::varrer_arquivos_grandes_expirados(&cfg_grandes_limpeza);
            if let Ok(mut lim) = limitador_limpeza.lock() {
                lim.limpar_expirados(Instant::now());
            }
        }
    });

    // Sem intents extras e sem cache
    let mut shard = Shard::new(ShardId::ONE, token, Intents::empty());
    let mut comando_registrado = false;
    let flags = EventTypeFlags::READY | EventTypeFlags::INTERACTION_CREATE;

    eprintln!("Bot iniciado (single-thread, Intents::empty(), sem cache).");

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                eprintln!("Sinal de encerramento recebido. Parando bot...");
                break;
            }
            item = shard.next_event(flags) => {
                let Some(item) = item else {
                    break;
                };
                let event = match item {
                    Ok(ev) => ev,
                    Err(err) => {
                        eprintln!("aviso no gateway: {err}");
                        continue;
                    }
                };

                match event {
                    Event::Ready(ready) => {
                        eprintln!(
                            "Conectado como {} (app_id={}).",
                            ready.user.name, ready.application.id
                        );
                        if !comando_registrado {
                            if let Err(e) = registrar_comandos(
                                &http,
                                ready.application.id,
                                config.bot.guild_id,
                            )
                            .await
                            {
                                eprintln!("erro ao registrar comandos: {e}");
                            } else {
                                comando_registrado = true;
                                eprintln!(
                                    "Comandos /otimizar e /analisar registrados (modal nativo, sem opções no slash)."
                                );
                            }
                        }
                    }
                    Event::InteractionCreate(interacao) => {
                        let http_i = Arc::clone(&http);
                        let cfg_i = Arc::clone(&config);
                        let tx_i = tx_fila.clone();
                        let lim_i = Arc::clone(&limitador);
                        let cont_i = Arc::clone(&contador_fila);
                        tokio::spawn(async move {
                            tratar_interacao(http_i, cfg_i, tx_i, lim_i, cont_i, interacao.0).await;
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    Ok(())
}

async fn registrar_comandos(
    http: &HttpClient,
    app_id: Id<ApplicationMarker>,
    guild_id: u64,
) -> Result<(), String> {
    let client = http.interaction(app_id);
    for (nome, descricao) in [
        (
            "otimizar",
            "Abre o formulário para otimizar seu addon Bedrock (use apenas addons seus ou com permissão).",
        ),
        (
            "analisar",
            "Abre o formulário para otimizar e analisar desempenho (use apenas addons seus ou com permissão).",
        ),
    ] {
        if guild_id > 0 {
            client
                .create_guild_command(Id::<GuildMarker>::new(guild_id))
                .chat_input(nome, descricao)
                .command_options(&[])
                .await
                .map_err(|e| e.to_string())?;
        } else {
            client
                .create_global_command()
                .chat_input(nome, descricao)
                .command_options(&[])
                .await
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn construir_modal_otimizacao(modo: ModoExecucao) -> InteractionResponse {
    let (custom_id, titulo) = match modo {
        ModoExecucao::Otimizar => ("modal_otimizar", "Otimizar Addon Bedrock"),
        ModoExecucao::Analisar => ("modal_analisar", "Analisar Desempenho do Addon"),
    };

    let campo_arquivo = Component::Label(Label {
        id: None,
        label: "Arquivo do addon".to_string(),
        description: Some(
            "Envie seu .mcaddon ou .mcpack (somente addons seus ou com permissão).".to_string(),
        ),
        component: Box::new(Component::FileUpload(FileUpload {
            custom_id: "arquivo".to_string(),
            id: None,
            max_values: Some(1),
            min_values: Some(1),
            required: Some(true),
            // Sem filtro de extensao para nao bloquear .mcaddon/.mcpack no seletor mobile
            file_types: None,
        })),
    });

    let campo_modo = Component::Label(Label {
        id: None,
        label: "Nível de otimização".to_string(),
        description: Some("Escolha entre Básico, Médio (recomendado) ou Máximo.".to_string()),
        component: Box::new(Component::SelectMenu(SelectMenu {
            channel_types: None,
            custom_id: "modo".to_string(),
            default_values: None,
            disabled: false,
            id: None,
            kind: SelectMenuType::Text,
            max_values: Some(1),
            min_values: Some(1),
            options: Some(vec![
                SelectMenuOption {
                    default: false,
                    description: Some("Compatível, sem perda (JSON, PNG e scripts)".to_string()),
                    emoji: None,
                    label: "Básico".to_string(),
                    value: "basico".to_string(),
                },
                SelectMenuOption {
                    default: true,
                    description: Some("1.26.40+, .brarchive + achatamento, sem perda".to_string()),
                    emoji: None,
                    label: "Médio (Recomendado)".to_string(),
                    value: "medio".to_string(),
                },
                SelectMenuOption {
                    default: false,
                    description: Some("1.26.40+, reduz mídia (com perda + amostras)".to_string()),
                    emoji: None,
                    label: "Máximo".to_string(),
                    value: "maximo".to_string(),
                },
            ]),
            placeholder: Some("Escolha o nível de otimização".to_string()),
            required: Some(true),
        })),
    });

    InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            components: Some(vec![campo_arquivo, campo_modo]),
            custom_id: Some(custom_id.to_string()),
            title: Some(titulo.to_string()),
            ..Default::default()
        }),
    }
}

async fn responder_texto_imediato(
    http: &HttpClient,
    interaction: &Interaction,
    texto: String,
    efemera: bool,
) {
    let flags = if efemera {
        Some(twilight_model::channel::message::MessageFlags::EPHEMERAL)
    } else {
        None
    };
    let resp = InteractionResponse {
        kind: InteractionResponseType::ChannelMessageWithSource,
        data: Some(InteractionResponseData {
            allowed_mentions: Some(AllowedMentions::default()),
            content: Some(truncar_texto(&texto, MAX_CONTEUDO_DISCORD)),
            flags,
            ..Default::default()
        }),
    };
    let _ = http
        .interaction(interaction.application_id)
        .create_response(interaction.id, &interaction.token, &resp)
        .await;
}

async fn tratar_interacao(
    http: Arc<HttpClient>,
    config: Arc<Config>,
    tx_fila: mpsc::Sender<TrabalhoFila>,
    limitador: Arc<Mutex<LimitadorTaxa>>,
    contador_fila: Arc<Mutex<ContadorFila>>,
    interaction: Interaction,
) {
    let recebido_em = Instant::now();
    match interaction.data.clone() {
        Some(InteractionData::ApplicationCommand(cmd)) => {
            let modo = match cmd.name.as_str() {
                "otimizar" => ModoExecucao::Otimizar,
                "analisar" => ModoExecucao::Analisar,
                _ => return,
            };

            let mut arquivo_id = None;
            let mut compat = Compatibilidade::Min12640;
            let mut modo_rotulo: &'static str = "Médio (1.26.40+, sem perda)";
            let mut opcoes_perda = OpcoesPerda::default();

            for opt in &cmd.options {
                match (opt.name.as_str(), &opt.value) {
                    ("arquivo", CommandOptionValue::Attachment(id)) => arquivo_id = Some(*id),
                    ("modo", CommandOptionValue::String(s)) => {
                        (compat, opcoes_perda, modo_rotulo) = resolver_modo_otimizacao(s);
                    }
                    // Fallback para clientes Discord com definicao antiga em cache
                    ("compatibilidade", CommandOptionValue::String(s)) => {
                        if s == "1.26.40+" {
                            compat = Compatibilidade::Min12640;
                            modo_rotulo = "Médio (1.26.40+, sem perda)";
                        } else {
                            compat = Compatibilidade::Compativel;
                            modo_rotulo = "Básico (sem perda)";
                        }
                    }
                    ("maximo", CommandOptionValue::Boolean(b)) => opcoes_perda.modo_maximo = *b,
                    ("perda_paleta", CommandOptionValue::Boolean(b)) => {
                        opcoes_perda.paleta_256 = *b;
                    }
                    ("perda_icone", CommandOptionValue::Boolean(b)) => opcoes_perda.icone_128 = *b,
                    ("perda_audio", CommandOptionValue::Boolean(b)) => {
                        opcoes_perda.audio_ogg_mono = *b;
                    }
                    _ => {}
                }
            }

            // Caminho normal: comando slash sem opcoes abre o Modal nativo
            let Some(anexo_id) = arquivo_id else {
                let modal = construir_modal_otimizacao(modo);
                if let Err(e) = http
                    .interaction(interaction.application_id)
                    .create_response(interaction.id, &interaction.token, &modal)
                    .await
                {
                    eprintln!("erro ao abrir modal: {e}");
                }
                return;
            };

            let Some(anexo) = cmd
                .resolved
                .as_ref()
                .and_then(|r| r.attachments.get(&anexo_id))
            else {
                responder_texto_imediato(
                    &http,
                    &interaction,
                    "Não foi possível localizar o anexo enviado.".to_string(),
                    true,
                )
                .await;
                return;
            };

            enfileirar_anexo_interacao(
                http,
                config,
                tx_fila,
                limitador,
                contador_fila,
                interaction,
                recebido_em,
                modo,
                compat,
                opcoes_perda,
                modo_rotulo,
                anexo,
            )
            .await;
        }
        Some(InteractionData::ModalSubmit(modal)) => {
            let modo = match modal.custom_id.as_str() {
                "modal_otimizar" => ModoExecucao::Otimizar,
                "modal_analisar" => ModoExecucao::Analisar,
                _ => return,
            };

            let mut arquivo_id: Option<Id<AttachmentMarker>> = None;
            let mut modo_val: Option<String> = None;

            for comp in &modal.components {
                let inner = match comp {
                    ModalInteractionComponent::Label(lbl) => lbl.component.as_ref(),
                    outro => outro,
                };
                match inner {
                    ModalInteractionComponent::FileUpload(fu) if fu.custom_id == "arquivo" => {
                        arquivo_id = fu.values.first().copied();
                    }
                    ModalInteractionComponent::StringSelect(ss) if ss.custom_id == "modo" => {
                        modo_val = ss.values.first().cloned();
                    }
                    _ => {}
                }
            }

            let Some(att_id) = arquivo_id else {
                responder_texto_imediato(
                    &http,
                    &interaction,
                    "Anexe um arquivo `.mcaddon` ou `.mcpack` no formulário.".to_string(),
                    true,
                )
                .await;
                return;
            };

            let Some(anexo) = modal
                .resolved
                .as_ref()
                .and_then(|r| r.attachments.get(&att_id))
            else {
                responder_texto_imediato(
                    &http,
                    &interaction,
                    "Não foi possível localizar o arquivo enviado no formulário.".to_string(),
                    true,
                )
                .await;
                return;
            };

            let (compat, opcoes_perda, modo_rotulo) =
                resolver_modo_otimizacao(modo_val.as_deref().unwrap_or("medio"));

            enfileirar_anexo_interacao(
                http,
                config,
                tx_fila,
                limitador,
                contador_fila,
                interaction,
                recebido_em,
                modo,
                compat,
                opcoes_perda,
                modo_rotulo,
                anexo,
            )
            .await;
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
async fn enfileirar_anexo_interacao(
    http: Arc<HttpClient>,
    config: Arc<Config>,
    tx_fila: mpsc::Sender<TrabalhoFila>,
    limitador: Arc<Mutex<LimitadorTaxa>>,
    contador_fila: Arc<Mutex<ContadorFila>>,
    interaction: Interaction,
    recebido_em: Instant,
    modo: ModoExecucao,
    compat: Compatibilidade,
    opcoes_perda: OpcoesPerda,
    modo_rotulo: &'static str,
    anexo: &DiscordAttachment,
) {
    let limite_efetivo = interaction
        .attachment_size_limit
        .min(config.limites.max_upload_bytes);
    if anexo.size > limite_efetivo {
        responder_texto_imediato(
            &http,
            &interaction,
            format!(
                "Arquivo grande demais ({} > limite de {}).",
                formatar_bytes(anexo.size),
                formatar_bytes(limite_efetivo)
            ),
            true,
        )
        .await;
        return;
    }

    // Valida URL antes mesmo de enfileirar ou responder positivamente
    if let Err(e) = download::validar_url_anexo_discord(&anexo.url) {
        responder_texto_imediato(&http, &interaction, format!("Anexo recusado: {e}"), true).await;
        return;
    }

    let usuario_opt = interaction
        .member
        .as_ref()
        .and_then(|m| m.user.as_ref())
        .or(interaction.user.as_ref())
        .map(|u| u.id);
    let user_id = usuario_opt.map(|id| id.get()).unwrap_or(0);
    let guild_id = interaction.guild_id.map(|g| g.get());

    let erro_limite = limitador.lock().ok().and_then(|mut lim| {
        lim.tentar_registrar(user_id, guild_id, Instant::now())
            .err()
    });
    if let Some(msg) = erro_limite {
        responder_texto_imediato(&http, &interaction, msg, true).await;
        return;
    }

    let posicao = match contador_fila.lock() {
        Ok(mut c) => c.enfileirar(),
        Err(_) => 1,
    };

    let nome_seguro = escapar_discord(&anexo.filename);
    // Resposta imediata efemera (< 3 s) sem upload pesado, seguida pelo GIF animado em embed
    responder_texto_imediato(
        &http,
        &interaction,
        format!(
            "⏳ Recebido `{nome_seguro}` ({}) — Posição na fila: **#{posicao}** ({modo_rotulo}).",
            formatar_bytes(anexo.size)
        ),
        true,
    )
    .await;
    atualizar_progresso_interacao(
        &http,
        interaction.application_id,
        &interaction.token,
        recebido_em,
        &nome_seguro,
        modo_rotulo,
        0,
        &format!("Posição na fila: #{posicao} — aguardando início..."),
    )
    .await;

    let trabalho = match TrabalhoTemp::criar(&config.caminhos.dir_temporario) {
        Ok(t) => t,
        Err(e) => {
            if let Ok(mut c) = contador_fila.lock() {
                c.concluir();
            }
            enviar_erro_final(&http, &interaction, recebido_em, &e).await;
            return;
        }
    };

    let ext = if anexo.filename.to_ascii_lowercase().ends_with(".mcpack") {
        "mcpack"
    } else {
        "mcaddon"
    };
    let arquivo_entrada = trabalho.dir.join(format!("entrada.{ext}"));

    // Baixa o anexo logo ao receber (links do Discord expiram)
    if let Err(e) =
        download::baixar_anexo_para_disco(&anexo.url, &arquivo_entrada, limite_efetivo).await
    {
        if let Ok(mut c) = contador_fila.lock() {
            c.concluir();
        }
        enviar_erro_final(&http, &interaction, recebido_em, &e).await;
        return;
    }

    let job = TrabalhoFila {
        trabalho,
        arquivo_entrada,
        nome_entrada: anexo.filename.clone(),
        compatibilidade: compat,
        modo,
        modo_rotulo,
        opcoes_perda,
        recebido_em,
        interaction_token: interaction.token,
        application_id: interaction.application_id,
        user_id: usuario_opt,
        guild_id: interaction.guild_id,
        channel_id: interaction.channel.as_ref().map(|c| c.id),
        attachment_size_limit: interaction.attachment_size_limit,
    };

    if tx_fila.send(job).await.is_err()
        && let Ok(mut c) = contador_fila.lock()
    {
        c.concluir();
    }
}

async fn processar_trabalho_fila(
    http: &Arc<HttpClient>,
    config: &Config,
    config_path: Option<&std::path::Path>,
    job: TrabalhoFila,
) {
    let ext = job
        .arquivo_entrada
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mcaddon");
    let arquivo_saida = job.trabalho.dir.join(format!("saida.{ext}"));

    let amostras_dir = if job.opcoes_perda.tem_alguma_perda() {
        let p = job.trabalho.dir.join("amostras");
        let _ = std::fs::create_dir_all(&p);
        Some(p)
    } else {
        None
    };

    let nome_seguro = escapar_discord(&job.nome_entrada);
    let modo_rotulo = job.modo_rotulo;
    atualizar_progresso_interacao(
        http,
        job.application_id,
        &job.interaction_token,
        job.recebido_em,
        &nome_seguro,
        modo_rotulo,
        5,
        "Iniciando otimização isolada...",
    )
    .await;

    let (tx_prog, mut rx_prog) = mpsc::unbounded_channel::<EstagioProgresso>();
    let http_prog = Arc::clone(http);
    let app_id_prog = job.application_id;
    let token_prog = job.interaction_token.clone();
    let recebido_prog = job.recebido_em;
    let nome_prog = nome_seguro.clone();
    let tarefa_progresso = tokio::spawn(async move {
        let mut ultimo_envio: Option<Instant> = None;
        let mut ultimo_estagio: Option<EstagioProgresso> = None;
        let mut pendente: Option<EstagioProgresso> = None;

        while let Some(est) = rx_prog.recv().await {
            if ultimo_estagio == Some(est) {
                continue;
            }
            let pode_enviar = ultimo_envio
                .map(|t| t.elapsed() >= INTERVALO_MIN_PROGRESSO)
                .unwrap_or(true);
            if pode_enviar {
                atualizar_progresso_interacao(
                    &http_prog,
                    app_id_prog,
                    &token_prog,
                    recebido_prog,
                    &nome_prog,
                    modo_rotulo,
                    est.percentual(),
                    est.descricao(),
                )
                .await;
                ultimo_envio = Some(Instant::now());
                ultimo_estagio = Some(est);
                pendente = None;
            } else {
                pendente = Some(est);
            }
        }

        if let Some(est) = pendente {
            atualizar_progresso_interacao(
                &http_prog,
                app_id_prog,
                &token_prog,
                recebido_prog,
                &nome_prog,
                modo_rotulo,
                est.percentual(),
                est.descricao(),
            )
            .await;
        }
    });

    let res = executar_isolado_com_progresso(
        config,
        config_path,
        &job.trabalho.dir,
        &job.arquivo_entrada,
        &arquivo_saida,
        job.compatibilidade,
        job.modo,
        job.opcoes_perda,
        amostras_dir.as_deref(),
        Some(tx_prog),
    )
    .await;
    let _ = tarefa_progresso.await;

    match res {
        Ok(mut rel) => {
            rel.nome_entrada = job.nome_entrada.clone();
            atualizar_progresso_interacao(
                http,
                job.application_id,
                &job.interaction_token,
                job.recebido_em,
                &nome_seguro,
                modo_rotulo,
                98,
                "Gerando relatório e enviando no seu privado...",
            )
            .await;
            crate::ia::enriquecer_relatorio_com_ia_se_ativo(&mut rel, &config.ia).await;
            let resumo = truncar_texto(&renderizar_resumo_discord(&rel), MAX_CONTEUDO_DISCORD);
            let md = renderizar_markdown(&rel).into_bytes();
            let nome_base = sanitizar_nome_saida(&job.nome_entrada, ext);
            let nome_md = format!("{nome_base}.relatorio.md");
            let nome_addon = format!("{nome_base}.otimizado.{ext}");

            // Abre DM do usuario uma unica vez para envio privado (addon nunca vai para chat publico)
            let dm_channel_id = abrir_canal_dm(http, job.user_id).await;
            let mut enviou_por_dm = false;
            let mut falhou_tudo = false;

            let addon_bytes_opt = match tokio::fs::read(&arquivo_saida).await {
                Ok(b) if (b.len() as u64) <= job.attachment_size_limit => Some(b),
                Ok(b) => {
                    let extra_link = if config.arquivos_grandes.habilitado {
                        match crate::arquivos_grandes::publicar_arquivo_temporario(
                            &config.arquivos_grandes,
                            &arquivo_saida,
                            &nome_addon,
                        ) {
                            Ok(url) => format!(
                                "\n\nLink temporário (válido por {} h): {url}",
                                config.arquivos_grandes.validade_horas.max(1)
                            ),
                            Err(e) => format!(
                                "\n\n> Não foi possível publicar link temporário: {}",
                                escapar_discord(&e)
                            ),
                        }
                    } else {
                        String::new()
                    };
                    let aviso = format!(
                        "{resumo}\n\n> O arquivo otimizado ({}) excede o limite de anexo do Discord ({}) e não pôde ser anexado.{extra_link}",
                        formatar_bytes(b.len() as u64),
                        formatar_bytes(job.attachment_size_limit)
                    );
                    match enviar_privado(
                        http,
                        &job,
                        dm_channel_id,
                        &truncar_texto(&aviso, MAX_CONTEUDO_DISCORD),
                        vec![Attachment::from_bytes(nome_md, md, 1)],
                    )
                    .await
                    {
                        ResultadoEnvioPrivado::Dm => enviou_por_dm = true,
                        ResultadoEnvioPrivado::Efemero => {}
                        ResultadoEnvioPrivado::Falhou => falhou_tudo = true,
                    }
                    if let Some(am_dir) = &amostras_dir {
                        enviar_amostras_perda(http, &job, dm_channel_id, config, am_dir, &rel)
                            .await;
                    }
                    notificar_pos_envio(http, &job, &nome_seguro, enviou_por_dm, falhou_tudo).await;
                    return;
                }
                Err(_) => None,
            };

            let Some(addon_bytes) = addon_bytes_opt else {
                match enviar_privado(
                    http,
                    &job,
                    dm_channel_id,
                    &resumo,
                    vec![Attachment::from_bytes(nome_md, md, 1)],
                )
                .await
                {
                    ResultadoEnvioPrivado::Dm => enviou_por_dm = true,
                    ResultadoEnvioPrivado::Efemero => {}
                    ResultadoEnvioPrivado::Falhou => falhou_tudo = true,
                }
                notificar_pos_envio(http, &job, &nome_seguro, enviou_por_dm, falhou_tudo).await;
                return;
            };

            let soma_anexos = addon_bytes.len() as u64 + md.len() as u64;
            if soma_anexos + 16_384 <= config.bot.limite_requisicao_discord_bytes {
                match enviar_privado(
                    http,
                    &job,
                    dm_channel_id,
                    &resumo,
                    vec![
                        Attachment::from_bytes(nome_addon, addon_bytes, 1),
                        Attachment::from_bytes(nome_md, md, 2),
                    ],
                )
                .await
                {
                    ResultadoEnvioPrivado::Dm => enviou_por_dm = true,
                    ResultadoEnvioPrivado::Efemero => {}
                    ResultadoEnvioPrivado::Falhou => falhou_tudo = true,
                }
            } else {
                // Respeita limite de 25 MiB por requisicao enviando separado
                match enviar_privado(
                    http,
                    &job,
                    dm_channel_id,
                    &resumo,
                    vec![Attachment::from_bytes(nome_md, md, 1)],
                )
                .await
                {
                    ResultadoEnvioPrivado::Dm => enviou_por_dm = true,
                    ResultadoEnvioPrivado::Efemero => {}
                    ResultadoEnvioPrivado::Falhou => falhou_tudo = true,
                }
                match enviar_privado(
                    http,
                    &job,
                    dm_channel_id,
                    "Arquivo otimizado enviado em mensagem separada para respeitar o limite de 25 MiB do Discord.",
                    vec![Attachment::from_bytes(nome_addon, addon_bytes, 1)],
                )
                .await
                {
                    ResultadoEnvioPrivado::Dm => enviou_por_dm = true,
                    ResultadoEnvioPrivado::Efemero => {}
                    ResultadoEnvioPrivado::Falhou => falhou_tudo = true,
                }
            }
            if let Some(am_dir) = &amostras_dir {
                enviar_amostras_perda(http, &job, dm_channel_id, config, am_dir, &rel).await;
            }
            notificar_pos_envio(http, &job, &nome_seguro, enviou_por_dm, falhou_tudo).await;
        }
        Err(msg) => {
            let texto = format!(
                "❌ Não foi possível otimizar `{nome_seguro}`:\n```\n{}\n```",
                escapar_discord(&msg)
            );
            let texto_truncado = truncar_texto(&texto, MAX_CONTEUDO_DISCORD);
            if job.recebido_em.elapsed() < LIMITE_TOKEN_INTERACAO
                && http
                    .interaction(job.application_id)
                    .update_response(&job.interaction_token)
                    .content(Some(&texto_truncado))
                    .keep_attachment_ids(&[])
                    .embeds(Some(&[]))
                    .await
                    .is_ok()
            {
                return;
            }
            let dm_channel_id = abrir_canal_dm(http, job.user_id).await;
            let _ = enviar_efemero_ou_dm(http, &job, dm_channel_id, &texto_truncado).await;
        }
    }
    // `job.trabalho` e descartado aqui -> pasta temporaria removida imediatamente
}

async fn enviar_erro_final(
    http: &HttpClient,
    interaction: &Interaction,
    recebido_em: Instant,
    erro: &str,
) {
    let texto = format!("Falha ao processar pedido: {}", escapar_discord(erro));
    let sem_mencoes = AllowedMentions::default();
    if recebido_em.elapsed() < LIMITE_TOKEN_INTERACAO {
        let client = http.interaction(interaction.application_id);
        let _ = client
            .create_followup(&interaction.token)
            .flags(MessageFlags::EPHEMERAL)
            .content(&truncar_texto(&texto, MAX_CONTEUDO_DISCORD))
            .allowed_mentions(Some(&sem_mencoes))
            .await;
    }
}

enum ResultadoEnvioPrivado {
    Dm,
    Efemero,
    Falhou,
}

async fn abrir_canal_dm(
    http: &HttpClient,
    user_id: Option<Id<UserMarker>>,
) -> Option<Id<ChannelMarker>> {
    let uid = user_id?;
    let resp = http.create_private_channel(uid).await.ok()?;
    let canal = resp.model().await.ok()?;
    Some(canal.id)
}

/// Tenta enviar primeiro no privado (DM); se falhar (ex.: DMs fechadas), usa followup efemero.
/// Nunca publica o addon, relatorio ou previews em canal publico.
async fn enviar_privado(
    http: &HttpClient,
    job: &TrabalhoFila,
    dm_channel_id: Option<Id<ChannelMarker>>,
    conteudo: &str,
    anexos: Vec<Attachment>,
) -> ResultadoEnvioPrivado {
    let sem_mencoes = AllowedMentions::default();

    if let Some(dm_cid) = dm_channel_id
        && http
            .create_message(dm_cid)
            .content(conteudo)
            .allowed_mentions(Some(&sem_mencoes))
            .attachments(&anexos)
            .await
            .is_ok()
    {
        return ResultadoEnvioPrivado::Dm;
    }

    if job.recebido_em.elapsed() < LIMITE_TOKEN_INTERACAO {
        let fallback_txt = format!(
            "> Não foi possível enviar no seu privado (DM fechada ou limite atingido). Resposta visível só para você:\n\n{conteudo}"
        );
        let client = http.interaction(job.application_id);
        if client
            .create_followup(&job.interaction_token)
            .flags(MessageFlags::EPHEMERAL)
            .content(&truncar_texto(&fallback_txt, MAX_CONTEUDO_DISCORD))
            .allowed_mentions(Some(&sem_mencoes))
            .attachments(&anexos)
            .await
            .is_ok()
        {
            return ResultadoEnvioPrivado::Efemero;
        }
    }

    ResultadoEnvioPrivado::Falhou
}

async fn enviar_efemero_ou_dm(
    http: &HttpClient,
    job: &TrabalhoFila,
    dm_channel_id: Option<Id<ChannelMarker>>,
    conteudo: &str,
) -> bool {
    let sem_mencoes = AllowedMentions::default();
    if job.recebido_em.elapsed() < LIMITE_TOKEN_INTERACAO {
        let client = http.interaction(job.application_id);
        if client
            .create_followup(&job.interaction_token)
            .flags(MessageFlags::EPHEMERAL)
            .content(conteudo)
            .allowed_mentions(Some(&sem_mencoes))
            .await
            .is_ok()
        {
            return true;
        }
    }
    if let Some(dm_cid) = dm_channel_id
        && http
            .create_message(dm_cid)
            .content(conteudo)
            .allowed_mentions(Some(&sem_mencoes))
            .await
            .is_ok()
    {
        return true;
    }
    false
}

fn resolver_modo_otimizacao(valor: &str) -> (Compatibilidade, OpcoesPerda, &'static str) {
    match valor {
        "basico" => (
            Compatibilidade::Compativel,
            OpcoesPerda::default(),
            "Básico (sem perda)",
        ),
        "maximo" => (
            Compatibilidade::Min12640,
            OpcoesPerda {
                paleta_256: true,
                icone_128: true,
                audio_ogg_mono: true,
                modo_maximo: true,
            },
            "Máximo (1.26.40+, com perda)",
        ),
        _ => (
            Compatibilidade::Min12640,
            OpcoesPerda::default(),
            "Médio (1.26.40+, sem perda)",
        ),
    }
}

#[allow(clippy::too_many_arguments)]
async fn atualizar_progresso_interacao(
    http: &HttpClient,
    app_id: Id<ApplicationMarker>,
    token: &str,
    recebido_em: Instant,
    nome_seguro: &str,
    modo_rotulo: &str,
    pct: u8,
    descricao: &str,
) {
    if recebido_em.elapsed() >= LIMITE_TOKEN_INTERACAO {
        return;
    }
    let pct_c = pct.min(100);
    let gif_bytes = progresso_gif::gerar_gif_barra_progresso(pct_c);
    let nome_gif = format!("progresso_{pct_c}.gif");
    let embed = Embed {
        author: None,
        color: Some(if pct_c >= 100 { 0x23A55A } else { 0x5865F2 }),
        description: Some(format!("**Modo:** {modo_rotulo}\n**Etapa:** {descricao}")),
        fields: Vec::new(),
        flags: None,
        footer: None,
        image: Some(EmbedImage {
            url: format!("attachment://{nome_gif}"),
            height: Some(56),
            width: Some(440),
            proxy_url: None,
            content_type: None,
            placeholder: None,
            placeholder_version: None,
            flags: None,
        }),
        kind: "rich".to_string(),
        provider: None,
        thumbnail: None,
        timestamp: None,
        title: Some(if pct_c >= 100 {
            truncar_texto(&format!("✅ Concluído — {nome_seguro}"), 250)
        } else {
            truncar_texto(&format!("⏳ Otimizando {nome_seguro}"), 250)
        }),
        url: None,
        video: None,
    };
    let anexos = [Attachment::from_bytes(nome_gif, gif_bytes, 1)];
    let embeds = [embed];
    let _ = http
        .interaction(app_id)
        .update_response(token)
        .content(Some(""))
        .keep_attachment_ids(&[])
        .attachments(&anexos)
        .embeds(Some(&embeds))
        .await;
}

async fn notificar_pos_envio(
    http: &HttpClient,
    job: &TrabalhoFila,
    nome_seguro: &str,
    enviou_por_dm: bool,
    falhou_tudo: bool,
) {
    let sem_mencoes = AllowedMentions::default();
    if enviou_por_dm {
        atualizar_progresso_interacao(
            http,
            job.application_id,
            &job.interaction_token,
            job.recebido_em,
            nome_seguro,
            job.modo_rotulo,
            100,
            "Addon otimizado e relatório enviados no seu privado (DM).",
        )
        .await;

        if job.guild_id.is_some()
            && let Some(cid) = job.channel_id
            && let Some(uid) = job.user_id
        {
            let apenas_usuario = AllowedMentions {
                users: vec![uid],
                ..AllowedMentions::default()
            };
            let msg_chat = format!("✅ Seu addon foi enviado no privado <@{}>!", uid.get());
            let _ = http
                .create_message(cid)
                .content(&msg_chat)
                .allowed_mentions(Some(&apenas_usuario))
                .await;
        }
    } else if !falhou_tudo {
        atualizar_progresso_interacao(
            http,
            job.application_id,
            &job.interaction_token,
            job.recebido_em,
            nome_seguro,
            job.modo_rotulo,
            100,
            "Entregue abaixo em mensagem privada (só você vê).",
        )
        .await;
    } else if let Some(cid) = job.channel_id {
        // Sem anexo nenhum: apenas avisa para habilitar DMs e tentar novamente
        if let Some(uid) = job.user_id {
            let apenas_usuario = AllowedMentions {
                users: vec![uid],
                ..AllowedMentions::default()
            };
            let aviso = format!(
                "Não consegui enviar o resultado no privado <@{}> (verifique se suas DMs de membros do servidor estão abertas) e o tempo da interação expirou. Tente novamente.",
                uid.get()
            );
            let _ = http
                .create_message(cid)
                .content(&truncar_texto(&aviso, MAX_CONTEUDO_DISCORD))
                .allowed_mentions(Some(&apenas_usuario))
                .await;
        } else {
            let aviso = format!(
                "Não consegui enviar o resultado de `{nome_seguro}` no privado (verifique se suas DMs de membros do servidor estão abertas) e o tempo da interação expirou. Tente novamente."
            );
            let _ = http
                .create_message(cid)
                .content(&truncar_texto(&aviso, MAX_CONTEUDO_DISCORD))
                .allowed_mentions(Some(&sem_mencoes))
                .await;
        }
    }
}

fn sanitizar_nome_saida(nome: &str, ext: &str) -> String {
    let sem_ext = nome
        .rsplit_once('.')
        .map(|(a, _)| a)
        .unwrap_or(nome)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect::<String>();
    if sem_ext.is_empty() {
        format!("addon_{ext}")
    } else {
        sem_ext
    }
}

async fn enviar_amostras_perda(
    http: &HttpClient,
    job: &TrabalhoFila,
    dm_channel_id: Option<Id<ChannelMarker>>,
    config: &Config,
    am_dir: &std::path::Path,
    rel: &nucleo::relatorio::Relatorio,
) {
    if rel.amostras_perda.is_empty() {
        return;
    }
    let mut anexos = Vec::new();
    let mut soma = 0u64;
    let mut id_seq = 1u64;
    for a in &rel.amostras_perda {
        for nome in [&a.arquivo_amostra_antes, &a.arquivo_amostra_depois] {
            let Ok(bytes) = tokio::fs::read(am_dir.join(nome)).await else {
                continue;
            };
            let len = bytes.len() as u64;
            if len > job.attachment_size_limit
                || soma + len + 16_384 > config.bot.limite_requisicao_discord_bytes
            {
                continue;
            }
            soma += len;
            anexos.push(Attachment::from_bytes(nome.clone(), bytes, id_seq));
            id_seq += 1;
        }
    }
    if !anexos.is_empty() {
        let _ = enviar_privado(
            http,
            job,
            dm_channel_id,
            "**Amostras antes/depois (opções com perda):** inspecione as imagens e ouça os áudios antes de publicar.",
            anexos,
        )
        .await;
    }
}

fn truncar_texto(texto: &str, max_chars: usize) -> String {
    if texto.chars().count() <= max_chars {
        return texto.to_string();
    }
    let mut out: String = texto.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_otimizacao_serializa_label_file_upload_e_select_com_tres_niveis() {
        let modal = construir_modal_otimizacao(ModoExecucao::Otimizar);
        let json = serde_json::to_value(&modal).expect("serializar modal");

        assert_eq!(json["type"], 9);
        assert_eq!(json["data"]["custom_id"], "modal_otimizar");
        let comps = json["data"]["components"]
            .as_array()
            .expect("components array");
        assert_eq!(comps.len(), 2);

        // Campo 0: Label (18) -> FileUpload (19) sem restricao de file_types
        assert_eq!(comps[0]["type"], 18);
        assert_eq!(comps[0]["component"]["type"], 19);
        assert_eq!(comps[0]["component"]["custom_id"], "arquivo");
        assert!(comps[0]["component"].get("file_types").is_none());

        // Campo 1: Label (18) -> SelectMenu (3) com 3 niveis
        assert_eq!(comps[1]["type"], 18);
        assert_eq!(comps[1]["component"]["type"], 3);
        assert_eq!(comps[1]["component"]["custom_id"], "modo");
        let opts = comps[1]["component"]["options"]
            .as_array()
            .expect("options array");
        assert_eq!(opts.len(), 3);
        assert_eq!(opts[0]["value"], "basico");
        assert_eq!(opts[1]["value"], "medio");
        assert_eq!(opts[1]["default"], true);
        assert_eq!(opts[2]["value"], "maximo");
    }
}
