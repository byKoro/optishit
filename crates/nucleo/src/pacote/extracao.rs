//! Extracao segura de arquivos `.mcpack` e `.mcaddon` com limites rigidos (Secao 6).

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::{ErroNucleo, Limites};

const ASSINATURA_ZIP_LOCAL: [u8; 4] = [b'P', b'K', 3, 4];
const ASSINATURA_ZIP_VAZIO: [u8; 4] = [b'P', b'K', 5, 6];
const TAMANHO_BUFFER: usize = 16 * 1024;
const LIMITE_INICIAL_PROPORCAO: u64 = 64 * 1024;
/// Limite minimo por entrada para checagem de proporcao individual, evitando falsos positivos
/// em arquivos `.mcstructure` esparsos dentro de pacotes legitimos maiores.
const LIMITE_INICIAL_PROPORCAO_ENTRADA: u64 = 2 * 1024 * 1024;
const MODO_UNIX_TIPO_MASCARA: u32 = 0o170000;
const MODO_UNIX_SYMLINK: u32 = 0o120000;

const NOMES_RESERVADOS_WINDOWS: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Informacoes sobre um `.mcpack` interno encontrado em um `.mcaddon`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubpackInterno {
    /// Caminho relativo original do `.mcpack` dentro do `.mcaddon` (ex.: `packs/meu_rp.mcpack`).
    pub caminho_mcpack: String,
    /// Pasta relativa dentro da raiz extraida onde o `.mcpack` foi descompactado.
    pub pasta_extraida: String,
}

/// Estrutura detectada pelo conteudo do zip (nunca apenas pela extensao).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum EstruturaPacote {
    /// Unico pack com `manifest.json` na raiz.
    McpackUnico,
    /// Multiplas pastas de packs contendo `manifest.json`.
    McaddonPastas { pastas_pack: Vec<String> },
    /// `.mcaddon` contendo arquivos `.mcpack` internos.
    McaddonComMcpacks { subpacks: Vec<SubpackInterno> },
}

/// Resultado de uma extracao validada.
#[derive(Debug, Clone)]
pub struct PacoteExtraido {
    pub pasta_raiz: PathBuf,
    pub estrutura: EstruturaPacote,
    pub bytes_extraidos: u64,
    pub arquivos_extraidos: usize,
}

/// Orcamento compartilhado entre o zip externo e eventuais `.mcpack` internos.
struct OrcamentoExtracao {
    bytes_extraidos: u64,
    arquivos: usize,
    tamanho_arquivo_raiz: u64,
}

/// Verifica a assinatura binaria do zip antes de tentar abrir.
pub fn verificar_assinatura_zip(caminho: &Path) -> Result<u64, ErroNucleo> {
    let meta =
        fs::metadata(caminho).map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
    if !meta.is_file() {
        return Err(ErroNucleo::FormatoInvalido(
            "entrada não é um arquivo regular".to_string(),
        ));
    }
    let tamanho = meta.len();
    if tamanho < 4 {
        return Err(ErroNucleo::FormatoInvalido(
            "arquivo pequeno demais para ser um .mcpack/.mcaddon válido".to_string(),
        ));
    }
    let mut file =
        File::open(caminho).map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
    let mut cabecalho = [0u8; 4];
    file.read_exact(&mut cabecalho)
        .map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
    if cabecalho != ASSINATURA_ZIP_LOCAL && cabecalho != ASSINATURA_ZIP_VAZIO {
        return Err(ErroNucleo::FormatoInvalido(
            "conteúdo não possui assinatura de arquivo zip (.mcpack/.mcaddon)".to_string(),
        ));
    }
    Ok(tamanho)
}

