//! Dados, resumo para o Discord (com escape hostil) e relatorio completo em `.md`.

use serde::{Deserialize, Serialize};

use crate::pacote::EstruturaPacote;
use crate::{
    AVISO_OBRIGATORIO, Compatibilidade, Gravidade, OpcoesPerda, Problema, ResultadoEtapa,
    StatusEtapa,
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
    linhas.push(format!("**{nome}**"));

    if rel.devolveu_original {
        let motivo = rel
            .motivo_original
            .as_deref()
            .unwrap_or("nenhuma etapa reduziu o tamanho mantendo integridade");
        linhas.push(format!("Original devolvido: {}", escapar_discord(motivo)));
    }

    let ganho = rel.ganho_bytes();
    let pct = rel.ganho_percentual();
    let economia_txt = if ganho > 0 {
        format!(", economia de {}", formatar_bytes(ganho as u64))
    } else {
        String::new()
    };
    linhas.push(format!(
        "Tamanho: {} → {} ({:+.1}%{economia_txt})",
        formatar_bytes(rel.tamanho_entrada_bytes),
        formatar_bytes(rel.tamanho_saida_bytes),
        -pct
    ));
    linhas.push(format!(
        "Arquivos: {} → {} | Verificações ok: {}",
        rel.arquivos_antes,
        rel.arquivos_depois,
        rel.verificacoes_ok.len()
    ));

    // Maiores ganhos por etapa em 1 linha
    let mut ganhos_etapas: Vec<(&str, i64)> = rel
        .etapas
        .iter()
        .filter(|e| e.status == StatusEtapa::Aplicada && e.ganho_bytes() > 0)
        .map(|e| (e.nome.as_str(), e.ganho_bytes()))
        .collect();
    ganhos_etapas.sort_by_key(|a| std::cmp::Reverse(a.1));
    let mut partes_ganhos: Vec<String> = ganhos_etapas
        .iter()
        .take(3)
        .map(|(n, b)| format!("`{n}` (−{})", formatar_bytes(*b as u64)))
        .collect();
    if rel
        .etapas
        .iter()
        .any(|e| e.nome == "achatar_pastas" && e.status == StatusEtapa::Aplicada)
    {
        partes_ganhos.push("`achatar_pastas`".to_string());
    }
    if rel
        .etapas
        .iter()
        .any(|e| e.nome == "brarchive" && e.status == StatusEtapa::Aplicada)
    {
        partes_ganhos.push("`brarchive` (ganho no zip)".to_string());
    }
    if !partes_ganhos.is_empty() {
        linhas.push(format!("Maiores ganhos: {}", partes_ganhos.join(", ")));
    }

    if let Some(ts) = &rel.teste_servidor {
        if ts.executado {
            let status_bds = if ts.aprovado { "aprovado" } else { "reprovado" };
            linhas.push(format!(
                "BDS: {status_bds} (E:{}→{}, B:{}→{}, I:{}→{})",
                ts.entidades_antes,
                ts.entidades_depois,
                ts.blocos_antes,
                ts.blocos_depois,
                ts.itens_antes,
                ts.itens_depois
            ));
        } else if let Some(motivo) = &ts.motivo_nao_testado {
            linhas.push(format!("BDS: não executado ({})", escapar_discord(motivo)));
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
            "**Atenção:** opções **com perda** aplicadas a seu pedido; confira as amostras antes de publicar."
                .to_string(),
        );
    } else if rel.opcoes_perda.modo_maximo {
        linhas.push("Modo de compressão: `maximo` (sem perda).".to_string());
    }

    // Prioriza pontos criticos (Alta/Media) no resumo do Discord
    let criticos: Vec<&Problema> = rel
        .problemas
        .iter()
        .filter(|p| matches!(p.gravidade, Gravidade::Alta | Gravidade::Media))
        .collect();
    if !criticos.is_empty() {
        linhas.push("**Pontos críticos:**".to_string());
        for p in criticos.iter().take(4) {
            linhas.push(format!(
                "- [{}] {}: {}",
                p.gravidade.rotulo(),
                escapar_discord(&p.arquivo),
                escapar_discord(&p.detalhe)
            ));
        }
        let restantes = rel.problemas.len().saturating_sub(4.min(criticos.len()));
        if restantes > 0 {
            linhas.push(format!(
                "… e mais {restantes} item(ns) no relatório `.md` anexo."
            ));
        }
    } else if !rel.problemas.is_empty() {
        linhas.push("**Pontos críticos:** nenhum (Alta/Média).".to_string());
        for p in rel.problemas.iter().take(3) {
            linhas.push(format!(
                "- [{}] {}: {}",
                p.gravidade.rotulo(),
                escapar_discord(&p.arquivo),
                escapar_discord(&p.detalhe)
            ));
        }
        if rel.problemas.len() > 3 {
            linhas.push(format!(
                "… e mais {} no relatório `.md` anexo.",
                rel.problemas.len() - 3
            ));
        }
    } else {
        linhas.push("**Pontos críticos:** nenhum encontrado.".to_string());
    }

    linhas.push(
        "Nota: UUIDs e versões foram mantidos; remova a versão antiga antes de importar."
            .to_string(),
    );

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
    let titulo = if rel
        .desempenho
        .as_ref()
        .is_some_and(|d| d.modo == ModoExecucao::Analisar)
    {
        "# Relatório de Análise de Desempenho\n\n"
    } else {
        "# Relatório de Otimização\n\n"
    };
    md.push_str(titulo);

    let ganho = rel.ganho_bytes();
    let pct = rel.ganho_percentual();
    let resumo_ganho = if ganho > 0 {
        format!(
            "{} → {} (**−{} / −{:.2}%**)",
            formatar_bytes(rel.tamanho_entrada_bytes),
            formatar_bytes(rel.tamanho_saida_bytes),
            formatar_bytes(ganho as u64),
            pct
        )
    } else {
        format!(
            "{} → {} ({:+.2}%)",
            formatar_bytes(rel.tamanho_entrada_bytes),
            formatar_bytes(rel.tamanho_saida_bytes),
            -pct
        )
    };
    md.push_str(&format!(
        "- **Arquivo:** `{}`\n",
        sanitizar_codigo_md(&rel.nome_entrada)
    ));
    md.push_str(&format!("- **Ganho total:** {resumo_ganho}\n"));
    md.push_str(&format!(
        "- **Arquivos:** {} → {}\n",
        rel.arquivos_antes, rel.arquivos_depois
    ));
    md.push_str(&format!(
        "- **Compatibilidade:** {}\n",
        rel.compatibilidade.como_texto()
    ));

    if let Some(ts) = &rel.teste_servidor {
        if ts.executado {
            let status = if ts.aprovado { "Aprovado" } else { "Reprovado" };
            let ver = ts
                .versao_servidor
                .as_deref()
                .map(|v| format!(" `{}`", sanitizar_codigo_md(v)))
                .unwrap_or_default();
            let extra_boot = match (ts.tempo_inicializacao_ms, ts.pico_memoria_bds_mb) {
                (Some(ms), Some(mb)) => format!(" · boot {ms} ms · pico {mb:.1} MB"),
                (Some(ms), None) => format!(" · boot {ms} ms"),
                (None, Some(mb)) => format!(" · pico {mb:.1} MB"),
                (None, None) => String::new(),
            };
            md.push_str(&format!(
                "- **Teste BDS{ver}:** {status} (entidades {}→{}, blocos {}→{}, itens {}→{}){extra_boot}\n",
                ts.entidades_antes,
                ts.entidades_depois,
                ts.blocos_antes,
                ts.blocos_depois,
                ts.itens_antes,
                ts.itens_depois
            ));
        } else {
            md.push_str(&format!(
                "- **Teste BDS:** Não executado ({})\n",
                sanitizar_texto_md(
                    ts.motivo_nao_testado
                        .as_deref()
                        .unwrap_or("servidor de teste indisponível")
                )
            ));
        }
    }

    if rel.devolveu_original {
        md.push_str(&format!(
            "- **Status:** Original devolvido ({})\n",
            rel.motivo_original.as_deref().unwrap_or("sem ganho seguro")
        ));
    }
    md.push_str("\n> **Nota:** UUIDs, versões e dependências foram mantidos. Talvez seja preciso remover a versão antiga antes de importar.\n");

    if let Some(ia) = &rel.resumo_ia {
        let limpo: String = ia
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .collect();
        let limpo = limpo.trim();
        if !limpo.is_empty() {
            md.push_str("\n## Resumo executivo (IA)\n\n");
            md.push_str("_Gerado apenas a partir das métricas/resultados (nenhum arquivo do addon foi enviado)._\n\n");
            md.push_str(limpo);
            md.push('\n');
        }
    }

    if let Some(ts) = &rel.teste_servidor
        && ts.executado
    {
        if !ts.diferencas_registro.is_empty() {
            md.push_str("\n### Diferenças no registro (BDS)\n\n");
            for d in &ts.diferencas_registro {
                md.push_str(&format!("- `{}`\n", sanitizar_codigo_md(d)));
            }
        }
        if !ts.erros_novos.is_empty() {
            md.push_str("\n### Erros novos detectados no otimizado (BDS)\n\n");
            for e in &ts.erros_novos {
                md.push_str(&format!("- {}\n", sanitizar_texto_md(e)));
            }
        }
        if !ts.avisos_novos.is_empty() {
            md.push_str("\n### Avisos novos detectados no otimizado (BDS)\n\n");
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
    }

    md.push_str("\n## Ganhos por etapa\n\n");
    md.push_str("| Etapa | Status | Antes | Depois | Ganho | Alterados |\n");
    md.push_str("|---|---|---:|---:|---:|---:|\n");
    for e in &rel.etapas {
        let status = match e.status {
            StatusEtapa::Aplicada => "aplicada",
            StatusEtapa::Revertida => "revertida",
            StatusEtapa::Pulada => "pulada",
        };
        let ganho_celula = if e.nome == "brarchive" {
            let dif = e.bytes_depois as i64 - e.bytes_antes as i64;
            if dif >= 0 {
                format!(
                    "+{} em disco *(ganho no zip final)*",
                    formatar_bytes(dif as u64)
                )
            } else {
                format!("−{}", formatar_bytes((-dif) as u64))
            }
        } else if e.nome == "achatar_pastas" {
            "subpastas → raiz *(ganho no .brarchive/zip)*".to_string()
        } else {
            let g = e.ganho_bytes();
            if g > 0 {
                format!("−{}", formatar_bytes(g as u64))
            } else if g < 0 {
                format!("+{}", formatar_bytes((-g) as u64))
            } else {
                "0 B".to_string()
            }
        };
        md.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | {} |\n",
            e.nome,
            status,
            formatar_bytes(e.bytes_antes),
            formatar_bytes(e.bytes_depois),
            ganho_celula,
            e.arquivos_alterados
        ));
    }

    let obs: Vec<(&str, &String)> = rel
        .etapas
        .iter()
        .flat_map(|e| e.observacoes.iter().map(move |o| (e.nome.as_str(), o)))
        .collect();
    if !obs.is_empty() {
        md.push_str("\n### Observações\n\n");
        for (etapa, texto) in obs {
            md.push_str(&format!("- `{etapa}`: {}\n", sanitizar_texto_md(texto)));
        }
    }

    md.push_str("\n## Pontos críticos deste addon\n\n");
    let criticos: Vec<&Problema> = rel
        .problemas
        .iter()
        .filter(|p| matches!(p.gravidade, Gravidade::Alta | Gravidade::Media))
        .collect();
    let opcionais: Vec<&Problema> = rel
        .problemas
        .iter()
        .filter(|p| matches!(p.gravidade, Gravidade::Baixa | Gravidade::Info))
        .collect();

    if criticos.is_empty() {
        md.push_str("Nenhum ponto crítico (Alta/Média) detectado neste addon.\n");
    } else {
        for p in &criticos {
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

    if !opcionais.is_empty() {
        md.push_str("\n### Melhorias opcionais (Baixa / Info)\n\n");
        md.push_str("| Gravidade | Arquivo | Evidência | Detalhe e sugestão |\n");
        md.push_str("|---|---|---|---|\n");
        for p in opcionais.iter().take(15) {
            md.push_str(&format!(
                "| {} | `{}` | {} | {} — {} |\n",
                p.gravidade.rotulo(),
                sanitizar_codigo_md(&p.arquivo),
                p.evidencia.rotulo(),
                sanitizar_texto_md(&p.detalhe).replace('|', "\\|"),
                sanitizar_texto_md(&p.sugestao).replace('|', "\\|"),
            ));
        }
        if opcionais.len() > 15 {
            md.push_str(&format!(
                "\n*… e mais {} sugestão(ões) de baixa prioridade omitida(s).*\n",
                opcionais.len() - 15
            ));
        }
    }

    if let Some(d) = &rel.desempenho {
        md.push_str("\n## Desempenho medido\n\n");
        md.push_str(&format!(
            "- **Modo:** `{}` · **Ticks:** {} · **Veredito:** {}\n",
            d.modo.como_texto(),
            d.ticks_medidos,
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
            for c in d.chamadas_antes.iter().take(10) {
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

    if !rel.verificacoes_ok.is_empty() {
        md.push_str("\n## Verificações de integridade\n\n");
        for v in &rel.verificacoes_ok {
            md.push_str(&format!("- ✅ {v}\n"));
        }
    }

    if !rel.opcoes_perda.tem_alguma_perda() {
        md.push_str("\n> Dica: ative opções com perda (`perda_paleta`, `perda_icone`, `perda_audio`) se quiser reduzir mídia ainda mais.\n");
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
