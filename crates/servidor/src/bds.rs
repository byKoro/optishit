//! Execucao controlada do Bedrock Dedicated Server (original x2, otimizado x1).
//!
//! Nunca roda ao mesmo tempo que a compressao de arquivos. Encerra com `stop` e
//! mata o processo apenas se passar do limite de tempo.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use nucleo::pacote::EstruturaPacote;
use nucleo::relatorio::ResumoTesteServidor;

use crate::log::{AnaliseLogBds, MARCADOR_REGISTRO, analisar_log_bds, comparar_execucoes};
use crate::mundo::preparar_instancia_bds;

/// Resultado bruto de uma execucao do BDS.
#[derive(Debug, Clone)]
pub struct ExecucaoBds {
    pub stdout: String,
    pub stderr: String,
    pub analise: AnaliseLogBds,
    pub tempo_inicio_ms: Option<u64>,
    pub pico_memoria_mb: Option<f64>,
}

/// Configuracao reutilizavel para execucao do Bedrock Dedicated Server isolado.
#[derive(Debug, Clone, Copy)]
pub struct ConfigExecucaoBds<'a> {
    pub bds_dir: &'a Path,
    pub dir_exec_base: &'a Path,
    pub estrutura: &'a EstruturaPacote,
    pub pack_medicao_dir: Option<&'a Path>,
    pub bwrap: Option<&'a Path>,
    pub timeout_seg: u64,
    pub max_prof_json: usize,
}

