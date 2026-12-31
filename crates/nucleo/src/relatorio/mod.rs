//! Dados, resumo para o Discord (com escape hostil) e relatorio completo em `.md`.

use serde::{Deserialize, Serialize};

use crate::pacote::EstruturaPacote;
use crate::{
    AVISO_OBRIGATORIO, Compatibilidade, OpcoesPerda, Problema, ResultadoEtapa, StatusEtapa,
};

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

/// Modo de execucao do comando (`otimizar` rapido ou `analisar` completo).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModoExecucao {
    #[default]
    Otimizar,
    Analisar,
}

impl ModoExecucao {
    pub fn como_texto(self) -> &'static str {
        match self {
            Self::Otimizar => "otimizar",
            Self::Analisar => "analisar",
        }
    }
}

/// Chamada a API do jogo agregada a partir de `.cpuprofile` (Etapa 4).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChamadaApiMedida {
    pub funcao: String,
    pub arquivo: String,
    pub chamadas_total: u64,
    pub chamadas_por_tick: f64,
    pub tempo_ativo_us: u64,
}

/// Estatisticas de tempo por tick coletadas via `.mcstats` (unidades em microssegundos).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MetricasTempoTick {
    pub amostras: usize,
    pub media_us: f64,
    pub p95_us: f64,
    pub p99_us: f64,
}

/// Resumo consolidado de desempenho medido no BDS (Etapa 4, Secoes 7 e 9).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ResumoDesempenho {
    #[serde(default)]
    pub modo: ModoExecucao,
    pub ticks_medidos: u64,
    pub ritmo_tick_ms_medio: Option<f64>,
    pub memoria_script_usada_kb: Option<f64>,
    pub memoria_script_alocada_kb: Option<f64>,
    pub base_mundo_sem_addon_level_tick_us: Option<f64>,
    pub level_tick_antes: Option<MetricasTempoTick>,
    pub level_tick_depois: Option<MetricasTempoTick>,
    pub script_tick_antes: Option<MetricasTempoTick>,
    pub script_tick_depois: Option<MetricasTempoTick>,
    pub script_job_tick_antes: Option<MetricasTempoTick>,
    pub script_job_tick_depois: Option<MetricasTempoTick>,
    pub comandos_por_tick_antes: Option<f64>,
    pub comandos_por_tick_depois: Option<f64>,
    #[serde(default)]
    pub chamadas_antes: Vec<ChamadaApiMedida>,
    #[serde(default)]
    pub chamadas_depois: Vec<ChamadaApiMedida>,
    #[serde(default)]
    pub diferencas_chamadas: Vec<String>,
    #[serde(default)]
    pub diferencas_inscricoes: Vec<String>,
    pub veredito_tempo: String,
    #[serde(default)]
    pub cenario_executado: Vec<String>,
    #[serde(default)]
    pub observacoes: Vec<String>,
}

