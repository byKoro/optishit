//! Analise AST de scripts (somente leitura, via `oxc_parser`) e juncao/minificacao
//! segura com `esbuild` (Secao 4.1).
//!
//! Proibicoes obrigatorias:
//! - Nunca usar `--minify` nem `--minify-syntax`.
//! - Sempre manter `--external:@minecraft/*` e `--ignore-annotations`.
//! - Nunca juntar se houver `import()` dinamico variavel, `import.meta`, `eval` ou `new Function`.
//! - Se houver `.name`, `constructor.name` ou `toString()`, minificar apenas espacos.
//! - Nunca executar `npm install`, `package.json` nem ler `tsconfig.json` do usuario.
//! - Manter comentarios de licença (`--legal-comments=inline`).
//! - Apagar `.js` antigos somente se TODOS entraram no bundle final.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    CallExpression, ComputedMemberExpression, ExportAllDeclaration, ExportFromDeclaration,
    Expression, IdentifierReference, ImportDeclaration, ImportExpression, NewExpression,
    StaticMemberExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;
use serde::Deserialize;

use crate::pacote::{EstruturaPacote, ManifestoInfo, carregar_manifestos};
use crate::{
    ErroNucleo, Gravidade, Limites, PastaGuard, Problema, ResultadoEtapa, StatusEtapa,
    TipoEvidencia, copiar_diretorio, criar_pasta_trabalho_interna,
};

/// Modo de minificacao permitido para um modulo de script (Secao 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModoMinificacaoScript {
    /// `--minify-whitespace --minify-identifiers`
    EspacosENomes,
    /// Somente `--minify-whitespace` (preserva `.name`, `constructor.name` e `toString()`).
    SoEspacos,
}

/// Decisao produzida pela analise AST de um modulo de script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisaoScripts {
    Juntar(ModoMinificacaoScript),
    NaoJuntar(Vec<String>),
}

/// Resultado da analise somente-leitura de um arquivo ou modulo JS.
#[derive(Debug, Clone)]
pub struct AnaliseScript {
    pub proibicoes_bundle: Vec<String>,
    pub exigir_so_espacos: Vec<String>,
    pub usa_vanilla_data: bool,
    pub imports_relativos: Vec<String>,
    pub erro_sintaxe: Option<String>,
}

/// Resultado consolidado da analise de um modulo de script de um pack.
#[derive(Debug, Clone)]
pub struct AnaliseModuloScript {
    pub entry_rel: String,
    pub decisao: DecisaoScripts,
    pub usa_vanilla_data: bool,
    pub arquivos_js_pack: Vec<String>,
    pub incompatibilidade_caixa: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct MetafileEsbuild {
    #[serde(default)]
    inputs: BTreeMap<String, serde_json::Value>,
}

struct VisitanteSeguranca {
    proibicoes_bundle: BTreeSet<String>,
    exigir_so_espacos: BTreeSet<String>,
    usa_vanilla_data: bool,
    imports_relativos: Vec<String>,
}

impl VisitanteSeguranca {
    fn novo() -> Self {
        Self {
            proibicoes_bundle: BTreeSet::new(),
            exigir_so_espacos: BTreeSet::new(),
            usa_vanilla_data: false,
            imports_relativos: Vec::new(),
        }
    }

