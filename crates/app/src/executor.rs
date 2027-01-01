//! Gerenciamento de pastas temporarias descartaveis e execucao isolada do subcomando `executor`.
//!
//! O token do Discord NUNCA e passado ao processo `executor` (`env_clear`).
//! No Linux de producao, o processo roda dentro de `bubblewrap` sem rede externa
//! e com sistema de arquivos somente leitura exceto a pasta do trabalho.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nucleo::pacote::{
    carregar_manifestos, construir_inventario, empacotar_e_verificar_com_opcoes, extrair_pacote,
};
use nucleo::relatorio::{
    AmostraPerda, ModoExecucao, Relatorio, ResumoDesempenho, ResumoTesteServidor,
};
use nucleo::{
    AVISO_OBRIGATORIO, Compatibilidade, ContextoEtapa, EtapaOtimizacao, Gravidade, OpcoesPerda,
    Problema, ResultadoEtapa, StatusEtapa, TipoEvidencia, copiar_diretorio, etapas, problemas,
    verificar,
};
use tokio::process::Command;

use crate::config::Config;

/// Limite maximo para o JSON de relatorio devolvido pelo `executor` (tratado como nao confiavel).
const MAX_BYTES_RELATORIO_JSON: u64 = 4 * 1024 * 1024;
const PREFIXO_JOB: &str = "job-";
const PREFIXO_PROGRESSO: &str = "OPTISHIT_PROGRESS:";
static CONTADOR_JOB: AtomicU64 = AtomicU64::new(0);

/// Estagios fixos emitidos pelo `executor` para atualizar a barra de progresso no Discord.
/// Nunca transporta strings vindas do addon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EstagioProgresso {
    Extraindo,
    BdsOriginal,
    JsonPng,
    MidiaPerda,
    Scripts,
    Brarchive,
    BdsOtimizado,
    Empacotando,
}

impl EstagioProgresso {
    pub fn codigo(self) -> &'static str {
        match self {
            Self::Extraindo => "extraindo",
            Self::BdsOriginal => "bds_original",
            Self::JsonPng => "json_png",
            Self::MidiaPerda => "midia_perda",
            Self::Scripts => "scripts",
            Self::Brarchive => "brarchive",
            Self::BdsOtimizado => "bds_otimizado",
            Self::Empacotando => "empacotando",
        }
    }

    pub fn percentual(self) -> u8 {
        match self {
            Self::Extraindo => 10,
            Self::BdsOriginal => 25,
            Self::JsonPng => 45,
            Self::MidiaPerda => 55,
            Self::Scripts => 65,
            Self::Brarchive => 75,
            Self::BdsOtimizado => 85,
            Self::Empacotando => 95,
        }
    }

    pub fn descricao(self) -> &'static str {
        match self {
            Self::Extraindo => "Extraindo e validando o pacote...",
            Self::BdsOriginal => "Testando addon original no servidor Bedrock...",
            Self::JsonPng => "Otimizando JSON e PNG sem perda...",
            Self::MidiaPerda => "Aplicando otimizações com perda e gerando amostras...",
            Self::Scripts => "Analisando e agrupando scripts...",
            Self::Brarchive => "Consolidando pastas e gerando .brarchive...",
            Self::BdsOtimizado => "Validando addon otimizado no servidor Bedrock...",
            Self::Empacotando => "Empacotando zip final e verificando integridade...",
        }
    }

    pub fn from_linha(linha: &str) -> Option<Self> {
        let codigo = linha.trim().strip_prefix(PREFIXO_PROGRESSO)?;
        match codigo {
            "extraindo" => Some(Self::Extraindo),
            "bds_original" => Some(Self::BdsOriginal),
            "json_png" => Some(Self::JsonPng),
            "midia_perda" => Some(Self::MidiaPerda),
            "scripts" => Some(Self::Scripts),
            "brarchive" => Some(Self::Brarchive),
            "bds_otimizado" => Some(Self::BdsOtimizado),
            "empacotando" => Some(Self::Empacotando),
            _ => None,
        }
    }
}

fn emitir_progresso(estagio: EstagioProgresso) {
    eprintln!("{PREFIXO_PROGRESSO}{}", estagio.codigo());
}

/// Pasta descartavel com remocao garantida ao sair de escopo (inclusive em erro).
pub struct TrabalhoTemp {
    pub dir: PathBuf,
}

impl TrabalhoTemp {
    pub fn criar(base: &Path) -> Result<Self, String> {
        fs::create_dir_all(base).map_err(|e| {
            format!(
                "não foi possível criar pasta temporária base '{}': {e}",
                base.display()
            )
        })?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id();
        let seq = CONTADOR_JOB.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!("{PREFIXO_JOB}{pid}-{nanos}-{seq}"));
        fs::create_dir(&dir).map_err(|e| {
            format!(
                "não foi possível criar pasta do trabalho '{}': {e}",
                dir.display()
            )
        })?;
        Ok(Self { dir })
    }
}

impl Drop for TrabalhoTemp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Remove pastas temporarias orfas com idade maior que `idade_maxima`.
pub fn varrer_temporarios_orfaos(base: &Path, idade_maxima: Duration) {
    let Ok(entradas) = fs::read_dir(base) else {
        return;
    };
    let agora = SystemTime::now();
    for item in entradas.flatten() {
        let nome = item.file_name();
        if !nome.to_string_lossy().starts_with(PREFIXO_JOB) {
            continue;
        }
        let caminho = item.path();
        let deve_apagar = item
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|modificado| agora.duration_since(modificado).ok())
            .is_some_and(|idade| idade >= idade_maxima);
        if deve_apagar {
            let _ = fs::remove_dir_all(&caminho);
        }
    }
}

