//! Regras estaticas de padroes de script via `oxc_parser` (somente leitura, Secao 9).
//!
//! Nunca afirma que algo esta lento sem medida — sempre marca `TipoEvidencia::Estatica`
//! e inclui linha:coluna + trecho curto (util em arquivos minificados).

use std::fs;
use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, CallExpression, DoWhileStatement, Expression, ForInStatement, ForOfStatement,
    ForStatement, StaticMemberExpression, TryStatement, WhileStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;

use crate::pacote::{Inventario, ManifestoInfo, TipoArquivo};
use crate::{Gravidade, Limites, Problema, RegraProblema, TipoEvidencia};

const MAX_PROBLEMAS_POR_ARQUIVO: usize = 12;

/// Detecta padroes de script que costumam gerar custo extra por tick (sem afirmar lentidao medida).
pub struct RegraPadroesScripts;

impl RegraProblema for RegraPadroesScripts {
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
            .filter(|i| i.tipo == TipoArquivo::Script)
        {
            if !item.caminho.ends_with(".js") && !item.caminho.ends_with(".mjs") {
                continue;
            }
            let Ok(codigo) = fs::read_to_string(pasta.join(&item.caminho)) else {
                continue;
            };
            out.extend(analisar_padroes_codigo_js(&item.caminho, &codigo));
        }
        out
    }
}

/// Analisa padroes de desempenho em um unico arquivo JS e devolve problemas com linha:coluna e trecho.
pub fn analisar_padroes_codigo_js(arquivo: &str, codigo: &str) -> Vec<Problema> {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, codigo, SourceType::mjs()).parse();
    if !ret.diagnostics.is_empty() {
        return Vec::new();
    }

    let mut v = VisitantePadroes::new(codigo);
    v.visit_program(&ret.program);
    let mut out = Vec::new();

    if v.run_interval_1_spans.len() > 1 {
        let pos = linha_coluna_trecho(codigo, v.run_interval_1_spans[0]);
        out.push(Problema {
            gravidade: Gravidade::Media,
            arquivo: arquivo.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: format!(
                "{} chamadas a `runInterval(..., 1)` encontradas ({pos}).",
                v.run_interval_1_spans.len()
            ),
            motivo: "Vários laços rodando a cada tick dificultam escalonar trabalho e distribuir carga entre ticks."
                .to_string(),
            sugestao: "Reúna em um único `runInterval` agendador que chama apenas as tarefas vencidas."
                .to_string(),
        });
    }

    for (span, sem_filtro) in v.get_entities_spans.iter().copied().take(2) {
        let pos = linha_coluna_trecho(codigo, span);
        let detalhe = if sem_filtro {
            format!("`getEntities()` sem filtro ({pos}).")
        } else {
            format!("`getEntities(...)` dentro de `runInterval` ({pos}).")
        };
        out.push(Problema {
            gravidade: Gravidade::Media,
            arquivo: arquivo.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe,
            motivo: "Consultar entidades sem filtro ou todo tick percorre mais entidades que o necessário (confirme o impacto na medição)."
                .to_string(),
            sugestao: "Use filtro por `type`, `location`/`maxDistance` ou prefira eventos."
                .to_string(),
        });
    }

    if let Some(span) = v.get_block_loop_span {
        let pos = linha_coluna_trecho(codigo, span);
        out.push(Problema {
            gravidade: Gravidade::Media,
            arquivo: arquivo.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: format!("Busca `getBlock(...)` dentro de laço ({pos})."),
            motivo: "Muitas chamadas individuais `getBlock` cruzam a ponte JS↔C++ repetidamente."
                .to_string(),
            sugestao: "Quando possível, use `dimension.getBlocks` com volume e filtro.".to_string(),
        });
    }

    if let Some(span) = v.run_command_interval_span {
        let pos = linha_coluna_trecho(codigo, span);
        out.push(Problema {
            gravidade: Gravidade::Media,
            arquivo: arquivo.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: format!("`runCommand` dentro de `runInterval` ({pos})."),
            motivo: "O primeiro comando da sessão custa cerca de ~150 ms na referência medida, e chamadas contínuas adicionam overhead por tick."
                .to_string(),
            sugestao: "Prefira métodos nativos da API; se precisar de comando, considere pré-aquecer com uma `.mcfunction` no pack."
                .to_string(),
        });
    }

    if let Some(span) = v.dim_repetido_span {
        let pos = linha_coluna_trecho(codigo, span);
        out.push(Problema {
            gravidade: Gravidade::Baixa,
            arquivo: arquivo.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: format!("Leitura repetida de `.dimension` em laço ({pos})."),
            motivo: "Em referência medida com 48 entidades, ler `entity.dimension` várias vezes representou ~21% do tempo de script."
                .to_string(),
            sugestao: "Guarde `const dim = entity.dimension` uma única vez por execução do laço."
                .to_string(),
        });
    }

    if let Some(span) = v.escrita_interval_span {
        let pos = linha_coluna_trecho(codigo, span);
        out.push(Problema {
            gravidade: Gravidade::Baixa,
            arquivo: arquivo.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: format!(
                "Gravação de propriedade/bloco dentro de `runInterval` ({pos})."
            ),
            motivo: "Gravar propriedades dinâmicas ou blocos sem verificar mudança gera trabalho desnecessário."
                .to_string(),
            sugestao: "Compare com o valor anterior e grave somente quando realmente mudar."
                .to_string(),
        });
    }

    if v.tem_run_interval_com_consulta && !v.menciona_jogadores {
        let pos = linha_coluna_trecho(codigo, v.primeiro_run_interval.unwrap_or(0));
        out.push(Problema {
            gravidade: Gravidade::Info,
            arquivo: arquivo.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: format!("`runInterval` consulta o mundo sem checar jogadores ativos ({pos})."),
            motivo: "Executar varreduras quando não há ninguém por perto desperdiça ticks."
                .to_string(),
            sugestao: "Coloque máquinas/tarefas para dormir quando não houver jogadores próximos."
                .to_string(),
        });
    }

    if let Some(span) = v.laco_mutavel_sem_try_span {
        let pos = linha_coluna_trecho(codigo, span);
        out.push(Problema {
            gravidade: Gravidade::Baixa,
            arquivo: arquivo.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: format!(
                "Laço com chamada que pode lançar erro sem `try/catch` interno ({pos})."
            ),
            motivo: "Se uma entidade/bloco falhar (ex.: chunk descarregado), o erro interrompe todos os demais itens do laço."
                .to_string(),
            sugestao: "Envolva o corpo por item em `try/catch` ou valide `isValid` antes de operar."
                .to_string(),
        });
    }

    if let Some(span) = v.efeito_interval_span {
        let pos = linha_coluna_trecho(codigo, span);
        out.push(Problema {
            gravidade: Gravidade::Baixa,
            arquivo: arquivo.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: format!(
                "Som, partícula ou animação disparados dentro de `runInterval` ({pos})."
            ),
            motivo: "Disparar efeitos visuais/sonoros via script a cada tick gera tráfego e chamadas extras."
                .to_string(),
            sugestao: "Prefira animação em repetição ou particle/sound controller no resource pack."
                .to_string(),
        });
    }

    out.truncate(MAX_PROBLEMAS_POR_ARQUIVO);
    out
}

