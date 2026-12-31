//! Biblioteca pura de otimizacao de addons Minecraft Bedrock.
//! Nao conhece Discord nem servidor Bedrock.

pub mod etapas;
pub mod pacote;
pub mod problemas;
pub mod relatorio;
pub mod verificar;

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Aviso obrigatorio da Secao 8 em todo relatorio gerado.
pub const AVISO_OBRIGATORIO: &str = "O servidor de teste não vê o jogo. Aparência, animações, sons, telas e controles não foram testados. Abra o addon em um mundo de teste antes de publicar e guarde o original.";

/// Limites configuraveis (sempre vindos da configuracao externa).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Limites {
    pub max_upload_bytes: u64,
    pub max_bytes_descompactados: u64,
    pub max_arquivos: usize,
    pub max_bytes_por_arquivo: u64,
    pub max_proporcao_zip: u64,
    pub max_profundidade_mcpack: usize,
    pub max_largura_imagem: u32,
    pub max_altura_imagem: u32,
    pub max_profundidade_json: usize,
    pub timeout_otimizar_seg: u64,
}

impl Default for Limites {
    fn default() -> Self {
        Self {
            max_upload_bytes: 52_428_800,
            max_bytes_descompactados: 314_572_800,
            max_arquivos: 20_000,
            max_bytes_por_arquivo: 52_428_800,
            max_proporcao_zip: 100,
            max_profundidade_mcpack: 1,
            max_largura_imagem: 8192,
            max_altura_imagem: 8192,
            max_profundidade_json: 64,
            timeout_otimizar_seg: 600,
        }
    }
}

/// Opcoes explicitas da Etapa 5 (somente ativadas a pedido do usuario).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpcoesPerda {
    pub paleta_256: bool,
    pub icone_128: bool,
    pub audio_ogg_mono: bool,
    pub modo_maximo: bool,
}

impl OpcoesPerda {
    pub fn tem_alguma_perda(self) -> bool {
        self.paleta_256 || self.icone_128 || self.audio_ogg_mono
    }
}

/// Modo de compatibilidade escolhido pelo usuario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compatibilidade {
    /// Sem `.brarchive` (compativel com versoes anteriores a 1.26.40).
    Compativel,
    /// Permite `.brarchive` na Etapa 2+ (exige 1.26.40+).
    Min12640,
}

impl Compatibilidade {
    pub fn como_texto(self) -> &'static str {
        match self {
            Self::Compativel => "compatível (sem .brarchive)",
            Self::Min12640 => "menor (exige Minecraft 1.26.40+, com .brarchive)",
        }
    }
}

/// Erro do nucleo de processamento.
#[derive(Debug)]
pub enum ErroNucleo {
    Io {
        contexto: String,
        fonte: std::io::Error,
    },
    FormatoInvalido(String),
    Seguranca(String),
    LimiteExcedido(String),
    MarketplaceDetectado(String),
    Zip(String),
    Empacotamento(String),
    VerificacaoFalhou(String),
    Json(String),
}

impl fmt::Display for ErroNucleo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { contexto, fonte } => write!(f, "erro de E/S em {contexto}: {fonte}"),
            Self::FormatoInvalido(msg) => write!(f, "formato inválido: {msg}"),
            Self::Seguranca(msg) => write!(f, "bloqueado por segurança: {msg}"),
            Self::LimiteExcedido(msg) => write!(f, "limite excedido: {msg}"),
            Self::MarketplaceDetectado(msg) => {
                write!(f, "conteúdo do Marketplace/criptografado recusado: {msg}")
            }
            Self::Zip(msg) => write!(f, "erro ao ler zip: {msg}"),
            Self::Empacotamento(msg) => write!(f, "erro ao empacotar zip final: {msg}"),
            Self::VerificacaoFalhou(msg) => write!(f, "verificação falhou: {msg}"),
            Self::Json(msg) => write!(f, "erro de JSON: {msg}"),
        }
    }
}

impl std::error::Error for ErroNucleo {}

impl ErroNucleo {
    pub fn io(contexto: impl Into<String>, fonte: std::io::Error) -> Self {
        Self::Io {
            contexto: contexto.into(),
            fonte,
        }
    }
}

/// Status de uma etapa de otimizacao.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusEtapa {
    Aplicada,
    Revertida,
    Pulada,
}

/// Resultado padronizado de qualquer etapa de otimizacao.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResultadoEtapa {
    pub nome: String,
    pub status: StatusEtapa,
    pub bytes_antes: u64,
    pub bytes_depois: u64,
    pub arquivos_alterados: usize,
    pub arquivos_pulados: usize,
    pub observacoes: Vec<String>,
}