/// Parametros de linha de comando para disparar o subprocesso `executor`.
pub struct ParametrosExecutor<'a> {
    pub exe: &'a Path,
    pub config: &'a Config,
    pub config_path: Option<&'a Path>,
    pub job_dir: &'a Path,
    pub entrada: &'a Path,
    pub saida: &'a Path,
    pub relatorio_json: &'a Path,
    pub compatibilidade: Compatibilidade,
    pub modo: ModoExecucao,
    pub opcoes_perda: OpcoesPerda,
    pub amostras_dir: Option<&'a Path>,
}

/// Retorna `None` apenas quando o operador deixou `bwrap = ""` explicitamente (ex.: container Discloud).
fn bwrap_ativo(config: &Config) -> Option<&Path> {
    if config.caminhos.bwrap.as_os_str().is_empty() {
        None
    } else {
        Some(config.caminhos.bwrap.as_path())
    }
}

/// Monta o comando para disparar o processo `executor` com ambiente limpo (sem `DISCORD_TOKEN`).
pub fn construir_comando_executor(params: &ParametrosExecutor<'_>) -> Command {
    let ParametrosExecutor {
        exe,
        config,
        config_path,
        job_dir,
        entrada,
        saida,
        relatorio_json,
        compatibilidade,
        modo,
        opcoes_perda,
        amostras_dir,
    } = *params;
    let compat_str = match compatibilidade {
        Compatibilidade::Compativel => "compativel",
        Compatibilidade::Min12640 => "1.26.40+",
    };
    let modo_str = modo.como_texto();

    #[cfg(target_os = "linux")]
    let mut cmd = if let Some(bwrap_bin) = bwrap_ativo(config) {
        let mut c = Command::new(bwrap_bin);
        c.args([
            "--unshare-net",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--die-with-parent",
            "--ro-bind",
            "/",
            "/",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--bind",
        ])
        .arg(job_dir)
        .arg(job_dir)
        .arg("--chdir")
        .arg(job_dir);
        if let Some(cfg_p) = config_path {
            c.arg("--ro-bind").arg(cfg_p).arg(cfg_p);
        }
        if let Some(bds) = &config.caminhos.bds_dir
            && bds.is_dir()
        {
            c.arg("--ro-bind").arg(bds).arg(bds);
        }
        if config.caminhos.pack_medicao.is_dir() {
            c.arg("--ro-bind")
                .arg(&config.caminhos.pack_medicao)
                .arg(&config.caminhos.pack_medicao);
        }
        if config.caminhos.pack_medicao_desempenho.is_dir() {
            c.arg("--ro-bind")
                .arg(&config.caminhos.pack_medicao_desempenho)
                .arg(&config.caminhos.pack_medicao_desempenho);
        }
        if config.caminhos.dir_cache_base.is_dir() {
            c.arg("--bind")
                .arg(&config.caminhos.dir_cache_base)
                .arg(&config.caminhos.dir_cache_base);
        }
        if let Some(am_dir) = amostras_dir {
            c.arg("--bind").arg(am_dir).arg(am_dir);
        }
        c.arg(exe);
        c
    } else {
        Command::new(exe)
    };

    #[cfg(not(target_os = "linux"))]
    let mut cmd = {
        let _ = job_dir;
        let _ = &config.caminhos.bwrap;
        Command::new(exe)
    };

    cmd.args(["executor", "--entrada"])
        .arg(entrada)
        .arg("--saida")
        .arg(saida)
        .arg("--relatorio-json")
        .arg(relatorio_json)
        .arg("--compatibilidade")
        .arg(compat_str)
        .arg("--modo")
        .arg(modo_str);

    if opcoes_perda.paleta_256 {
        cmd.arg("--perda-paleta");
    }
    if opcoes_perda.icone_128 {
        cmd.arg("--perda-icone");
    }
    if opcoes_perda.audio_ogg_mono {
        cmd.arg("--perda-audio");
    }
    if opcoes_perda.modo_maximo {
        cmd.arg("--maximo");
    }
    if let Some(am_dir) = amostras_dir {
        cmd.arg("--amostras-dir").arg(am_dir);
    }

    if let Some(cfg_p) = config_path {
        cmd.arg("--config").arg(cfg_p);
    }

    // Limpa totalmente o ambiente para garantir que DISCORD_TOKEN nunca chegue ao executor
    cmd.env_clear();
    #[cfg(unix)]
    {
        cmd.env("PATH", "/usr/local/bin:/usr/bin:/bin");
    }
    #[cfg(windows)]
    {
        for var in ["SYSTEMROOT", "WINDIR", "TEMP", "TMP"] {
            if let Ok(val) = std::env::var(var) {
                cmd.env(var, val);
            }
        }
    }

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    cmd
}

/// Executa o subcomando `executor` isolado, com timeout e validacao do JSON de retorno.
#[allow(clippy::too_many_arguments)]
pub async fn executar_isolado(
    config: &Config,
    config_path: Option<&Path>,
    job_dir: &Path,
    entrada: &Path,
    saida: &Path,
    compatibilidade: Compatibilidade,
    modo: ModoExecucao,
    opcoes_perda: OpcoesPerda,
    amostras_dir: Option<&Path>,
) -> Result<Relatorio, String> {
    executar_isolado_com_progresso(
        config,
        config_path,
        job_dir,
        entrada,
        saida,
        compatibilidade,
        modo,
        opcoes_perda,
        amostras_dir,
        None,
    )
    .await
}

