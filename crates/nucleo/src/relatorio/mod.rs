//! Dados, resumo para o Discord (com escape hostil) e relatorio completo em `.md`.

use serde::{Deserialize, Serialize};

use crate::pacote::EstruturaPacote;
use crate::{AVISO_OBRIGATORIO, Compatibilidade, Problema, ResultadoEtapa, StatusEtapa};

/// Resultado da comparacao antes/depois no Bedrock Dedicated Server isolado (Etapa 2).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ResumoTesteServidor {
    pub executado: bool,
    pub aprovado: bool,
    pub motivo_nao_testado: Option<String>,
    pub versao_servidor: Option<String>,
    pub erros_novos: Vec<String>,
    pub avisos_novos: Vec<String>,
    pub erros_preexistentes: Vec<String>,
    pub entidades_antes: usize,
    pub entidades_depois: usize,
    pub blocos_antes: usize,
    pub blocos_depois: usize,
    pub itens_antes: usize,
    pub itens_depois: usize,
    pub diferencas_registro: Vec<String>,
    pub pico_memoria_bds_mb: Option<f64>,
    pub tempo_inicializacao_ms: Option<u64>,
}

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
    #[serde(default)]
    pub teste_servidor: Option<ResumoTesteServidor>,
    #[serde(default)]
    pub resumo_ia: Option<String>,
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
    if let Some(ts) = &rel.teste_servidor {
        if ts.executado {
            let status_bds = if ts.aprovado { "aprovado" } else { "reprovado" };
            linhas.push(format!(
                "Teste no servidor Bedrock: {status_bds} (entidades {}→{}, blocos {}→{}, itens {}→{})",
                ts.entidades_antes,
                ts.entidades_depois,
                ts.blocos_antes,
                ts.blocos_depois,
                ts.itens_antes,
                ts.itens_depois
            ));
        } else if let Some(motivo) = &ts.motivo_nao_testado {
            linhas.push(format!(
                "Teste no servidor Bedrock: não executado ({})",
                escapar_discord(motivo)
            ));
        }
    }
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
    if let Some(ia) = &rel.resumo_ia {
        let trecho_ia = escapar_discord(ia.trim());
        if !trecho_ia.is_empty() {
            let espaco = 1950usize
                .saturating_sub(aviso.chars().count())
                .saturating_sub(corpo.chars().count())
                .saturating_sub(18);
            if espaco > 40 {
                let curto: String = trecho_ia.chars().take(espaco).collect();
                corpo.push_str(&format!("\n\n**Resumo (IA):** {curto}"));
            }
        }
    }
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
    let titulo = if rel.etapas.iter().any(|e| e.nome == "scripts_bundle") {
        "# Relatório de Otimização (Etapa 3)\n\n"
    } else if rel.teste_servidor.is_some() || rel.etapas.iter().any(|e| e.nome == "brarchive") {
        "# Relatório de Otimização (Etapa 2)\n\n"
    } else {
        "# Relatório de Otimização (Etapa 1)\n\n"
    };
    md.push_str(titulo);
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

    if let Some(ts) = &rel.teste_servidor {
        md.push_str("\n## Teste no servidor Bedrock isolado\n\n");
        if ts.executado {
            md.push_str(&format!(
                "- **Status:** {}\n",
                if ts.aprovado { "Aprovado" } else { "Reprovado" }
            ));
            if let Some(v) = &ts.versao_servidor {
                md.push_str(&format!(
                    "- **Versão do servidor:** `{}`\n",
                    sanitizar_codigo_md(v)
                ));
            }
            if let Some(ms) = ts.tempo_inicializacao_ms {
                md.push_str(&format!("- **Tempo de inicialização:** {ms} ms\n"));
            }
            if let Some(mb) = ts.pico_memoria_bds_mb {
                md.push_str(&format!("- **Pico de memória do BDS:** {mb:.1} MB\n"));
            }
            md.push_str(&format!(
                "- **Registro:** entidades {} → {}, blocos {} → {}, itens {} → {}\n",
                ts.entidades_antes,
                ts.entidades_depois,
                ts.blocos_antes,
                ts.blocos_depois,
                ts.itens_antes,
                ts.itens_depois
            ));
            if !ts.diferencas_registro.is_empty() {
                md.push_str("\n### Diferenças no registro\n\n");
                for d in &ts.diferencas_registro {
                    md.push_str(&format!("- `{}`\n", sanitizar_codigo_md(d)));
                }
            }
            if !ts.erros_novos.is_empty() {
                md.push_str("\n### Erros novos detectados no otimizado\n\n");
                for e in &ts.erros_novos {
                    md.push_str(&format!("- {}\n", sanitizar_texto_md(e)));
                }
            }
            if !ts.avisos_novos.is_empty() {
                md.push_str("\n### Avisos novos detectados no otimizado\n\n");
                for a in &ts.avisos_novos {
                    md.push_str(&format!("- {}\n", sanitizar_texto_md(a)));
                }
            }
            if !ts.erros_preexistentes.is_empty() {
                md.push_str("\n### Erros pré-existentes no original (não reprovaram)\n\n");
                for e in &ts.erros_preexistentes {
                    md.push_str(&format!("- {}\n", sanitizar_texto_md(e)));
                }
            }
        } else {
            md.push_str(&format!(
                "- **Status:** Não executado ({})\n",
                sanitizar_texto_md(
                    ts.motivo_nao_testado
                        .as_deref()
                        .unwrap_or("servidor de teste indisponível")
                )
            ));
        }
    }

    md.push_str("\n## Escopo ainda não incluído nesta etapa\n\n");
    md.push_str("- Medição detalhada com profiler, `.mcstats` e jogador simulado (previsto para Etapa 4).\n");
    md.push_str("- Opções com perda mediante pedido explícito do usuário: paleta 256 cores, ícones e áudio Ogg (previsto para Etapa 5).\n");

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

    if let Some(ia) = &rel.resumo_ia {
        let limpo: String = ia
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .collect();
        let limpo = limpo.trim();
        if !limpo.is_empty() {
            md.push_str("\n## Resumo e próximos passos (gerado por IA)\n\n");
            md.push_str("_Gerado apenas a partir das métricas/resultados acima (nenhum arquivo do addon foi enviado)._\n\n");
            md.push_str(limpo);
            md.push('\n');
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
