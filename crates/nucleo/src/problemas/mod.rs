//! Regras padronizadas de deteccao de problemas (Secao 9).

pub mod audio;
pub mod desempenho_medido;
pub mod duplicatas;
pub mod packs;
pub mod referencias;
pub mod scripts_padroes;

use std::path::Path;

use crate::pacote::{Inventario, ManifestoInfo};
use crate::{Limites, Problema, RegraProblema};

pub use desempenho_medido::analisar_desempenho_medido;

/// Executa todas as regras estaticas da Etapa 1.
pub fn executar_regras_etapa1(
    inventario: &Inventario,
    manifestos: &[ManifestoInfo],
    pasta: &Path,
    limites: &Limites,
) -> Vec<Problema> {
    let regras: Vec<Box<dyn RegraProblema>> = vec![
        Box::new(packs::RegraUuidDuplicado),
        Box::new(packs::RegraDependenciasManifesto),
        Box::new(packs::RegraTexturasGrandes),
    ];

    let mut problemas = Vec::new();
    for regra in regras {
        problemas.extend(regra.analisar(inventario, manifestos, pasta, limites));
    }
    problemas
}

/// Executa todas as regras estaticas da Etapa 4 (packs + duplicatas + audio + referencias + AST JS).
pub fn executar_regras_etapa4(
    inventario: &Inventario,
    manifestos: &[ManifestoInfo],
    pasta: &Path,
    limites: &Limites,
) -> Vec<Problema> {
    let regras: Vec<Box<dyn RegraProblema>> = vec![
        Box::new(packs::RegraUuidDuplicado),
        Box::new(packs::RegraDependenciasManifesto),
        Box::new(packs::RegraTexturasGrandes),
        Box::new(duplicatas::RegraArquivosDuplicados),
        Box::new(audio::RegraAudioOgg),
        Box::new(referencias::RegraReferenciasEUnused),
        Box::new(scripts_padroes::RegraPadroesScripts),
    ];

    let mut problemas = Vec::new();
    for regra in regras {
        problemas.extend(regra.analisar(inventario, manifestos, pasta, limites));
    }
    problemas
}