    fn registrar_specifier(&mut self, spec: &str) {
        if spec == "@minecraft/vanilla-data" || spec.starts_with("@minecraft/vanilla-data/") {
            self.usa_vanilla_data = true;
        } else if spec.starts_with("./") || spec.starts_with("../") {
            self.imports_relativos.push(spec.to_string());
        }
    }
}

impl<'a> Visit<'a> for VisitanteSeguranca {
    fn visit_expression(&mut self, it: &Expression<'a>) {
        if matches!(it, Expression::ImportMeta(_)) {
            self.proibicoes_bundle.insert("import.meta".to_string());
        }
        walk::walk_expression(self, it);
    }

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        match &it.source {
            Expression::StringLiteral(s) => {
                if let Some(val) = s.value.as_str() {
                    self.registrar_specifier(val);
                }
            }
            _ => {
                self.proibicoes_bundle
                    .insert("import() dinâmico com caminho variável".to_string());
            }
        }
        walk::walk_import_expression(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if it.name == "eval" {
            self.proibicoes_bundle.insert("eval".to_string());
        }
        walk::walk_identifier_reference(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        match &it.callee {
            Expression::Identifier(id) if id.name == "eval" => {
                self.proibicoes_bundle.insert("eval()".to_string());
            }
            Expression::Identifier(id) if id.name == "Function" => {
                self.proibicoes_bundle.insert("Function(...)".to_string());
            }
            Expression::StaticMemberExpression(m) if m.property.name == "toString" => {
                self.exigir_so_espacos.insert(".toString()".to_string());
            }
            Expression::StaticMemberExpression(m)
                if m.property.name == "constructor" && !it.arguments.is_empty() =>
            {
                // `x.constructor("...")` pode executar codigo dinamico
                self.proibicoes_bundle
                    .insert(".constructor(...)".to_string());
            }
            _ => {}
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        if let Expression::Identifier(id) = &it.callee
            && id.name == "Function"
        {
            self.proibicoes_bundle.insert("new Function()".to_string());
        }
        walk::walk_new_expression(self, it);
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if it.property.name == "name" {
            self.exigir_so_espacos
                .insert(".name / constructor.name".to_string());
        }
        walk::walk_static_member_expression(self, it);
    }

    fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
        if let Expression::StringLiteral(s) = &it.expression {
            if s.value == "name" {
                self.exigir_so_espacos.insert("[\"name\"]".to_string());
            } else if s.value == "toString" {
                self.exigir_so_espacos.insert("[\"toString\"]".to_string());
            }
        }
        walk::walk_computed_member_expression(self, it);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        if let Some(val) = it.source.value.as_str() {
            self.registrar_specifier(val);
        }
        walk::walk_import_declaration(self, it);
    }

    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        if let Some(val) = it.source.value.as_str() {
            self.registrar_specifier(val);
        }
        walk::walk_export_from_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        if let Some(val) = it.source.value.as_str() {
            self.registrar_specifier(val);
        }
        walk::walk_export_all_declaration(self, it);
    }
}

/// Analisa um unico arquivo JavaScript (somente leitura) usando `oxc_parser`.
pub fn analisar_codigo_js(codigo: &str) -> AnaliseScript {
    let allocator = Allocator::default();
    let source_type = SourceType::mjs();
    let ret = Parser::new(&allocator, codigo, source_type).parse();

    if !ret.diagnostics.is_empty() {
        let msg = ret.diagnostics[0].to_string();
        return AnaliseScript {
            proibicoes_bundle: vec![format!("erro de sintaxe JS: {msg}")],
            exigir_so_espacos: Vec::new(),
            usa_vanilla_data: false,
            imports_relativos: Vec::new(),
            erro_sintaxe: Some(msg),
        };
    }

    let mut visitor = VisitanteSeguranca::novo();
    visitor.visit_program(&ret.program);

    // Tambem detecta @minecraft/vanilla-data embutido em bundle ja compilado (>100 KB)
    if codigo.len() > 100 * 1024
        && (codigo.contains("@minecraft/vanilla-data")
            || (codigo.contains("MinecraftBlockTypes")
                && codigo.contains("MinecraftItemTypes")
                && codigo.contains("MinecraftEntityTypes"))
            || (codigo.contains("MinecraftBlockTypes") && codigo.contains("MinecraftItemTypes")))
    {
        visitor.usa_vanilla_data = true;
    }

    AnaliseScript {
        proibicoes_bundle: visitor.proibicoes_bundle.into_iter().collect(),
        exigir_so_espacos: visitor.exigir_so_espacos.into_iter().collect(),
        usa_vanilla_data: visitor.usa_vanilla_data,
        imports_relativos: visitor.imports_relativos,
        erro_sintaxe: None,
    }
}

/// Analisa todos os scripts de um modulo de script (somente leitura) e devolve a decisao segura.
pub fn analisar_modulo_script(
    pasta_pack: &Path,
    entry_rel: &str,
) -> Result<AnaliseModuloScript, ErroNucleo> {
    let scripts_dir = pasta_pack.join("scripts");
    let arquivos_js = if scripts_dir.is_dir() {
        listar_js_relativos(pasta_pack, &scripts_dir)?
    } else {
        Vec::new()
    };

    let mut proibicoes = BTreeSet::new();
    let mut so_espacos = BTreeSet::new();
    let mut usa_vanilla_data = false;
    let mut incompatibilidade_caixa = Vec::new();

    for rel in &arquivos_js {
        let abs = pasta_pack.join(rel);
        let Ok(codigo) = fs::read_to_string(&abs) else {
            proibicoes.insert(format!("arquivo JS não-UTF-8 ou ilegível: {rel}"));
            continue;
        };
        let analise = analisar_codigo_js(&codigo);
        for p in analise.proibicoes_bundle {
            proibicoes.insert(format!("{rel}: {p}"));
        }
        for s in analise.exigir_so_espacos {
            so_espacos.insert(s);
        }
        if analise.usa_vanilla_data {
            usa_vanilla_data = true;
        }
        for spec in &analise.imports_relativos {
            if let Some(motivo) = verificar_caixa_import(pasta_pack, &abs, spec) {
                incompatibilidade_caixa.push(format!("{rel} -> '{spec}' ({motivo})"));
            }
        }
    }

    if !incompatibilidade_caixa.is_empty() {
        proibicoes.insert(
            "import com diferença de maiúsculas/minúsculas (falharia no Linux)".to_string(),
        );
    }

    let decisao = if !proibicoes.is_empty() {
        DecisaoScripts::NaoJuntar(proibicoes.into_iter().collect())
    } else if !so_espacos.is_empty() {
        DecisaoScripts::Juntar(ModoMinificacaoScript::SoEspacos)
    } else {
        DecisaoScripts::Juntar(ModoMinificacaoScript::EspacosENomes)
    };

    Ok(AnaliseModuloScript {
        entry_rel: entry_rel.to_string(),
        decisao,
        usa_vanilla_data,
        arquivos_js_pack: arquivos_js,
        incompatibilidade_caixa,
    })
}

/// Executa somente a analise AST estatica em todos os packs e adiciona problemas ao relatorio
/// (nao modifica nenhum arquivo; seguro mesmo quando o BDS nao esta disponivel).
pub fn analisar_scripts_pasta(
    pasta: &Path,
    estrutura: &EstruturaPacote,
    max_prof_json: usize,
    problemas: &mut Vec<Problema>,
) -> Result<usize, ErroNucleo> {
    let manifestos = carregar_manifestos(pasta, estrutura, max_prof_json)?;
    let mut modulos_analisados = 0usize;

    for (man, rel_pack) in manifestos.iter().zip(pastas_da_estrutura(estrutura)) {
        let pasta_pack = if rel_pack.is_empty() {
            pasta.to_path_buf()
        } else {
            pasta.join(&rel_pack)
        };
        for m in &man.modulos {
            if m.tipo != "script" {
                continue;
            }
            let Some(entry) = &m.entry else {
                continue;
            };
            modulos_analisados += 1;
            let analise = analisar_modulo_script(&pasta_pack, entry)?;
            let caminho_rel = if rel_pack.is_empty() {
                entry.clone()
            } else {
                format!("{rel_pack}/{entry}")
            };
            registrar_problemas_analise(&caminho_rel, &analise, problemas);
        }
    }

    Ok(modulos_analisados)
}

fn registrar_problemas_analise(
    caminho_entry: &str,
    analise: &AnaliseModuloScript,
    problemas: &mut Vec<Problema>,
) {
    if analise.usa_vanilla_data {
        problemas.push(Problema {
            gravidade: Gravidade::Media,
            arquivo: caminho_entry.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: "Possível inclusão de @minecraft/vanilla-data no script".to_string(),
            motivo: "Importar @minecraft/vanilla-data completo costuma adicionar centenas de KB (~890 KB medido em referência) ao pacote."
                .to_string(),
            sugestao: "Use IDs em texto diretamente ou inclua apenas os enums necessários."
                .to_string(),
        });
    }
    for inc in &analise.incompatibilidade_caixa {
        problemas.push(Problema {
            gravidade: Gravidade::Media,
            arquivo: caminho_entry.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: format!("Import com maiúsculas/minúsculas divergentes: {inc}"),
            motivo: "Pode funcionar no Windows, mas falha no Linux (sistema sensível a caixa)."
                .to_string(),
            sugestao: "Alinhe o caminho do import exatamente ao nome do arquivo no disco."
                .to_string(),
        });
    }
    if let DecisaoScripts::NaoJuntar(motivos) = &analise.decisao {
        let resumo = motivos
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        problemas.push(Problema {
            gravidade: Gravidade::Info,
            arquivo: caminho_entry.to_string(),
            evidencia: TipoEvidencia::Estatica,
            detalhe: format!("Scripts não foram agrupados por segurança: {resumo}"),
            motivo: "Recursos dinâmicos ou erros de sintaxe impedem agrupamento seguro sem alterar comportamento."
                .to_string(),
            sugestao: "Os scripts originais foram preservados intactos.".to_string(),
        });
    }
}

/// Agrupa e minifica os modulos de script de cada pack separadamente usando `esbuild`.
/// Sempre valida via `oxc_parser` antes e depois, e reverte o pack em qualquer falha.
pub fn otimizar_scripts_pasta(
    pasta_trabalho: &Path,
    estrutura: &EstruturaPacote,
    esbuild_bin: &Path,
    bwrap: Option<&Path>,
    timeout_seg: u64,
    limites: &Limites,
    problemas: &mut Vec<Problema>,
) -> Result<ResultadoEtapa, ErroNucleo> {
    let manifestos = carregar_manifestos(pasta_trabalho, estrutura, limites.max_profundidade_json)?;
    let pai_temp = pasta_trabalho.parent().unwrap_or_else(|| Path::new("."));
    let backup = criar_pasta_trabalho_interna(pai_temp, "backup-scripts")?;
    let _guard_backup = PastaGuard(backup.clone());
    copiar_diretorio(pasta_trabalho, &backup)?;

    let mut bytes_antes = 0u64;
    let mut bytes_depois = 0u64;
    let mut alterados = 0usize;
    let mut pulados = 0usize;
    let mut observacoes = Vec::new();
    let mut tem_script = false;

    for (man, rel_pack) in manifestos.iter().zip(pastas_da_estrutura(estrutura)) {
        let pasta_pack = if rel_pack.is_empty() {
            pasta_trabalho.to_path_buf()
        } else {
            pasta_trabalho.join(&rel_pack)
        };
        let script_entries: Vec<&str> = man
            .modulos
            .iter()
            .filter(|m| m.tipo == "script")
            .filter_map(|m| m.entry.as_deref())
            .collect();
        if script_entries.is_empty() {
            continue;
        }
        tem_script = true;

        // Nao mistura multiplos entrypoints do mesmo pack se houver mais de um
        if script_entries.len() > 1 {
            pulados += script_entries.len();
            observacoes.push(format!(
                "Pack '{}' possui múltiplos módulos script; mantidos intactos por segurança.",
                if rel_pack.is_empty() {
                    "raiz"
                } else {
                    &rel_pack
                }
            ));
            continue;
        }

        let entry_rel = script_entries[0].replace('\\', "/");
        let entry_abs = pasta_pack.join(&entry_rel);
        if !entry_abs.is_file() {
            pulados += 1;
            observacoes.push(format!(
                "Entrada de script '{entry_rel}' não encontrada no pack '{}'.",
                if rel_pack.is_empty() {
                    "raiz"
                } else {
                    &rel_pack
                }
            ));
            continue;
        }

        let analise = analisar_modulo_script(&pasta_pack, &entry_rel)?;
        let total_pack_js_antes = somar_tamanhos_rel(&pasta_pack, &analise.arquivos_js_pack);
        bytes_antes = bytes_antes.saturating_add(total_pack_js_antes);

        let caminho_rel_msg = if rel_pack.is_empty() {
            entry_rel.clone()
        } else {
            format!("{rel_pack}/{entry_rel}")
        };
        registrar_problemas_analise(&caminho_rel_msg, &analise, problemas);

        let modo = match &analise.decisao {
            DecisaoScripts::Juntar(m) => *m,
            DecisaoScripts::NaoJuntar(motivos) => {
                pulados += 1;
                bytes_depois = bytes_depois.saturating_add(total_pack_js_antes);
                observacoes.push(format!(
                    "'{caminho_rel_msg}' mantido intacto: {}",
                    motivos.join("; ")
                ));
                continue;
            }
        };

        let work_esb = criar_pasta_trabalho_interna(pai_temp, "esbuild")?;
        let _guard_esb = PastaGuard(work_esb.clone());
        let out_bundle = work_esb.join("bundle.js");
        let meta_path = work_esb.join("meta.json");

        let res_esb = executar_esbuild(
            esbuild_bin,
            &entry_abs,
            &out_bundle,
            &meta_path,
            &pasta_pack,
            &work_esb,
            modo,
            bwrap,
            timeout_seg,
        );

        if let Err(err) = res_esb {
            pulados += 1;
            bytes_depois = bytes_depois.saturating_add(total_pack_js_antes);
            observacoes.push(format!(
                "esbuild falhou em '{caminho_rel_msg}' (original mantido): {err}"
            ));
            continue;
        }

        let bundle_bytes = match fs::read(&out_bundle) {
            Ok(b) => b,
            Err(e) => {
                pulados += 1;
                bytes_depois = bytes_depois.saturating_add(total_pack_js_antes);
                observacoes.push(format!("falha ao ler saída do esbuild: {e}"));
                continue;
            }
        };

        // Revalida sintaxe da saida com oxc_parser
        let bundle_str = match std::str::from_utf8(&bundle_bytes) {
            Ok(s) => s,
            Err(_) => {
                pulados += 1;
                bytes_depois = bytes_depois.saturating_add(total_pack_js_antes);
                observacoes.push(format!(
                    "saída do esbuild em '{caminho_rel_msg}' não é UTF-8 válido; original mantido."
                ));
                continue;
            }
        };
        let check_out = analisar_codigo_js(bundle_str);
        if let Some(err_s) = check_out.erro_sintaxe {
            pulados += 1;
            bytes_depois = bytes_depois.saturating_add(total_pack_js_antes);
            observacoes.push(format!(
                "saída do esbuild falhou na validação sintática ({err_s}); original mantido."
            ));
            continue;
        }

        // Regra Secao 4.1: se ja era 1 arquivo e nao ficou menor, mantem original
        if analise.arquivos_js_pack.len() <= 1 && bundle_bytes.len() as u64 >= total_pack_js_antes {
            pulados += 1;
            bytes_depois = bytes_depois.saturating_add(total_pack_js_antes);
            observacoes.push(format!(
                "'{caminho_rel_msg}' já era um arquivo e não diminuiu; original mantido."
            ));
            continue;
        }

        let inputs_meta = ler_inputs_metafile(&meta_path, &pasta_pack).unwrap_or_default();
        let entry_norm = entry_rel.to_ascii_lowercase();
        let todos_entraram = analise.arquivos_js_pack.iter().all(|rel| {
            let r_low = rel.to_ascii_lowercase();
            r_low == entry_norm || inputs_meta.contains(&r_low)
        });

        // Se nao ficou menor que o total dos arquivos que serao substituidos, mantem original
        let bytes_que_ficam_se_nao_todos: u64 = if todos_entraram {
            0
        } else {
            analise
                .arquivos_js_pack
                .iter()
                .filter(|rel| rel.to_ascii_lowercase() != entry_norm)
                .map(|rel| {
                    fs::metadata(pasta_pack.join(rel))
                        .map(|m| m.len())
                        .unwrap_or(0)
                })
                .sum()
        };
        let total_depois_previsto = bundle_bytes.len() as u64 + bytes_que_ficam_se_nao_todos;
        if total_depois_previsto >= total_pack_js_antes {
            pulados += 1;
            bytes_depois = bytes_depois.saturating_add(total_pack_js_antes);
            observacoes.push(format!(
                "'{caminho_rel_msg}' não obteve redução após junção; original mantido."
            ));
            continue;
        }

        // Grava no mesmo caminho `entry` do manifest.json
        fs::write(&entry_abs, &bundle_bytes)
            .map_err(|e| ErroNucleo::io(entry_abs.display().to_string(), e))?;

        let mut removidos = 0usize;
        if todos_entraram && analise.arquivos_js_pack.len() > 1 {
            for rel in &analise.arquivos_js_pack {
                if rel.to_ascii_lowercase() != entry_norm {
                    let abs = pasta_pack.join(rel);
                    if abs.is_file() {
                        fs::remove_file(&abs).map_err(|e| ErroNucleo::io(rel, e))?;
                        removidos += 1;
                    }
                }
            }
            remover_dirs_vazios(&pasta_pack.join("scripts"));
        } else if !todos_entraram && analise.arquivos_js_pack.len() > 1 {
            let fora: Vec<&String> = analise
                .arquivos_js_pack
                .iter()
                .filter(|rel| {
                    let low = rel.to_ascii_lowercase();
                    low != entry_norm && !inputs_meta.contains(&low)
                })
                .collect();
            observacoes.push(format!(
                "'{caminho_rel_msg}': {} arquivo(s) JS não entraram no bundle e foram preservados intactos (ex.: {:?}).",
                fora.len(),
                fora.into_iter().take(3).collect::<Vec<_>>()
            ));
        }

        let modo_txt = match modo {
            ModoMinificacaoScript::EspacosENomes => "espaços e nomes",
            ModoMinificacaoScript::SoEspacos => "só espaços (.name/toString detectado)",
        };
        observacoes.push(format!(
            "'{caminho_rel_msg}' processado ({modo_txt}, {removidos} arquivo(s) antigo(s) removido(s))."
        ));

        alterados += 1;
        bytes_depois = bytes_depois.saturating_add(total_depois_previsto);
    }

    if !tem_script {
        observacoes.push("Addon não possui módulo script.".to_string());
    }

    // Se por algum motivo o resultado aumentou o total, reverte inteiro
    if alterados > 0 && bytes_depois > bytes_antes {
        restaurar_pasta(&backup, pasta_trabalho)?;
        observacoes.push("Etapa revertida porque o tamanho total de scripts aumentou.".to_string());
        return Ok(ResultadoEtapa {
            nome: "scripts_bundle".to_string(),
            status: StatusEtapa::Revertida,
            bytes_antes,
            bytes_depois: bytes_antes,
            arquivos_alterados: 0,
            arquivos_pulados: pulados,
            observacoes,
        });
    }

    Ok(ResultadoEtapa {
        nome: "scripts_bundle".to_string(),
        status: if alterados > 0 {
            StatusEtapa::Aplicada
        } else {
            StatusEtapa::Pulada
        },
        bytes_antes,
        bytes_depois,
        arquivos_alterados: alterados,
        arquivos_pulados: pulados,
        observacoes,
    })
}

#[allow(clippy::too_many_arguments)]
fn executar_esbuild(
    esbuild_bin: &Path,
    entry_abs: &Path,
    out_bundle: &Path,
    meta_path: &Path,
    pasta_pack: &Path,
    work_esb: &Path,
    modo: ModoMinificacaoScript,
    bwrap: Option<&Path>,
    timeout_seg: u64,
) -> Result<(), String> {
    let mut args = vec![
        entry_abs.to_string_lossy().into_owned(),
        "--bundle".to_string(),
        "--format=esm".to_string(),
        format!("--outfile={}", out_bundle.display()),
        "--external:@minecraft/*".to_string(),
        "--ignore-annotations".to_string(),
        "--legal-comments=inline".to_string(),
        format!("--metafile={}", meta_path.display()),
        "--tsconfig-raw={}".to_string(),
        "--minify-whitespace".to_string(),
    ];
    // PROIBIDO pela Secao 4.1: nunca adicionar --minify nem --minify-syntax!
    if modo == ModoMinificacaoScript::EspacosENomes {
        args.push("--minify-identifiers".to_string());
    }

    #[cfg(target_os = "linux")]
    let mut cmd = if let Some(bwrap_bin) = bwrap {
        let mut c = Command::new(bwrap_bin);
        c.args([
            "--unshare-net",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--die-with-parent",
            "--ro-bind",
            "/",
            "/",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--ro-bind",
        ])
        .arg(pasta_pack)
        .arg(pasta_pack)
        .arg("--bind")
        .arg(work_esb)
        .arg(work_esb)
        .arg("--chdir")
        .arg(pasta_pack)
        .arg("--")
        .arg(esbuild_bin)
        .args(&args);
        c
    } else {
        let mut c = Command::new(esbuild_bin);
        c.current_dir(pasta_pack).args(&args);
        c
    };

    #[cfg(not(target_os = "linux"))]
    let mut cmd = {
        let _ = (bwrap, work_esb);
        let mut c = Command::new(esbuild_bin);
        c.current_dir(pasta_pack).args(&args);
        c
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear();

    #[cfg(windows)]
    if let Ok(sr) = std::env::var("SYSTEMROOT") {
        cmd.env("SYSTEMROOT", sr);
    }

    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "não foi possível executar esbuild ('{}'): {e}",
            esbuild_bin.display()
        )
    })?;

    let limite = Duration::from_secs(timeout_seg.clamp(10, 120));
    let inicio = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                let out = child.wait_with_output().ok();
                let stderr = out
                    .map(|o| String::from_utf8_lossy(&o.stderr).trim().to_string())
                    .unwrap_or_default();
                return Err(if stderr.is_empty() {
                    format!("código {:?}", status.code())
                } else {
                    stderr.chars().take(300).collect()
                });
            }
            Ok(None) => {
                if inicio.elapsed() >= limite {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("tempo limite excedido ({} s)", limite.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(format!("erro ao aguardar esbuild: {e}"));
            }
        }
    }
}