/// Extrai um `.mcpack` ou `.mcaddon` de forma segura para `destino` (que deve ser uma pasta nova).
pub fn extrair_pacote(
    arquivo: &Path,
    destino: &Path,
    limites: &Limites,
) -> Result<PacoteExtraido, ErroNucleo> {
    let tamanho_raiz = verificar_assinatura_zip(arquivo)?;
    fs::create_dir_all(destino).map_err(|e| ErroNucleo::io(destino.display().to_string(), e))?;

    let mut orcamento = OrcamentoExtracao {
        bytes_extraidos: 0,
        arquivos: 0,
        tamanho_arquivo_raiz: tamanho_raiz,
    };

    extrair_zip_para_pasta(arquivo, destino, tamanho_raiz, limites, &mut orcamento)?;

    let estrutura = if destino.join("manifest.json").is_file() {
        // Verifica se ha .mcpack interno inesperado (nao permitimos aninhamento > limite)
        let mcpacks_internos = listar_arquivos_mcpack(destino)?;
        if !mcpacks_internos.is_empty() {
            return Err(ErroNucleo::FormatoInvalido(
                "pack único contém arquivos .mcpack aninhados inesperados".to_string(),
            ));
        }
        EstruturaPacote::McpackUnico
    } else {
        let mcpacks_internos = listar_arquivos_mcpack(destino)?;
        if !mcpacks_internos.is_empty() {
            if limites.max_profundidade_mcpack == 0 {
                return Err(ErroNucleo::LimiteExcedido(
                    "profundidade de .mcpack interno excede o limite configurado (0)".to_string(),
                ));
            }
            let subpacks =
                extrair_mcpacks_internos(destino, &mcpacks_internos, limites, &mut orcamento)?;
            EstruturaPacote::McaddonComMcpacks { subpacks }
        } else {
            let pastas_pack = encontrar_pastas_com_manifesto(destino)?;
            if pastas_pack.is_empty() {
                return Err(ErroNucleo::FormatoInvalido(
                    "nenhum manifest.json encontrado dentro do pacote".to_string(),
                ));
            }
            EstruturaPacote::McaddonPastas { pastas_pack }
        }
    };

    Ok(PacoteExtraido {
        pasta_raiz: destino.to_path_buf(),
        estrutura,
        bytes_extraidos: orcamento.bytes_extraidos,
        arquivos_extraidos: orcamento.arquivos,
    })
}

fn extrair_mcpacks_internos(
    destino: &Path,
    mcpacks: &[String],
    limites: &Limites,
    orcamento: &mut OrcamentoExtracao,
) -> Result<Vec<SubpackInterno>, ErroNucleo> {
    let pasta_subpacks_rel = "__mcpack_extraidos";
    let pasta_subpacks_abs = destino.join(pasta_subpacks_rel);
    fs::create_dir_all(&pasta_subpacks_abs)
        .map_err(|e| ErroNucleo::io(pasta_subpacks_abs.display().to_string(), e))?;

    let mut subpacks = Vec::with_capacity(mcpacks.len());
    for (idx, rel) in mcpacks.iter().enumerate() {
        let caminho_abs = destino.join(rel);
        let tam_sub = verificar_assinatura_zip(&caminho_abs)?;
        let nome_sub = format!("subpack_{idx:03}");
        let pasta_sub_abs = pasta_subpacks_abs.join(&nome_sub);
        fs::create_dir_all(&pasta_sub_abs)
            .map_err(|e| ErroNucleo::io(pasta_sub_abs.display().to_string(), e))?;

        extrair_zip_para_pasta(&caminho_abs, &pasta_sub_abs, tam_sub, limites, orcamento)?;

        // Bloqueia segundo nivel de .mcpack interno
        let sub_aninhados = listar_arquivos_mcpack(&pasta_sub_abs)?;
        if !sub_aninhados.is_empty() && limites.max_profundidade_mcpack <= 1 {
            return Err(ErroNucleo::LimiteExcedido(
                "encontrado .mcpack aninhado além da profundidade máxima permitida (1)".to_string(),
            ));
        }

        if !pasta_sub_abs.join("manifest.json").is_file() {
            return Err(ErroNucleo::FormatoInvalido(format!(
                "subpack '{rel}' não possui manifest.json na raiz"
            )));
        }

        // Remove o binario .mcpack bruto apos extracao validada para evitar duplicacao nas etapas
        fs::remove_file(&caminho_abs)
            .map_err(|e| ErroNucleo::io(caminho_abs.display().to_string(), e))?;

        subpacks.push(SubpackInterno {
            caminho_mcpack: rel.clone(),
            pasta_extraida: format!("{pasta_subpacks_rel}/{nome_sub}"),
        });
    }

    Ok(subpacks)
}

