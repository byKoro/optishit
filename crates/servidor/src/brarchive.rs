//! Etapa de empacotamento `.brarchive` (Secao 4.4).
//!
//! Usa o otimizador oficial do Bedrock Dedicated Server (`PackOptimizerConfigPath`) quando
//! disponivel e verifica tudo com `nucleo::etapas::brarchive::verificar_brarchive_pack`
//! (nunca confiando no codigo de saida 0). Se indisponivel ou incompativel (ex.: Linux),
//! recorre ao gravador nativo em Rust quando `usar_fallback_nativo` esta ativo.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static SEQ_BR: AtomicU64 = AtomicU64::new(0);

fn caminho_sem_prefixo_verbatim(p: &Path) -> PathBuf {
    let c = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    #[cfg(windows)]
    if let Some(s) = c.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        return PathBuf::from(s);
    }
    c
}

use nucleo::etapas::brarchive::{
    aplicar_brarchive_nativo, limpar_brarchives_vazios, verificar_brarchive_pack,
};
use nucleo::pacote::{EstruturaPacote, construir_inventario};
use nucleo::{ErroNucleo, Limites, ResultadoEtapa, StatusEtapa, copiar_diretorio};
use serde::Serialize;

#[derive(Serialize)]
struct ConfigPackOptimizer {
    input_directory: String,
    output_directory: String,
    mode: String,
    verbose_logging: bool,
}

/// Retorna os caminhos relativos de cada pasta de pack dentro de `pasta_trabalho`.
pub fn listar_pastas_packs(estrutura: &EstruturaPacote) -> Vec<String> {
    match estrutura {
        EstruturaPacote::McpackUnico => vec![String::new()],
        EstruturaPacote::McaddonPastas { pastas_pack } => pastas_pack.clone(),
        EstruturaPacote::McaddonComMcpacks { subpacks } => {
            subpacks.iter().map(|s| s.pasta_extraida.clone()).collect()
        }
    }
}