/// Executa o subcomando `executor` isolado emitindo estagios fixos de progresso via canal opcional.
#[allow(clippy::too_many_arguments)]
pub async fn executar_isolado_com_progresso(
    config: &Config,
    config_path: Option<&Path>,
    job_dir: &Path,
    entrada: &Path,
    saida: &Path,
    compatibilidade: Compatibilidade,
    modo: ModoExecucao,
    opcoes_perda: OpcoesPerda,
    amostras_dir: Option<&Path>,
    tx_progresso: Option<tokio::sync::mpsc::UnboundedSender<EstagioProgresso>>,
) -> Result<Relatorio, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("não foi possível localizar executável atual: {e}"))?;
    let relatorio_json = job_dir.join("relatorio.json");

    let mut cmd = construir_comando_executor(&ParametrosExecutor {
        exe: &exe,
        config,
        config_path,
        job_dir,
        entrada,
        saida,
        relatorio_json: &relatorio_json,
        compatibilidade,
        modo,
        opcoes_perda,
        amostras_dir,
    });

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("falha ao iniciar processo executor isolado: {e}"))?;

    let stderr_handle = child.stderr.take().map(|se| {
        tokio::spawn(async move {
            let mut reader = tokio::io::AsyncBufReadExt::lines(tokio::io::BufReader::new(se));
            let mut erro_buf = String::new();
            while let Ok(Some(linha)) = reader.next_line().await {
                if let Some(est) = EstagioProgresso::from_linha(&linha) {
                    if let Some(tx) = &tx_progresso {
                        let _ = tx.send(est);
                    }
                    continue;
                }
                if erro_buf.len() < 2048 {
                    if !erro_buf.is_empty() {
                        erro_buf.push('\n');
                    }
                    let rest = 2048 - erro_buf.len();
                    let trecho: String = linha.chars().take(rest).collect();
                    erro_buf.push_str(&trecho);
                }
            }
            erro_buf
        })
    });

    let timeout_base = match modo {
        ModoExecucao::Otimizar => config.limites.timeout_otimizar_seg,
        ModoExecucao::Analisar => config.servidor.timeout_analisar_seg,
    };
    let timeout = Duration::from_secs(timeout_base.max(10));
    let status = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(res) => res.map_err(|e| format!("falha ao aguardar executor: {e}"))?,
        Err(_) => {
            if let Some(h) = stderr_handle {
                h.abort();
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(format!(
                "tempo limite excedido ({} s) ao processar o addon",
                timeout.as_secs()
            ));
        }
    };

    let stderr_buf = match stderr_handle {
        Some(h) => tokio::time::timeout(Duration::from_millis(300), h)
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or_default()
            .trim()
            .to_string(),
        None => String::new(),
    };

    if !status.success() {
        return Err(if stderr_buf.is_empty() {
            format!("executor terminou com código {:?}", status.code())
        } else {
            stderr_buf
                .strip_prefix("erro: ")
                .unwrap_or(&stderr_buf)
                .to_string()
        });
    }

    // Le o JSON de relatorio com teto rigido (dados tratados como nao confiaveis)
    let file = fs::File::open(&relatorio_json)
        .map_err(|e| format!("executor não gerou relatório JSON: {e}"))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("erro ao ler metadados do relatório JSON: {e}"))?;
    if meta.len() > MAX_BYTES_RELATORIO_JSON {
        return Err("relatório JSON devolvido pelo executor excede o limite de 4 MiB".to_string());
    }

    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_BYTES_RELATORIO_JSON + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("falha ao ler relatório JSON: {e}"))?;
    if bytes.len() as u64 > MAX_BYTES_RELATORIO_JSON {
        return Err("relatório JSON devolvido pelo executor excede o limite de 4 MiB".to_string());
    }

    let rel: Relatorio = serde_json::from_slice(&bytes)
        .map_err(|e| format!("relatório JSON devolvido pelo executor é inválido: {e}"))?;

    if !saida.is_file() {
        return Err("executor terminou sem gravar o arquivo de saída".to_string());
    }

    Ok(rel)
}

/// Execucao direta do subcomando interno `executor` (roda dentro do sandbox).
///
/// Orquestra as etapas da Etapa 1 + Etapa 2 (`.brarchive` quando `Min12640` e
/// comparacao antes/depois no Bedrock Dedicated Server quando `bds_dir` esta configurado),
/// com rollback automatico por etapa se o servidor reprovar.
#[allow(clippy::too_many_arguments)]
pub fn rodar_modo_executor(
    entrada: &Path,
    saida: &Path,
    relatorio_json: &Path,
    config: &Config,
    compatibilidade: Compatibilidade,
    modo: ModoExecucao,
    opcoes_perda: OpcoesPerda,
    amostras_dir: Option<&Path>,
) -> Result<(), String> {
    let rel = executar_pipeline_etapa2(
        entrada,
        saida,
        config,
        compatibilidade,
        modo,
        opcoes_perda,
        amostras_dir,
    )?;

    let json =
        serde_json::to_vec(&rel).map_err(|e| format!("erro ao serializar relatório: {e}"))?;
    if json.len() as u64 > MAX_BYTES_RELATORIO_JSON {
        return Err("relatório gerado excedeu limite interno de 4 MiB".to_string());
    }
    fs::write(relatorio_json, json).map_err(|e| format!("erro ao gravar relatório JSON: {e}"))?;
    Ok(())
}

