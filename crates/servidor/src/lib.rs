//! Modulo de execucao isolada do Bedrock Dedicated Server:
//! otimizacao `.brarchive`, coleta de registros, `.cpuprofile`, `.mcstats` e comparacao de desempenho.
//!
//! Depende exclusivamente de `nucleo`, `flate2` (ja no `Cargo.lock`) e `serde`/`serde_json`.

pub mod bds;
pub mod brarchive;
pub mod log;
pub mod mcstats;
pub mod mundo;
pub mod profiler;

pub use bds::{
    BaselineMundoSemAddon, ConfigExecucaoBds, ExecucaoBds, ModoMedicaoBds, avaliar_veredito_tempo,
    carregar_ou_medir_base_sem_addon, comparar_chamadas_por_tick, comparar_desempenho,
    comparar_inscricoes_eventos, executar_bds_com_modo, executar_bds_uma_vez,
    testar_antes_e_depois,
};
pub use brarchive::otimizar_pasta_com_brarchive;
pub use log::{
    AnaliseLogBds, CenarioSimulado, MARCADOR_CENARIO, MARCADOR_REGISTRO, MARCADOR_RITMO,
    MARCADOR_RUNTIME, RegistroJogo, RitmoTick, RuntimeStatsJs, analisar_log_bds,
    comparar_execucoes,
};
pub use mcstats::{ResumoMcstats, decodificar_base64, ler_mcstats_arquivo, parsear_mcstats};
pub use mundo::{
    InstanciaBds, MODULOS_PERMITIDOS_SEGUROS, MODULOS_PROIBIDOS, OpcoesMundoBds, PreparacaoBds,
    gerar_server_properties_com_opcoes, habilitar_beta_apis_em_level_dat, preparar_instancia_bds,
    preparar_instancia_bds_com_opcoes,
};
pub use profiler::{PerfilCpu, ler_cpuprofile_arquivo, parsear_cpuprofile};