struct VisitantePadroes<'s> {
    codigo: &'s str,
    depth_interval: usize,
    depth_loop: usize,
    depth_try: usize,
    dim_no_laco: usize,
    run_interval_1_spans: Vec<u32>,
    primeiro_run_interval: Option<u32>,
    get_entities_spans: Vec<(u32, bool)>,
    get_block_loop_span: Option<u32>,
    run_command_interval_span: Option<u32>,
    dim_repetido_span: Option<u32>,
    escrita_interval_span: Option<u32>,
    laco_mutavel_sem_try_span: Option<u32>,
    efeito_interval_span: Option<u32>,
    tem_run_interval_com_consulta: bool,
    menciona_jogadores: bool,
}

impl<'s> VisitantePadroes<'s> {
    fn new(codigo: &'s str) -> Self {
        Self {
            codigo,
            depth_interval: 0,
            depth_loop: 0,
            depth_try: 0,
            dim_no_laco: 0,
            run_interval_1_spans: Vec::new(),
            primeiro_run_interval: None,
            get_entities_spans: Vec::new(),
            get_block_loop_span: None,
            run_command_interval_span: None,
            dim_repetido_span: None,
            escrita_interval_span: None,
            laco_mutavel_sem_try_span: None,
            efeito_interval_span: None,
            tem_run_interval_com_consulta: false,
            menciona_jogadores: codigo.contains("getPlayers") || codigo.contains("getAllPlayers"),
        }
    }

    fn entrar_laco<F: FnOnce(&mut Self)>(&mut self, f: F) {
        let dim_ant = self.dim_no_laco;
        self.dim_no_laco = 0;
        self.depth_loop += 1;
        f(self);
        self.depth_loop -= 1;
        self.dim_no_laco = dim_ant;
    }
}