/// Amostra antes/depois gerada por uma etapa com perda solicitada pelo usuario (Etapa 5).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AmostraPerda {
    pub categoria: String,
    pub arquivo_origem: String,
    pub bytes_antes: u64,
    pub bytes_depois: u64,
    pub detalhe: String,
    pub arquivo_amostra_antes: String,
    pub arquivo_amostra_depois: String,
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
    pub desempenho: Option<ResumoDesempenho>,
    #[serde(default)]
    pub opcoes_perda: OpcoesPerda,
    #[serde(default)]
    pub amostras_perda: Vec<AmostraPerda>,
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
    if let Some(d) = &rel.desempenho {
        if let Some(top) = d.chamadas_antes.first() {
            linhas.push(format!(
                "Desempenho ({}): top API `{}` ({:.2}×/tick) | {}",
                d.modo.como_texto(),
                escapar_discord(&top.funcao),
                top.chamadas_por_tick,
                escapar_discord(&d.veredito_tempo)
            ));
        } else {
            linhas.push(format!(
                "Desempenho ({}): {} ticks | {}",
                d.modo.como_texto(),
                d.ticks_medidos,
                escapar_discord(&d.veredito_tempo)
            ));
        }
    }
    if rel.opcoes_perda.tem_alguma_perda() {
        linhas.push(
            "**Atenção:** opções **com perda** foram aplicadas a seu pedido; confira as amostras antes/depois antes de publicar."
                .to_string(),
        );
    } else if rel.opcoes_perda.modo_maximo {
        linhas.push("Modo de compressão: `maximo` (sem perda).".to_string());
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
    let titulo = if rel.opcoes_perda.tem_alguma_perda() || rel.opcoes_perda.modo_maximo {
        "# Relatório de Otimização (Etapa 5)\n\n"
    } else if let Some(d) = &rel.desempenho {
        if d.modo == ModoExecucao::Analisar {
            "# Relatório de Análise de Desempenho (Etapa 4)\n\n"
        } else {
            "# Relatório de Otimização (Etapa 4)\n\n"
        }
    } else if rel.etapas.iter().any(|e| e.nome == "scripts_bundle") {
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

    if let Some(d) = &rel.desempenho {
        md.push_str("\n## Desempenho medido no servidor Bedrock\n\n");
        md.push_str(&format!("- **Modo:** `{}`\n", d.modo.como_texto()));
        md.push_str(&format!("- **Ticks medidos:** {}\n", d.ticks_medidos));
        md.push_str(&format!(
            "- **Veredito de tempo:** {}\n",
            sanitizar_texto_md(&d.veredito_tempo)
        ));
        if let Some(ritmo) = d.ritmo_tick_ms_medio {
            md.push_str(&format!("- **Ritmo médio do tick:** {ritmo:.2} ms\n"));
        }
        if let Some(base_us) = d.base_mundo_sem_addon_level_tick_us {
            md.push_str(&format!(
                "- **Base do mundo sem addon (`level_tick` médio):** {:.2} ms ({:.0} µs)\n",
                base_us / 1000.0,
                base_us
            ));
        }
        if let Some(usada) = d.memoria_script_usada_kb {
            let aloc_txt = d
                .memoria_script_alocada_kb
                .map(|a| format!(" / alocada {a:.1} KB"))
                .unwrap_or_default();
            md.push_str(&format!(
                "- **Memória dos scripts (total do runtime):** {usada:.1} KB{aloc_txt}\n"
            ));
        }
        if let Some(cmd_a) = d.comandos_por_tick_antes {
            let cmd_d = d
                .comandos_por_tick_depois
                .map(|v| format!(" → {v:.2}"))
                .unwrap_or_default();
            md.push_str(&format!("- **Comandos por tick:** {cmd_a:.2}{cmd_d}\n"));
        }
        if !d.cenario_executado.is_empty() {
            md.push_str("\n### Cenário executado\n\n");
            for c in &d.cenario_executado {
                md.push_str(&format!("- {}\n", sanitizar_texto_md(c)));
            }
        }
        if d.level_tick_antes.is_some()
            || d.script_tick_antes.is_some()
            || d.script_job_tick_antes.is_some()
        {
            md.push_str("\n### Tempos por tick (`.mcstats`)\n\n");
            md.push_str(
                "| Métrica | Antes média | Antes p95 | Antes p99 | Depois média | Depois p95 | Depois p99 |\n",
            );
            md.push_str("|---|---:|---:|---:|---:|---:|---:|\n");
            for (rotulo, a, b) in [
                ("`level_tick`", &d.level_tick_antes, &d.level_tick_depois),
                ("`script_tick`", &d.script_tick_antes, &d.script_tick_depois),
                (
                    "`script_job_tick`",
                    &d.script_job_tick_antes,
                    &d.script_job_tick_depois,
                ),
            ] {
                let (am, ap95, ap99) = formatar_metricas_linha(a.as_ref());
                let (bm, bp95, bp99) = formatar_metricas_linha(b.as_ref());
                md.push_str(&format!(
                    "| {rotulo} | {am} | {ap95} | {ap99} | {bm} | {bp95} | {bp99} |\n"
                ));
            }
        }
        if !d.chamadas_antes.is_empty() {
            md.push_str("\n### Principais chamadas à API (`.cpuprofile`, original)\n\n");
            md.push_str("| Função | Arquivo | Chamadas | Chamadas/tick | Tempo ativo |\n");
            md.push_str("|---|---|---:|---:|---:|\n");
            for c in d.chamadas_antes.iter().take(20) {
                md.push_str(&format!(
                    "| `{}` | `{}` | {} | {:.2} | {:.2} ms |\n",
                    sanitizar_codigo_md(&c.funcao),
                    sanitizar_codigo_md(&c.arquivo),
                    c.chamadas_total,
                    c.chamadas_por_tick,
                    c.tempo_ativo_us as f64 / 1000.0
                ));
            }
        }
        if !d.diferencas_chamadas.is_empty() {
            md.push_str("\n### Diferenças nas chamadas por tick\n\n");
            for dif in &d.diferencas_chamadas {
                md.push_str(&format!("- {}\n", sanitizar_texto_md(dif)));
            }
        }
        if !d.diferencas_inscricoes.is_empty() {
            md.push_str("\n### Diferenças nas inscrições de eventos\n\n");
            for dif in &d.diferencas_inscricoes {
                md.push_str(&format!("- {}\n", sanitizar_texto_md(dif)));
            }
        }
        if !d.observacoes.is_empty() {
            md.push_str("\n### Observações da medição\n\n");
            for obs in &d.observacoes {
                md.push_str(&format!("- {}\n", sanitizar_texto_md(obs)));
            }
        }
    }

    if !rel.amostras_perda.is_empty() {
        md.push_str("\n## Amostras antes/depois (opções com perda)\n\n");
        md.push_str("> **Modo com perda solicitado explicitamente pelo usuário.** Inspecione visualmente as imagens e ouça os áudios de amostra antes de publicar.\n\n");
        md.push_str("| Categoria | Arquivo original | Antes | Depois | Detalhe | Amostras |\n");
        md.push_str("|---|---|---:|---:|---|---|\n");
        for a in &rel.amostras_perda {
            md.push_str(&format!(
                "| `{}` | `{}` | {} | {} | {} | `{}`, `{}` |\n",
                sanitizar_codigo_md(&a.categoria),
                sanitizar_codigo_md(&a.arquivo_origem),
                formatar_bytes(a.bytes_antes),
                formatar_bytes(a.bytes_depois),
                sanitizar_texto_md(&a.detalhe),
                sanitizar_codigo_md(&a.arquivo_amostra_antes),
                sanitizar_codigo_md(&a.arquivo_amostra_depois),
            ));
        }
    }

    md.push_str("\n## Escopo ainda não incluído nesta etapa\n\n");
    if rel.desempenho.is_none() {
        md.push_str(
            "- Medição detalhada com profiler, `.mcstats` e jogador simulado (disponível com `bds_dir` configurado / `/analisar`).\n",
        );
    }
    if !rel.opcoes_perda.tem_alguma_perda() {
        md.push_str(
            "- Opções com perda (paleta 256 cores, ícone 128×128 e áudio Ogg mono q2) não foram solicitadas neste pedido; ative explicitamente via flags/opções se quiser reduzir ainda mais mídia.\n",
        );
    }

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

fn formatar_metricas_linha(m: Option<&MetricasTempoTick>) -> (String, String, String) {
    match m {
        Some(v) if v.amostras > 0 => (
            format!("{:.2} ms", v.media_us / 1000.0),
            format!("{:.2} ms", v.p95_us / 1000.0),
            format!("{:.2} ms", v.p99_us / 1000.0),
        ),
        _ => ("—".to_string(), "—".to_string(), "—".to_string()),
    }
}
