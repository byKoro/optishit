//! Dados, resumo para o Discord (com escape hostil) e relatorio completo em `.md`.

use serde::{Deserialize, Serialize};

use crate::pacote::EstruturaPacote;
use crate::{AVISO_OBRIGATORIO, Compatibilidade, Problema, ResultadoEtapa, StatusEtapa};

/// Resultado completo de uma execucao do otimizador (contrato JSON executor -> bot).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Relatorio {
    pub nome_entrada: String,
    pub compatibilidade: Compatibilidade,
    pub estrutura: EstruturaPacote,
    pub tamanho_entrada_bytes: u64,
    pub tamanho_saida_bytes: u64,
    pub arquivos_antes: usize,
    pub arquivos_depois: usize,
    pub etapas: Vec<ResultadoEtapa>,
    pub verificacoes_ok: Vec<String>,
    pub devolveu_original: bool,
    pub motivo_original: Option<String>,
    pub problemas: Vec<Problema>,
    pub aviso_obrigatorio: String,
}

impl Relatorio {
    pub fn ganho_bytes(&self) -> i64 {
        self.tamanho_entrada_bytes as i64 - self.tamanho_saida_bytes as i64
    }

    pub fn ganho_percentual(&self) -> f64 {
        if self.tamanho_entrada_bytes == 0 {
            return 0.0;
        }
        (self.ganho_bytes() as f64 / self.tamanho_entrada_bytes as f64) * 100.0
    }
}