impl<'a, 's> Visit<'a> for VisitantePadroes<'s> {
    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        self.entrar_laco(|s| walk::walk_for_statement(s, it));
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.entrar_laco(|s| walk::walk_for_in_statement(s, it));
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.entrar_laco(|s| walk::walk_for_of_statement(s, it));
    }

    fn visit_while_statement(&mut self, it: &WhileStatement<'a>) {
        self.entrar_laco(|s| walk::walk_while_statement(s, it));
    }

    fn visit_do_while_statement(&mut self, it: &DoWhileStatement<'a>) {
        self.entrar_laco(|s| walk::walk_do_while_statement(s, it));
    }

    fn visit_try_statement(&mut self, it: &TryStatement<'a>) {
        self.depth_try += 1;
        walk::walk_try_statement(self, it);
        self.depth_try -= 1;
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if self.depth_loop > 0 && it.property.name == "dimension" {
            self.dim_no_laco += 1;
            if self.dim_no_laco >= 2 && self.dim_repetido_span.is_none() {
                self.dim_repetido_span = Some(it.span.start);
            }
        }
        walk::walk_static_member_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let nome_metodo = match &it.callee {
            Expression::StaticMemberExpression(m) => Some(m.property.name.as_str()),
            Expression::Identifier(id) => Some(id.name.as_str()),
            _ => None,
        };

        if let Some(metodo) = nome_metodo {
            if metodo == "runInterval" {
                let start = it.span.start;
                if self.primeiro_run_interval.is_none() {
                    self.primeiro_run_interval = Some(start);
                }
                let eh_tick_1 = match it.arguments.get(1) {
                    None => true,
                    Some(Argument::NumericLiteral(num)) => (num.value - 1.0).abs() < f64::EPSILON,
                    _ => false,
                };
                if eh_tick_1 {
                    self.run_interval_1_spans.push(start);
                }
                self.depth_interval += 1;
                walk::walk_call_expression(self, it);
                self.depth_interval -= 1;
                return;
            }

            if metodo == "forEach" {
                self.entrar_laco(|s| walk::walk_call_expression(s, it));
                return;
            }

            if metodo == "getEntities" {
                let sem_filtro = it.arguments.is_empty();
                if sem_filtro || self.depth_interval > 0 {
                    self.get_entities_spans.push((it.span.start, sem_filtro));
                    if self.depth_interval > 0 {
                        self.tem_run_interval_com_consulta = true;
                    }
                }
            }

            if metodo == "getBlock" && self.depth_loop > 0 && self.get_block_loop_span.is_none() {
                self.get_block_loop_span = Some(it.span.start);
                if self.depth_interval > 0 {
                    self.tem_run_interval_com_consulta = true;
                }
            }

            if matches!(metodo, "runCommand" | "runCommandAsync")
                && self.depth_interval > 0
                && self.run_command_interval_span.is_none()
            {
                self.run_command_interval_span = Some(it.span.start);
            }

            if matches!(
                metodo,
                "setDynamicProperty" | "setBlockType" | "setBlockPermutation"
            ) && self.depth_interval > 0
                && self.escrita_interval_span.is_none()
            {
                self.escrita_interval_span = Some(it.span.start);
            }

            if matches!(metodo, "playSound" | "spawnParticle" | "playAnimation")
                && self.depth_interval > 0
                && self.efeito_interval_span.is_none()
            {
                self.efeito_interval_span = Some(it.span.start);
            }

            if matches!(
                metodo,
                "runCommand"
                    | "runCommandAsync"
                    | "setBlockType"
                    | "setBlockPermutation"
                    | "teleport"
                    | "applyDamage"
                    | "triggerEvent"
            ) && self.depth_loop > 0
                && self.depth_try == 0
                && self.laco_mutavel_sem_try_span.is_none()
            {
                self.laco_mutavel_sem_try_span = Some(it.span.start);
            }
        }

        let _ = self.codigo;
        walk::walk_call_expression(self, it);
    }
}

fn linha_coluna_trecho(codigo: &str, offset_u32: u32) -> String {
    let idx = (offset_u32 as usize).min(codigo.len());
    let mut linha = 1usize;
    let mut col = 1usize;
    for (i, ch) in codigo.char_indices() {
        if i >= idx {
            break;
        }
        if ch == '\n' {
            linha += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    let inicio_seguro = if codigo.is_char_boundary(idx) {
        idx
    } else {
        codigo
            .char_indices()
            .take_while(|(i, _)| *i < idx)
            .last()
            .map(|(i, _)| i)
            .unwrap_or(0)
    };
    let trecho: String = codigo[inicio_seguro..]
        .chars()
        .take(48)
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    format!("L{linha}:C{col} `{}`", trecho.trim().replace('`', "'"))
}
