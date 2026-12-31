//! Etapas de otimizacao (JSON, PNG sem perda, .brarchive e scripts).

pub mod brarchive;
pub mod json;
pub mod png;
pub mod scripts;

pub use json::EtapaJson;
pub use png::EtapaPng;
