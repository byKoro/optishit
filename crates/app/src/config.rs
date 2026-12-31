//! Parser TOML proprio e minimo (zero dependencias extras) para configuracao do bot.
//!
//! Nunca le `DISCORD_TOKEN` do arquivo: o token vem apenas da variavel de ambiente
//! no subcomando `bot` e nunca chega ao processo `executor`.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use nucleo::Limites;

#[derive(Debug, Clone)]
pub struct CaminhosConfig {
    pub sete_zip: PathBuf,
    pub bwrap: PathBuf,
    pub dir_temporario: PathBuf,
    pub bds_dir: Option<PathBuf>,
    pub pack_medicao: PathBuf,
    pub pack_medicao_desempenho: PathBuf,
    pub dir_cache_base: PathBuf,
    pub esbuild: PathBuf,
    pub ffmpeg: PathBuf,
}

impl Default for CaminhosConfig {
    fn default() -> Self {
        let dir_temporario = if cfg!(windows) {
            std::env::temp_dir().join("bot-otimizador")
        } else {
            PathBuf::from("/tmp/bot-otimizador")
        };
        let dir_cache_base = if cfg!(windows) {
            std::env::temp_dir().join("bot-otimizador-cache")
        } else {
            PathBuf::from("/tmp/bot-otimizador-cache")
        };
        let sete_zip = if cfg!(windows) {
            detectar_sete_zip_windows().unwrap_or_else(|| PathBuf::from("7z.exe"))
        } else {
            PathBuf::from("7zz")
        };
        let esbuild = if cfg!(windows) {
            detectar_esbuild_windows().unwrap_or_else(|| PathBuf::from("esbuild.exe"))
        } else {
            PathBuf::from("esbuild")
        };
        let ffmpeg = if cfg!(windows) {
            detectar_ffmpeg_windows().unwrap_or_else(|| PathBuf::from("ffmpeg.exe"))
        } else {
            PathBuf::from("ffmpeg")
        };
        Self {
            sete_zip,
            bwrap: PathBuf::from("bwrap"),
            dir_temporario,
            bds_dir: None,
            pack_medicao: PathBuf::from("pack_medicao/registro"),
            pack_medicao_desempenho: PathBuf::from("pack_medicao/desempenho"),
            dir_cache_base,
            esbuild,
            ffmpeg,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ServidorConfig {
    pub timeout_bds_seg: u64,
    pub timeout_analisar_seg: u64,
    pub ticks_otimizar: u64,
    pub ticks_analisar: u64,
    pub pares_analisar: usize,
    pub usar_brarchive_nativo_fallback: bool,
}

impl Default for ServidorConfig {
    fn default() -> Self {
        Self {
            timeout_bds_seg: 60,
            timeout_analisar_seg: 1500,
            ticks_otimizar: 200,
            ticks_analisar: 600,
            pares_analisar: 3,
            usar_brarchive_nativo_fallback: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BotConfig {
    pub guild_id: u64,
    pub max_trabalhos_usuario_hora: usize,
    pub max_trabalhos_servidor_hora: usize,
    pub limite_requisicao_discord_bytes: u64,
}

impl Default for BotConfig {
    fn default() -> Self {
        Self {
            guild_id: 0,
            max_trabalhos_usuario_hora: 5,
            max_trabalhos_servidor_hora: 30,
            // 24 MiB: margem de seguranca abaixo do limite de 25 MiB da API do Discord
            limite_requisicao_discord_bytes: 25_165_824,
        }
    }
}

#[derive(Debug, Clone)]
pub struct IaConfig {
    pub habilitada: bool,
    pub base_url: String,
    pub modelo: String,
    pub enviar_nomes_arquivos: bool,
    pub timeout_seg: u64,
    pub max_tokens: u32,
}

impl Default for IaConfig {
    fn default() -> Self {
        Self {
            habilitada: false,
            base_url: "https://generativelanguage.googleapis.com/v1beta/openai".to_string(),
            modelo: "gemini-3.5-flash-lite".to_string(),
            enviar_nomes_arquivos: false,
            timeout_seg: 15,
            max_tokens: 600,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ArquivosGrandesConfig {
    pub habilitado: bool,
    pub dir_publico: String,
    pub url_base: String,
    pub validade_horas: u64,
}

impl Default for ArquivosGrandesConfig {
    fn default() -> Self {
        Self {
            habilitado: false,
            dir_publico: String::new(),
            url_base: String::new(),
            validade_horas: 24,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub caminhos: CaminhosConfig,
    pub limites: Limites,
    pub bot: BotConfig,
    pub servidor: ServidorConfig,
    pub ia: IaConfig,
    pub arquivos_grandes: ArquivosGrandesConfig,
}

#[derive(Debug)]
pub struct ErroConfig(pub String);

impl fmt::Display for ErroConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "erro de configuração: {}", self.0)
    }
}

impl std::error::Error for ErroConfig {}

impl Config {
    pub fn carregar(caminho: Option<&Path>) -> Result<Self, ErroConfig> {
        match caminho {
            Some(p) => {
                let conteudo = fs::read_to_string(p).map_err(|e| {
                    ErroConfig(format!("não foi possível ler '{}': {e}", p.display()))
                })?;
                let mut cfg = Self::parsear_toml(&conteudo)?;
                cfg.normalizar_caminhos_relativos();
                Ok(cfg)
            }
            None => Ok(Self::default()),
        }
    }

    /// Faz o parse de um subconjunto estrito de TOML: `[secao]`, `chave = valor` (string, inteiro, bool) e comentarios `#`.
    pub fn parsear_toml(texto: &str) -> Result<Self, ErroConfig> {
        let texto = texto.strip_prefix('\u{FEFF}').unwrap_or(texto);
        let mut cfg = Self::default();
        let mut secao = String::new();

        for (idx, linha_bruta) in texto.lines().enumerate() {
            let num_linha = idx + 1;
            let linha = remover_comentario(linha_bruta).trim();
            if linha.is_empty() {
                continue;
            }

            if linha.starts_with('[') {
                if !linha.ends_with(']') {
                    return Err(ErroConfig(format!(
                        "linha {num_linha}: cabeçalho de seção sem ']'"
                    )));
                }
                secao = linha[1..linha.len() - 1].trim().to_string();
                match secao.as_str() {
                    "caminhos" | "limites" | "bot" | "ia" | "arquivos_grandes" => {}
                    outro => {
                        return Err(ErroConfig(format!(
                            "linha {num_linha}: seção desconhecida '[{outro}]'"
                        )));
                    }
                }
                continue;
            }

            let Some((chave_raw, valor_raw)) = linha.split_once('=') else {
                return Err(ErroConfig(format!(
                    "linha {num_linha}: esperado 'chave = valor'"
                )));
            };
            let chave = chave_raw.trim();
            let valor = valor_raw.trim();
            if chave.is_empty() || valor.is_empty() {
                return Err(ErroConfig(format!(
                    "linha {num_linha}: chave ou valor vazio"
                )));
            }

            match (secao.as_str(), chave) {
                ("caminhos", "sete_zip") => {
                    cfg.caminhos.sete_zip = PathBuf::from(parse_string(valor, num_linha)?);
                }
                ("caminhos", "bwrap") => {
                    cfg.caminhos.bwrap = PathBuf::from(parse_string(valor, num_linha)?);
                }
                ("caminhos", "dir_temporario") => {
                    cfg.caminhos.dir_temporario = PathBuf::from(parse_string(valor, num_linha)?);
                }
                ("caminhos", "bds_dir") => {
                    let s = parse_string(valor, num_linha)?;
                    cfg.caminhos.bds_dir = if s.trim().is_empty() {
                        None
                    } else {
                        Some(PathBuf::from(s))
                    };
                }
                ("caminhos", "pack_medicao") => {
                    cfg.caminhos.pack_medicao = PathBuf::from(parse_string(valor, num_linha)?);
                }
                ("caminhos", "pack_medicao_desempenho") => {
                    cfg.caminhos.pack_medicao_desempenho =
                        PathBuf::from(parse_string(valor, num_linha)?);
                }
                ("caminhos", "dir_cache_base") => {
                    cfg.caminhos.dir_cache_base = PathBuf::from(parse_string(valor, num_linha)?);
                }
                ("caminhos", "esbuild") => {
                    cfg.caminhos.esbuild = PathBuf::from(parse_string(valor, num_linha)?);
                }
                ("caminhos", "ffmpeg") => {
                    cfg.caminhos.ffmpeg = PathBuf::from(parse_string(valor, num_linha)?);
                }
                ("limites", "max_upload_bytes") => {
                    cfg.limites.max_upload_bytes = parse_u64(valor, num_linha)?;
                }
                ("limites", "max_bytes_descompactados") => {
                    cfg.limites.max_bytes_descompactados = parse_u64(valor, num_linha)?;
                }
                ("limites", "max_arquivos") => {
                    cfg.limites.max_arquivos = parse_usize(valor, num_linha)?;
                }
                ("limites", "max_bytes_por_arquivo") => {
                    cfg.limites.max_bytes_por_arquivo = parse_u64(valor, num_linha)?;
                }
                ("limites", "max_proporcao_zip") => {
                    cfg.limites.max_proporcao_zip = parse_u64(valor, num_linha)?;
                }
                ("limites", "max_profundidade_mcpack") => {
                    cfg.limites.max_profundidade_mcpack = parse_usize(valor, num_linha)?;
                }
                ("limites", "max_largura_imagem") => {
                    cfg.limites.max_largura_imagem = parse_u32(valor, num_linha)?;
                }
                ("limites", "max_altura_imagem") => {
                    cfg.limites.max_altura_imagem = parse_u32(valor, num_linha)?;
                }
                ("limites", "max_profundidade_json") => {
                    cfg.limites.max_profundidade_json = parse_usize(valor, num_linha)?;
                }
                ("limites", "timeout_otimizar_seg") => {
                    cfg.limites.timeout_otimizar_seg = parse_u64(valor, num_linha)?;
                }
                ("limites", "timeout_analisar_seg") => {
                    cfg.servidor.timeout_analisar_seg = parse_u64(valor, num_linha)?;
                }
                ("limites", "timeout_bds_seg") => {
                    cfg.servidor.timeout_bds_seg = parse_u64(valor, num_linha)?;
                }
                ("limites", "ticks_otimizar") => {
                    cfg.servidor.ticks_otimizar = parse_u64(valor, num_linha)?;
                }
                ("limites", "ticks_analisar") => {
                    cfg.servidor.ticks_analisar = parse_u64(valor, num_linha)?;
                }
                ("limites", "pares_analisar") => {
                    cfg.servidor.pares_analisar = parse_usize(valor, num_linha)?.max(1);
                }
                ("limites", "usar_brarchive_nativo_fallback") => {
                    cfg.servidor.usar_brarchive_nativo_fallback = parse_bool(valor, num_linha)?;
                }
                ("bot", "guild_id") => {
                    cfg.bot.guild_id = parse_u64(valor, num_linha)?;
                }
                ("bot", "max_trabalhos_usuario_hora") => {
                    cfg.bot.max_trabalhos_usuario_hora = parse_usize(valor, num_linha)?;
                }
                ("bot", "max_trabalhos_servidor_hora") => {
                    cfg.bot.max_trabalhos_servidor_hora = parse_usize(valor, num_linha)?;
                }
                ("bot", "limite_requisicao_discord_bytes") => {
                    cfg.bot.limite_requisicao_discord_bytes = parse_u64(valor, num_linha)?;
                }
                ("ia", "habilitada") => {
                    cfg.ia.habilitada = parse_bool(valor, num_linha)?;
                }
                ("ia", "base_url") => {
                    cfg.ia.base_url = parse_string(valor, num_linha)?;
                }
                ("ia", "modelo") => {
                    cfg.ia.modelo = parse_string(valor, num_linha)?;
                }
                ("ia", "enviar_nomes_arquivos") => {
                    cfg.ia.enviar_nomes_arquivos = parse_bool(valor, num_linha)?;
                }
                ("ia", "timeout_seg") => {
                    cfg.ia.timeout_seg = parse_u64(valor, num_linha)?;
                }
                ("ia", "max_tokens") => {
                    cfg.ia.max_tokens = parse_u32(valor, num_linha)?;
                }
                ("arquivos_grandes", "habilitado") => {
                    cfg.arquivos_grandes.habilitado = parse_bool(valor, num_linha)?;
                }
                ("arquivos_grandes", "dir_publico") => {
                    cfg.arquivos_grandes.dir_publico = parse_string(valor, num_linha)?;
                }
                ("arquivos_grandes", "url_base") => {
                    cfg.arquivos_grandes.url_base = parse_string(valor, num_linha)?;
                }
                ("arquivos_grandes", "validade_horas") => {
                    cfg.arquivos_grandes.validade_horas = parse_u64(valor, num_linha)?;
                }
                _ => {
                    return Err(ErroConfig(format!(
                        "linha {num_linha}: chave desconhecida '{chave}' em '[{secao}]'"
                    )));
                }
            }
        }

        Ok(cfg)
    }
}

fn remover_comentario(linha: &str) -> &str {
    let mut em_aspas_duplas = false;
    let mut em_aspas_simples = false;
    let mut escape = false;

    for (i, ch) in linha.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if em_aspas_duplas {
            if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                em_aspas_duplas = false;
            }
            continue;
        }
        if em_aspas_simples {
            if ch == '\'' {
                em_aspas_simples = false;
            }
            continue;
        }
        match ch {
            '"' => em_aspas_duplas = true,
            '\'' => em_aspas_simples = true,
            '#' => return &linha[..i],
            _ => {}
        }
    }
    linha
}

fn parse_string(valor: &str, num_linha: usize) -> Result<String, ErroConfig> {
    if valor.starts_with('\'') && valor.ends_with('\'') && valor.len() >= 2 {
        return Ok(valor[1..valor.len() - 1].to_string());
    }
    if !(valor.starts_with('"') && valor.ends_with('"') && valor.len() >= 2) {
        return Err(ErroConfig(format!(
            "linha {num_linha}: string deve estar entre aspas"
        )));
    }
    let interior = &valor[1..valor.len() - 1];
    let mut out = String::with_capacity(interior.len());
    let mut chars = interior.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(outro) => {
                    return Err(ErroConfig(format!(
                        "linha {num_linha}: escape desconhecido '\\{outro}'"
                    )));
                }
                None => {
                    return Err(ErroConfig(format!(
                        "linha {num_linha}: escape incompleto na string"
                    )));
                }
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

fn parse_u64(valor: &str, num_linha: usize) -> Result<u64, ErroConfig> {
    let limpo = valor.replace('_', "");
    limpo.parse::<u64>().map_err(|e| {
        ErroConfig(format!(
            "linha {num_linha}: inteiro inválido '{valor}': {e}"
        ))
    })
}

fn parse_usize(valor: &str, num_linha: usize) -> Result<usize, ErroConfig> {
    let v = parse_u64(valor, num_linha)?;
    usize::try_from(v)
        .map_err(|_| ErroConfig(format!("linha {num_linha}: valor fora do limite de usize")))
}

fn parse_u32(valor: &str, num_linha: usize) -> Result<u32, ErroConfig> {
    let v = parse_u64(valor, num_linha)?;
    u32::try_from(v)
        .map_err(|_| ErroConfig(format!("linha {num_linha}: valor fora do limite de u32")))
}

fn parse_bool(valor: &str, num_linha: usize) -> Result<bool, ErroConfig> {
    match valor {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(ErroConfig(format!(
            "linha {num_linha}: booleano inválido '{valor}' (use true ou false)"
        ))),
    }
}

fn detectar_sete_zip_windows() -> Option<PathBuf> {
    let candidatos = [
        r"C:\Program Files\7-Zip\7z.exe",
        r"C:\Program Files (x86)\7-Zip\7z.exe",
        r"C:\Users\Usuario\AppData\Local\Programs\Prime Files\7z.exe",
    ];
    for c in candidatos {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn detectar_esbuild_windows() -> Option<PathBuf> {
    let candidatos = [r"C:\Users\Usuario\AppData\Local\Programs\esbuild\esbuild.exe"];
    for c in candidatos {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn detectar_ffmpeg_windows() -> Option<PathBuf> {
    let candidatos = [
        r"C:\Users\Usuario\AppData\Local\Microsoft\WinGet\Packages\Gyan.FFmpeg_Microsoft.Winget.Source_8wekyb3d8bbwe\ffmpeg-9.0.2-full_build\bin\ffmpeg.exe",
    ];
    for c in candidatos {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

impl Config {
    fn normalizar_caminhos_relativos(&mut self) {
        let Ok(cwd) = std::env::current_dir() else {
            return;
        };

        let resolver_dir = |p: &mut PathBuf| {
            if !p.as_os_str().is_empty() && p.is_relative() {
                let abs = cwd.join(&*p);
                *p = fs::canonicalize(&abs).unwrap_or(abs);
            }
        };

        let resolver_bin = |p: &mut PathBuf| {
            if !p.as_os_str().is_empty() && p.is_relative() && p.components().count() > 1 {
                let abs = cwd.join(&*p);
                *p = fs::canonicalize(&abs).unwrap_or(abs);
            }
        };

        resolver_dir(&mut self.caminhos.dir_temporario);
        resolver_dir(&mut self.caminhos.pack_medicao);
        resolver_dir(&mut self.caminhos.pack_medicao_desempenho);
        resolver_dir(&mut self.caminhos.dir_cache_base);
        if let Some(bds) = &mut self.caminhos.bds_dir {
            resolver_dir(bds);
        }

        resolver_bin(&mut self.caminhos.sete_zip);
        resolver_bin(&mut self.caminhos.bwrap);
        resolver_bin(&mut self.caminhos.esbuild);
        resolver_bin(&mut self.caminhos.ffmpeg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carregar_normaliza_caminhos_relativos_com_pasta_e_preserva_nome_simples() {
        let base = std::env::temp_dir().join(format!(
            "optishit-cfg-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&base).expect("criar tmp cfg");
        let cfg_path = base.join("teste.toml");
        fs::write(
            &cfg_path,
            "[caminhos]\nsete_zip = \"./bin/7zz\"\nbds_dir = \"./bds\"\nffmpeg = \"ffmpeg\"\n",
        )
        .expect("gravar toml");

        let cfg = Config::carregar(Some(&cfg_path)).expect("carregar cfg");
        let _ = fs::remove_dir_all(&base);

        assert!(cfg.caminhos.sete_zip.is_absolute());
        assert!(
            cfg.caminhos.sete_zip.ends_with("bin/7zz")
                || cfg.caminhos.sete_zip.ends_with(r"bin\7zz")
        );
        let bds = cfg.caminhos.bds_dir.expect("bds_dir definido");
        assert!(bds.is_absolute());
        assert_eq!(cfg.caminhos.ffmpeg, PathBuf::from("ffmpeg"));
    }
}