/// Escapa formatacao Markdown do Discord e neutraliza mencoes vindas de nomes/logs hostis.
pub fn escapar_discord(texto: &str) -> String {
    let mut out = String::with_capacity(texto.len());
    for ch in texto.chars() {
        match ch {
            '\\' | '*' | '_' | '`' | '~' | '|' | '>' | '[' | ']' | '(' | ')' => {
                out.push('\\');
                out.push(ch);
            }
            '<' => {
                out.push('<');
                out.push('\u{200B}');
            }
            '@' => {
                out.push('@');
                out.push('\u{200B}');
            }
            '\n' | '\r' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Formata tamanho em bytes de forma legivel (B, KB, MB).
pub fn formatar_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB ({} B)", bytes as f64 / (1024.0 * 1024.0), bytes)
    } else if bytes >= 1024 {
        format!("{:.1} KB ({} B)", bytes as f64 / 1024.0, bytes)
    } else {
        format!("{bytes} B")
    }
}

/// Gera o resumo curto para a mensagem do Discord (respeitando limite de 2000 caracteres).
pub fn renderizar_resumo_discord(rel: &Relatorio) -> String {
    let mut linhas = Vec::new();
    let nome = escapar_discord(&rel.nome_entrada);
    linhas.push(format!("**Resultado da otimização:** {nome}"));

    if rel.devolveu_original {
        let motivo = rel
            .motivo_original
            .as_deref()
            .unwrap_or("nenhuma etapa reduziu o tamanho mantendo integridade");
        linhas.push(format!("Original devolvido: {}", escapar_discord(motivo)));
    }

    let dif = rel.ganho_bytes();
    let pct = rel.ganho_percentual();
    linhas.push(format!(
        "Tamanho: {} → {} ({:+.1}%)",
        formatar_bytes(rel.tamanho_entrada_bytes),
        formatar_bytes(rel.tamanho_saida_bytes),
        -pct
    ));
    let _ = dif;
    linhas.push(format!(
        "Arquivos: {} → {}",
        rel.arquivos_antes, rel.arquivos_depois
    ));
    linhas.push(format!(
        "Verificações aprovadas: {}",
        rel.verificacoes_ok.len()
    ));
    linhas.push("Nota: UUIDs e versões foram mantidos. Talvez seja necessário remover a versão antiga antes de importar.".to_string());

    if !rel.problemas.is_empty() {
        linhas.push("**Principais problemas encontrados:**".to_string());
        for p in rel.problemas.iter().take(5) {
            linhas.push(format!(
                "- [{}] {}: {}",
                p.gravidade.rotulo(),
                escapar_discord(&p.arquivo),
                escapar_discord(&p.detalhe)
            ));
        }
        if rel.problemas.len() > 5 {
            linhas.push(format!(
                "… e mais {} no relatório `.md` anexo.",
                rel.problemas.len() - 5
            ));
        }
    }

    let aviso = format!("\n\n> {AVISO_OBRIGATORIO}");
    let mut corpo = linhas.join("\n");
    let limite_corpo = 1950usize.saturating_sub(aviso.chars().count());
    if corpo.chars().count() > limite_corpo {
        corpo = corpo.chars().take(limite_corpo.saturating_sub(1)).collect();
        corpo.push('…');
    }
    corpo.push_str(&aviso);
    corpo
}

/// Gera o relatorio completo em Markdown para envio como anexo `.md`.
pub fn renderizar_markdown(rel: &Relatorio) -> String {
    let mut md = String::new();
    md.push_str("# Relatório de Otimização (Etapa 1)\n\n");
    md.push_str(&format!(
        "- **Arquivo:** `{}`\n",
        sanitizar_codigo_md(&rel.nome_entrada)
    ));
    md.push_str(&format!(
        "- **Compatibilidade escolhida:** {}\n",
        rel.compatibilidade.como_texto()
    ));
    md.push_str(&format!(
        "- **Tamanho antes:** {}\n",
        formatar_bytes(rel.tamanho_entrada_bytes)
    ));
    md.push_str(&format!(
        "- **Tamanho depois:** {}\n",
        formatar_bytes(rel.tamanho_saida_bytes)
    ));
    md.push_str(&format!(
        "- **Diferença:** {} B ({:+.2}%)\n",
        -rel.ganho_bytes(),
        -rel.ganho_percentual()
    ));
    md.push_str(&format!(
        "- **Arquivos:** {} → {}\n",
        rel.arquivos_antes, rel.arquivos_depois
    ));

    if rel.devolveu_original {
        md.push_str(&format!(
            "- **Status:** Original devolvido ({})\n",
            rel.motivo_original.as_deref().unwrap_or("sem ganho seguro")
        ));
    }
    md.push_str("\n> **Nota:** UUIDs, versões e dependências não foram alterados. Pode ser preciso remover a versão antiga do jogo antes de importar.\n\n");

    md.push_str("## Etapas executadas\n\n");
    md.push_str("| Etapa | Status | Antes | Depois | Ganho | Alterados | Pulados |\n");
    md.push_str("|---|---|---:|---:|---:|---:|---:|\n");
    for e in &rel.etapas {
        let status = match e.status {
            StatusEtapa::Aplicada => "aplicada",
            StatusEtapa::Revertida => "revertida",
            StatusEtapa::Pulada => "pulada",
        };
        md.push_str(&format!(
            "| `{}` | {} | {} | {} | {} B | {} | {} |\n",
            e.nome,
            status,
            formatar_bytes(e.bytes_antes),
            formatar_bytes(e.bytes_depois),
            e.ganho_bytes(),
            e.arquivos_alterados,
            e.arquivos_pulados
        ));
    }

    let obs: Vec<(&str, &String)> = rel
        .etapas
        .iter()
        .flat_map(|e| e.observacoes.iter().map(move |o| (e.nome.as_str(), o)))
        .collect();
    if !obs.is_empty() {
        md.push_str("\n### Observações das etapas\n\n");
        for (etapa, texto) in obs {
            md.push_str(&format!("- `{etapa}`: {}\n", sanitizar_texto_md(texto)));
        }
    }

    md.push_str("\n## Verificações de integridade\n\n");
    for v in &rel.verificacoes_ok {
        md.push_str(&format!("- ✅ {v}\n"));
    }

    md.push_str("\n## Escopo da Etapa 1 (não testado aqui)\n\n");
    md.push_str("- Scripts não foram analisados nem agrupados (previsto para Etapa 3).\n");
    md.push_str("- `.brarchive` não foi aplicado nesta etapa (previsto para Etapa 2).\n");
    md.push_str("- O addon não foi aberto no Bedrock Dedicated Server nesta etapa (previsto para Etapa 2).\n");

    md.push_str("\n## Problemas apontados\n\n");
    if rel.problemas.is_empty() {
        md.push_str("Nenhum problema estático identificado.\n");
    } else {
        for p in &rel.problemas {
            md.push_str(&format!(
                "### [{}] `{}`\n- **Evidência:** {}\n- **Detalhe:** {}\n- **Motivo:** {}\n- **Sugestão:** {}\n\n",
                p.gravidade.rotulo(),
                sanitizar_codigo_md(&p.arquivo),
                p.evidencia.rotulo(),
                sanitizar_texto_md(&p.detalhe),
                sanitizar_texto_md(&p.motivo),
                sanitizar_texto_md(&p.sugestao),
            ));
        }
    }

    md.push_str("\n## Aviso obrigatório\n\n");
    md.push_str(&format!("> {}\n", rel.aviso_obrigatorio));
    md
}

fn sanitizar_codigo_md(s: &str) -> String {
    s.replace('`', "'").replace(['\n', '\r'], " ")
}

fn sanitizar_texto_md(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}