impl ResultadoEtapa {
    pub fn ganho_bytes(&self) -> i64 {
        self.bytes_antes as i64 - self.bytes_depois as i64
    }
}

/// Contexto passado para cada etapa de otimizacao.
pub struct ContextoEtapa<'a> {
    pub pasta_trabalho: &'a Path,
    pub pasta_original: &'a Path,
    pub limites: &'a Limites,
    pub compatibilidade: Compatibilidade,
    pub problemas: &'a mut Vec<Problema>,
}

/// Contrato unico para toda tecnica de otimizacao (Secao 2.6).
pub trait EtapaOtimizacao {
    fn nome(&self) -> &'static str;
    fn executar(&self, ctx: &mut ContextoEtapa<'_>) -> Result<ResultadoEtapa, ErroNucleo>;
}

/// Gravidade de um problema apontado no relatorio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gravidade {
    Alta,
    Media,
    Baixa,
    Info,
}

impl Gravidade {
    pub fn rotulo(self) -> &'static str {
        match self {
            Self::Alta => "Alta",
            Self::Media => "Média",
            Self::Baixa => "Baixa",
            Self::Info => "Info",
        }
    }
}

/// Origem da evidencia de um problema (Secao 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TipoEvidencia {
    Medida,
    Estatica,
}

impl TipoEvidencia {
    pub fn rotulo(self) -> &'static str {
        match self {
            Self::Medida => "medida",
            Self::Estatica => "encontrada no código/arquivo",
        }
    }
}

/// Item padronizado de problema apontado (Secao 9).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Problema {
    pub gravidade: Gravidade,
    pub arquivo: String,
    pub evidencia: TipoEvidencia,
    pub detalhe: String,
    pub motivo: String,
    pub sugestao: String,
}

/// Contrato unico para regras de deteccao de problemas (Secao 2.6).
pub trait RegraProblema {
    fn analisar(
        &self,
        inventario: &pacote::Inventario,
        manifestos: &[pacote::ManifestoInfo],
        pasta: &Path,
        limites: &Limites,
    ) -> Vec<Problema>;
}

/// Copia recursivamente todos os arquivos de `origem` para `destino`.
pub fn copiar_diretorio(origem: &Path, destino: &Path) -> Result<(), ErroNucleo> {
    std::fs::create_dir_all(destino)
        .map_err(|e| ErroNucleo::io(destino.display().to_string(), e))?;
    let entradas =
        std::fs::read_dir(origem).map_err(|e| ErroNucleo::io(origem.display().to_string(), e))?;
    for item in entradas {
        let item = item.map_err(|e| ErroNucleo::io(origem.display().to_string(), e))?;
        let tipo = item
            .file_type()
            .map_err(|e| ErroNucleo::io(item.path().display().to_string(), e))?;
        let src = item.path();
        let dst = destino.join(item.file_name());
        if tipo.is_dir() {
            copiar_diretorio(&src, &dst)?;
        } else if tipo.is_file() {
            std::fs::copy(&src, &dst)
                .map_err(|e| ErroNucleo::io(format!("copiar {}", dst.display()), e))?;
        }
    }
    Ok(())
}

/// Cria uma pasta temporaria unica dentro de `base` (ou `std::env::temp_dir()`).
pub(crate) fn criar_pasta_trabalho_interna(
    base: &Path,
    prefixo: &str,
) -> Result<PathBuf, ErroNucleo> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    for tentativa in 0..1000u32 {
        let nome = format!("{prefixo}-{pid}-{nanos}-{tentativa}");
        let caminho = base.join(nome);
        match std::fs::create_dir(&caminho) {
            Ok(()) => return Ok(caminho),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(ErroNucleo::io(caminho.display().to_string(), e)),
        }
    }
    Err(ErroNucleo::Io {
        contexto: base.display().to_string(),
        fonte: std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "não foi possível criar pasta temporária única",
        ),
    })
}

/// Remove a pasta interna ao sair do escopo.
pub(crate) struct PastaGuard(pub PathBuf);