/// Aplica `.brarchive` em todos os packs da `pasta_trabalho` com snapshot e rollback integral
/// caso a verificacao falhe.
pub fn otimizar_pasta_com_brarchive(
    pasta_trabalho: &Path,
    estrutura: &EstruturaPacote,
    bds_dir: Option<&Path>,
    bwrap: Option<&Path>,
    usar_fallback_nativo: bool,
    timeout_seg: u64,
    limites: &Limites,
) -> Result<ResultadoEtapa, ErroNucleo> {
    let inv_antes = construir_inventario(pasta_trabalho)?;
    let bytes_antes = inv_antes.total_bytes;

    let pai_temp = pasta_trabalho.parent().unwrap_or_else(|| Path::new("."));
    let seq = SEQ_BR.fetch_add(1, Ordering::Relaxed);
    let work_dir = pai_temp.join(format!("br-{seq}"));
    fs::create_dir_all(&work_dir).map_err(|e| ErroNucleo::io(work_dir.display().to_string(), e))?;
    let _guard = GuardDir(work_dir.clone());

    let backup = work_dir.join("backup");
    copiar_diretorio(pasta_trabalho, &backup)?;

    let packs = listar_pastas_packs(estrutura);
    let mut observacoes = Vec::new();
    let mut archives_total = 0usize;
    let mut pulados = 0usize;
    let mut alterados = 0usize;

    let bds_exe = bds_dir.and_then(localizar_executavel_bds);
    let usar_oficial = bds_exe.is_some();

    if usar_oficial && let Some(exe) = bds_exe.as_deref() {
        let dir_in = work_dir.join("in");
        let dir_out = work_dir.join("out");
        let dir_home = work_dir.join("home");
        fs::create_dir_all(&dir_in).map_err(|e| ErroNucleo::io(dir_in.display().to_string(), e))?;
        fs::create_dir_all(&dir_out)
            .map_err(|e| ErroNucleo::io(dir_out.display().to_string(), e))?;
        fs::create_dir_all(&dir_home)
            .map_err(|e| ErroNucleo::io(dir_home.display().to_string(), e))?;

        let mut mapa_packs = Vec::new();
        for (idx, rel) in packs.iter().enumerate() {
            let src = if rel.is_empty() {
                pasta_trabalho.to_path_buf()
            } else {
                pasta_trabalho.join(rel)
            };
            if src.join("__brarchive").exists() {
                pulados += 1;
                observacoes.push(format!(
                    "Pack '{}' já continha __brarchive/ e foi mantido.",
                    if rel.is_empty() { "raiz" } else { rel }
                ));
                continue;
            }
            let slug = format!("p{idx}");
            copiar_diretorio(&src, &dir_in.join(&slug))?;
            mapa_packs.push((slug, rel.clone(), src));
        }

        if mapa_packs.is_empty() {
            return Ok(ResultadoEtapa {
                nome: "brarchive".to_string(),
                status: StatusEtapa::Pulada,
                bytes_antes,
                bytes_depois: bytes_antes,
                arquivos_alterados: 0,
                arquivos_pulados: pulados,
                observacoes,
            });
        }

        let cfg_path = work_dir.join("pack_optimizer_config.json");
        let dir_in_limpo = caminho_sem_prefixo_verbatim(&dir_in);
        let dir_out_limpo = caminho_sem_prefixo_verbatim(&dir_out);
        let cfg = ConfigPackOptimizer {
            input_directory: dir_in_limpo.to_string_lossy().into_owned(),
            output_directory: dir_out_limpo.to_string_lossy().into_owned(),
            mode: "brarchive".to_string(),
            verbose_logging: false,
        };
        let cfg_json = serde_json::to_vec(&cfg)
            .map_err(|e| ErroNucleo::Json(format!("erro ao serializar config optimizer: {e}")))?;
        fs::write(&cfg_path, cfg_json)
            .map_err(|e| ErroNucleo::io(cfg_path.display().to_string(), e))?;

        let bds_pai = exe.parent().unwrap_or_else(|| Path::new("."));
        let res_exec = executar_pack_optimizer(
            exe,
            bds_pai,
            &cfg_path,
            &dir_home,
            &work_dir,
            bwrap,
            timeout_seg,
        );

        let mut oficial_ok = false;
        if let Err(err) = res_exec {
            observacoes.push(format!("Otimizador oficial do BDS falhou: {err}"));
        } else {
            // Nunca confiar no codigo de saida 0: validar cada pack logicamente
            let mut falha_validacao: Option<String> = None;
            let mut dup_removidas = 0usize;
            let mut vazios_removidos = 0usize;

            for (slug, rel, dst_pack) in &mapa_packs {
                let pack_in = dir_in.join(slug);
                let pack_out = dir_out.join(slug);
                if !pack_out.is_dir() {
                    falha_validacao = Some(format!(
                        "saída não encontrada para pack '{}'",
                        if rel.is_empty() { "raiz" } else { rel }
                    ));
                    break;
                }
                match verificar_brarchive_pack(&pack_in, &pack_out, limites.max_profundidade_json) {
                    Ok(mut ver) => {
                        // Remove duplicatas soltas identicas (ex.: pasta materials/ no otimizador oficial)
                        let mut dup_removidas_pack = 0usize;
                        for dup in ver.duplicatas_detectadas.drain(..) {
                            let cam_dup = pack_out.join(&dup);
                            if cam_dup.is_file() && fs::remove_file(&cam_dup).is_ok() {
                                dup_removidas_pack += 1;
                            }
                        }
                        dup_removidas += dup_removidas_pack;

                        // Remove .brarchive vazios (0 entradas) ou so de placeholders e pastas vazias
                        let vazios_pack = match limpar_brarchives_vazios(&pack_out) {
                            Ok(n) => n,
                            Err(e) => {
                                falha_validacao = Some(format!(
                                    "limpeza de .brarchive vazios falhou em '{}': {e}",
                                    if rel.is_empty() { "raiz" } else { rel }
                                ));
                                break;
                            }
                        };
                        vazios_removidos += vazios_pack;

                        let ver_final = if dup_removidas_pack > 0 || vazios_pack > 0 {
                            match verificar_brarchive_pack(
                                &pack_in,
                                &pack_out,
                                limites.max_profundidade_json,
                            ) {
                                Ok(v) => v,
                                Err(e) => {
                                    falha_validacao = Some(format!(
                                        "revalidação falhou em '{}': {e}",
                                        if rel.is_empty() { "raiz" } else { rel }
                                    ));
                                    break;
                                }
                            }
                        } else {
                            ver
                        };
                        archives_total += ver_final.archives_lidos;
                        alterados += ver_final.arquivos_arquivados;
                        // Substitui pack de trabalho pela versao validada
                        substituir_conteudo_pasta(&pack_out, dst_pack)?;
                    }
                    Err(e) => {
                        falha_validacao = Some(format!(
                            "validação falhou em '{}': {e}",
                            if rel.is_empty() { "raiz" } else { rel }
                        ));
                        break;
                    }
                }
            }

            if let Some(motivo) = falha_validacao {
                restaurar_pasta(&backup, pasta_trabalho)?;
                observacoes.push(format!("Otimizador oficial revertido: {motivo}"));
                archives_total = 0;
                alterados = 0;
            } else {
                oficial_ok = true;
                observacoes.push(format!(
                    "Gerado pelo otimizador oficial do BDS ({archives_total} arquivo(s) .brarchive verificados)."
                ));
                if dup_removidas > 0 {
                    observacoes.push(format!(
                        "{dup_removidas} duplicata(s) idêntica(s) entre arquivo solto e .brarchive foram removidas (Secao 4.4)."
                    ));
                }
                if vazios_removidos > 0 {
                    observacoes.push(format!(
                        "{vazios_removidos} arquivo(s) .brarchive vazio(s)/placeholder e pastas vazias foram removidos."
                    ));
                }
            }
        }

        if oficial_ok {
            let inv_depois = construir_inventario(pasta_trabalho)?;
            return Ok(ResultadoEtapa {
                nome: "brarchive".to_string(),
                status: if archives_total > 0 {
                    StatusEtapa::Aplicada
                } else {
                    StatusEtapa::Pulada
                },
                bytes_antes,
                bytes_depois: inv_depois.total_bytes,
                arquivos_alterados: alterados,
                arquivos_pulados: pulados,
                observacoes,
            });
        }

        if !usar_fallback_nativo {
            return Ok(ResultadoEtapa {
                nome: "brarchive".to_string(),
                status: StatusEtapa::Revertida,
                bytes_antes,
                bytes_depois: bytes_antes,
                arquivos_alterados: 0,
                arquivos_pulados: pulados,
                observacoes,
            });
        }
        observacoes.push("Tentando fallback nativo em Rust para .brarchive.".to_string());
    } else if !usar_fallback_nativo {
        observacoes.push(
            "BDS não configurado e fallback nativo de .brarchive está desativado.".to_string(),
        );
        return Ok(ResultadoEtapa {
            nome: "brarchive".to_string(),
            status: StatusEtapa::Pulada,
            bytes_antes,
            bytes_depois: bytes_antes,
            arquivos_alterados: 0,
            arquivos_pulados: packs.len(),
            observacoes,
        });
    } else {
        observacoes
            .push("BDS não configurado; usando gravador nativo em Rust para .brarchive.".into());
    }

    // Fallback nativo em Rust (verificado contra o backup)
    for rel in &packs {
        let pack_dir = if rel.is_empty() {
            pasta_trabalho.to_path_buf()
        } else {
            pasta_trabalho.join(rel)
        };
        match aplicar_brarchive_nativo(&pack_dir, limites.max_profundidade_json) {
            Ok(res) => {
                if let Some(motivo) = res.pulado_motivo {
                    pulados += 1;
                    observacoes.push(format!(
                        "Pack '{}' pulado: {motivo}",
                        if rel.is_empty() { "raiz" } else { rel }
                    ));
                } else {
                    archives_total += res.archives_criados;
                    alterados += res.arquivos_arquivados;
                }
            }
            Err(err) => {
                restaurar_pasta(&backup, pasta_trabalho)?;
                observacoes.push(format!("Fallback nativo revertido: {err}"));
                return Ok(ResultadoEtapa {
                    nome: "brarchive".to_string(),
                    status: StatusEtapa::Revertida,
                    bytes_antes,
                    bytes_depois: bytes_antes,
                    arquivos_alterados: 0,
                    arquivos_pulados: pulados,
                    observacoes,
                });
            }
        }
    }

    let inv_depois = construir_inventario(pasta_trabalho)?;
    if archives_total > 0 {
        observacoes.push(format!(
            "Gerado pelo gravador nativo em Rust ({archives_total} arquivo(s) .brarchive verificados)."
        ));
    }

    Ok(ResultadoEtapa {
        nome: "brarchive".to_string(),
        status: if archives_total > 0 {
            StatusEtapa::Aplicada
        } else {
            StatusEtapa::Pulada
        },
        bytes_antes,
        bytes_depois: inv_depois.total_bytes,
        arquivos_alterados: alterados,
        arquivos_pulados: pulados,
        observacoes,
    })
}

