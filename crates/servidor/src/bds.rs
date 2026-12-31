//! Execucao controlada do Bedrock Dedicated Server (original x2, otimizado x1, ou pares alternados).
//!
//! Nunca roda ao mesmo tempo que a compressao de arquivos. Encerra com `stop` e
//! mata o processo apenas se passar do limite de tempo.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use nucleo::pacote::EstruturaPacote;
use nucleo::relatorio::{
    ChamadaApiMedida, MetricasTempoTick, ModoExecucao, ResumoDesempenho, ResumoTesteServidor,
};
use serde::{Deserialize, Serialize};

use crate::log::{
    AnaliseLogBds, MARCADOR_CENARIO, MARCADOR_REGISTRO, analisar_log_bds, comparar_execucoes,
};
use crate::mcstats::{ResumoMcstats, ler_mcstats_arquivo};
use crate::mundo::{OpcoesMundoBds, preparar_instancia_bds_com_opcoes};
use crate::profiler::{PerfilCpu, ler_cpuprofile_arquivo};

/// Modo de medicao ao executar o BDS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModoMedicaoBds {
    /// Etapa 2/3: apenas inicializacao e coleta de registros.
    RegistroRapido,
    /// Etapa 4: liga `script profiler start/stop` e opcionalmente `.mcstats` / cenario beta.
    Perfil {
        ticks_janela: u64,
        habilitar_mcstats: bool,
        usar_beta_cenario: bool,
    },
}

/// Resultado bruto de uma execucao do BDS.
#[derive(Debug, Clone)]
pub struct ExecucaoBds {
    pub stdout: String,
    pub stderr: String,
    pub analise: AnaliseLogBds,
    pub tempo_inicio_ms: Option<u64>,
    pub pico_memoria_mb: Option<f64>,
    pub perfil_cpu: Option<PerfilCpu>,
    pub mcstats: Option<ResumoMcstats>,
    pub ticks_janela: u64,
}

/// Cache numerico da base do mundo plano sem addon por versao do BDS (Secao 2.3).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaselineMundoSemAddon {
    pub versao_servidor: String,
    pub level_tick_medio_us: Option<f64>,
    pub script_tick_medio_us: Option<f64>,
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

/// Roda o BDS uma unica vez em uma instancia descartavel (modo rapido de registro).
pub fn executar_bds_uma_vez(
    cfg: &ConfigExecucaoBds<'_>,
    rotulo: &str,
    pasta_addon: &Path,
) -> Result<ExecucaoBds, String> {
    executar_bds_com_modo(
        cfg,
        rotulo,
        pasta_addon,
        ModoMedicaoBds::RegistroRapido,
        None,
    )
}

/// Roda o BDS em modo rapido ou com profiler `.cpuprofile` + `.mcstats` + mundo beta.
pub fn executar_bds_com_modo(
    cfg: &ConfigExecucaoBds<'_>,
    rotulo: &str,
    pasta_addon: &Path,
    modo: ModoMedicaoBds,
    level_dat_base: Option<&Path>,
) -> Result<ExecucaoBds, String> {
    let (habilitar_mcstats, habilitar_beta, ticks_janela) = match modo {
        ModoMedicaoBds::RegistroRapido => (false, false, 0),
        ModoMedicaoBds::Perfil {
            ticks_janela,
            habilitar_mcstats,
            usar_beta_cenario,
        } => (habilitar_mcstats, usar_beta_cenario, ticks_janela.max(20)),
    };

    // Se precisa habilitar Beta APIs e nao ha `level.dat` base, gera um mundo plano limpo primeiro
    let mut temp_level_dat: Option<PathBuf> = None;
    let level_dat_efetivo: Option<&Path> = if let Some(p) = level_dat_base {
        Some(p)
    } else if habilitar_beta {
        let gerado = gerar_level_dat_plano_limpo(cfg.bds_dir, cfg.dir_exec_base, cfg.bwrap)?;
        temp_level_dat = Some(gerado);
        temp_level_dat.as_deref()
    } else {
        None
    };

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir_exec = cfg
        .dir_exec_base
        .join(format!("bds-{rotulo}-{}-{nanos}", std::process::id()));
    let prep = preparar_instancia_bds_com_opcoes(
        cfg.bds_dir,
        &dir_exec,
        pasta_addon,
        cfg.estrutura,
        cfg.pack_medicao_dir,
        cfg.max_prof_json,
        OpcoesMundoBds {
            habilitar_mcstats,
            habilitar_experimentos_beta: habilitar_beta,
            level_dat_base: level_dat_efetivo,
        },
    )?;

    let res = rodar_processo_bds(
        cfg,
        rotulo,
        &prep.instancia.dir,
        &prep.instancia.exe,
        &prep.instancia.home_dir,
        prep.usando_pack_medicao,
        modo,
        ticks_janela,
    );

    if let Some(p) = temp_level_dat {
        let _ = fs::remove_file(p);
    }
    res
}

