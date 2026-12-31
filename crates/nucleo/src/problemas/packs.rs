//! Regras estaticas de deteccao de problemas em packs (Etapa 1).

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use png::Decoder;

use crate::pacote::{Inventario, ManifestoInfo, TipoArquivo};
use crate::{Gravidade, Limites, Problema, RegraProblema, TipoEvidencia};

/// Detecta UUIDs repetidos entre packs e modulos.
pub struct RegraUuidDuplicado;

impl RegraProblema for RegraUuidDuplicado {
    fn analisar(
        &self,
        _inventario: &Inventario,
        manifestos: &[ManifestoInfo],
        _pasta: &Path,
        _limites: &Limites,
    ) -> Vec<Problema> {
        let mut vistos: HashMap<&str, &str> = HashMap::new();
        let mut out = Vec::new();
        for m in manifestos {
            if let Some(anterior) = vistos.insert(m.uuid.as_str(), m.caminho.as_str()) {
                out.push(Problema {
                    gravidade: Gravidade::Alta,
                    arquivo: m.caminho.clone(),
                    evidencia: TipoEvidencia::Estatica,
                    detalhe: format!(
                        "UUID de cabeçalho duplicado ('{}'), também usado em '{anterior}'",
                        m.uuid
                    ),
                    motivo: "O Minecraft pode ignorar ou sobrescrever um dos packs ao importar."
                        .to_string(),
                    sugestao: "Gere um UUID novo para cada pack e cada módulo.".to_string(),
                });
            }
            for modulo in &m.modulos {
                if let Some(anterior) = vistos.insert(modulo.uuid.as_str(), m.caminho.as_str()) {
                    out.push(Problema {
                        gravidade: Gravidade::Alta,
                        arquivo: m.caminho.clone(),
                        evidencia: TipoEvidencia::Estatica,
                        detalhe: format!(
                            "UUID de módulo duplicado ('{}'), também usado em '{anterior}'",
                            modulo.uuid
                        ),
                        motivo: "Módulos com o mesmo UUID causam conflito de carregamento."
                            .to_string(),
                        sugestao: "Gere um UUID exclusivo para cada módulo.".to_string(),
                    });
                }
            }
        }
        out
    }
}

/// Aponta dependencias de API beta ou scripts presentes (nao modificados na Etapa 1).
pub struct RegraDependenciasManifesto;

impl RegraProblema for RegraDependenciasManifesto {
    fn analisar(
        &self,
        _inventario: &Inventario,
        manifestos: &[ManifestoInfo],
        _pasta: &Path,
        _limites: &Limites,
    ) -> Vec<Problema> {
        let mut out = Vec::new();
        for m in manifestos {
            for dep in &m.dependencias {
                let nome = match &dep.module_name {
                    Some(n) => n.as_str(),
                    None => continue,
                };
                if let Some(ver) = dep.versao.as_ref().and_then(|v| v.as_str())
                    && ver.contains("beta")
                {
                    out.push(Problema {
                        gravidade: Gravidade::Media,
                        arquivo: m.caminho.clone(),
                        evidencia: TipoEvidencia::Estatica,
                        detalhe: format!("Dependência de API beta: {nome} ({ver})"),
                        motivo: "APIs beta exigem experimentos ativos e podem mudar entre versões do jogo.".to_string(),
                        sugestao: "Se possível, migre para uma versão estável da API.".to_string(),
                    });
                }
            }
        }
        out
    }
}

/// Sinaliza texturas PNG muito grandes apenas lendo o cabecalho (sem afirmar lentidao medida).
pub struct RegraTexturasGrandes;

impl RegraProblema for RegraTexturasGrandes {
    fn analisar(
        &self,
        inventario: &Inventario,
        _manifestos: &[ManifestoInfo],
        pasta: &Path,
        _limites: &Limites,
    ) -> Vec<Problema> {
        let mut out = Vec::new();
        for item in inventario
            .itens
            .iter()
            .filter(|i| i.tipo == TipoArquivo::Png)
        {
            let Ok(file) = File::open(pasta.join(&item.caminho)) else {
                continue;
            };
            let Ok(reader) = Decoder::new(BufReader::new(file)).read_info() else {
                continue;
            };
            let info = reader.info();
            if info.width > 1024 || info.height > 1024 {
                out.push(Problema {
                    gravidade: Gravidade::Info,
                    arquivo: item.caminho.clone(),
                    evidencia: TipoEvidencia::Estatica,
                    detalhe: format!("Textura com resolução alta ({}x{})", info.width, info.height),
                    motivo: "Texturas grandes aumentam o download e o uso de memória no aparelho do jogador (não medido pelo servidor).".to_string(),
                    sugestao: "Avalie reduzir a resolução se não houver perda visual perceptível.".to_string(),
                });
            }
        }
        out
    }
}