pub fn localizar_executavel_bds(bds_dir: &Path) -> Option<PathBuf> {
    let candidatos = if cfg!(windows) {
        ["bedrock_server.exe", "bedrock_server"]
    } else {
        ["bedrock_server", "bedrock_server.exe"]
    };
    for nome in candidatos {
        let p = bds_dir.join(nome);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn executar_pack_optimizer(
    bds_exe: &Path,
    bds_dir: &Path,
    cfg_path: &Path,
    home_dir: &Path,
    work_dir: &Path,
    bwrap: Option<&Path>,
    timeout_seg: u64,
) -> Result<(), String> {
    let bds_exe = caminho_sem_prefixo_verbatim(bds_exe);
    let bds_dir = caminho_sem_prefixo_verbatim(bds_dir);
    let work_dir = caminho_sem_prefixo_verbatim(work_dir);
    let home_dir = caminho_sem_prefixo_verbatim(home_dir);
    let cfg_path = caminho_sem_prefixo_verbatim(cfg_path);
    let arg_cfg = format!("PackOptimizerConfigPath={}", cfg_path.display());

    #[cfg(target_os = "linux")]
    let mut cmd = if let Some(bwrap_bin) = bwrap {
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
        .arg(&bds_dir)
        .arg(&bds_dir)
        .arg("--bind")
        .arg(&work_dir)
        .arg(&work_dir)
        .arg("--chdir")
        .arg(&bds_dir)
        .arg("--")
        .arg(&bds_exe)
        .arg(&arg_cfg);
        c
    } else {
        let mut c = Command::new(&bds_exe);
        c.current_dir(&bds_dir).arg(&arg_cfg);
        c
    };

    #[cfg(not(target_os = "linux"))]
    let mut cmd = {
        let _ = (work_dir, bwrap);
        let mut c = Command::new(&bds_exe);
        c.current_dir(&bds_dir).arg(&arg_cfg);
        c
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_clear()
        .env("APPDATA", &home_dir)
        .env("LOCALAPPDATA", &home_dir)
        .env("USERPROFILE", &home_dir)
        .env("HOME", &home_dir);

    #[cfg(target_os = "linux")]
    cmd.env("LD_LIBRARY_PATH", &bds_dir)
        .env("XDG_DATA_HOME", &home_dir)
        .env("XDG_CONFIG_HOME", &home_dir);

    #[cfg(windows)]
    if let Ok(sr) = std::env::var("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", sr);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("falha ao iniciar bedrock_server: {e}"))?;

    let limite = Duration::from_secs(timeout_seg.max(15));
    let inicio = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                return Err(format!("código de saída {:?}", status.code()));
            }
            Ok(None) => {
                if inicio.elapsed() >= limite {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("tempo limite excedido ({} s)", limite.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(format!("erro ao aguardar processo: {e}"));
            }
        }
    }
}

fn substituir_conteudo_pasta(origem: &Path, destino: &Path) -> Result<(), ErroNucleo> {
    if destino.exists() {
        fs::remove_dir_all(destino)
            .map_err(|e| ErroNucleo::io(destino.display().to_string(), e))?;
    }
    copiar_diretorio(origem, destino)
}

fn restaurar_pasta(backup: &Path, destino: &Path) -> Result<(), ErroNucleo> {
    substituir_conteudo_pasta(backup, destino)
}

struct GuardDir(PathBuf);

impl Drop for GuardDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