fn ler_inputs_metafile(meta_path: &Path, pasta_pack: &Path) -> Option<BTreeSet<String>> {
    let bytes = fs::read(meta_path).ok()?;
    let meta: MetafileEsbuild = serde_json::from_slice(&bytes).ok()?;
    let base_canon = fs::canonicalize(pasta_pack).ok();

    let mut set = BTreeSet::new();
    for k in meta.inputs.keys() {
        let p = Path::new(k);
        let rel = if p.is_absolute() {
            p.strip_prefix(pasta_pack)
                .ok()
                .map(PathBuf::from)
                .or_else(|| {
                    let bc = base_canon.as_ref()?;
                    fs::canonicalize(p)
                        .ok()?
                        .strip_prefix(bc)
                        .ok()
                        .map(PathBuf::from)
                })
        } else {
            Some(p.to_path_buf())
        };
        if let Some(r) = rel {
            let norm = r.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
            let norm = norm.strip_prefix("./").unwrap_or(&norm).to_string();
            set.insert(norm);
        }
    }
    Some(set)
}

fn verificar_caixa_import(pasta_pack: &Path, arquivo_origem: &Path, spec: &str) -> Option<String> {
    let base_dir = arquivo_origem.parent()?;
    let limpo = spec.split(['?', '#']).next().unwrap_or(spec);
    let candidatos = if limpo.ends_with(".js") || limpo.ends_with(".mjs") {
        vec![limpo.to_string()]
    } else {
        vec![
            limpo.to_string(),
            format!("{limpo}.js"),
            format!("{limpo}.mjs"),
            format!("{limpo}/index.js"),
        ]
    };

    for cand in &candidatos {
        let alvo = base_dir.join(cand);
        if alvo.is_file() {
            // Verifica cada segmento contra o nome exato no sistema de arquivos
            let mut atual = base_dir.to_path_buf();
            for seg in cand.split('/') {
                if seg.is_empty() || seg == "." {
                    continue;
                }
                if seg == ".." {
                    atual = atual.parent()?.to_path_buf();
                    continue;
                }
                let entradas = fs::read_dir(&atual).ok()?;
                let mut achou_exato = false;
                let mut achou_diferente: Option<String> = None;
                for item in entradas.flatten() {
                    let nome = item.file_name().to_string_lossy().into_owned();
                    if nome == seg {
                        achou_exato = true;
                        break;
                    }
                    if nome.eq_ignore_ascii_case(seg) {
                        achou_diferente = Some(nome);
                    }
                }
                if !achou_exato {
                    if let Some(real) = achou_diferente {
                        return Some(format!("esperado '{seg}', encontrado '{real}'"));
                    }
                    return None;
                }
                atual.push(seg);
            }
            return None;
        }
    }

    let _ = pasta_pack;
    None
}