fn extrair_zip_para_pasta(
    arquivo: &Path,
    destino: &Path,
    tamanho_este_zip: u64,
    limites: &Limites,
    orcamento: &mut OrcamentoExtracao,
) -> Result<(), ErroNucleo> {
    let file = File::open(arquivo).map_err(|e| ErroNucleo::io(arquivo.display().to_string(), e))?;
    let mut archive = ZipArchive::new(file).map_err(|e| {
        ErroNucleo::Zip(format!(
            "não foi possível abrir '{}': {e}",
            arquivo.display()
        ))
    })?;

    let mut caminhos_arquivos_lower = HashSet::<String>::new();
    let mut caminhos_dirs_lower = HashSet::<String>::new();
    let mut buffer = vec![0u8; TAMANHO_BUFFER];

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| ErroNucleo::Zip(format!("entrada #{i} inválida: {e}")))?;

        let nome_bruto = entry
            .name()
            .map_err(|e| ErroNucleo::Zip(format!("nome inválido na entrada #{i}: {e}")))?
            .into_owned();

        if entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|m| (m & MODO_UNIX_TIPO_MASCARA) == MODO_UNIX_SYMLINK)
        {
            return Err(ErroNucleo::Seguranca(format!(
                "link simbólico recusado no zip: '{nome_bruto}'"
            )));
        }

        let eh_diretorio =
            entry.is_dir() || nome_bruto.ends_with('/') || nome_bruto.ends_with('\\');
        let caminho_rel_norm = validar_caminho_entrada(&nome_bruto, eh_diretorio)?;

        if entry.enclosed_name().is_none() {
            return Err(ErroNucleo::Seguranca(format!(
                "caminho inseguro recusado no zip: '{nome_bruto}'"
            )));
        }

        if caminho_rel_norm.is_empty() {
            continue;
        }

        // Evita colisao de maiusculas/minusculas (Windows x Linux) e arquivo x pasta
        let lower = caminho_rel_norm.to_ascii_lowercase();
        if eh_diretorio {
            if caminhos_arquivos_lower.contains(&lower) {
                return Err(ErroNucleo::Seguranca(format!(
                    "colisão entre arquivo e pasta no zip: '{caminho_rel_norm}'"
                )));
            }
            caminhos_dirs_lower.insert(lower);
            let destino_dir = destino.join(&caminho_rel_norm);
            fs::create_dir_all(&destino_dir)
                .map_err(|e| ErroNucleo::io(destino_dir.display().to_string(), e))?;
            continue;
        }

        // Verifica segmentos pais contra arquivos existentes
        let partes: Vec<&str> = caminho_rel_norm.split('/').collect();
        for depth in 1..partes.len() {
            let pai_lower = partes[..depth].join("/").to_ascii_lowercase();
            if caminhos_arquivos_lower.contains(&pai_lower) {
                return Err(ErroNucleo::Seguranca(format!(
                    "colisão entre arquivo e pasta pai no zip: '{caminho_rel_norm}'"
                )));
            }
            caminhos_dirs_lower.insert(pai_lower);
        }

        if caminhos_dirs_lower.contains(&lower) || !caminhos_arquivos_lower.insert(lower) {
            return Err(ErroNucleo::Seguranca(format!(
                "colisão de nomes ignorando maiúsculas/minúsculas no zip: '{caminho_rel_norm}'"
            )));
        }

        orcamento.arquivos += 1;
        if orcamento.arquivos > limites.max_arquivos {
            return Err(ErroNucleo::LimiteExcedido(format!(
                "quantidade de arquivos excedeu o limite ({})",
                limites.max_arquivos
            )));
        }

        let destino_arq = destino.join(&caminho_rel_norm);
        if let Some(pai) = destino_arq.parent() {
            fs::create_dir_all(pai).map_err(|e| ErroNucleo::io(pai.display().to_string(), e))?;
        }

        let comprimido_entrada = entry.compressed_size();
        let mut saida = File::create(&destino_arq)
            .map_err(|e| ErroNucleo::io(destino_arq.display().to_string(), e))?;
        let mut bytes_entrada = 0u64;

        loop {
            let lidos = entry.read(&mut buffer).map_err(|e| {
                ErroNucleo::Zip(format!("falha ao extrair '{caminho_rel_norm}': {e}"))
            })?;
            if lidos == 0 {
                break;
            }
            let lidos_u64 = lidos as u64;
            bytes_entrada = bytes_entrada.saturating_add(lidos_u64);
            orcamento.bytes_extraidos = orcamento.bytes_extraidos.saturating_add(lidos_u64);

            if bytes_entrada > limites.max_bytes_por_arquivo {
                return Err(ErroNucleo::LimiteExcedido(format!(
                    "arquivo '{caminho_rel_norm}' excedeu o limite por arquivo ({} bytes)",
                    limites.max_bytes_por_arquivo
                )));
            }
            if orcamento.bytes_extraidos > limites.max_bytes_descompactados {
                return Err(ErroNucleo::LimiteExcedido(format!(
                    "tamanho total extraído excedeu o limite ({} bytes)",
                    limites.max_bytes_descompactados
                )));
            }
            if bytes_entrada > LIMITE_INICIAL_PROPORCAO_ENTRADA
                && (comprimido_entrada == 0
                    || bytes_entrada > comprimido_entrada.saturating_mul(limites.max_proporcao_zip))
            {
                return Err(ErroNucleo::LimiteExcedido(format!(
                    "possível bomba de zip em '{caminho_rel_norm}' (proporção acima de {}:1)",
                    limites.max_proporcao_zip
                )));
            }
            if orcamento.bytes_extraidos > LIMITE_INICIAL_PROPORCAO {
                let ref_tam = orcamento.tamanho_arquivo_raiz.min(tamanho_este_zip);
                if ref_tam == 0
                    || orcamento.bytes_extraidos > ref_tam.saturating_mul(limites.max_proporcao_zip)
                {
                    return Err(ErroNucleo::LimiteExcedido(format!(
                        "possível bomba de zip no pacote total (proporção acima de {}:1)",
                        limites.max_proporcao_zip
                    )));
                }
            }

            saida
                .write_all(&buffer[..lidos])
                .map_err(|e| ErroNucleo::io(destino_arq.display().to_string(), e))?;
        }
    }

    Ok(())
}

