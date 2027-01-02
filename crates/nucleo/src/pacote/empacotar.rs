//! Empacotamento final via 7-Zip (somente Deflate, nivel 9) e verificacao por reabertura.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::pacote::{EstruturaPacote, extrair_pacote};
use crate::{ErroNucleo, Limites, PastaGuard, copiar_diretorio, criar_pasta_trabalho_interna};

/// Empacota `pasta_staging` em `saida` usando o executavel `sete_zip` configurado,
/// preservando a estrutura original (`.mcpack`, `.mcaddon` com pastas ou `.mcaddon` com `.mcpack`),
/// e reabre o zip resultante comparando todos os arquivos byte a byte.
pub fn empacotar_e_verificar(
    pasta_staging: &Path,
    estrutura: &EstruturaPacote,
    saida: &Path,
    sete_zip: &Path,
    pasta_temp_base: &Path,
    limites: &Limites,
) -> Result<u64, ErroNucleo> {
    empacotar_e_verificar_com_opcoes(
        pasta_staging,
        estrutura,
        saida,
        sete_zip,
        pasta_temp_base,
        limites,
        false,
    )
}

/// Empacota `pasta_staging` em `saida` com Deflate nivel 9 (ou `-mfb=258 -mpass=15` no modo `maximo`),
/// sempre em single-thread (`-mmt=off`), e reabre comparando byte a byte.
pub fn empacotar_e_verificar_com_opcoes(
    pasta_staging: &Path,
    estrutura: &EstruturaPacote,
    saida: &Path,
    sete_zip: &Path,
    pasta_temp_base: &Path,
    limites: &Limites,
    maximo: bool,
) -> Result<u64, ErroNucleo> {
    let saida_abs = if saida.is_absolute() {
        saida.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| ErroNucleo::io("current_dir", e))?
            .join(saida)
    };

    if let Some(pai) = saida_abs.parent() {
        fs::create_dir_all(pai).map_err(|e| ErroNucleo::io(pai.display().to_string(), e))?;
    }
    if saida_abs.exists() {
        fs::remove_file(&saida_abs)
            .map_err(|e| ErroNucleo::io(saida_abs.display().to_string(), e))?;
    }

    match estrutura {
        EstruturaPacote::McpackUnico | EstruturaPacote::McaddonPastas { .. } => {
            crate::etapas::brarchive::remover_dirs_vazios(pasta_staging)?;
            executar_7z_deflate(sete_zip, pasta_staging, &saida_abs, maximo)?;
        }
        EstruturaPacote::McaddonComMcpacks { subpacks } => {
            let repack_dir = criar_pasta_trabalho_interna(pasta_temp_base, "repack")?;
            let _guard = PastaGuard(repack_dir.clone());

            // Copia arquivos extras que nao sao da pasta temporaria __mcpack_extraidos
            let pastas_internas: HashSet<&str> = ["__mcpack_extraidos"].into_iter().collect();
            copiar_exceto_topo(pasta_staging, &repack_dir, &pastas_internas)?;

            // Reempacota cada subpack no caminho relativo original
            for sub in subpacks {
                let pasta_sub = pasta_staging.join(&sub.pasta_extraida);
                let destino_mcpack = repack_dir.join(&sub.caminho_mcpack);
                if let Some(pai) = destino_mcpack.parent() {
                    fs::create_dir_all(pai)
                        .map_err(|e| ErroNucleo::io(pai.display().to_string(), e))?;
                }
                crate::etapas::brarchive::remover_dirs_vazios(&pasta_sub)?;
                executar_7z_deflate(sete_zip, &pasta_sub, &destino_mcpack, maximo)?;
            }

            crate::etapas::brarchive::remover_dirs_vazios(&repack_dir)?;
            executar_7z_deflate(sete_zip, &repack_dir, &saida_abs, maximo)?;
        }
    }

    // Verifica reabrindo o zip final com o mesmo extrator seguro.
    // Desabilita apenas a razao de compressao na reabertura do proprio arquivo recem-gerado
    // para que arquivos legitimos muito comprimiveis (ex.: .mcstructure) nao gerem falso positivo
    // quando o 7-Zip -mx=9 comprime melhor que o zip de entrada.
    let mut limites_reabertura = limites.clone();
    limites_reabertura.max_proporcao_zip = u64::MAX;
    let verify_dir = criar_pasta_trabalho_interna(pasta_temp_base, "verify-zip")?;
    let _guard_v = PastaGuard(verify_dir.clone());
    let reaberto = extrair_pacote(&saida_abs, &verify_dir, &limites_reabertura).map_err(|e| {
        ErroNucleo::VerificacaoFalhou(format!("zip final não pôde ser reaberto: {e}"))
    })?;

    crate::verificar::comparar_diretorios_byte_a_byte(pasta_staging, &reaberto.pasta_raiz)
        .map_err(|e| {
            ErroNucleo::VerificacaoFalhou(format!(
                "conteúdo reaberto do zip final difere do esperado: {e}"
            ))
        })?;

    let tam = fs::metadata(&saida_abs)
        .map_err(|e| ErroNucleo::io(saida_abs.display().to_string(), e))?
        .len();
    Ok(tam)
}

fn executar_7z_deflate(
    sete_zip: &Path,
    dir_origem: &Path,
    saida_abs: &Path,
    maximo: bool,
) -> Result<(), ErroNucleo> {
    let saida_str = saida_abs.to_str().ok_or_else(|| {
        ErroNucleo::Empacotamento("caminho de saída contém caracteres não-UTF-8".to_string())
    })?;

    // Sem shell: argumentos passados diretamente ao processo.
    // `-mmt=off` mantem o uso de memoria baixo (uma thread) para maquinas de 2 GB.
    let mut cmd = Command::new(sete_zip);
    cmd.current_dir(dir_origem)
        .args(["a", "-tzip", "-mm=Deflate", "-mx=9", "-mtc=off"]);
    if maximo {
        cmd.args(["-mfb=258", "-mpass=15"]);
    }
    let output = cmd
        .args(["-mmt=off", "--", saida_str, "."])
        .output()
        .map_err(|e| {
            ErroNucleo::Empacotamento(format!(
                "falha ao executar 7-Zip ('{}'): {e}",
                sete_zip.display()
            ))
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(ErroNucleo::Empacotamento(format!(
            "7-Zip retornou status {:?}: {} {}",
            output.status.code(),
            stderr.trim(),
            stdout.trim()
        )));
    }
    Ok(())
}

fn copiar_exceto_topo(
    origem: &Path,
    destino: &Path,
    ignorar_topo: &HashSet<&str>,
) -> Result<(), ErroNucleo> {
    let entradas =
        fs::read_dir(origem).map_err(|e| ErroNucleo::io(origem.display().to_string(), e))?;
    for item in entradas {
        let item = item.map_err(|e| ErroNucleo::io(origem.display().to_string(), e))?;
        let nome = item.file_name();
        if let Some(s) = nome.to_str()
            && ignorar_topo.contains(s)
        {
            continue;
        }
        let tipo = item
            .file_type()
            .map_err(|e| ErroNucleo::io(item.path().display().to_string(), e))?;
        let src = item.path();
        let dst = destino.join(&nome);
        if tipo.is_dir() {
            copiar_diretorio(&src, &dst)?;
        } else if tipo.is_file() {
            fs::copy(&src, &dst)
                .map_err(|e| ErroNucleo::io(format!("copiar {}", dst.display()), e))?;
        }
    }
    Ok(())
}