fn listar_js_relativos(pasta_pack: &Path, atual: &Path) -> Result<Vec<String>, ErroNucleo> {
    let mut saida = Vec::new();
    listar_js_rec(pasta_pack, atual, &mut saida)?;
    saida.sort();
    Ok(saida)
}

fn listar_js_rec(raiz: &Path, atual: &Path, saida: &mut Vec<String>) -> Result<(), ErroNucleo> {
    let entradas =
        fs::read_dir(atual).map_err(|e| ErroNucleo::io(atual.display().to_string(), e))?;
    for item in entradas {
        let item = item.map_err(|e| ErroNucleo::io(atual.display().to_string(), e))?;
        let tipo = item
            .file_type()
            .map_err(|e| ErroNucleo::io(item.path().display().to_string(), e))?;
        let caminho = item.path();
        if tipo.is_dir() {
            listar_js_rec(raiz, &caminho, saida)?;
        } else if tipo.is_file() {
            let ext = caminho
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default();
            // Ignora .ts propositalmente (Secao 3)
            if ext.eq_ignore_ascii_case("js") || ext.eq_ignore_ascii_case("mjs") {
                let rel = caminho
                    .strip_prefix(raiz)
                    .map_err(|_| ErroNucleo::FormatoInvalido("erro de caminho relativo".into()))?
                    .to_string_lossy()
                    .replace('\\', "/");
                saida.push(rel);
            }
        }
    }
    Ok(())
}