fn executar_pipeline_etapa2(
    entrada: &Path,
    saida: &Path,
    config: &Config,
    compatibilidade: Compatibilidade,
    modo: ModoExecucao,
    opcoes_perda: OpcoesPerda,
    amostras_dir: Option<&Path>,
) -> Result<Relatorio, String> {
    let tamanho_entrada_bytes = fs::metadata(entrada)
        .map_err(|e| format!("erro ao ler metadados de entrada: {e}"))?
        .len();
    let nome_entrada = entrada
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "addon".to_string());

    let base_temp = saida
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    fs::create_dir_all(&base_temp).map_err(|e| format!("erro ao criar pasta temporária: {e}"))?;

    let dir_exec = criar_pasta_unica(&base_temp, "etapa2")?;
    let _guard = GuardDir(dir_exec.clone());

    let dir_orig = dir_exec.join("original");
    emitir_progresso(EstagioProgresso::Extraindo);
    let extraido =
        extrair_pacote(entrada, &dir_orig, &config.limites).map_err(|e| e.to_string())?;
    let manifestos = carregar_manifestos(
        &dir_orig,
        &extraido.estrutura,
        config.limites.max_profundidade_json,
    )
    .map_err(|e| e.to_string())?;
    let inv_orig = construir_inventario(&dir_orig).map_err(|e| e.to_string())?;

    let mut lista_problemas =
        problemas::executar_regras_etapa4(&inv_orig, &manifestos, &dir_orig, &config.limites);

    let bds_dir_ativo = config
        .caminhos
        .bds_dir
        .as_deref()
        .filter(|p| servidor::brarchive::localizar_executavel_bds(p).is_some());
    let pack_medicao_ativo = if config.caminhos.pack_medicao.is_dir() {
        Some(config.caminhos.pack_medicao.as_path())
    } else {
        None
    };
    let pack_medicao_desemp_ativo = if config.caminhos.pack_medicao_desempenho.is_dir() {
        Some(config.caminhos.pack_medicao_desempenho.as_path())
    } else {
        None
    };
    let ticks_janela = match modo {
        ModoExecucao::Otimizar => config.servidor.ticks_otimizar,
        ModoExecucao::Analisar => config.servidor.ticks_analisar,
    };
    let modo_bds = servidor::ModoMedicaoBds::Perfil {
        ticks_janela,
        habilitar_mcstats: true,
        usar_beta_cenario: false,
    };

    // Cache numerico da base sem addon (apenas no modo /analisar)
    let base_sem_addon = if modo == ModoExecucao::Analisar
        && let Some(bds) = bds_dir_ativo
    {
        servidor::carregar_ou_medir_base_sem_addon(
            bds,
            &dir_exec,
            &config.caminhos.dir_cache_base,
            bwrap_ativo(config),
            config.servidor.timeout_bds_seg,
        )
        .ok()
    } else {
        None
    };

    // Baseline do BDS (original x2), reaproveitada em eventual rollback (Secao 8)
    let mut baseline_bds: Option<(servidor::ExecucaoBds, servidor::ExecucaoBds)> = None;
    let mut bds_nao_testado: Option<String> = None;
    if let Some(bds) = bds_dir_ativo {
        emitir_progresso(EstagioProgresso::BdsOriginal);
        let cfg_bds = servidor::ConfigExecucaoBds {
            bds_dir: bds,
            dir_exec_base: &dir_exec,
            estrutura: &extraido.estrutura,
            pack_medicao_dir: pack_medicao_ativo,
            bwrap: bwrap_ativo(config),
            timeout_seg: config.servidor.timeout_bds_seg,
            max_prof_json: config.limites.max_profundidade_json,
        };
        match servidor::executar_bds_com_modo(&cfg_bds, "orig1", &dir_orig, modo_bds, None) {
            Ok(o1) if o1.analise.iniciou_servidor => {
                match servidor::executar_bds_com_modo(&cfg_bds, "orig2", &dir_orig, modo_bds, None)
                {
                    Ok(o2) => baseline_bds = Some((o1, o2)),
                    Err(e) => {
                        bds_nao_testado = Some(format!("segunda execução do original falhou: {e}"));
                    }
                }
            }
            Ok(o1) => {
                bds_nao_testado =
                    Some(o1.analise.versao_script_incompativel.unwrap_or_else(|| {
                        "servidor Bedrock não iniciou nem com o addon original".to_string()
                    }));
            }
            Err(e) => {
                bds_nao_testado = Some(e);
            }
        }
    }

    // Executa etapas em passagem unica salvando snapshots para rollback sem recomprimir tudo
    let quer_br = compatibilidade == Compatibilidade::Min12640;
    let mut probs_json_png = Vec::new();

    let dir_json = dir_exec.join("snap_json");
    emitir_progresso(EstagioProgresso::JsonPng);
    copiar_diretorio(&dir_orig, &dir_json).map_err(|e| e.to_string())?;
    let res_json = {
        let mut ctx = ContextoEtapa {
            pasta_trabalho: &dir_json,
            pasta_original: &dir_orig,
            limites: &config.limites,
            compatibilidade,
            problemas: &mut probs_json_png,
        };
        etapas::EtapaJson
            .executar(&mut ctx)
            .map_err(|e| e.to_string())?
    };
    verificar::verificar_estrutura_e_manifestos(
        &dir_orig,
        &dir_json,
        &extraido.estrutura,
        config.limites.max_profundidade_json,
    )
    .map_err(|e| e.to_string())?;
    verificar::verificar_outros_arquivos(&dir_orig, &dir_json).map_err(|e| e.to_string())?;

    let dir_json_png = dir_exec.join("snap_json_png");
    copiar_diretorio(&dir_json, &dir_json_png).map_err(|e| e.to_string())?;
    let res_png = {
        let mut ctx = ContextoEtapa {
            pasta_trabalho: &dir_json_png,
            pasta_original: &dir_orig,
            limites: &config.limites,
            compatibilidade,
            problemas: &mut probs_json_png,
        };
        etapas::EtapaPngComOpcoes {
            maximo: opcoes_perda.modo_maximo,
        }
        .executar(&mut ctx)
        .map_err(|e| e.to_string())?
    };
    verificar::verificar_estrutura_e_manifestos(
        &dir_orig,
        &dir_json_png,
        &extraido.estrutura,
        config.limites.max_profundidade_json,
    )
    .map_err(|e| e.to_string())?;
    verificar::verificar_outros_arquivos(&dir_orig, &dir_json_png).map_err(|e| e.to_string())?;

    // Etapas opcionais COM PERDA (Etapa 5 — somente quando o usuario pediu explicitamente)
    let mut etapas_perda: Vec<ResultadoEtapa> = Vec::new();
    let mut amostras_perda: Vec<AmostraPerda> = Vec::new();
    if opcoes_perda.tem_alguma_perda() {
        emitir_progresso(EstagioProgresso::MidiaPerda);
        if opcoes_perda.paleta_256 {
            let (rp, am) =
                etapas::perda::otimizar_paleta_256(&dir_json_png, amostras_dir, &config.limites)
                    .map_err(|e| e.to_string())?;
            etapas_perda.push(rp);
            if let Some(a) = am {
                amostras_perda.push(a);
            }
        }
        if opcoes_perda.icone_128 {
            let (ri, am) =
                etapas::perda::otimizar_icones_128(&dir_json_png, amostras_dir, &config.limites)
                    .map_err(|e| e.to_string())?;
            etapas_perda.push(ri);
            if let Some(a) = am {
                amostras_perda.push(a);
            }
        }
        if opcoes_perda.audio_ogg_mono {
            let (ra, am) = etapas::perda::otimizar_audio_ogg(
                &dir_json_png,
                amostras_dir,
                &config.caminhos.ffmpeg,
                bwrap_ativo(config),
                config.servidor.timeout_bds_seg,
            )
            .map_err(|e| e.to_string())?;
            etapas_perda.push(ra);
            if let Some(a) = am {
                amostras_perda.push(a);
            }
        }
        verificar::verificar_estrutura_e_manifestos(
            &dir_orig,
            &dir_json_png,
            &extraido.estrutura,
            config.limites.max_profundidade_json,
        )
        .map_err(|e| e.to_string())?;
    }

    // Analise AST de scripts sempre roda em modo somente leitura (mesmo sem BDS)
    let _ = etapas::scripts::analisar_scripts_pasta(
        &dir_orig,
        &extraido.estrutura,
        config.limites.max_profundidade_json,
        &mut lista_problemas,
    );

    // Lista de candidatos do mais otimizado ao menos otimizado (ordem de rollback da Secao 8:
    // desativa scripts PRIMEIRO, depois .brarchive, depois PNG, mantendo JSON por ultimo).
    let mut planos: Vec<(PathBuf, Vec<ResultadoEtapa>)> = Vec::new();
    let res_scripts_opt = if baseline_bds.is_some() {
        emitir_progresso(EstagioProgresso::Scripts);
        let dir_scripts = dir_exec.join("snap_scripts");
        copiar_diretorio(&dir_json_png, &dir_scripts).map_err(|e| e.to_string())?;
        let mut probs_descartaveis = Vec::new();
        let res_sc = etapas::scripts::otimizar_scripts_pasta(
            &dir_scripts,
            &extraido.estrutura,
            &config.caminhos.esbuild,
            bwrap_ativo(config),
            config.limites.timeout_otimizar_seg,
            &config.limites,
            &mut probs_descartaveis,
        )
        .map_err(|e| e.to_string())?;
        Some((dir_scripts, res_sc))
    } else {
        None
    };

    if let Some((ref dir_sc, ref res_sc)) = res_scripts_opt
        && res_sc.status == StatusEtapa::Aplicada
    {
        if quer_br {
            emitir_progresso(EstagioProgresso::Brarchive);
            if baseline_bds.is_some() {
                let dir_sc_flat = dir_exec.join("snap_scripts_flat_br");
                copiar_diretorio(dir_sc, &dir_sc_flat).map_err(|e| e.to_string())?;
                if let Ok(res_flat) = etapas::pastas::achatar_pastas_seguras(
                    &dir_sc_flat,
                    &extraido.estrutura,
                    config.limites.max_profundidade_json,
                ) && res_flat.status == StatusEtapa::Aplicada
                {
                    let res_br_flat = servidor::otimizar_pasta_com_brarchive(
                        &dir_sc_flat,
                        &extraido.estrutura,
                        bds_dir_ativo,
                        bwrap_ativo(config),
                        config.servidor.usar_brarchive_nativo_fallback,
                        config.servidor.timeout_bds_seg,
                        &config.limites,
                    )
                    .map_err(|e| e.to_string())?;
                    planos.push((
                        dir_sc_flat,
                        vec![
                            res_json.clone(),
                            res_png.clone(),
                            res_sc.clone(),
                            res_flat,
                            res_br_flat,
                        ],
                    ));
                }
            }
            let dir_sc_br = dir_exec.join("snap_scripts_br");
            copiar_diretorio(dir_sc, &dir_sc_br).map_err(|e| e.to_string())?;
            let res_br = servidor::otimizar_pasta_com_brarchive(
                &dir_sc_br,
                &extraido.estrutura,
                bds_dir_ativo,
                bwrap_ativo(config),
                config.servidor.usar_brarchive_nativo_fallback,
                config.servidor.timeout_bds_seg,
                &config.limites,
            )
            .map_err(|e| e.to_string())?;
            planos.push((
                dir_sc_br,
                vec![res_json.clone(), res_png.clone(), res_sc.clone(), res_br],
            ));
        }
        planos.push((
            dir_sc.clone(),
            vec![res_json.clone(), res_png.clone(), res_sc.clone()],
        ));
    }

    let nota_scripts_fallback = match &res_scripts_opt {
        Some((_, r)) if r.status != StatusEtapa::Aplicada => Some(r.clone()),
        None => Some(ResultadoEtapa {
            nome: "scripts_bundle".to_string(),
            status: StatusEtapa::Pulada,
            bytes_antes: 0,
            bytes_depois: 0,
            arquivos_alterados: 0,
            arquivos_pulados: 0,
            observacoes: vec![
                "Scripts mantidos intactos porque o servidor Bedrock não pôde testar o addon (Seção 8)."
                    .to_string(),
            ],
        }),
        _ => None,
    };

    if quer_br {
        emitir_progresso(EstagioProgresso::Brarchive);
        if baseline_bds.is_some() {
            let dir_flat = dir_exec.join("snap_flat_br");
            copiar_diretorio(&dir_json_png, &dir_flat).map_err(|e| e.to_string())?;
            if let Ok(res_flat) = etapas::pastas::achatar_pastas_seguras(
                &dir_flat,
                &extraido.estrutura,
                config.limites.max_profundidade_json,
            ) && res_flat.status == StatusEtapa::Aplicada
            {
                let res_br_flat = servidor::otimizar_pasta_com_brarchive(
                    &dir_flat,
                    &extraido.estrutura,
                    bds_dir_ativo,
                    bwrap_ativo(config),
                    config.servidor.usar_brarchive_nativo_fallback,
                    config.servidor.timeout_bds_seg,
                    &config.limites,
                )
                .map_err(|e| e.to_string())?;
                let mut et = vec![res_json.clone(), res_png.clone()];
                if let Some(rs) = &nota_scripts_fallback {
                    et.push(rs.clone());
                }
                et.push(res_flat);
                et.push(res_br_flat);
                planos.push((dir_flat, et));
            }
        }
        let dir_br = dir_exec.join("snap_br");
        copiar_diretorio(&dir_json_png, &dir_br).map_err(|e| e.to_string())?;
        let res_br = servidor::otimizar_pasta_com_brarchive(
            &dir_br,
            &extraido.estrutura,
            bds_dir_ativo,
            bwrap_ativo(config),
            config.servidor.usar_brarchive_nativo_fallback,
            config.servidor.timeout_bds_seg,
            &config.limites,
        )
        .map_err(|e| e.to_string())?;
        let mut et = vec![res_json.clone(), res_png.clone()];
        if let Some(rs) = &nota_scripts_fallback {
            et.push(rs.clone());
        }
        et.push(res_br);
        planos.push((dir_br, et));
    }
    {
        let mut et = vec![res_json.clone(), res_png];
        if let Some(rs) = &nota_scripts_fallback {
            et.push(rs.clone());
        }
        planos.push((dir_json_png, et));
    }
    planos.push((dir_json, vec![res_json]));

    let mut etapas_finais: Vec<ResultadoEtapa> = Vec::new();
    let mut etapas_revertidas: Vec<ResultadoEtapa> = Vec::new();
    let mut dir_aprovado: Option<PathBuf> = None;
    let mut teste_servidor_final: Option<ResumoTesteServidor> = None;
    let mut desempenho_final: Option<ResumoDesempenho> = None;
    let mut motivo_fallback: Option<String> = None;

    if baseline_bds.is_some() {
        emitir_progresso(EstagioProgresso::BdsOtimizado);
    }
    for (idx_plano, (dir_cand, resultados_plano)) in planos.into_iter().enumerate() {
        // Se nao ha baseline do BDS, aceita o primeiro plano valido por conteudo
        let Some((ref o1, ref o2)) = baseline_bds else {
            lista_problemas.extend(probs_json_png.clone());
            etapas_finais = resultados_plano;
            dir_aprovado = Some(dir_cand);
            if bds_dir_ativo.is_some() {
                teste_servidor_final = Some(ResumoTesteServidor {
                    executado: false,
                    aprovado: false,
                    motivo_nao_testado: bds_nao_testado.clone(),
                    ..Default::default()
                });
            }
            break;
        };

        let bds = bds_dir_ativo.expect("baseline existe apenas quando bds_dir_ativo existe");
        let cfg_bds = servidor::ConfigExecucaoBds {
            bds_dir: bds,
            dir_exec_base: &dir_exec,
            estrutura: &extraido.estrutura,
            pack_medicao_dir: pack_medicao_ativo,
            bwrap: bwrap_ativo(config),
            timeout_seg: config.servidor.timeout_bds_seg,
            max_prof_json: config.limites.max_profundidade_json,
        };
        let opt_exec = servidor::executar_bds_com_modo(
            &cfg_bds,
            &format!("opt_{idx_plano}"),
            &dir_cand,
            modo_bds,
            None,
        )?;
        let resumo = servidor::comparar_execucoes(o1, o2, &opt_exec);
        let difs_chamadas = servidor::comparar_chamadas_por_tick(
            &[o1.clone(), o2.clone()],
            std::slice::from_ref(&opt_exec),
        );
        let difs_inscr =
            servidor::comparar_inscricoes_eventos(o1.mcstats.as_ref(), opt_exec.mcstats.as_ref());

        if resumo.aprovado && difs_chamadas.is_empty() && difs_inscr.is_empty() {
            lista_problemas.extend(probs_json_png.clone());
            etapas_finais = resultados_plano;
            dir_aprovado = Some(dir_cand.clone());
            teste_servidor_final = Some(resumo);

            // Executa pares alternados adicionais e cenario beta com jogador simulado no modo /analisar
            let mut orig_execs = vec![o1.clone(), o2.clone()];
            let mut opt_execs = vec![opt_exec];
            let mut cenario_extra = None;

            if modo == ModoExecucao::Analisar {
                let pares_extras = config.servidor.pares_analisar.saturating_sub(1);
                for par in 0..pares_extras {
                    if let Ok(op) = servidor::executar_bds_com_modo(
                        &cfg_bds,
                        &format!("orig_par_{par}"),
                        &dir_orig,
                        modo_bds,
                        None,
                    ) {
                        orig_execs.push(op);
                    }
                    if let Ok(ot) = servidor::executar_bds_com_modo(
                        &cfg_bds,
                        &format!("opt_par_{par}"),
                        &dir_cand,
                        modo_bds,
                        None,
                    ) {
                        opt_execs.push(ot);
                    }
                }
                if pack_medicao_desemp_ativo.is_some() {
                    let cfg_beta = servidor::ConfigExecucaoBds {
                        pack_medicao_dir: pack_medicao_desemp_ativo,
                        ..cfg_bds
                    };
                    cenario_extra = servidor::executar_bds_com_modo(
                        &cfg_beta,
                        "cenario_beta",
                        &dir_cand,
                        servidor::ModoMedicaoBds::Perfil {
                            ticks_janela: 120.min(ticks_janela),
                            habilitar_mcstats: true,
                            usar_beta_cenario: true,
                        },
                        None,
                    )
                    .ok();
                }
            }

            let d = servidor::comparar_desempenho(
                modo,
                &orig_execs,
                &opt_execs,
                base_sem_addon.as_ref(),
                cenario_extra.as_ref(),
            );
            lista_problemas.extend(problemas::analisar_desempenho_medido(&d));
            desempenho_final = Some(d);
            break;
        } else {
            let desc = if !resumo.erros_novos.is_empty() {
                format!("erro novo no BDS: {}", resumo.erros_novos[0])
            } else if !resumo.diferencas_registro.is_empty() {
                format!("diferença no registro: {}", resumo.diferencas_registro[0])
            } else if !difs_chamadas.is_empty() {
                format!("aumento de chamadas/tick: {}", difs_chamadas[0])
            } else if !difs_inscr.is_empty() {
                format!("mudança em inscrições de eventos: {}", difs_inscr[0])
            } else if !resumo.avisos_novos.is_empty() {
                format!("aviso novo no BDS: {}", resumo.avisos_novos[0])
            } else {
                resumo
                    .motivo_nao_testado
                    .clone()
                    .unwrap_or_else(|| "falha no teste do servidor Bedrock".to_string())
            };
            // Registra explicitamente as etapas opcionais que serao revertidas neste fallback
            for r in &resultados_plano {
                if matches!(
                    r.nome.as_str(),
                    "achatar_pastas" | "brarchive" | "scripts_bundle"
                ) && r.status == StatusEtapa::Aplicada
                    && !etapas_revertidas.iter().any(|ev| ev.nome == r.nome)
                {
                    let mut rev = r.clone();
                    rev.status = StatusEtapa::Revertida;
                    rev.observacoes.push(format!(
                        "Revertida automaticamente após falha no BDS: {desc}"
                    ));
                    etapas_revertidas.push(rev);
                }
            }
            motivo_fallback = Some(desc);
            teste_servidor_final = Some(resumo);
            etapas_finais = resultados_plano;
        }
    }

    // Mantem no relatorio as etapas que foram de fato revertidas (e nao estao aplicadas no plano vencedor)
    for rev in etapas_revertidas {
        if !etapas_finais
            .iter()
            .any(|e| e.nome == rev.nome && e.status == StatusEtapa::Aplicada)
        {
            if let Some(pos) = etapas_finais.iter().position(|e| e.nome == rev.nome) {
                etapas_finais[pos] = rev;
            } else {
                etapas_finais.push(rev);
            }
        }
    }
    etapas_finais.extend(etapas_perda);

    // Registra erros pre-existentes encontrados no original como medida do BDS
    if let Some(ref ts) = teste_servidor_final {
        for err_pre in ts.erros_preexistentes.iter().take(10) {
            lista_problemas.push(Problema {
                gravidade: Gravidade::Media,
                arquivo: nome_entrada.clone(),
                evidencia: TipoEvidencia::Medida,
                detalhe: format!("Erro pré-existente no original (BDS): {err_pre}"),
                motivo: "Já ocorria antes da otimização; não reprovou o pacote.".to_string(),
                sugestao: "Verifique esse erro no addon original antes de publicar.".to_string(),
            });
        }
    }

    let mut verificacoes_ok = vec![
        "Assinatura zip e extração segura dentro dos limites".to_string(),
        "Manifestos lidos e pacote verificado contra criptografia do Marketplace".to_string(),
        "Estrutura de arquivos, UUIDs, versões, dependências e entry preservados".to_string(),
        "Arquivos fora de JSON/PNG (scripts, .lang, .mcfunction, .mcstructure, sons, TGA/JPG) verificados".to_string(),
    ];

    if etapas_finais
        .iter()
        .any(|e| e.nome == "scripts_bundle" && e.status == StatusEtapa::Aplicada)
    {
        verificacoes_ok.push(
            "Scripts analisados via oxc_parser, agrupados com esbuild sem --minify-syntax e revalidados"
                .to_string(),
        );
    }

    if etapas_finais
        .iter()
        .any(|e| e.nome == "achatar_pastas" && e.status == StatusEtapa::Aplicada)
    {
        verificacoes_ok.push(
            "Subpastas seguras (blocks/items/entities/recipes/models/animations) reagrupadas e validadas no BDS"
                .to_string(),
        );
    }

    if etapas_finais
        .iter()
        .any(|e| e.nome == "brarchive" && e.status == StatusEtapa::Aplicada)
    {
        verificacoes_ok.push(
            "Arquivos .brarchive reabertos e conferidos logicamente contra a entrada".to_string(),
        );
    }

    if let Some(ref ts) = teste_servidor_final
        && ts.executado
        && ts.aprovado
    {
        verificacoes_ok.push(
            "Servidor Bedrock isolado: sem erros novos e registro idêntico (entidades/blocos/itens)"
                .to_string(),
        );
    }

    let (tamanho_saida_bytes, arquivos_depois, devolveu_original, motivo_original) =
        if let Some(dir_ok) = dir_aprovado {
            emitir_progresso(EstagioProgresso::Empacotando);
            let inv_depois = construir_inventario(&dir_ok).map_err(|e| e.to_string())?;
            let tam_emp = empacotar_e_verificar_com_opcoes(
                &dir_ok,
                &extraido.estrutura,
                saida,
                &config.caminhos.sete_zip,
                &dir_exec,
                &config.limites,
                opcoes_perda.modo_maximo,
            )
            .map_err(|e| e.to_string())?;
            verificacoes_ok.push("Zip final reaberto e comparado byte a byte".to_string());

            if tam_emp >= tamanho_entrada_bytes {
                fs::copy(entrada, saida)
                    .map_err(|e| format!("erro ao copiar original para saída: {e}"))?;
                (
                    tamanho_entrada_bytes,
                    inv_orig.total_arquivos(),
                    true,
                    Some(
                        "o arquivo final não ficou menor que o original; original preservado"
                            .to_string(),
                    ),
                )
            } else {
                (tam_emp, inv_depois.total_arquivos(), false, None)
            }
        } else {
            fs::copy(entrada, saida)
                .map_err(|e| format!("erro ao copiar original para saída: {e}"))?;
            (
                tamanho_entrada_bytes,
                inv_orig.total_arquivos(),
                true,
                motivo_fallback
                    .or_else(|| Some("nenhuma etapa passou no teste do servidor".into())),
            )
        };

    lista_problemas.sort_by_key(|p| p.gravidade);

    Ok(Relatorio {
        nome_entrada,
        compatibilidade,
        estrutura: extraido.estrutura,
        tamanho_entrada_bytes,
        tamanho_saida_bytes,
        arquivos_antes: inv_orig.total_arquivos(),
        arquivos_depois,
        etapas: etapas_finais,
        verificacoes_ok,
        devolveu_original,
        motivo_original,
        problemas: lista_problemas,
        teste_servidor: teste_servidor_final,
        desempenho: desempenho_final,
        opcoes_perda,
        amostras_perda,
        resumo_ia: None,
        aviso_obrigatorio: AVISO_OBRIGATORIO.to_string(),
    })
}

