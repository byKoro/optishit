//! Regras padronizadas de deteccao de problemas (Secao 9).

pub mod packs;

use std::path::Path;

use crate::pacote::{Inventario, ManifestoInfo};
use crate::{Limites, Problema, RegraProblema};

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
