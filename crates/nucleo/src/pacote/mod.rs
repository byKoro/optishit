//! Extracao segura, manifesto, inventario e empacotamento final.

pub mod empacotar;
pub mod extracao;
pub mod inventario;
pub mod manifesto;

pub use empacotar::{empacotar_e_verificar, empacotar_e_verificar_com_opcoes};
pub use extracao::{EstruturaPacote, PacoteExtraido, SubpackInterno, extrair_pacote};
pub use inventario::{Inventario, ItemArquivo, TipoArquivo, construir_inventario};
pub use manifesto::{DependenciaManifesto, ManifestoInfo, ModuloManifesto, carregar_manifestos};