fn gerar_level_dat_plano_limpo(
    bds_dir: &Path,
    dir_exec_base: &Path,
    bwrap: Option<&Path>,
) -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir_boot = dir_exec_base.join(format!("bds-boot-flat-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir_boot).map_err(|e| format!("falha ao criar pasta boot: {e}"))?;
    let cfg_dummy = ConfigExecucaoBds {
        bds_dir,
        dir_exec_base,
        estrutura: &EstruturaPacote::McpackUnico,
        pack_medicao_dir: None,
        bwrap,
        timeout_seg: 30,
        max_prof_json: 64,
    };
    let res = gerar_level_dat_minimo(&cfg_dummy, &dir_boot);
    let _ = fs::remove_dir_all(&dir_boot);
    res
}

fn gerar_level_dat_minimo(cfg: &ConfigExecucaoBds<'_>, dir_boot: &Path) -> Result<PathBuf, String> {
    let pasta_dummy = dir_boot.join("_dummy_pack");
    fs::create_dir_all(&pasta_dummy).map_err(|e| format!("erro ao criar dummy pack: {e}"))?;
    fs::write(
        pasta_dummy.join("manifest.json"),
        br#"{"format_version":2,"header":{"name":"Boot","uuid":"00000000-0000-4000-8000-000000000001","version":[1,0,0]},"modules":[{"type":"data","uuid":"00000000-0000-4000-8000-000000000002","version":[1,0,0]}]}"#,
    )
    .map_err(|e| format!("erro ao gravar dummy manifest: {e}"))?;

    let inst_dir = dir_boot.join("inst");
    let prep = preparar_instancia_bds_com_opcoes(
        cfg.bds_dir,
        &inst_dir,
        &pasta_dummy,
        &EstruturaPacote::McpackUnico,
        None,
        64,
        OpcoesMundoBds::default(),
    )?;
    let _ = rodar_processo_bds(
        cfg,
        "boot-flat",
        &prep.instancia.dir,
        &prep.instancia.exe,
        &prep.instancia.home_dir,
        false,
        ModoMedicaoBds::RegistroRapido,
        0,
    )?;

    let src = prep
        .instancia
        .dir
        .join("worlds")
        .join("Bedrock level")
        .join("level.dat");
    let dst = cfg
        .dir_exec_base
        .join(format!("level-base-{}.dat", std::process::id()));
    fs::copy(&src, &dst).map_err(|e| format!("falha ao copiar level.dat limpo: {e}"))?;
    let _ = fs::remove_dir_all(&pasta_dummy);
    Ok(dst)
}

#[allow(clippy::too_many_arguments)]
fn rodar_processo_bds(
    cfg: &ConfigExecucaoBds<'_>,
    rotulo: &str,
    inst_dir: &Path,
    inst_exe: &Path,
    home_dir: &Path,
    usando_pack_medicao: bool,
    modo: ModoMedicaoBds,
    ticks_janela: u64,
) -> Result<ExecucaoBds, String> {
    #[cfg(target_os = "linux")]
    let mut cmd = if let Some(bwrap_bin) = cfg.bwrap {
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
        .arg(inst_dir)
        .arg(inst_dir)
        .arg("--chdir")
        .arg(inst_dir)
        .arg("--")
        .arg(inst_exe);
        c
    } else {
        let mut c = Command::new(inst_exe);
        c.current_dir(inst_dir);
        c
    };

    #[cfg(not(target_os = "linux"))]
    let mut cmd = {
        let _ = cfg.bwrap;
        let mut c = Command::new(inst_exe);
        c.current_dir(inst_dir);
        c
    };

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear()
        .env("APPDATA", home_dir)
        .env("LOCALAPPDATA", home_dir)
        .env("USERPROFILE", home_dir)
        .env("HOME", home_dir);

    #[cfg(target_os = "linux")]
    cmd.env("LD_LIBRARY_PATH", inst_dir)
        .env("XDG_DATA_HOME", home_dir)
        .env("XDG_CONFIG_HOME", home_dir);

    #[cfg(windows)]
    if let Ok(sr) = std::env::var("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", sr);
    }

    let inicio = Instant::now();
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("falha ao iniciar BDS ({rotulo}): {e}"))?;
    let pid = child.id();
    let mut stdin_opt = child.stdin.take();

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
    let mut cenario_em: Option<Instant> = None;
    let mut profiler_iniciado_em: Option<Instant> = None;
    let mut profiler_parado_em: Option<Instant> = None;
    let mut profiler_salvo = false;
    let mut tempo_inicio_ms: Option<u64> = None;
    let mut pico_memoria_mb: Option<f64> = None;
    let mut enviou_stop = false;

    let modo_perfil = matches!(modo, ModoMedicaoBds::Perfil { .. });
    let usa_beta = matches!(
        modo,
        ModoMedicaoBds::Perfil {
            usar_beta_cenario: true,
            ..
        }
    );
    let duracao_janela = Duration::from_millis(ticks_janela.saturating_mul(50).max(1000));
    let timeout = Duration::from_secs(cfg.timeout_seg.max(20).max(duracao_janela.as_secs() + 25));
    let espera_registro = Duration::from_secs(if usando_pack_medicao { 10 } else { 4 });
    let mut ultima_amostra_mem = Instant::now();

    loop {
        while let Ok((eh_out, linha)) = rx.try_recv() {
            if eh_out {
                if started_em.is_none() && linha.contains("Server started.") {
                    started_em = Some(Instant::now());
                    tempo_inicio_ms = Some(inicio.elapsed().as_millis() as u64);
                }
                if registro_em.is_none() && linha.contains(MARCADOR_REGISTRO) {
                    registro_em = Some(Instant::now());
                }
                if cenario_em.is_none() && linha.contains(MARCADOR_CENARIO) {
                    cenario_em = Some(Instant::now());
                }
                if linha.contains("Profile saved to") || linha.contains("Failed to save profile") {
                    profiler_salvo = true;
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

        if modo_perfil {
            let pronto_iniciar_prof = if let Some(t_reg) = registro_em {
                t_reg.elapsed() >= Duration::from_millis(300)
            } else if let Some(t_start) = started_em {
                t_start.elapsed() >= Duration::from_secs(3)
            } else {
                false
            };

            if profiler_iniciado_em.is_none() && pronto_iniciar_prof {
                if let Some(si) = stdin_opt.as_mut() {
                    let _ = si.write_all(b"script profiler start\n");
                    let _ = si.flush();
                }
                profiler_iniciado_em = Some(Instant::now());
            }

            if let Some(t_prof) = profiler_iniciado_em
                && profiler_parado_em.is_none()
            {
                let janela_ok = t_prof.elapsed() >= duracao_janela;
                let cenario_ok = !usa_beta
                    || cenario_em.is_some()
                    || t_prof.elapsed() >= duracao_janela + Duration::from_secs(4);
                if janela_ok && cenario_ok {
                    if let Some(si) = stdin_opt.as_mut() {
                        let _ = si.write_all(b"script profiler stop\n");
                        let _ = si.flush();
                    }
                    profiler_parado_em = Some(Instant::now());
                }
            }

            let pronto_stop = profiler_parado_em
                .is_some_and(|t| profiler_salvo || t.elapsed() >= Duration::from_secs(4));
            if !enviou_stop && pronto_stop {
                if let Some(mut si) = stdin_opt.take() {
                    let _ = si.write_all(b"stop\n");
                    let _ = si.flush();
                }
                enviou_stop = true;
            }
        } else {
            let pronto_para_parar = if let Some(t_reg) = registro_em {
                t_reg.elapsed() >= Duration::from_millis(800)
            } else if let Some(t_start) = started_em {
                t_start.elapsed() >= espera_registro
            } else {
                false
            };

            if !enviou_stop && pronto_para_parar {
                if let Some(mut si) = stdin_opt.take() {
                    let _ = si.write_all(b"stop\n");
                    let _ = si.flush();
                }
                enviou_stop = true;
            }
        }

        match child.try_wait() {
            Ok(Some(_)) => {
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
                    if !enviou_stop && let Some(mut si) = stdin_opt.take() {
                        let _ = si.write_all(b"stop\n");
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

    let perfil_cpu = if modo_perfil {
        encontrar_mais_recente(
            &[
                inst_dir.join("logs").join("profiles"),
                home_dir
                    .join("Minecraft Bedrock Server")
                    .join("logs")
                    .join("profiles"),
                home_dir
                    .join(".local")
                    .join("share")
                    .join("Minecraft Bedrock Server")
                    .join("logs")
                    .join("profiles"),
            ],
            "cpuprofile",
        )
        .and_then(|p| ler_cpuprofile_arquivo(&p, ticks_janela).ok())
    } else {
        None
    };

    let mcstats = if matches!(
        modo,
        ModoMedicaoBds::Perfil {
            habilitar_mcstats: true,
            ..
        }
    ) {
        encontrar_mais_recente(
            &[
                inst_dir.join("logs").join("diagnostics"),
                home_dir
                    .join("Minecraft Bedrock Server")
                    .join("logs")
                    .join("diagnostics"),
                home_dir
                    .join(".local")
                    .join("share")
                    .join("Minecraft Bedrock Server")
                    .join("logs")
                    .join("diagnostics"),
            ],
            "mcstats",
        )
        .and_then(|p| ler_mcstats_arquivo(&p).ok())
    } else {
        None
    };

    let stdout = stdout_linhas.join("\n");
    let stderr = stderr_linhas.join("\n");
    let analise = analisar_log_bds(&stdout, &stderr);

    Ok(ExecucaoBds {
        stdout,
        stderr,
        analise,
        tempo_inicio_ms,
        pico_memoria_mb,
        perfil_cpu,
        mcstats,
        ticks_janela,
    })
}

/// Carrega do cache ou mede o mundo plano sem addon para a versao atual do BDS (Secao 2.3).
pub fn carregar_ou_medir_base_sem_addon(
    bds_dir: &Path,
    dir_exec_base: &Path,
    cache_dir: &Path,
    bwrap: Option<&Path>,
    timeout_seg: u64,
) -> Result<BaselineMundoSemAddon, String> {
    let _ = fs::create_dir_all(cache_dir);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pasta_vazia = dir_exec_base.join(format!("base-vazio-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&pasta_vazia).map_err(|e| format!("falha ao criar pasta base: {e}"))?;
    fs::write(
        pasta_vazia.join("manifest.json"),
        br#"{"format_version":2,"header":{"name":"Base","uuid":"00000000-0000-4000-8000-000000000099","version":[1,0,0]},"modules":[{"type":"data","uuid":"00000000-0000-4000-8000-000000000098","version":[1,0,0]}]}"#,
    )
    .map_err(|e| format!("falha ao gravar manifest base: {e}"))?;

    // Verifica se ja existe qualquer cache valido caso nao saibamos a versao antes do boot
    if let Ok(entries) = fs::read_dir(cache_dir) {
        for e in entries.flatten() {
            let nome = e.file_name().to_string_lossy().into_owned();
            if nome.starts_with("baseline_bds_")
                && nome.ends_with(".json")
                && let Ok(txt) = fs::read_to_string(e.path())
                && let Ok(base) = serde_json::from_str::<BaselineMundoSemAddon>(&txt)
            {
                let _ = fs::remove_dir_all(&pasta_vazia);
                return Ok(base);
            }
        }
    }

    let cfg = ConfigExecucaoBds {
        bds_dir,
        dir_exec_base,
        estrutura: &EstruturaPacote::McpackUnico,
        pack_medicao_dir: None,
        bwrap,
        timeout_seg,
        max_prof_json: 64,
    };
    let exec = executar_bds_com_modo(
        &cfg,
        "base-sem-addon",
        &pasta_vazia,
        ModoMedicaoBds::Perfil {
            ticks_janela: 100,
            habilitar_mcstats: true,
            usar_beta_cenario: false,
        },
        None,
    );
    let _ = fs::remove_dir_all(&pasta_vazia);
    let exec = exec?;

    let versao = exec
        .analise
        .versao_servidor
        .unwrap_or_else(|| "desconhecida".to_string());
    let base = BaselineMundoSemAddon {
        versao_servidor: versao.clone(),
        level_tick_medio_us: exec
            .mcstats
            .as_ref()
            .and_then(|m| m.level_tick.as_ref().map(|t| t.media_us)),
        script_tick_medio_us: exec
            .mcstats
            .as_ref()
            .and_then(|m| m.script_tick.as_ref().map(|t| t.media_us)),
        pico_memoria_mb: exec.pico_memoria_mb,
    };

    let versao_segura: String = versao
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if let Ok(json_bytes) = serde_json::to_vec_pretty(&base) {
        let _ = fs::write(
            cache_dir.join(format!("baseline_bds_{versao_segura}.json")),
            json_bytes,
        );
    }

    Ok(base)
}

/// Compara chamadas/tick, inscricoes de eventos e (no modo `/analisar`) tempos por tick (Secoes 7 e 8).
pub fn comparar_desempenho(
    modo: ModoExecucao,
    orig_execs: &[ExecucaoBds],
    opt_execs: &[ExecucaoBds],
    base_sem_addon: Option<&BaselineMundoSemAddon>,
    cenario_extra: Option<&ExecucaoBds>,
) -> ResumoDesempenho {
    let ticks_medidos = orig_execs
        .first()
        .map(|e| e.ticks_janela)
        .unwrap_or(0)
        .max(opt_execs.first().map(|e| e.ticks_janela).unwrap_or(0));

    let chamadas_antes = orig_execs
        .first()
        .and_then(|e| e.perfil_cpu.as_ref())
        .map(|p| p.chamadas.clone())
        .unwrap_or_default();
    let chamadas_depois = opt_execs
        .first()
        .and_then(|e| e.perfil_cpu.as_ref())
        .map(|p| p.chamadas.clone())
        .unwrap_or_default();

    let diferencas_chamadas = comparar_chamadas_por_tick(orig_execs, opt_execs);
    let diferencas_inscricoes = comparar_inscricoes_eventos(
        orig_execs.first().and_then(|e| e.mcstats.as_ref()),
        opt_execs.first().and_then(|e| e.mcstats.as_ref()),
    );

    let level_tick_antes = combinar_metricas(orig_execs, |m| m.level_tick.as_ref());
    let level_tick_depois = combinar_metricas(opt_execs, |m| m.level_tick.as_ref());
    let script_tick_antes = combinar_metricas(orig_execs, |m| m.script_tick.as_ref());
    let script_tick_depois = combinar_metricas(opt_execs, |m| m.script_tick.as_ref());
    let script_job_tick_antes = combinar_metricas(orig_execs, |m| m.script_job_tick.as_ref());
    let script_job_tick_depois = combinar_metricas(opt_execs, |m| m.script_job_tick.as_ref());

    let comandos_por_tick_antes = media_opt(
        orig_execs
            .iter()
            .filter_map(|e| e.mcstats.as_ref()?.comandos_por_tick),
    );
    let comandos_por_tick_depois = media_opt(
        opt_execs
            .iter()
            .filter_map(|e| e.mcstats.as_ref()?.comandos_por_tick),
    );

    let veredito_tempo = match modo {
        ModoExecucao::Otimizar => {
            "não julgado no /otimizar (use /analisar para pares alternados)".to_string()
        }
        ModoExecucao::Analisar => avaliar_veredito_tempo(
            level_tick_antes.as_ref(),
            level_tick_depois.as_ref(),
            script_tick_antes.as_ref(),
            script_tick_depois.as_ref(),
        ),
    };

    let ritmo_tick_ms_medio = cenario_extra
        .and_then(|e| e.analise.ritmo.as_ref().map(|r| r.media_ms))
        .or_else(|| {
            orig_execs
                .first()
                .and_then(|e| e.analise.ritmo.as_ref().map(|r| r.media_ms))
        });

    let memoria_script_usada_kb = cenario_extra
        .and_then(|e| {
            e.analise
                .runtime_stats
                .as_ref()
                .map(|r| r.memory_used_size / 1024.0)
        })
        .or_else(|| {
            orig_execs
                .first()
                .and_then(|e| e.mcstats.as_ref()?.memoria_script_usada_kb)
        });
    let memoria_script_alocada_kb = cenario_extra
        .and_then(|e| {
            e.analise
                .runtime_stats
                .as_ref()
                .map(|r| r.memory_allocated_size / 1024.0)
        })
        .or_else(|| {
            orig_execs
                .first()
                .and_then(|e| e.mcstats.as_ref()?.memoria_script_alocada_kb)
        });

    let mut cenario_executado = vec![format!(
        "{} execução(ões) original × {} otimizada ({} ticks/janela)",
        orig_execs.len(),
        opt_execs.len(),
        ticks_medidos
    )];
    let mut observacoes = Vec::new();
    if let Some(cen_exec) = cenario_extra {
        if let Some(c) = &cen_exec.analise.cenario {
            cenario_executado.push(format!(
                "jogador simulado: {}, entidades testadas: {}, blocos testados: {}, itens testados: {}, erros capturados: {}",
                if c.jogador_simulado { "sim" } else { "não" },
                c.entidades_testadas,
                c.blocos_testados,
                c.itens_testados,
                c.erros_capturados
            ));
        } else {
            observacoes.push(
                "Cenário beta com jogador simulado não emitiu marcador de conclusão (verifique se o addon usa experimento incompatível)."
                    .to_string(),
            );
        }
    }
    if let Some(p) = orig_execs.first().and_then(|e| e.perfil_cpu.as_ref())
        && p.tempo_ocioso_us > 0
    {
        observacoes.push(format!(
            "Profiler separou {:.1} ms de espera ociosa do tempo ativo das funções.",
            p.tempo_ocioso_us as f64 / 1000.0
        ));
    }
    if let Some(m) = orig_execs.first().and_then(|e| e.mcstats.as_ref())
        && m.blocos_invalidos_ignorados > 0
    {
        observacoes.push(format!(
            ".mcstats: {} bloco(s) truncado(s)/inválido(s) ignorado(s) com segurança.",
            m.blocos_invalidos_ignorados
        ));
    }

    ResumoDesempenho {
        modo,
        ticks_medidos,
        ritmo_tick_ms_medio,
        memoria_script_usada_kb,
        memoria_script_alocada_kb,
        base_mundo_sem_addon_level_tick_us: base_sem_addon.and_then(|b| b.level_tick_medio_us),
        level_tick_antes,
        level_tick_depois,
        script_tick_antes,
        script_tick_depois,
        script_job_tick_antes,
        script_job_tick_depois,
        comandos_por_tick_antes,
        comandos_por_tick_depois,
        chamadas_antes,
        chamadas_depois,
        diferencas_chamadas,
        diferencas_inscricoes,
        veredito_tempo,
        cenario_executado,
        observacoes,
    }
}

/// Compara chamadas/tick da API nativa (`::`) agregadas por nome de funcao,
/// evitando falsos positivos quando varios modulos `.js` sao reunidos em um unico bundle.
pub fn comparar_chamadas_por_tick(
    orig_execs: &[ExecucaoBds],
    opt_execs: &[ExecucaoBds],
) -> Vec<String> {
    let Some(opt_prof) = opt_execs.first().and_then(|e| e.perfil_cpu.as_ref()) else {
        return Vec::new();
    };
    let mut por_fn_orig: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for ex in orig_execs {
        if let Some(p) = &ex.perfil_cpu {
            let mut soma_exec: BTreeMap<&str, f64> = BTreeMap::new();
            for c in &p.chamadas {
                if c.funcao.contains("::") {
                    *soma_exec.entry(c.funcao.as_str()).or_insert(0.0) += c.chamadas_por_tick;
                }
            }
            for (funcao, total_tick) in soma_exec {
                por_fn_orig.entry(funcao).or_default().push(total_tick);
            }
        }
    }
    if por_fn_orig.is_empty() {
        return Vec::new();
    }

    let mut soma_opt: BTreeMap<&str, f64> = BTreeMap::new();
    for c in &opt_prof.chamadas {
        if c.funcao.contains("::") {
            *soma_opt.entry(c.funcao.as_str()).or_insert(0.0) += c.chamadas_por_tick;
        }
    }

    let mut difs = Vec::new();
    for (funcao, total_opt) in soma_opt {
        let vals = por_fn_orig.get(funcao).cloned().unwrap_or_default();
        let max_orig = vals.iter().copied().fold(0.0f64, f64::max);
        let min_orig = if vals.is_empty() {
            0.0
        } else {
            vals.iter().copied().fold(f64::MAX, f64::min)
        };
        let variacao = (max_orig - min_orig).max(0.0);
        let limite = max_orig + (variacao * 1.5).max(0.25);
        if total_opt > limite {
            difs.push(format!(
                "`{funcao}`: {total_opt:.2}×/tick no otimizado > limite {limite:.2}×/tick (original: {min_orig:.2}..{max_orig:.2})"
            ));
        }
    }
    difs
}

/// Compara `fine_grained_subscribers` do `.mcstats` antes e depois.
pub fn comparar_inscricoes_eventos(
    orig: Option<&ResumoMcstats>,
    opt: Option<&ResumoMcstats>,
) -> Vec<String> {
    let (Some(a), Some(b)) = (orig, opt) else {
        return Vec::new();
    };
    let mut difs = Vec::new();
    for (chave, va) in &a.inscricoes_eventos {
        let vb = b.inscricoes_eventos.get(chave).copied().unwrap_or(0);
        if *va != vb {
            difs.push(format!("{chave}: {va} → {vb}"));
        }
    }
    for (chave, vb) in &b.inscricoes_eventos {
        if !a.inscricoes_eventos.contains_key(chave) && *vb > 0 {
            difs.push(format!("{chave}: 0 → {vb}"));
        }
    }
    difs
}

/// Regra da Secao 7: piora acima de 15% na media ou 25% no p99 (com piso de ruido de 100 us).
pub fn avaliar_veredito_tempo(
    level_a: Option<&MetricasTempoTick>,
    level_d: Option<&MetricasTempoTick>,
    script_a: Option<&MetricasTempoTick>,
    script_d: Option<&MetricasTempoTick>,
) -> String {
    let mut pioras = Vec::new();
    for (nome, a, d) in [
        ("level_tick", level_a, level_d),
        ("script_tick", script_a, script_d),
    ] {
        let (Some(va), Some(vd)) = (a, d) else {
            continue;
        };
        if va.amostras == 0 || vd.amostras == 0 {
            continue;
        }
        let dif_media = vd.media_us - va.media_us;
        if va.media_us > 0.0 && dif_media >= 100.0 && (dif_media / va.media_us) > 0.15 {
            pioras.push(format!(
                "{nome} média +{:.1}% ({:.2}→{:.2} ms)",
                (dif_media / va.media_us) * 100.0,
                va.media_us / 1000.0,
                vd.media_us / 1000.0
            ));
        }
        let dif_p99 = vd.p99_us - va.p99_us;
        if va.p99_us > 0.0 && dif_p99 >= 100.0 && (dif_p99 / va.p99_us) > 0.25 {
            pioras.push(format!(
                "{nome} p99 +{:.1}% ({:.2}→{:.2} ms)",
                (dif_p99 / va.p99_us) * 100.0,
                va.p99_us / 1000.0,
                vd.p99_us / 1000.0
            ));
        }
    }
    if pioras.is_empty() {
        "sem mudança clara".to_string()
    } else {
        format!("piora detectada: {}", pioras.join("; "))
    }
}

fn combinar_metricas<F>(execs: &[ExecucaoBds], f: F) -> Option<MetricasTempoTick>
where
    F: Fn(&ResumoMcstats) -> Option<&MetricasTempoTick>,
{
    let lista: Vec<&MetricasTempoTick> = execs
        .iter()
        .filter_map(|e| e.mcstats.as_ref().and_then(&f))
        .collect();
    if lista.is_empty() {
        return None;
    }
    let amostras = lista.iter().map(|m| m.amostras).sum();
    let media_us = lista.iter().map(|m| m.media_us).sum::<f64>() / lista.len() as f64;
    let p95_us = lista.iter().map(|m| m.p95_us).sum::<f64>() / lista.len() as f64;
    let p99_us = lista.iter().map(|m| m.p99_us).sum::<f64>() / lista.len() as f64;
    Some(MetricasTempoTick {
        amostras,
        media_us,
        p95_us,
        p99_us,
    })
}

fn media_opt<I: Iterator<Item = f64>>(it: I) -> Option<f64> {
    let vals: Vec<f64> = it.collect();
    if vals.is_empty() {
        None
    } else {
        Some(vals.iter().sum::<f64>() / vals.len() as f64)
    }
}

fn encontrar_mais_recente(dirs: &[PathBuf], extensao: &str) -> Option<PathBuf> {
    let mut melhor: Option<(std::time::SystemTime, u64, PathBuf)> = None;
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some(extensao) {
                continue;
            }
            let Ok(meta) = e.metadata() else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 {
                continue;
            }
            let mtime = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            let substituir = match &melhor {
                None => true,
                Some((mt, len, _)) => mtime > *mt || (mtime == *mt && meta.len() > *len),
            };
            if substituir {
                melhor = Some((mtime, meta.len(), p));
            }
        }
    }
    melhor.map(|(_, _, p)| p)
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

/// Reexporta helper para testes que desejam validar tipo `ChamadaApiMedida`.
pub fn _tipo_chamada_usado(_: &ChamadaApiMedida) {}
