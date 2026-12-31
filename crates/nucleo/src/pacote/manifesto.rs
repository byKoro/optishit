//! Leitura e validacao de `manifest.json` e deteccao de packs do Marketplace/criptografados.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ErroNucleo;
use crate::pacote::EstruturaPacote;

/// Assinatura de `contents.json` criptografado do Bedrock Marketplace (uint32 LE em offset 4).
const MAGIC_CONTENTS_CRIPTOGRAFADO_LE: [u8; 4] = [0xFC, 0xB9, 0xCF, 0x9B];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuloManifesto {
    pub tipo: String,
    pub uuid: String,
    pub versao: Value,
    pub entry: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependenciaManifesto {
    pub uuid: Option<String>,
    pub module_name: Option<String>,
    pub versao: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestoInfo {
    /// Caminho relativo do `manifest.json` dentro da pasta extraida.
    pub caminho: String,
    pub nome: String,
    pub uuid: String,
    pub versao: Value,
    pub min_engine_version: Option<Value>,
    pub modulos: Vec<ModuloManifesto>,
    pub dependencias: Vec<DependenciaManifesto>,
}

/// Carrega e valida todos os manifestos encontrados segundo a estrutura do pacote.
/// Recusa packs criptografados ou com sinais de protecao do Marketplace.
pub fn carregar_manifestos(
    pasta_raiz: &Path,
    estrutura: &EstruturaPacote,
    max_profundidade_json: usize,
) -> Result<Vec<ManifestoInfo>, ErroNucleo> {
    let caminhos_pastas: Vec<String> = match estrutura {
        EstruturaPacote::McpackUnico => vec![String::new()],
        EstruturaPacote::McaddonPastas { pastas_pack } => pastas_pack.clone(),
        EstruturaPacote::McaddonComMcpacks { subpacks } => {
            subpacks.iter().map(|s| s.pasta_extraida.clone()).collect()
        }
    };

    let mut manifestos = Vec::with_capacity(caminhos_pastas.len());
    for pasta_rel in caminhos_pastas {
        let pasta_pack = if pasta_rel.is_empty() {
            pasta_raiz.to_path_buf()
        } else {
            pasta_raiz.join(&pasta_rel)
        };
        verificar_nao_marketplace(&pasta_pack, &pasta_rel)?;
        let caminho_manifesto = pasta_pack.join("manifest.json");
        let rel_manifesto = if pasta_rel.is_empty() {
            "manifest.json".to_string()
        } else {
            format!("{pasta_rel}/manifest.json")
        };
        let info = ler_manifesto(&caminho_manifesto, &rel_manifesto, max_profundidade_json)?;
        manifestos.push(info);
    }

    Ok(manifestos)
}

fn verificar_nao_marketplace(pasta_pack: &Path, rotulo: &str) -> Result<(), ErroNucleo> {
    let contents = pasta_pack.join("contents.json");
    if contents.is_file() {
        let bytes =
            fs::read(&contents).map_err(|e| ErroNucleo::io(contents.display().to_string(), e))?;
        if bytes.len() >= 8 && bytes[4..8] == MAGIC_CONTENTS_CRIPTOGRAFADO_LE {
            return Err(ErroNucleo::MarketplaceDetectado(format!(
                "contents.json criptografado detectado em '{}'",
                if rotulo.is_empty() { "raiz" } else { rotulo }
            )));
        }
    }
    let entradas = fs::read_dir(pasta_pack)
        .map_err(|e| ErroNucleo::io(pasta_pack.display().to_string(), e))?;
    for item in entradas {
        let item = item.map_err(|e| ErroNucleo::io(pasta_pack.display().to_string(), e))?;
        let nome = item.file_name().to_string_lossy().to_ascii_lowercase();
        if nome.ends_with(".key") || nome == "signatures.json" {
            return Err(ErroNucleo::MarketplaceDetectado(format!(
                "arquivo '{nome}' indica pacote protegido/Marketplace"
            )));
        }
    }
    Ok(())
}

/// Le um unico `manifest.json` tolerando BOM e comentarios.
pub fn ler_manifesto(
    caminho: &Path,
    relativo: &str,
    max_profundidade_json: usize,
) -> Result<ManifestoInfo, ErroNucleo> {
    let bruto = fs::read(caminho).map_err(|e| ErroNucleo::io(caminho.display().to_string(), e))?;
    let texto = std::str::from_utf8(&bruto)
        .map_err(|_| ErroNucleo::FormatoInvalido(format!("'{relativo}' não é UTF-8 válido")))?;
    let limpo = crate::etapas::json::limpar_json_para_leitura(texto, max_profundidade_json)
        .map_err(|e| ErroNucleo::FormatoInvalido(format!("'{relativo}' inválido: {e}")))?;

    let valor: Value = serde_json::from_str(&limpo)
        .map_err(|e| ErroNucleo::FormatoInvalido(format!("'{relativo}' não é JSON válido: {e}")))?;

    let header = valor
        .get("header")
        .and_then(Value::as_object)
        .ok_or_else(|| ErroNucleo::FormatoInvalido(format!("'{relativo}' sem objeto 'header'")))?;

    let uuid = header
        .get("uuid")
        .and_then(Value::as_str)
        .ok_or_else(|| ErroNucleo::FormatoInvalido(format!("'{relativo}' sem header.uuid")))?
        .to_string();

    let versao = header
        .get("version")
        .cloned()
        .ok_or_else(|| ErroNucleo::FormatoInvalido(format!("'{relativo}' sem header.version")))?;

    let nome = header
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let min_engine_version = header.get("min_engine_version").cloned();

    let mut modulos = Vec::new();
    if let Some(arr) = valor.get("modules").and_then(Value::as_array) {
        for m in arr {
            let obj = m.as_object().ok_or_else(|| {
                ErroNucleo::FormatoInvalido(format!("'{relativo}' possui módulo inválido"))
            })?;
            let tipo = obj
                .get("type")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    ErroNucleo::FormatoInvalido(format!("'{relativo}' possui módulo sem 'type'"))
                })?
                .to_string();
            let mod_uuid = obj
                .get("uuid")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    ErroNucleo::FormatoInvalido(format!("'{relativo}' possui módulo sem 'uuid'"))
                })?
                .to_string();
            let mod_versao = obj.get("version").cloned().ok_or_else(|| {
                ErroNucleo::FormatoInvalido(format!("'{relativo}' possui módulo sem 'version'"))
            })?;
            let entry = obj.get("entry").and_then(Value::as_str).map(String::from);
            modulos.push(ModuloManifesto {
                tipo,
                uuid: mod_uuid,
                versao: mod_versao,
                entry,
            });
        }
    }

    let mut dependencias = Vec::new();
    if let Some(arr) = valor.get("dependencies").and_then(Value::as_array) {
        for d in arr {
            if let Some(obj) = d.as_object() {
                dependencias.push(DependenciaManifesto {
                    uuid: obj.get("uuid").and_then(Value::as_str).map(String::from),
                    module_name: obj
                        .get("module_name")
                        .and_then(Value::as_str)
                        .map(String::from),
                    versao: obj.get("version").cloned(),
                });
            }
        }
    }

    Ok(ManifestoInfo {
        caminho: relativo.to_string(),
        nome,
        uuid,
        versao,
        min_engine_version,
        modulos,
        dependencias,
    })
}