fn criar_pasta_unica(base: &Path, prefixo: &str) -> Result<PathBuf, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    for tentativa in 0..1000u32 {
        let p = base.join(format!("{prefixo}-{pid}-{nanos}-{tentativa}"));
        match fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("erro ao criar pasta '{}': {e}", p.display())),
        }
    }
    Err("não foi possível criar pasta temporária única".to_string())
}

struct GuardDir(PathBuf);

impl Drop for GuardDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estagio_progresso_parse_estrito_e_rejeita_lixo() {
        assert_eq!(
            EstagioProgresso::from_linha("OPTISHIT_PROGRESS:extraindo"),
            Some(EstagioProgresso::Extraindo)
        );
        assert_eq!(
            EstagioProgresso::from_linha("  OPTISHIT_PROGRESS:bds_otimizado\r\n"),
            Some(EstagioProgresso::BdsOtimizado)
        );
        assert_eq!(
            EstagioProgresso::from_linha("OPTISHIT_PROGRESS:empacotando"),
            Some(EstagioProgresso::Empacotando)
        );
        assert_eq!(
            EstagioProgresso::from_linha("OPTISHIT_PROGRESS:invalido"),
            None
        );
        assert_eq!(
            EstagioProgresso::from_linha("erro: OPTISHIT_PROGRESS:extraindo"),
            None
        );
        assert_eq!(EstagioProgresso::from_linha("@everyone fake"), None);
    }
}
