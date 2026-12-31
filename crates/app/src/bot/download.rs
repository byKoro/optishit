//! Download em streaming de anexos do Discord reaproveitando `hyper`/`hyper-rustls`
//! ja presentes no grafo do `twilight-http` (proibido `reqwest`).
//!
//! Valida esquema HTTPS e host permitido (`cdn.discordapp.com` ou `media.discordapp.net`),
//! bloqueia redirecionamentos fora dessa lista e corta o download ao exceder `max_bytes`.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use http::{HeaderValue, Method, Request, StatusCode, Uri, header};
use http_body_util::{BodyExt, Empty};
use hyper_rustls::ConfigBuilderExt;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use tokio::fs::File;
use tokio::io::AsyncWriteExt;

const HOSTS_PERMITIDOS: &[&str] = &["cdn.discordapp.com", "media.discordapp.net"];
const MAX_REDIRECIONAMENTOS: usize = 3;
const TIMEOUT_DOWNLOAD_SEG: u64 = 120;

/// Valida que a URL usa `https://` e aponta exclusivamente para hosts oficiais de anexos do Discord.
pub fn validar_url_anexo_discord(url: &str) -> Result<Uri, String> {
    let uri: Uri = url
        .parse()
        .map_err(|e| format!("URL de anexo inválida: {e}"))?;

    if uri.scheme_str() != Some("https") {
        return Err("URL de anexo recusada: apenas HTTPS é permitido".to_string());
    }

    let authority = uri
        .authority()
        .ok_or_else(|| "URL de anexo sem host".to_string())?;
    let host = authority.host().to_ascii_lowercase();

    // Bloqueia credenciais embutidas (user@host) e portas fora de 443
    if authority.as_str().contains('@') {
        return Err("URL de anexo recusada: credenciais não são permitidas".to_string());
    }
    if let Some(porta) = authority.port_u16()
        && porta != 443
    {
        return Err(format!("URL de anexo recusada: porta inesperada ({porta})"));
    }

    if !HOSTS_PERMITIDOS.contains(&host.as_str()) {
        return Err(format!(
            "URL de anexo recusada: host '{host}' fora da lista permitida"
        ));
    }

    Ok(uri)
}

/// Baixa um anexo em blocos direto para o disco, respeitando `max_bytes` e validando redirecionamentos.
pub async fn baixar_anexo_para_disco(
    url_inicial: &str,
    destino: &Path,
    max_bytes: u64,
) -> Result<u64, String> {
    let mut uri = validar_url_anexo_discord(url_inicial)?;

    let mut http_conn = HttpConnector::new();
    http_conn.enforce_http(false);

    // Mantemos `ring` (ja no Cargo.lock) para evitar dependencias de build como cmake/NASM.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls_config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("falha ao configurar versões TLS: {e}"))?
        .try_with_platform_verifier()
        .map_err(|e| format!("falha ao iniciar TLS do sistema: {e}"))?
        .with_no_client_auth();

    let https_conn = hyper_rustls::HttpsConnectorBuilder::new()
        .with_tls_config(tls_config)
        .https_only()
        .enable_http1()
        .enable_http2()
        .wrap_connector(http_conn);

    let client: Client<_, Empty<hyper::body::Bytes>> =
        Client::builder(TokioExecutor::new()).build(https_conn);

    let operacao = async {
        let mut tentativas_redir = 0usize;
        let resp = loop {
            let req = Request::builder()
                .method(Method::GET)
                .uri(uri.clone())
                .header(
                    header::USER_AGENT,
                    HeaderValue::from_static("bot-otimizador-bedrock/0.1"),
                )
                .body(Empty::new())
                .map_err(|e| format!("erro ao montar requisição de download: {e}"))?;

            let resp = client
                .request(req)
                .await
                .map_err(|e| format!("erro ao baixar anexo do Discord: {e}"))?;

            if resp.status().is_redirection() {
                tentativas_redir += 1;
                if tentativas_redir > MAX_REDIRECIONAMENTOS {
                    return Err("muitos redirecionamentos ao baixar anexo".to_string());
                }
                let loc = resp
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| "redirecionamento sem cabeçalho Location".to_string())?;
                // Revalida estritamente o destino (apenas https em hosts permitidos do Discord)
                uri = validar_url_anexo_discord(loc)?;
                continue;
            }

            break resp;
        };

        if resp.status() != StatusCode::OK {
            return Err(format!(
                "falha no download do anexo (HTTP {})",
                resp.status().as_u16()
            ));
        }

        if let Some(cl) = resp
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            && cl > max_bytes
        {
            return Err(format!(
                "anexo ({cl} bytes) excede o limite permitido ({max_bytes} bytes)"
            ));
        }

        let mut arquivo = File::create(destino)
            .await
            .map_err(|e| format!("não foi possível criar arquivo temporário: {e}"))?;
        let mut body = resp.into_body();
        let mut total = 0u64;

        while let Some(frame_res) = body.frame().await {
            let frame = frame_res.map_err(|e| format!("erro ao ler stream do anexo: {e}"))?;
            if let Some(chunk) = frame.data_ref() {
                total = total.saturating_add(chunk.len() as u64);
                if total > max_bytes {
                    drop(arquivo);
                    let _ = tokio::fs::remove_file(destino).await;
                    return Err(format!(
                        "download abortado: arquivo excedeu o limite ({max_bytes} bytes)"
                    ));
                }
                arquivo
                    .write_all(chunk)
                    .await
                    .map_err(|e| format!("erro ao gravar anexo em disco: {e}"))?;
            }
        }

        arquivo
            .flush()
            .await
            .map_err(|e| format!("erro ao finalizar arquivo baixado: {e}"))?;

        Ok(total)
    };

    tokio::time::timeout(Duration::from_secs(TIMEOUT_DOWNLOAD_SEG), operacao)
        .await
        .map_err(|_| "tempo limite excedido ao baixar anexo do Discord".to_string())?
}