/// Valida um caminho vindo do zip e devolve a versao normalizada com `/`.
pub fn validar_caminho_entrada(nome_bruto: &str, eh_diretorio: bool) -> Result<String, ErroNucleo> {
    if nome_bruto.is_empty() {
        return Err(ErroNucleo::Seguranca(
            "entrada com nome vazio no zip".to_string(),
        ));
    }
    if nome_bruto.contains('\0') {
        return Err(ErroNucleo::Seguranca(
            "entrada com byte nulo recusada no zip".to_string(),
        ));
    }

    // Rejeita caminhos absolutos com barra inicial ou letra de unidade
    if nome_bruto.starts_with('/') || nome_bruto.starts_with('\\') {
        return Err(ErroNucleo::Seguranca(format!(
            "caminho absoluto recusado no zip: '{nome_bruto}'"
        )));
    }
    let bytes = nome_bruto.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(ErroNucleo::Seguranca(format!(
            "letra de unidade recusada no zip: '{nome_bruto}'"
        )));
    }

    let normalizado = nome_bruto.replace('\\', "/");
    let mut segmentos = Vec::new();
    for seg in normalizado.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(ErroNucleo::Seguranca(format!(
                "travessia de diretório ('..') recusada no zip: '{nome_bruto}'"
            )));
        }
        if seg.contains(':') {
            return Err(ErroNucleo::Seguranca(format!(
                "caractere ':' recusado no caminho do zip: '{nome_bruto}'"
            )));
        }
        if eh_nome_reservado_windows(seg) {
            return Err(ErroNucleo::Seguranca(format!(
                "nome reservado do Windows recusado no zip: '{nome_bruto}'"
            )));
        }
        segmentos.push(seg);
    }

    if segmentos.is_empty() && !eh_diretorio {
        return Err(ErroNucleo::Seguranca(format!(
            "caminho de arquivo inválido no zip: '{nome_bruto}'"
        )));
    }

    Ok(segmentos.join("/"))
}