fn pastas_da_estrutura(estrutura: &EstruturaPacote) -> Vec<String> {
    match estrutura {
        EstruturaPacote::McpackUnico => vec![String::new()],
        EstruturaPacote::McaddonPastas { pastas_pack } => pastas_pack.clone(),
        EstruturaPacote::McaddonComMcpacks { subpacks } => {
            subpacks.iter().map(|s| s.pasta_extraida.clone()).collect()
        }
    }
}

fn somar_tamanhos_rel(raiz: &Path, relativos: &[String]) -> u64 {
    relativos
        .iter()
        .map(|r| fs::metadata(raiz.join(r)).map(|m| m.len()).unwrap_or(0))
        .sum()
}

fn remover_dirs_vazios(pasta: &Path) {
    if !pasta.is_dir() {
        return;
    }
    let Ok(entradas) = fs::read_dir(pasta) else {
        return;
    };
    for item in entradas.flatten() {
        let p = item.path();
        if p.is_dir() {
            remover_dirs_vazios(&p);
        }
    }
    if fs::read_dir(pasta)
        .ok()
        .and_then(|mut it| it.next())
        .is_none()
    {
        let _ = fs::remove_dir(pasta);
    }
}

fn restaurar_pasta(backup: &Path, destino: &Path) -> Result<(), ErroNucleo> {
    if destino.exists() {
        fs::remove_dir_all(destino)
            .map_err(|e| ErroNucleo::io(destino.display().to_string(), e))?;
    }
    copiar_diretorio(backup, destino)
}

#[allow(dead_code)]
fn _manter_tipo_manifesto(_m: &ManifestoInfo) {}
