//! Preparacao de instancia descartavel do Bedrock Dedicated Server (Secoes 5 e 6).
//!
//! Compartilha os arquivos do servidor oficial em modo somente leitura sem nunca
//! modifica-los, gera `server.properties` minimo em loopback, remove modulos perigosos
//! de `config/default/permissions.json` e instala os packs do addon + pack de medicao.

use std::fs;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;

use nucleo::pacote::{EstruturaPacote, carregar_manifestos};
use nucleo::{ErroNucleo, copiar_diretorio};
use serde::Serialize;

use crate::brarchive::{listar_pastas_packs, localizar_executavel_bds};

/// Modulos permitidos no BDS isolado (nunca inclui server-net nem server-admin).
pub const MODULOS_PERMITIDOS_SEGUROS: &[&str] = &[
    "@minecraft/common",
    "@minecraft/server",
    "@minecraft/server-ui",
    "@minecraft/server-gametest",
    "@minecraft/debug-utilities",
    "@minecraft/server-graphics",
];

/// Modulos explicitamente bloqueados por seguranca (Secao 6).
pub const MODULOS_PROIBIDOS: &[&str] = &["@minecraft/server-net", "@minecraft/server-admin"];

const DIRS_COMPARTILHADOS: &[&str] = &["definitions", "data", "behavior_packs", "resource_packs"];
const ARQUIVOS_COPIADOS: &[&str] = &[
    "allowlist.json",
    "packetlimitconfig.json",
    "permissions.json",
    "profanity_filter.wlist",
];

#[derive(Serialize)]
struct PackAtivo {
    pack_id: String,
    version: serde_json::Value,
}

#[derive(Serialize)]
struct PermissionsJson<'a> {
    allowed_modules: &'a [&'static str],
}

/// Instancia temporaria do BDS com limpeza segura (remove junctions/symlinks ANTES de apagar).
pub struct InstanciaBds {
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub home_dir: PathBuf,
    junctions: Vec<PathBuf>,
}

