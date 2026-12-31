//! Modulo da Etapa 2: execucao isolada do Bedrock Dedicated Server,
//! otimizacao `.brarchive`, coleta de registros (`pack_medicao/registro`) e comparacao de logs.
//!
//! Depende exclusivamente de `nucleo` (e `serde`/`serde_json` ja no grafo).

pub mod bds;
pub mod brarchive;
pub mod log;
pub mod mundo;

pub use bds::{ConfigExecucaoBds, ExecucaoBds, executar_bds_uma_vez, testar_antes_e_depois};
pub use brarchive::otimizar_pasta_com_brarchive;
pub use log::{AnaliseLogBds, RegistroJogo, analisar_log_bds, comparar_execucoes};
pub use mundo::{
    InstanciaBds, MODULOS_PERMITIDOS_SEGUROS, MODULOS_PROIBIDOS, PreparacaoBds,
    preparar_instancia_bds,
};