/// Roda o BDS uma unica vez em uma instancia descartavel.
pub fn executar_bds_uma_vez(
    cfg: &ConfigExecucaoBds<'_>,
    rotulo: &str,
    pasta_addon: &Path,
) -> Result<ExecucaoBds, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir_exec = cfg
        .dir_exec_base
        .join(format!("bds-{rotulo}-{}-{nanos}", std::process::id()));
    let prep = preparar_instancia_bds(
        cfg.bds_dir,
        &dir_exec,
        pasta_addon,
        cfg.estrutura,
        cfg.pack_medicao_dir,
        cfg.max_prof_json,
    )?;

    #[cfg(target_os = "linux")]
    let mut cmd = {
        let bwrap_bin = cfg.bwrap.unwrap_or_else(|| Path::new("bwrap"));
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
            "--ro-bind",
        ])
        .arg(cfg.bds_dir)
        .arg(cfg.bds_dir)
        .arg("--bind")
        .arg(&prep.instancia.dir)
        .arg(&prep.instancia.dir)
        .arg("--chdir")
        .arg(&prep.instancia.dir)
        .arg("--")
        .arg(&prep.instancia.exe);
        c
    };

    #[cfg(not(target_os = "linux"))]
    let mut cmd = {
        let _ = cfg.bwrap;
        let mut c = Command::new(&prep.instancia.exe);
        c.current_dir(&prep.instancia.dir);
        c
    };

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear()
        .env("APPDATA", &prep.instancia.home_dir)
        .env("LOCALAPPDATA", &prep.instancia.home_dir)
        .env("USERPROFILE", &prep.instancia.home_dir)
        .env("HOME", &prep.instancia.home_dir);

    #[cfg(windows)]
    if let Ok(sr) = std::env::var("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", sr);
    }

    let inicio = Instant::now();
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("falha ao iniciar BDS ({rotulo}): {e}"))?;
    let pid = child.id();

    let (tx, rx) = mpsc::channel::<(bool, String)>();
    if let Some(so) = child.stdout.take() {
        let tx_o = tx.clone();
        std::thread::spawn(move || {
            for linha in BufReader::new(so).lines().map_while(Result::ok) {
                let _ = tx_o.send((true, linha));
            }
        });
    }
    if let Some(se) = child.stderr.take() {
        let tx_e = tx.clone();
        std::thread::spawn(move || {
            for linha in BufReader::new(se).lines().map_while(Result::ok) {
                let _ = tx_e.send((false, linha));
            }
        });
    }
    drop(tx);

    let mut stdout_linhas = Vec::new();
    let mut stderr_linhas = Vec::new();
    let mut started_em: Option<Instant> = None;
    let mut registro_em: Option<Instant> = None;
    let mut tempo_inicio_ms: Option<u64> = None;
    let mut pico_memoria_mb: Option<f64> = None;
    let mut enviou_stop = false;

    let timeout = Duration::from_secs(cfg.timeout_seg.max(20));
    let espera_registro = Duration::from_secs(if prep.usando_pack_medicao { 10 } else { 4 });
    let mut ultima_amostra_mem = Instant::now();

    loop {
        while let Ok((eh_out, linha)) = rx.try_recv() {
            if eh_out {
                if started_em.is_none() && linha.contains("Server started.") {
                    let agora = Instant::now();
                    started_em = Some(agora);
                    tempo_inicio_ms = Some(inicio.elapsed().as_millis() as u64);
                }
                if registro_em.is_none() && linha.contains(MARCADOR_REGISTRO) {
                    registro_em = Some(Instant::now());
                }
                stdout_linhas.push(linha);
            } else {
                stderr_linhas.push(linha);
            }
        }

        if ultima_amostra_mem.elapsed() >= Duration::from_millis(1000) || registro_em.is_some() {
            if let Some(m) = ler_pico_memoria_mb(pid) {
                pico_memoria_mb = Some(pico_memoria_mb.map_or(m, |prev| prev.max(m)));
            }
            ultima_amostra_mem = Instant::now();
        }

        let pronto_para_parar = if let Some(t_reg) = registro_em {
            t_reg.elapsed() >= Duration::from_millis(800)
        } else if let Some(t_start) = started_em {
            t_start.elapsed() >= espera_registro
        } else {
            false
        };

        if !enviou_stop && pronto_para_parar {
            if let Some(mut si) = child.stdin.take() {
                let _ = writeln!(si, "stop");
                let _ = si.flush();
            }
            enviou_stop = true;
        }

        match child.try_wait() {
            Ok(Some(_)) => {
                // Drena ultimas linhas apos encerramento
                while let Ok((eh_out, linha)) = rx.recv_timeout(Duration::from_millis(50)) {
                    if eh_out {
                        stdout_linhas.push(linha);
                    } else {
                        stderr_linhas.push(linha);
                    }
                }
                break;
            }
            Ok(None) => {
                if inicio.elapsed() >= timeout {
                    if !enviou_stop && let Some(mut si) = child.stdin.take() {
                        let _ = writeln!(si, "stop");
                        let _ = si.flush();
                        enviou_stop = true;
                    }
                    if inicio.elapsed() >= timeout + Duration::from_secs(5) {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }

    let stdout = stdout_linhas.join("\n");
    let stderr = stderr_linhas.join("\n");
    let analise = analisar_log_bds(&stdout, &stderr);

    Ok(ExecucaoBds {
        stdout,
        stderr,
        analise,
        tempo_inicio_ms,
        pico_memoria_mb,
    })
}

/// Executa o ciclo de verificacao da Etapa 2 (Secao 7/8):
/// original duas vezes (baseline estavel) e otimizado uma vez, sempre em sequencia.
pub fn testar_antes_e_depois(
    cfg: &ConfigExecucaoBds<'_>,
    pasta_original: &Path,
    pasta_otimizado: &Path,
) -> Result<ResumoTesteServidor, String> {
    let orig1 = executar_bds_uma_vez(cfg, "orig1", pasta_original)?;
    if !orig1.analise.iniciou_servidor {
        return Ok(ResumoTesteServidor {
            executado: false,
            aprovado: false,
            motivo_nao_testado: Some(
                "servidor Bedrock não iniciou nem com o addon original".to_string(),
            ),
            versao_servidor: orig1.analise.versao_servidor,
            pico_memoria_bds_mb: orig1.pico_memoria_mb,
            ..Default::default()
        });
    }

    let orig2 = executar_bds_uma_vez(cfg, "orig2", pasta_original)?;
    let opt = executar_bds_uma_vez(cfg, "opt", pasta_otimizado)?;

    Ok(comparar_execucoes(&orig1, &orig2, &opt))
}

#[cfg(target_os = "linux")]
fn ler_pico_memoria_mb(pid: u32) -> Option<f64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for linha in status.lines() {
        if let Some(resto) = linha.strip_prefix("VmHWM:") {
            let kb: f64 = resto.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024.0);
        }
    }
    None
}

#[cfg(windows)]
fn ler_pico_memoria_mb(pid: u32) -> Option<f64> {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let texto = String::from_utf8_lossy(&out.stdout);
    let linha = texto.lines().next()?.trim();
    if !linha.starts_with('"') {
        return None;
    }
    let ultima = linha.rsplit(',').next()?;
    let digitos: String = ultima.chars().filter(|c| c.is_ascii_digit()).collect();
    let kb: f64 = digitos.parse().ok()?;
    Some(kb / 1024.0)
}

#[cfg(all(not(target_os = "linux"), not(windows)))]
fn ler_pico_memoria_mb(_pid: u32) -> Option<f64> {
    None
}