impl Drop for InstanciaBds {
    fn drop(&mut self) {
        // Remove junctions/symlinks primeiro para garantir que a pasta original do BDS nunca seja afetada
        for j in &self.junctions {
            #[cfg(windows)]
            {
                let _ = fs::remove_dir(j);
            }
            #[cfg(not(windows))]
            {
                let _ = fs::remove_file(j);
            }
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub struct PreparacaoBds {
    pub instancia: InstanciaBds,
    pub modulos_restritos_detectados: Vec<String>,
    pub usando_pack_medicao: bool,
    pub porta_v4: u16,
    pub porta_v6: u16,
}

/// Opcoes extras para preparacao do mundo BDS (Etapa 4).
#[derive(Debug, Clone, Copy, Default)]
pub struct OpcoesMundoBds<'a> {
    pub habilitar_mcstats: bool,
    pub habilitar_experimentos_beta: bool,
    pub level_dat_base: Option<&'a Path>,
}

/// Patch NBT minimo em `level.dat` para habilitar `gametest` (APIs Beta) dentro de `experiments`.
/// Idempotente e atualiza o tamanho do payload LE em `level.dat[4..8]`.
pub fn habilitar_beta_apis_em_level_dat(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.len() < 12 {
        return Err("level.dat curto demais para aplicar experimento Beta APIs".to_string());
    }
    let needle = [
        0x0A, 0x0B, 0x00, b'e', b'x', b'p', b'e', b'r', b'i', b'm', b'e', b'n', b't', b's',
    ];
    let Some(pos) = bytes.windows(needle.len()).position(|w| w == needle) else {
        return Err("compound 'experiments' não encontrado em level.dat".to_string());
    };
    let ins_pos = pos + needle.len();

    let mut out = bytes.to_vec();
    let tag_gametest = [
        0x01, 0x08, 0x00, b'g', b'a', b'm', b'e', b't', b'e', b's', b't', 0x01,
    ];
    if let Some(gt_rel) = out[ins_pos..]
        .windows(tag_gametest.len() - 1)
        .position(|w| w == &tag_gametest[..tag_gametest.len() - 1])
    {
        out[ins_pos + gt_rel + tag_gametest.len() - 1] = 0x01;
    } else {
        out.splice(ins_pos..ins_pos, tag_gametest);
    }

    for chave in [
        b"experiments_ever_used".as_slice(),
        b"saved_with_toggled_experiments".as_slice(),
    ] {
        let mut pat = Vec::with_capacity(3 + chave.len());
        pat.push(0x01);
        pat.extend_from_slice(&(chave.len() as u16).to_le_bytes());
        pat.extend_from_slice(chave);
        if let Some(kpos) = out.windows(pat.len()).position(|w| w == pat.as_slice())
            && kpos + pat.len() < out.len()
        {
            out[kpos + pat.len()] = 0x01;
        }
    }

    let payload_len = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&payload_len.to_le_bytes());
    Ok(out)
}

/// Prepara uma copia descartavel e segura do BDS para testar uma versao de um addon.
pub fn preparar_instancia_bds(
    bds_dir: &Path,
    dir_exec: &Path,
    pasta_addon: &Path,
    estrutura: &EstruturaPacote,
    pack_medicao_dir: Option<&Path>,
    max_prof_json: usize,
) -> Result<PreparacaoBds, String> {
    preparar_instancia_bds_com_opcoes(
        bds_dir,
        dir_exec,
        pasta_addon,
        estrutura,
        pack_medicao_dir,
        max_prof_json,
        OpcoesMundoBds::default(),
    )
}

/// Prepara uma copia descartavel do BDS com suporte a `.mcstats` e experimentos Beta APIs.
pub fn preparar_instancia_bds_com_opcoes(
    bds_dir: &Path,
    dir_exec: &Path,
    pasta_addon: &Path,
    estrutura: &EstruturaPacote,
    pack_medicao_dir: Option<&Path>,
    max_prof_json: usize,
    opcoes: OpcoesMundoBds<'_>,
) -> Result<PreparacaoBds, String> {
    let bds_dir = fs::canonicalize(bds_dir).unwrap_or_else(|_| bds_dir.to_path_buf());
    let bds_dir = bds_dir.as_path();

    let exe_orig = localizar_executavel_bds(bds_dir).ok_or_else(|| {
        format!(
            "executável do Bedrock Dedicated Server não encontrado em '{}'",
            bds_dir.display()
        )
    })?;

    fs::create_dir_all(dir_exec)
        .map_err(|e| format!("falha ao criar pasta da instância BDS: {e}"))?;
    let dir_exec = fs::canonicalize(dir_exec).unwrap_or_else(|_| dir_exec.to_path_buf());
    let dir_exec = dir_exec.as_path();
    let home_dir = dir_exec.join("user_home");
    fs::create_dir_all(home_dir.join("Minecraft Bedrock Server").join("logs"))
        .map_err(|e| format!("falha ao criar user_home: {e}"))?;
    fs::create_dir_all(dir_exec.join("logs").join("profiles"))
        .map_err(|e| format!("falha ao criar logs/profiles: {e}"))?;
    fs::create_dir_all(dir_exec.join("logs").join("diagnostics"))
        .map_err(|e| format!("falha ao criar logs/diagnostics: {e}"))?;

    let mut junctions = Vec::new();
    let exe_dst = dir_exec.join(exe_orig.file_name().unwrap_or_default());
    vincular_arquivo_somente_leitura(&exe_orig, &exe_dst)?;

    // No Linux, bibliotecas compartilhadas (.so) na raiz do BDS tambem podem ser necessarias
    if !cfg!(windows)
        && let Ok(entradas) = fs::read_dir(bds_dir)
    {
        for item in entradas.flatten() {
            let nome = item.file_name().to_string_lossy().into_owned();
            if nome.ends_with(".so") || nome.contains(".so.") {
                let dst = dir_exec.join(&nome);
                let _ = vincular_arquivo_somente_leitura(&item.path(), &dst);
            }
        }
    }

    for nome_dir in DIRS_COMPARTILHADOS {
        let src = bds_dir.join(nome_dir);
        if src.is_dir() {
            let dst = dir_exec.join(nome_dir);
            vincular_diretorio_somente_leitura(&src, &dst)?;
            junctions.push(dst);
        }
    }

    for arq in ARQUIVOS_COPIADOS {
        let src = bds_dir.join(arq);
        if src.is_file() {
            let _ = fs::copy(&src, dir_exec.join(arq));
        }
    }

    // Endurece permissions.json: remove @minecraft/server-admin e nunca permite @minecraft/server-net
    let perm_dir = dir_exec.join("config").join("default");
    fs::create_dir_all(&perm_dir)
        .map_err(|e| format!("falha ao criar config/default no BDS: {e}"))?;
    let perm_json = serde_json::to_vec_pretty(&PermissionsJson {
        allowed_modules: MODULOS_PERMITIDOS_SEGUROS,
    })
    .map_err(|e| format!("erro ao serializar permissions.json: {e}"))?;
    fs::write(perm_dir.join("permissions.json"), perm_json)
        .map_err(|e| format!("erro ao gravar permissions.json: {e}"))?;

    let (porta_v4, porta_v6) = reservar_portas_loopback();
    let props = gerar_server_properties_com_opcoes(porta_v4, porta_v6, opcoes.habilitar_mcstats);
    fs::write(dir_exec.join("server.properties"), props)
        .map_err(|e| format!("erro ao gravar server.properties: {e}"))?;

    // Cria estrutura do mundo isolado (mundo plano, comandos ligados, packs apenas deste addon)
    let world_dir = dir_exec.join("worlds").join("Bedrock level");
    let world_bp = world_dir.join("behavior_packs");
    let world_rp = world_dir.join("resource_packs");
    fs::create_dir_all(&world_bp).map_err(|e| format!("erro ao criar behavior_packs: {e}"))?;
    fs::create_dir_all(&world_rp).map_err(|e| format!("erro ao criar resource_packs: {e}"))?;
    if let Some(base_ld) = opcoes.level_dat_base
        && base_ld.is_file()
    {
        let raw = fs::read(base_ld).map_err(|e| format!("erro ao ler level.dat base: {e}"))?;
        let final_bytes = if opcoes.habilitar_experimentos_beta {
            habilitar_beta_apis_em_level_dat(&raw)?
        } else {
            raw
        };
        fs::write(world_dir.join("level.dat"), final_bytes)
            .map_err(|e| format!("erro ao gravar level.dat: {e}"))?;
    }

    let manifestos = carregar_manifestos(pasta_addon, estrutura, max_prof_json)
        .map_err(|e| format!("falha ao ler manifestos para teste BDS: {e}"))?;
    let pastas_pack = listar_pastas_packs(estrutura);

    let mut bps_ativos = Vec::new();
    let mut rps_ativos = Vec::new();
    let mut modulos_restritos_detectados = Vec::new();

    for (idx, (man, rel)) in manifestos.iter().zip(pastas_pack.iter()).enumerate() {
        for dep in &man.dependencias {
            if let Some(m) = &dep.module_name
                && MODULOS_PROIBIDOS.contains(&m.as_str())
                && !modulos_restritos_detectados.contains(m)
            {
                modulos_restritos_detectados.push(m.clone());
            }
        }

        let src = if rel.is_empty() {
            pasta_addon.to_path_buf()
        } else {
            pasta_addon.join(rel)
        };
        let eh_rp = man.modulos.iter().any(|m| m.tipo == "resources");
        let eh_bp = man
            .modulos
            .iter()
            .any(|m| m.tipo == "data" || m.tipo == "script");

        if eh_bp {
            let dst = world_bp.join(format!("addon_bp_{idx:03}"));
            copiar_diretorio(&src, &dst).map_err(|e: ErroNucleo| e.to_string())?;
            bps_ativos.push(PackAtivo {
                pack_id: man.uuid.clone(),
                version: man.versao.clone(),
            });
        } else if eh_rp {
            let dst = world_rp.join(format!("addon_rp_{idx:03}"));
            copiar_diretorio(&src, &dst).map_err(|e: ErroNucleo| e.to_string())?;
            rps_ativos.push(PackAtivo {
                pack_id: man.uuid.clone(),
                version: man.versao.clone(),
            });
        }
    }

    // Instala pack de medicao proprio (coleta EntityTypes, BlockTypes e ItemTypes)
    let mut usando_pack_medicao = false;
    if let Some(pm_dir) = pack_medicao_dir
        && pm_dir.join("manifest.json").is_file()
    {
        let dst_pm = world_bp.join("optishit_medicao");
        copiar_diretorio(pm_dir, &dst_pm).map_err(|e: ErroNucleo| e.to_string())?;
        if let Ok(pm_man) = nucleo::pacote::manifesto::ler_manifesto(
            &dst_pm.join("manifest.json"),
            "optishit_medicao/manifest.json",
            max_prof_json,
        ) {
            bps_ativos.push(PackAtivo {
                pack_id: pm_man.uuid,
                version: pm_man.versao,
            });
            usando_pack_medicao = true;
        }
    }

    let bp_json = serde_json::to_vec_pretty(&bps_ativos)
        .map_err(|e| format!("erro ao serializar world_behavior_packs.json: {e}"))?;
    let rp_json = serde_json::to_vec_pretty(&rps_ativos)
        .map_err(|e| format!("erro ao serializar world_resource_packs.json: {e}"))?;
    fs::write(world_dir.join("world_behavior_packs.json"), bp_json)
        .map_err(|e| format!("erro ao gravar world_behavior_packs.json: {e}"))?;
    fs::write(world_dir.join("world_resource_packs.json"), rp_json)
        .map_err(|e| format!("erro ao gravar world_resource_packs.json: {e}"))?;

    Ok(PreparacaoBds {
        instancia: InstanciaBds {
            dir: dir_exec.to_path_buf(),
            exe: exe_dst,
            home_dir,
            junctions,
        },
        modulos_restritos_detectados,
        usando_pack_medicao,
        porta_v4,
        porta_v6,
    })
}

/// Gera `server.properties` com as configuracoes minimas e seguras das Secoes 5 e 6.
pub fn gerar_server_properties(porta_v4: u16, porta_v6: u16) -> String {
    gerar_server_properties_com_opcoes(porta_v4, porta_v6, false)
}

/// Gera `server.properties` com opcao de captura automatica `.mcstats`.
pub fn gerar_server_properties_com_opcoes(
    porta_v4: u16,
    porta_v6: u16,
    habilitar_mcstats: bool,
) -> String {
    let diag = if habilitar_mcstats { "true" } else { "false" };
    format!(
        "server-name=Optishit Test Server\n\
gamemode=survival\n\
difficulty=easy\n\
allow-cheats=true\n\
max-players=2\n\
online-mode=false\n\
server-ip=127.0.0.1\n\
server-port={porta_v4}\n\
server-portv6={porta_v6}\n\
enable-lan-visibility=false\n\
view-distance=5\n\
tick-distance=4\n\
player-idle-timeout=0\n\
max-threads=2\n\
level-name=Bedrock level\n\
level-type=FLAT\n\
content-log-file-enabled=false\n\
content-log-console-output-enabled=true\n\
content-log-level=info\n\
emit-server-telemetry=false\n\
diagnostics-capture-auto-start={diag}\n\
script-watchdog-enable=true\n\
script-watchdog-enable-exception-handling=true\n\
script-watchdog-enable-shutdown=true\n\
script-watchdog-hang-exception=true\n\
script-watchdog-hang-threshold=10000\n\
script-watchdog-spike-threshold=100\n\
script-watchdog-slow-threshold=10\n\
script-watchdog-memory-warning=100\n\
script-watchdog-memory-limit=250\n"
    )
}

fn reservar_portas_loopback() -> (u16, u16) {
    let p1 = UdpSocket::bind("127.0.0.1:0")
        .and_then(|s| s.local_addr())
        .map(|a| a.port())
        .unwrap_or(19134);
    let p2 = UdpSocket::bind("127.0.0.1:0")
        .and_then(|s| s.local_addr())
        .map(|a| a.port())
        .unwrap_or(p1.saturating_add(1));
    (p1, if p2 == p1 { p1.saturating_add(1) } else { p2 })
}

fn vincular_arquivo_somente_leitura(src: &Path, dst: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        let src_abs = fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
        std::os::unix::fs::symlink(&src_abs, dst)
            .map_err(|e| format!("falha ao criar symlink para '{}': {e}", src_abs.display()))
    }
    #[cfg(not(unix))]
    {
        if fs::hard_link(src, dst).is_ok() {
            return Ok(());
        }
        fs::copy(src, dst)
            .map(|_| ())
            .map_err(|e| format!("falha ao copiar '{}': {e}", src.display()))
    }
}

fn vincular_diretorio_somente_leitura(src: &Path, dst: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let status = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(dst)
            .arg(src)
            .status()
            .map_err(|e| format!("falha ao criar junction para '{}': {e}", src.display()))?;
        if !status.success() {
            return Err(format!("mklink /J falhou para '{}'", src.display()));
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        let src_abs = fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
        std::os::unix::fs::symlink(&src_abs, dst)
            .map_err(|e| format!("falha ao criar symlink para '{}': {e}", src_abs.display()))
    }
}
