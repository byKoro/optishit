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

use nucleo::Compatibilidade;
use nucleo::relatorio::Relatorio;
use tokio::process::Command;

use crate::config::Config;

/// Limite maximo para o JSON de relatorio devolvido pelo `executor` (tratado como nao confiavel).
const MAX_BYTES_RELATORIO_JSON: u64 = 4 * 1024 * 1024;
const PREFIXO_JOB: &str = "job-";
static CONTADOR_JOB: AtomicU64 = AtomicU64::new(0);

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
    } = *params;
    let compat_str = match compatibilidade {
        Compatibilidade::Compativel => "compativel",
        Compatibilidade::Min12640 => "1.26.40+",
    };

    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = Command::new(&config.caminhos.bwrap);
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
        c.arg(exe);
        c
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
        .arg(compat_str);

    if let Some(cfg_p) = config_path {
        cmd.arg("--config").arg(cfg_p);
    }

    // Limpa totalmente o ambiente para garantir que DISCORD_TOKEN nunca chegue ao executor
    cmd.env_clear();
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
pub async fn executar_isolado(
    config: &Config,
    config_path: Option<&Path>,
    job_dir: &Path,
    entrada: &Path,
    saida: &Path,
    compatibilidade: Compatibilidade,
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
    });

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("falha ao iniciar processo executor isolado: {e}"))?;

    let timeout = Duration::from_secs(config.limites.timeout_otimizar_seg.max(10));
    let status = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(res) => res.map_err(|e| format!("falha ao aguardar executor: {e}"))?,
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(format!(
                "tempo limite excedido ({} s) ao processar o addon",
                timeout.as_secs()
            ));
        }
    };

    if !status.success() {
        let mut stderr_buf = String::new();
        if let Some(se) = child.stderr.take() {
            let mut limited = Vec::new();
            let _ = tokio::io::AsyncReadExt::read_to_end(
                &mut tokio::io::AsyncReadExt::take(se, 2048),
                &mut limited,
            )
            .await;
            stderr_buf = String::from_utf8_lossy(&limited).trim().to_string();
        }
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
pub fn rodar_modo_executor(
    entrada: &Path,
    saida: &Path,
    relatorio_json: &Path,
    config: &Config,
    compatibilidade: Compatibilidade,
) -> Result<(), String> {
    let rel = nucleo::executar_pipeline_etapa1(
        entrada,
        saida,
        &config.limites,
        &config.caminhos.sete_zip,
        compatibilidade,
    )
    .map_err(|e| e.to_string())?;

    let json =
        serde_json::to_vec(&rel).map_err(|e| format!("erro ao serializar relatório: {e}"))?;
    if json.len() as u64 > MAX_BYTES_RELATORIO_JSON {
        return Err("relatório gerado excedeu limite interno de 4 MiB".to_string());
    }
    fs::write(relatorio_json, json).map_err(|e| format!("erro ao gravar relatório JSON: {e}"))?;
    Ok(())
}
