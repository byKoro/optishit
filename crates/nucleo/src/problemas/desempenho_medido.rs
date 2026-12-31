//! Regras de problemas baseadas estritamente em evidencias medidas no BDS (Etapa 4, Secao 9).

use crate::relatorio::ResumoDesempenho;
use crate::{Gravidade, Problema, TipoEvidencia};

/// Analisa `ResumoDesempenho` e gera problemas com `TipoEvidencia::Medida`.
pub fn analisar_desempenho_medido(res: &ResumoDesempenho) -> Vec<Problema> {
    let mut out = Vec::new();

    for dif in &res.diferencas_chamadas {
        out.push(Problema {
            gravidade: Gravidade::Alta,
            arquivo: "scripts".to_string(),
            evidencia: TipoEvidencia::Medida,
            detalhe: format!("Aumento medido de chamadas à API após otimização: {dif}"),
            motivo: "Otimizações não devem aumentar o número de chamadas por tick.".to_string(),
            sugestao:
                "Etapa responsável deve ser revertida; verifique o status das etapas no relatório."
                    .to_string(),
        });
    }

    for dif in &res.diferencas_inscricoes {
        out.push(Problema {
            gravidade: Gravidade::Alta,
            arquivo: "scripts".to_string(),
            evidencia: TipoEvidencia::Medida,
            detalhe: format!("Mudança medida nas inscrições de eventos: {dif}"),
            motivo: "Alteração nas inscrições pode indicar quebra na inicialização dos scripts."
                .to_string(),
            sugestao: "Reverta a etapa de scripts e compare o bundle gerado.".to_string(),
        });
    }

    if res.veredito_tempo.to_ascii_lowercase().starts_with("piora") {
        out.push(Problema {
            gravidade: Gravidade::Alta,
            arquivo: "servidor".to_string(),
            evidencia: TipoEvidencia::Medida,
            detalhe: format!("Regressão de tempo medida: {}", res.veredito_tempo),
            motivo: "A diferença excedeu o limite de tolerância de 15% na média ou 25% no p99."
                .to_string(),
            sugestao: "Considere usar o original ou desativar a etapa que causou a regressão."
                .to_string(),
        });
    }

    // Avalia chamadas medidas no addon (baseline antes)
    for c in &res.chamadas_antes {
        let fn_low = c.funcao.to_ascii_lowercase();
        if fn_low.contains("getentities") && c.chamadas_por_tick >= 1.0 {
            out.push(Problema {
                gravidade: Gravidade::Media,
                arquivo: c.arquivo.clone(),
                evidencia: TipoEvidencia::Medida,
                detalhe: format!(
                    "`{}` chamado {:.2}×/tick ({} chamadas em {} ticks).",
                    c.funcao, c.chamadas_por_tick, c.chamadas_total, res.ticks_medidos
                ),
                motivo: "Consultas frequentes a entidades tendem a crescer conforme mais mobs/itens existem no mundo."
                    .to_string(),
                sugestao: "Aplique filtros (`type`, `location`, `maxDistance`), reduza a frequência ou use eventos."
                    .to_string(),
            });
        } else if fn_low.contains("runcommand") && c.chamadas_por_tick >= 0.5 {
            out.push(Problema {
                gravidade: Gravidade::Media,
                arquivo: c.arquivo.clone(),
                evidencia: TipoEvidencia::Medida,
                detalhe: format!(
                    "`{}` chamado {:.2}×/tick ({} chamadas em {} ticks).",
                    c.funcao, c.chamadas_por_tick, c.chamadas_total, res.ticks_medidos
                ),
                motivo: "Comandos recorrentes via script têm custo de parsing e despacho maior que a API nativa."
                    .to_string(),
                sugestao: "Substitua por métodos diretos de `@minecraft/server` sempre que possível."
                    .to_string(),
            });
        } else if fn_low.contains("getblock") && c.chamadas_por_tick >= 5.0 {
            out.push(Problema {
                gravidade: Gravidade::Media,
                arquivo: c.arquivo.clone(),
                evidencia: TipoEvidencia::Medida,
                detalhe: format!(
                    "`{}` chamado {:.2}×/tick ({} chamadas em {} ticks).",
                    c.funcao, c.chamadas_por_tick, c.chamadas_total, res.ticks_medidos
                ),
                motivo: "Leituras intensivas bloco a bloco pressionam a ponte JS↔C++.".to_string(),
                sugestao:
                    "Use `getBlocks` com volume/filtro ou espaçamento maior entre varreduras."
                        .to_string(),
            });
        } else if (fn_low.contains("::dimension") || fn_low.contains("getdimension"))
            && c.chamadas_por_tick >= 2.0
        {
            out.push(Problema {
                gravidade: Gravidade::Baixa,
                arquivo: c.arquivo.clone(),
                evidencia: TipoEvidencia::Medida,
                detalhe: format!(
                    "`{}` chamado {:.2}×/tick ({} chamadas em {} ticks).",
                    c.funcao, c.chamadas_por_tick, c.chamadas_total, res.ticks_medidos
                ),
                motivo: "Acesso repetido à dimensão pode ser evitado guardando a referência em variável local."
                    .to_string(),
                sugestao: "Leia `world.getDimension(...)` ou `entity.dimension` uma vez por tick/execução."
                    .to_string(),
            });
        } else if (fn_low.contains("playsound") || fn_low.contains("spawnparticle"))
            && c.chamadas_por_tick >= 1.0
        {
            out.push(Problema {
                gravidade: Gravidade::Baixa,
                arquivo: c.arquivo.clone(),
                evidencia: TipoEvidencia::Medida,
                detalhe: format!(
                    "`{}` chamado {:.2}×/tick ({} chamadas em {} ticks).",
                    c.funcao, c.chamadas_por_tick, c.chamadas_total, res.ticks_medidos
                ),
                motivo: "Efeitos disparados em alta frequência por script consomem CPU e rede."
                    .to_string(),
                sugestao:
                    "Use animações/controladores em repetição no resource pack quando possível."
                        .to_string(),
            });
        }
    }

    if let Some(st) = &res.script_tick_antes
        && (st.media_us >= 2000.0 || st.p99_us >= 10_000.0)
    {
        out.push(Problema {
            gravidade: if st.p99_us >= 10_000.0 {
                Gravidade::Media
            } else {
                Gravidade::Baixa
            },
            arquivo: "scripts".to_string(),
            evidencia: TipoEvidencia::Medida,
            detalhe: format!(
                "`script_tick` medido no original: média {:.2} ms, p99 {:.2} ms ({} amostras).",
                st.media_us / 1000.0,
                st.p99_us / 1000.0,
                st.amostras
            ),
            motivo: "Um tick completo tem orçamento de 50 ms; scripts acima de 2 ms médios ou 10 ms no p99 reduzem a folga do servidor."
                .to_string(),
            sugestao: "Distribua tarefas pesadas entre ticks (orçamento ~3 ms/tick) e reduza chamadas da tabela acima."
                .to_string(),
        });
    }

    out
}
