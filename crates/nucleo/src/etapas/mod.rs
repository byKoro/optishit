//! Etapas de otimizacao (JSON, PNG sem perda, .brarchive, scripts e opcoes com perda).

pub mod brarchive;
pub mod json;
pub mod pastas;
pub mod perda;
pub mod png;
pub mod scripts;

pub use json::EtapaJson;
pub use png::{EtapaPng, EtapaPngComOpcoes};