impl Drop for PastaGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Executa o pipeline completo da Etapa 1 (extracao segura, validacao, JSON, PNG,
/// verificacoes de integridade, empacotamento Deflate via 7-Zip e relatorio).
pub fn executar_pipeline_etapa1(
    entrada: &Path,
    saida: &Path,
    limites: &Limites,
    sete_zip: &Path,
    compatibilidade: Compatibilidade,
) -> Result<relatorio::Relatorio, ErroNucleo> {
    let tamanho_entrada_bytes = std::fs::metadata(entrada)
        .map_err(|e| ErroNucleo::io(entrada.display().to_string(), e))?
        .len();
    let nome_entrada = entrada
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "addon".to_string());

    let base_temp = saida
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&base_temp)
        .map_err(|e| ErroNucleo::io(base_temp.display().to_string(), e))?;

    let dir_exec = criar_pasta_trabalho_interna(&base_temp, "nucleo")?;
    let _guard = PastaGuard(dir_exec.clone());
    let dir_orig = dir_exec.join("original");
    let dir_trab = dir_exec.join("trabalho");

    // 1. Extracao segura e inventario
    let extraido = pacote::extrair_pacote(entrada, &dir_orig, limites)?;
    let manifestos = pacote::carregar_manifestos(
        &dir_orig,
        &extraido.estrutura,
        limites.max_profundidade_json,
    )?;
    let inv_orig = pacote::construir_inventario(&dir_orig)?;

    copiar_diretorio(&dir_orig, &dir_trab)?;

    // 2. Regras estaticas de problemas
    let mut problemas =
        problemas::executar_regras_etapa1(&inv_orig, &manifestos, &dir_orig, limites);

    // 3. Executa etapas de otimizacao da Etapa 1 (sem mexer em scripts nem .brarchive)
    let etapas_lista: Vec<Box<dyn EtapaOtimizacao>> =
        vec![Box::new(etapas::EtapaJson), Box::new(etapas::EtapaPng)];
    let mut resultados_etapas = Vec::with_capacity(etapas_lista.len());

    for etapa in etapas_lista {
        let mut ctx = ContextoEtapa {
            pasta_trabalho: &dir_trab,
            pasta_original: &dir_orig,
            limites,
            compatibilidade,
            problemas: &mut problemas,
        };
        let res = etapa.executar(&mut ctx)?;
        resultados_etapas.push(res);
    }

    // 4. Verificacoes finais contra a copia original
    let mut verificacoes_ok = vec![
        "Assinatura zip e extração segura dentro dos limites".to_string(),
        "Manifestos lidos e pacote verificado contra criptografia do Marketplace".to_string(),
    ];

    verificar::verificar_estrutura_e_manifestos(
        &dir_orig,
        &dir_trab,
        &extraido.estrutura,
        limites.max_profundidade_json,
    )?;
    verificacoes_ok.push(
        "Estrutura de arquivos, UUIDs, versões, dependências e entry preservados".to_string(),
    );

    verificar::verificar_outros_arquivos(&dir_orig, &dir_trab)?;
    verificacoes_ok.push(
        "Arquivos fora de JSON/PNG (scripts, .lang, .mcfunction, .mcstructure, sons, TGA/JPG) idênticos byte a byte".to_string(),
    );
    verificacoes_ok.push(
        "JSONs alterados verificados por sequência de tokens (números como texto exato) e árvore"
            .to_string(),
    );
    verificacoes_ok.push(
        "PNGs alterados verificados pixel a pixel em RGBA (incluindo RGB oculto com alfa 0)"
            .to_string(),
    );

    // 5. Empacotamento Deflate -mx=9 e reabertura completa
    let inv_depois = pacote::construir_inventario(&dir_trab)?;
    let tamanho_empacotado = pacote::empacotar_e_verificar(
        &dir_trab,
        &extraido.estrutura,
        saida,
        sete_zip,
        &dir_exec,
        limites,
    )?;
    verificacoes_ok.push("Zip final reaberto e comparado byte a byte".to_string());

    let (tamanho_saida_bytes, devolveu_original, motivo_original) = if tamanho_empacotado
        >= tamanho_entrada_bytes
    {
        std::fs::copy(entrada, saida)
            .map_err(|e| ErroNucleo::io(saida.display().to_string(), e))?;
        (
            tamanho_entrada_bytes,
            true,
            Some("o arquivo final não ficou menor que o original; original preservado".to_string()),
        )
    } else {
        (tamanho_empacotado, false, None)
    };

    problemas.sort_by_key(|p| p.gravidade);

    Ok(relatorio::Relatorio {
        nome_entrada,
        compatibilidade,
        estrutura: extraido.estrutura,
        tamanho_entrada_bytes,
        tamanho_saida_bytes,
        arquivos_antes: inv_orig.total_arquivos(),
        arquivos_depois: inv_depois.total_arquivos(),
        etapas: resultados_etapas,
        verificacoes_ok,
        devolveu_original,
        motivo_original,
        problemas,
        teste_servidor: None,
        desempenho: None,
        opcoes_perda: OpcoesPerda::default(),
        amostras_perda: Vec::new(),
        resumo_ia: None,
        aviso_obrigatorio: AVISO_OBRIGATORIO.to_string(),
    })
}