fn eh_nome_reservado_windows(segmento: &str) -> bool {
    let limpo = segmento.trim_end_matches([' ', '.']);
    let base = limpo.split('.').next().unwrap_or(limpo);
    let upper = base.to_ascii_uppercase();
    NOMES_RESERVADOS_WINDOWS.contains(&upper.as_str())
}

fn listar_arquivos_mcpack(raiz: &Path) -> Result<Vec<String>, ErroNucleo> {
    let mut encontrados = Vec::new();
    listar_mcpack_rec(raiz, raiz, &mut encontrados)?;
    encontrados.sort();
    Ok(encontrados)
}

fn listar_mcpack_rec(raiz: &Path, atual: &Path, saida: &mut Vec<String>) -> Result<(), ErroNucleo> {
    let entradas =
        fs::read_dir(atual).map_err(|e| ErroNucleo::io(atual.display().to_string(), e))?;
    for item in entradas {
        let item = item.map_err(|e| ErroNucleo::io(atual.display().to_string(), e))?;
        let tipo = item
            .file_type()
            .map_err(|e| ErroNucleo::io(item.path().display().to_string(), e))?;
        let caminho = item.path();
        if tipo.is_dir() {
            listar_mcpack_rec(raiz, &caminho, saida)?;
        } else if tipo.is_file() {
            let eh_mcpack = caminho
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("mcpack"));
            if eh_mcpack {
                let rel = caminho
                    .strip_prefix(raiz)
                    .map_err(|_| {
                        ErroNucleo::FormatoInvalido(
                            "falha ao calcular caminho relativo".to_string(),
                        )
                    })?
                    .to_string_lossy()
                    .replace('\\', "/");
                saida.push(rel);
            }
        }
    }
    Ok(())
}

fn encontrar_pastas_com_manifesto(raiz: &Path) -> Result<Vec<String>, ErroNucleo> {
    let mut pastas = Vec::new();
    encontrar_manifestos_rec(raiz, raiz, 0, &mut pastas)?;
    pastas.sort();
    Ok(pastas)
}

fn encontrar_manifestos_rec(
    raiz: &Path,
    atual: &Path,
    profundidade: usize,
    pastas: &mut Vec<String>,
) -> Result<(), ErroNucleo> {
    if profundidade > 4 {
        return Ok(());
    }
    let entradas =
        fs::read_dir(atual).map_err(|e| ErroNucleo::io(atual.display().to_string(), e))?;
    for item in entradas {
        let item = item.map_err(|e| ErroNucleo::io(atual.display().to_string(), e))?;
        let tipo = item
            .file_type()
            .map_err(|e| ErroNucleo::io(item.path().display().to_string(), e))?;
        if tipo.is_dir() {
            let caminho = item.path();
            if caminho.join("manifest.json").is_file() {
                let rel = caminho
                    .strip_prefix(raiz)
                    .map_err(|_| {
                        ErroNucleo::FormatoInvalido(
                            "falha ao calcular caminho relativo".to_string(),
                        )
                    })?
                    .to_string_lossy()
                    .replace('\\', "/");
                pastas.push(rel);
            } else {
                encontrar_manifestos_rec(raiz, &caminho, profundidade + 1, pastas)?;
            }
        }
    }
    Ok(())
}
