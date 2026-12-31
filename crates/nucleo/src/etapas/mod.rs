//! Etapas de otimizacao (JSON, PNG sem perda e .brarchive).

pub mod brarchive;
pub mod json;
pub mod png;

pub use json::EtapaJson;
pub use png::EtapaPng;
