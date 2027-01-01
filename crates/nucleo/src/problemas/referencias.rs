//! Regras estaticas de referencias quebradas, `textures_list.json` ausente e
//! possiveis arquivos sem uso (Secao 9).

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::etapas::json::limpar_json_para_leitura;
use crate::pacote::{Inventario, ManifestoInfo, TipoArquivo};
use crate::{Gravidade, Limites, Problema, RegraProblema, TipoEvidencia};

const MAX_ITENS_NAO_USADOS: usize = 15;
const MAX_ITENS_REF_AUSENTE: usize = 15;

/// Verifica `textures_list.json`, referencias de texturas/sons e possiveis arquivos sem uso.
pub struct RegraReferenciasEUnused;

impl RegraProblema for RegraReferenciasEUnused {
    fn analisar(
        &self,
        inventario: &Inventario,
        manifestos: &[ManifestoInfo],
        pasta: &Path,
        limites: &Limites,
    ) -> Vec<Problema> {
        let mut out = Vec::new();
        let arquivos_set: HashSet<String> = inventario
            .itens
            .iter()
            .map(|i| normalizar_chave(&i.caminho))
            .collect();

        // Identifica Resource Packs a partir dos manifestos
        let mut rps: Vec<String> = Vec::new();
        for m in manifestos {
            if !m.modulos.iter().any(|md| md.tipo == "resources") {
                continue;
            }
            let prefixo = m
                .caminho
                .rsplit_once('/')
                .map(|(dir, _)| dir.to_string())
                .unwrap_or_default();
            rps.push(prefixo);
        }

        let mut refs_ausentes = 0usize;
        let mut possiveis_nao_usados: Vec<(u64, String)> = Vec::new();

        for rp in &rps {
            let join_rp = |rel: &str| {
                if rp.is_empty() {
                    rel.to_string()
                } else {
                    format!("{rp}/{rel}")
                }
            };

            let tl_rel = join_rp("textures/textures_list.json");
            let has_textures = inventario.itens.iter().any(|i| {
                i.tipo == TipoArquivo::Png
                    && (rp.is_empty() || i.caminho.starts_with(&format!("{rp}/")))
            });
            if has_textures && !arquivos_set.contains(&normalizar_chave(&tl_rel)) {
                out.push(Problema {
                    gravidade: Gravidade::Info,
                    arquivo: tl_rel,
                    evidencia: TipoEvidencia::Estatica,
                    detalhe: "Arquivo `textures/textures_list.json` ausente no resource pack."
                        .to_string(),
                    motivo: "Algumas ferramentas e versões recomendam listar texturas explicitamente. Não medimos ganho no jogo com isso."
                        .to_string(),
                    sugestao: "Avalie gerar `textures/textures_list.json` listando as texturas do pack."
                        .to_string(),
                });
            }

            let mut texturas_referenciadas: BTreeSet<String> = BTreeSet::new();
            let mut sons_referenciados: BTreeSet<String> = BTreeSet::new();

            // Coleta referencias a partir de terrain_texture.json e item_texture.json
            for arq in [
                "textures/terrain_texture.json",
                "textures/item_texture.json",
            ] {
                let rel = join_rp(arq);
                let abs = pasta.join(&rel);
                if let Some(val) = ler_json_tolerante(&abs, limites.max_profundidade_json) {
                    let mut paths = Vec::new();
                    if let Some(td) = val.get("texture_data").and_then(Value::as_object) {
                        for entry in td.values() {
                            if let Some(tex) = entry.get("textures") {
                                coletar_strings_textura(tex, &mut paths);
                            }
                        }
                    }
                    for p in paths {
                        let p_norm = p.trim().replace('\\', "/");
                        if p_norm.is_empty() {
                            continue;
                        }
                        let base_rel = join_rp(&p_norm);
                        texturas_referenciadas.insert(normalizar_chave(&base_rel));
                        if !existe_textura(&base_rel, &arquivos_set)
                            && !eh_textura_provavelmente_vanilla(&p_norm)
                        {
                            refs_ausentes += 1;
                            if refs_ausentes <= MAX_ITENS_REF_AUSENTE {
                                out.push(Problema {
                                    gravidade: Gravidade::Media,
                                    arquivo: rel.clone(),
                                    evidencia: TipoEvidencia::Estatica,
                                    detalhe: format!("Referência a textura inexistente: `{p_norm}`"),
                                    motivo: "Pode resultar em textura roxa/preta no jogo."
                                        .to_string(),
                                    sugestao: "Corrija o caminho ou adicione o arquivo de textura correspondente."
                                        .to_string(),
                                });
                            }
                        }
                    }
                }
            }

            // Coleta referencias de sounds/sound_definitions.json
            let sd_rel = join_rp("sounds/sound_definitions.json");
            let sd_abs = pasta.join(&sd_rel);
            if let Some(val) = ler_json_tolerante(&sd_abs, limites.max_profundidade_json) {
                let defs = val.get("sound_definitions").unwrap_or(&val);
                if let Some(map) = defs.as_object() {
                    for def in map.values() {
                        if let Some(sounds) = def.get("sounds").and_then(Value::as_array) {
                            for s in sounds {
                                let name_opt =
                                    s.as_str().or_else(|| s.get("name").and_then(Value::as_str));
                                let Some(name) = name_opt else { continue };
                                let p_norm = name.trim().replace('\\', "/");
                                if p_norm.is_empty() {
                                    continue;
                                }
                                let base_rel = join_rp(&p_norm);
                                sons_referenciados.insert(normalizar_chave(&base_rel));
                                if !existe_som(&base_rel, &arquivos_set)
                                    && !eh_som_provavelmente_vanilla(&p_norm)
                                {
                                    refs_ausentes += 1;
                                    if refs_ausentes <= MAX_ITENS_REF_AUSENTE {
                                        out.push(Problema {
                                            gravidade: Gravidade::Media,
                                            arquivo: sd_rel.clone(),
                                            evidencia: TipoEvidencia::Estatica,
                                            detalhe: format!(
                                                "Referência a som inexistente: `{p_norm}`"
                                            ),
                                            motivo: "O som pode não tocar no jogo e gerar aviso no log."
                                                .to_string(),
                                            sugestao: "Verifique o caminho e a extensão (`.ogg`/`.fsb`/`.wav`)."
                                                .to_string(),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Coleta todos os caminhos mencionados em JSONs/textos do pacote para evitar falsos positivos
            let mut corpus_texto = String::new();
            for item in &inventario.itens {
                let eh_texto = matches!(item.tipo, TipoArquivo::Json | TipoArquivo::Script)
                    || item.caminho.ends_with(".material")
                    || item.caminho.ends_with(".lang");
                if eh_texto
                    && item.tamanho_bytes <= 2 * 1024 * 1024
                    && let Ok(txt) = fs::read_to_string(pasta.join(&item.caminho))
                {
                    corpus_texto.push_str(&txt.to_ascii_lowercase());
                    corpus_texto.push('\n');
                }
            }

            // Procura possiveis arquivos sem uso (texturas em textures/ e sons em sounds/)
            for item in &inventario.itens {
                if !rp.is_empty() && !item.caminho.starts_with(&format!("{rp}/")) {
                    continue;
                }
                let nome_baixo = item.caminho.to_ascii_lowercase();
                if nome_baixo.ends_with("/pack_icon.png") || nome_baixo == "pack_icon.png" {
                    continue;
                }
                let eh_tex = item.tipo == TipoArquivo::Png && nome_baixo.contains("textures/");
                let eh_som = item.tipo == TipoArquivo::Audio && nome_baixo.contains("sounds/");
                if !eh_tex && !eh_som {
                    continue;
                }
                let sem_ext = item
                    .caminho
                    .rsplit_once('.')
                    .map(|(a, _)| a)
                    .unwrap_or(&item.caminho);
                let rel_no_pack = if rp.is_empty() {
                    sem_ext
                } else {
                    sem_ext.strip_prefix(&format!("{rp}/")).unwrap_or(sem_ext)
                };
                let chave_sem_ext = normalizar_chave(sem_ext);
                let citado_struct = if eh_tex {
                    texturas_referenciadas.contains(&chave_sem_ext)
                } else {
                    sons_referenciados.contains(&chave_sem_ext)
                };
                if citado_struct {
                    continue;
                }
                let rel_baixo = rel_no_pack.replace('\\', "/").to_ascii_lowercase();
                let stem_baixo = Path::new(&rel_baixo)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&rel_baixo);
                if corpus_texto.contains(&rel_baixo)
                    || (stem_baixo.len() >= 5 && corpus_texto.contains(stem_baixo))
                {
                    continue;
                }
                possiveis_nao_usados.push((item.tamanho_bytes, item.caminho.clone()));
            }
        }

        if refs_ausentes > MAX_ITENS_REF_AUSENTE {
            out.push(Problema {
                gravidade: Gravidade::Media,
                arquivo: "resource_pack".to_string(),
                evidencia: TipoEvidencia::Estatica,
                detalhe: format!(
                    "Mais {} referência(s) a arquivos inexistentes omitidas.",
                    refs_ausentes - MAX_ITENS_REF_AUSENTE
                ),
                motivo: "Lista limitada para manter o relatório legível.".to_string(),
                sugestao:
                    "Revise `terrain_texture.json`, `item_texture.json` e `sound_definitions.json`."
                        .to_string(),
            });
        }

        possiveis_nao_usados.sort_by_key(|a| std::cmp::Reverse(a.0));
        let total_nu = possiveis_nao_usados.len();
        for (tam, cam) in possiveis_nao_usados.into_iter().take(MAX_ITENS_NAO_USADOS) {
            out.push(Problema {
                gravidade: Gravidade::Info,
                arquivo: cam,
                evidencia: TipoEvidencia::Estatica,
                detalhe: format!(
                    "Possível arquivo sem uso ({:.1} KB).",
                    tam as f64 / 1024.0
                ),
                motivo: "Não encontramos referência direta em JSON/scripts, mas o caminho pode ser montado dinamicamente por script ou outro pack."
                    .to_string(),
                sugestao: "Confira manualmente antes de remover (o bot nunca apaga automaticamente)."
                    .to_string(),
            });
        }
        if total_nu > MAX_ITENS_NAO_USADOS {
            out.push(Problema {
                gravidade: Gravidade::Info,
                arquivo: "resource_pack".to_string(),
                evidencia: TipoEvidencia::Estatica,
                detalhe: format!(
                    "Mais {} possível(is) arquivo(s) sem uso omitidos.",
                    total_nu - MAX_ITENS_NAO_USADOS
                ),
                motivo: "Lista limitada aos maiores arquivos para manter o relatório legível."
                    .to_string(),
                sugestao: "Audite as pastas `textures/` e `sounds/` antes de publicar.".to_string(),
            });
        }

        out
    }
}

fn normalizar_chave(s: &str) -> String {
    s.replace('\\', "/").to_ascii_lowercase()
}

fn ler_json_tolerante(caminho: &Path, max_prof: usize) -> Option<Value> {
    let texto = fs::read_to_string(caminho).ok()?;
    let limpo = limpar_json_para_leitura(&texto, max_prof).ok()?;
    serde_json::from_str(&limpo).ok()
}

fn coletar_strings_textura(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::String(s) => out.push(s.clone()),
        Value::Object(map) => {
            if let Some(p) = map.get("path").and_then(Value::as_str) {
                out.push(p.to_string());
            }
        }
        Value::Array(arr) => {
            for item in arr {
                coletar_strings_textura(item, out);
            }
        }
        _ => {}
    }
}

fn existe_textura(base_rel: &str, arquivos: &HashSet<String>) -> bool {
    let b = normalizar_chave(base_rel);
    if arquivos.contains(&b) {
        return true;
    }
    for ext in [".png", ".tga", ".jpg", ".jpeg"] {
        if arquivos.contains(&format!("{b}{ext}")) {
            return true;
        }
    }
    false
}

fn existe_som(base_rel: &str, arquivos: &HashSet<String>) -> bool {
    let b = normalizar_chave(base_rel);
    if arquivos.contains(&b) {
        return true;
    }
    for ext in [".ogg", ".wav", ".fsb"] {
        if arquivos.contains(&format!("{b}{ext}")) {
            return true;
        }
    }
    false
}

fn eh_som_provavelmente_vanilla(p_norm: &str) -> bool {
    let p = normalizar_chave(p_norm);
    const PREFIXOS_SOM_VANILLA: &[&str] = &[
        "sounds/note/",
        "sounds/random/",
        "sounds/mob/",
        "sounds/dig/",
        "sounds/step/",
        "sounds/damage/",
        "sounds/fire/",
        "sounds/liquid/",
        "sounds/portal/",
        "sounds/tile/",
        "sounds/minecart/",
        "sounds/ambient/",
        "sounds/music/",
        "sounds/block/",
        "sounds/item/",
        "sounds/ui/",
        "sounds/weather/",
        "sounds/beacon/",
        "sounds/bubble/",
        "sounds/camera/",
        "sounds/conduit/",
        "sounds/crossbow/",
        "sounds/elytra/",
        "sounds/horn/",
        "sounds/jump/",
        "sounds/land/",
        "sounds/leashknot/",
        "sounds/lodestone/",
        "sounds/mace/",
        "sounds/ominous/",
        "sounds/pick_berries/",
        "sounds/raid/",
        "sounds/record/",
        "sounds/respawn_anchor/",
        "sounds/smithing_table/",
        "sounds/trial_spawner/",
        "sounds/use/",
        "sounds/vault/",
        "sounds/vr/",
    ];
    PREFIXOS_SOM_VANILLA.iter().any(|pref| p.starts_with(pref))
}

fn eh_textura_provavelmente_vanilla(p_norm: &str) -> bool {
    let p = normalizar_chave(p_norm);
    const PREFIXOS_ENTIDADE_VANILLA: &[&str] = &[
        "textures/entity/steve",
        "textures/entity/alex",
        "textures/entity/creeper/",
        "textures/entity/skeleton/",
        "textures/entity/slime/",
        "textures/entity/illager/",
        "textures/entity/ghast/",
        "textures/entity/hoglin/",
        "textures/entity/iron_golem/",
        "textures/entity/piglin/",
        "textures/entity/shulker/",
        "textures/entity/breeze/",
        "textures/entity/creaking/",
        "textures/entity/zombie/",
        "textures/entity/spider/",
        "textures/entity/enderman/",
        "textures/entity/warden/",
        "textures/entity/wither/",
        "textures/entity/dragon/",
        "textures/entity/villager2/",
        "textures/entity/wolf/",
        "textures/entity/cat/",
        "textures/entity/horse2/",
        "textures/entity/axolotl/",
        "textures/entity/bee/",
        "textures/entity/blaze/",
        "textures/entity/guardian/",
        "textures/entity/phantom/",
        "textures/entity/pillager/",
        "textures/entity/ravager/",
        "textures/entity/vex/",
        "textures/entity/vindicator/",
        "textures/entity/witch/",
        "textures/entity/allay/",
        "textures/entity/armadillo/",
        "textures/entity/camel/",
        "textures/entity/sniffer/",
        "textures/entity/frog/",
        "textures/entity/goat/",
        "textures/entity/panda/",
        "textures/entity/fox/",
        "textures/entity/cow/",
        "textures/entity/pig/",
        "textures/entity/sheep/",
        "textures/entity/chicken/",
        "textures/entity/squid/",
        "textures/entity/turtle/",
        "textures/entity/dolphin/",
        "textures/entity/fish/",
        "textures/entity/strider/",
        "textures/entity/zoglin/",
        "textures/entity/chest/",
        "textures/entity/banner/",
        "textures/entity/bed/",
        "textures/entity/boat/",
        "textures/entity/minecart",
        "textures/entity/arrow",
        "textures/entity/trident",
        "textures/entity/shield",
        "textures/entity/elytra",
        "textures/entity/armor_stand",
        "textures/entity/breeze_wind",
        "textures/entity/bat",
        "textures/entity/silverfish",
        "textures/entity/magma_cube",
    ];
    if PREFIXOS_ENTIDADE_VANILLA
        .iter()
        .any(|pref| p.starts_with(pref))
    {
        return true;
    }

    if let Some(nome) = p.strip_prefix("textures/blocks/")
        && !nome.contains('/')
    {
        const BLOCOS_VANILLA: &[&str] = &[
            "powder_snow",
            "stone",
            "dirt",
            "grass_",
            "planks_",
            "log_",
            "wool_",
            "glass",
            "sand",
            "gravel",
            "cobblestone",
            "obsidian",
            "bedrock",
            "water_",
            "lava_",
            "fire_",
            "ice",
            "snow",
            "deepslate",
            "netherrack",
            "soul_",
            "basalt",
            "blackstone",
            "tuff",
            "calcite",
            "amethyst",
            "copper",
            "iron_",
            "gold_",
            "diamond_",
            "emerald_",
            "redstone_",
            "lapis_",
            "coal_",
            "quartz_",
        ];
        if BLOCOS_VANILLA.iter().any(|pref| nome.starts_with(pref)) {
            return true;
        }
    }

    false
}
