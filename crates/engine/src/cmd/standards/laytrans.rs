//! Layer Translator (`LAYTRANS`): map and convert drawing layers to company standard layers
//! with optional entity `ByLayer` normalization, source layer purging, and JSON mapping presets.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use cadcraft_color::Color;
use cadcraft_doc::{Drawing, EntityKind, EntityStore, Layer, Lineweight};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::bad;
use super::super::layer::merge::xref_layer;
use super::audit::{StandardTables, ensure_linetype, merge_standard_tables, set_common_bylayer};
use super::{
    MAPPING_MARKER, MAPPING_VERSION, MAX_MAPPING_FILE_BYTES, MAX_MAPPINGS, load_standard_drawings, path_list_param, read_capped_bytes,
    resolve_standard_path, strict_bool,
};
use crate::{Result, Session};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MappingFile {
    #[serde(rename = "cadcraftLayerMapping")]
    pub version: u64,
    pub mappings: BTreeMap<String, String>,
}

impl MappingFile {
    pub(super) fn from_bytes(cmd: &str, bytes: &[u8]) -> Result<Self> {
        let text = std::str::from_utf8(bytes).map_err(|_| bad(cmd, "mapping file is not valid UTF-8"))?;
        let val: Value = serde_json::from_str(text).map_err(|e| bad(cmd, format!("invalid layer mapping JSON: {e}")))?;
        match val.get(MAPPING_MARKER).and_then(Value::as_u64) {
            Some(v) if v == MAPPING_VERSION => {}
            Some(v) => return Err(bad(cmd, format!("unsupported layer mapping version {v}"))),
            None => return Err(bad(cmd, format!("not a CADCraft layer mapping file (missing `{MAPPING_MARKER}`)"))),
        }
        let parsed: Self = serde_json::from_value(val).map_err(|e| bad(cmd, format!("invalid layer mapping structure: {e}")))?;
        if parsed.mappings.len() > MAX_MAPPINGS {
            return Err(bad(cmd, format!("mapping file exceeds {MAX_MAPPINGS} entries")));
        }
        Ok(parsed)
    }

    pub(super) fn to_bytes(&self, cmd: &str) -> Result<Vec<u8>> {
        serde_json::to_vec_pretty(self).map_err(|e| bad(cmd, format!("failed to serialize mapping file: {e}")))
    }
}

struct LaytransOptions {
    map: BTreeMap<String, (String, String)>,
    std_paths: Vec<String>,
    map_same_names: bool,
    mapping_file: Option<String>,
    save_mapping: Option<String>,
    force_by_layer: bool,
    translate_blocks: bool,
    purge: bool,
    overwrite: bool,
}

impl LaytransOptions {
    fn parse(cmd: &str, p: &Value) -> Result<Self> {
        let map = parse_map_param(cmd, p)?;
        let std_paths = path_list_param(cmd, p, "standards", "standards")?;
        let mapping_file = str_opt(cmd, p, "mappingFile")?;
        let save_mapping = str_opt(cmd, p, "saveMapping")?;
        let same_default = !std_paths.is_empty() && map.is_empty() && mapping_file.is_none();
        let map_same_names = strict_bool(cmd, p, "mapSameNames", same_default)?;
        let force_by_layer = strict_bool(cmd, p, "forceByLayer", false)?;
        let translate_blocks = strict_bool(cmd, p, "translateBlocks", true)?;
        let purge = strict_bool(cmd, p, "purge", true)?;
        let overwrite = strict_bool(cmd, p, "overwrite", false)?;
        Ok(Self { map, std_paths, map_same_names, mapping_file, save_mapping, force_by_layer, translate_blocks, purge, overwrite })
    }
}

fn str_opt(cmd: &str, p: &Value, key: &str) -> Result<Option<String>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let t = s.trim();
            Ok((!t.is_empty()).then(|| t.to_string()))
        }
        Some(_) => Err(bad(cmd, format!("`{key}` must be a string"))),
    }
}

fn parse_map_param(cmd: &str, p: &Value) -> Result<BTreeMap<String, (String, String)>> {
    let Some(val) = p.get("map").filter(|v| !v.is_null()) else {
        return Ok(BTreeMap::new());
    };
    let obj = val.as_object().ok_or_else(|| bad(cmd, "`map` must be an object of { fromLayer: toLayer }"))?;
    if obj.len() > MAX_MAPPINGS {
        return Err(bad(cmd, format!("`map` exceeds {MAX_MAPPINGS} entries")));
    }
    let mut out: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (k, v) in obj {
        let target = v.as_str().ok_or_else(|| bad(cmd, format!("target layer for `{k}` must be a string")))?;
        validate_layer_pair(cmd, k, target)?;
        let src = k.trim().to_string();
        let dst = target.trim().to_string();
        let lower = src.to_ascii_lowercase();
        if let Some((prev_src, prev_dst)) = out.get(&lower)
            && !prev_dst.eq_ignore_ascii_case(&dst)
        {
            return Err(bad(cmd, format!("conflicting case-insensitive mappings for `{prev_src}` and `{src}`")));
        }
        out.insert(lower, (src, dst));
    }
    Ok(out)
}

fn validate_layer_pair(cmd: &str, from: &str, to: &str) -> Result<()> {
    let from = from.trim();
    let to = to.trim();
    if from.is_empty() || to.is_empty() {
        return Err(bad(cmd, "source and target layer names cannot be empty"));
    }
    if xref_layer(from) || xref_layer(to) {
        return Err(bad(cmd, format!("cannot translate xref-dependent layer (`{from}` -> `{to}`)")));
    }
    Ok(())
}

pub(super) fn run_laytrans(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "laytrans";
    let opts = LaytransOptions::parse(cmd, p)?;
    let st = s.state()?;
    let host = st.path.clone();

    let loaded = if opts.std_paths.is_empty() { Vec::new() } else { load_standard_drawings(cmd, host.as_deref(), &opts.std_paths)? };
    let std_tables = merge_standard_tables(&loaded);

    let mut merged: BTreeMap<String, (String, String)> = BTreeMap::new();
    if let Some(ref mf) = opts.mapping_file {
        let path = resolve_standard_path(cmd, host.as_deref(), mf)?;
        let bytes = read_capped_bytes(cmd, &path, MAX_MAPPING_FILE_BYTES)?;
        let file = MappingFile::from_bytes(cmd, &bytes)?;
        for (src, dst) in file.mappings {
            validate_layer_pair(cmd, &src, &dst)?;
            let src_trim = src.trim().to_string();
            let dst_trim = dst.trim().to_string();
            let key = src_trim.to_ascii_lowercase();
            if let Some((_, prev_dst)) = merged.get(&key)
                && !prev_dst.eq_ignore_ascii_case(&dst_trim)
            {
                return Err(bad(cmd, format!("conflicting mapping for `{src_trim}` in mapping file (`{prev_dst}` vs `{dst_trim}`)")));
            }
            merged.entry(key).or_insert((src_trim, dst_trim));
        }
    }
    if opts.map_same_names {
        for layer in &st.drawing().layers {
            if !xref_layer(&layer.name)
                && let Some(std_layer) = std_tables.layers.get(&layer.name.to_ascii_lowercase())
            {
                merged.entry(layer.name.to_ascii_lowercase()).or_insert_with(|| (layer.name.clone(), std_layer.name.clone()));
            }
        }
    }
    for (src_lower, pair) in &opts.map {
        merged.insert(src_lower.clone(), pair.clone());
    }

    if merged.is_empty() {
        return Err(bad(cmd, "no layer mappings provided (pass `map`, `mappingFile`, or `standards` with matching layer names)"));
    }
    if merged.len() > MAX_MAPPINGS {
        return Err(bad(cmd, format!("too many layer mappings (limit {MAX_MAPPINGS})")));
    }

    let translated: BTreeMap<String, String> = merged.values().cloned().collect();
    let save_target = prepare_mapping_write(cmd, opts.save_mapping.as_deref(), &translated, opts.overwrite)?;

    let mut lower_map: BTreeMap<String, String> = BTreeMap::new();
    for (src_lower, (_, dst)) in &merged {
        lower_map.insert(src_lower.clone(), dst.clone());
    }

    // Stage on a cloned drawing and persist mappingFile first so write errors never partially mutate the drawing.
    let mut staged = (**st.drawing()).clone();
    let stats = apply_translation(&mut staged, &std_tables, &lower_map, opts.translate_blocks, opts.force_by_layer, opts.purge);

    if let Some((path, bytes)) = &save_target {
        write_mapping_file(cmd, path, bytes, opts.overwrite)?;
    }
    *s.doc_mut()? = staged;

    Ok(json!({
        "translated": translated,
        "objectsMoved": stats.objects_moved,
        "blocksUpdated": stats.blocks_updated,
        "layersCreated": stats.layers_created,
        "layersPurged": stats.layers_purged,
        "byLayerReset": stats.by_layer_reset,
        "savedMapping": save_target.map(|(p, _)| p),
    }))
}

#[derive(Default)]
struct TranslateStats {
    objects_moved: usize,
    blocks_updated: usize,
    layers_created: usize,
    layers_purged: usize,
    by_layer_reset: usize,
}

fn collect_attdef_layers(d: &Drawing) -> HashMap<String, HashMap<String, String>> {
    let mut map = HashMap::new();
    for blk in d.blocks.values().filter(|b| b.xref_path.is_none()) {
        let mut tags = HashMap::new();
        for e in blk.entities.iter() {
            if let EntityKind::AttDef(def) = &e.kind {
                tags.insert(def.tag.to_ascii_lowercase(), e.common.layer.clone());
            }
        }
        if !tags.is_empty() {
            map.insert(blk.name.to_ascii_lowercase(), tags);
        }
    }
    map
}

fn effective_attrib_layer<'a>(
    attdef_layers: &'a HashMap<String, HashMap<String, String>>,
    block_name: &str,
    tag: &str,
    insert_layer: &'a str,
) -> &'a str {
    let def_layer =
        attdef_layers.get(&block_name.to_ascii_lowercase()).and_then(|tags| tags.get(&tag.to_ascii_lowercase())).map(String::as_str).unwrap_or("0");
    if def_layer == "0" { insert_layer } else { def_layer }
}

fn apply_translation(
    d: &mut Drawing,
    std_tables: &StandardTables,
    lower_map: &BTreeMap<String, String>,
    translate_blocks: bool,
    force_by_layer: bool,
    purge: bool,
) -> TranslateStats {
    let mut stats = TranslateStats::default();
    let resolved_targets = ensure_target_layers(d, std_tables, lower_map, &mut stats.layers_created);
    let attdef_layers = collect_attdef_layers(d);

    let canonical_map: BTreeMap<String, String> = lower_map
        .iter()
        .map(|(src, dst)| (src.clone(), resolved_targets.get(&dst.to_ascii_lowercase()).cloned().unwrap_or_else(|| dst.clone())))
        .collect();

    translate_store(&mut d.model, &canonical_map, &attdef_layers, force_by_layer, &mut stats);
    for layout in &mut d.layouts {
        translate_store(&mut layout.entities, &canonical_map, &attdef_layers, force_by_layer, &mut stats);
    }
    if translate_blocks {
        let block_names: Vec<String> = d.blocks.values().filter(|b| b.xref_path.is_none()).map(|b| b.name.clone()).collect();
        for key in block_names {
            if let Some(blk) = d.blocks.get_mut(&key)
                && store_needs_update(&blk.entities, &canonical_map, &attdef_layers, force_by_layer)
            {
                let mut inner = TranslateStats::default();
                translate_store(&mut Arc::make_mut(blk).entities, &canonical_map, &attdef_layers, force_by_layer, &mut inner);
                stats.objects_moved += inner.objects_moved;
                stats.by_layer_reset += inner.by_layer_reset;
                if inner.objects_moved > 0 || inner.by_layer_reset > 0 {
                    stats.blocks_updated += 1;
                }
            }
        }
    }

    translate_viewports_and_proxies(d, &canonical_map);

    let clayer = d.header.str("CLAYER", "0");
    if let Some(dst_name) = canonical_map.get(&clayer.to_ascii_lowercase())
        && !clayer.eq_ignore_ascii_case(dst_name)
    {
        if let Some(l) = d.layer_mut(dst_name) {
            l.frozen = false;
        }
        d.header.set_str("CLAYER", dst_name);
    }

    if purge {
        stats.layers_purged = purge_translated_sources(d, &canonical_map);
    }
    stats
}

fn translate_viewports_and_proxies(d: &mut Drawing, canonical_map: &BTreeMap<String, String>) {
    let vp_needs = |vp: &cadcraft_doc::Viewport| {
        vp.frozen_layers.iter().any(|l| canonical_map.contains_key(&l.to_ascii_lowercase()))
            || vp.layer_colors.iter().any(|(l, _)| canonical_map.contains_key(&l.to_ascii_lowercase()))
    };
    for layout in &mut d.layouts {
        let hs: Vec<_> = layout.entities.iter().filter(|e| matches!(&e.kind, EntityKind::Viewport(v) if vp_needs(v))).map(|e| e.handle).collect();
        for h in hs {
            layout.entities.modify(h, |e| {
                if let EntityKind::Viewport(v) = &mut e.kind {
                    for l in &mut v.frozen_layers {
                        if let Some(dst) = canonical_map.get(&l.to_ascii_lowercase()) {
                            *l = dst.clone();
                        }
                    }
                    let mut seen_frozen = HashSet::new();
                    v.frozen_layers.retain(|l| seen_frozen.insert(l.to_ascii_lowercase()));
                    for (l, _) in &mut v.layer_colors {
                        if let Some(dst) = canonical_map.get(&l.to_ascii_lowercase()) {
                            *l = dst.clone();
                        }
                    }
                    let mut seen_colors = HashSet::new();
                    v.layer_colors.retain(|(l, _)| seen_colors.insert(l.to_ascii_lowercase()));
                }
            });
        }
    }
    for entry in &mut d.proxy_layers {
        if let Some(dst) = canonical_map.get(&entry.to_ascii_lowercase()) {
            *entry = dst.clone();
        }
    }
}

fn ensure_target_layers(
    d: &mut Drawing,
    std_tables: &StandardTables,
    lower_map: &BTreeMap<String, String>,
    created: &mut usize,
) -> BTreeMap<String, String> {
    let mut targets = BTreeMap::new();
    for dst in lower_map.values() {
        let dst_lower = dst.to_ascii_lowercase();
        if targets.contains_key(&dst_lower) {
            continue;
        }
        if let Some(std_layer) = std_tables.layers.get(&dst_lower) {
            ensure_linetype(d, std_tables, &std_layer.linetype);
            if let Some(existing) = d.layer_mut(&std_layer.name) {
                existing.color = std_layer.color;
                existing.linetype = std_layer.linetype.clone();
                existing.lineweight = std_layer.lineweight;
                existing.plot = std_layer.plot;
                existing.transparency = std_layer.transparency;
                existing.plot_style = std_layer.plot_style.clone();
                existing.description = std_layer.description.clone();
                targets.insert(dst_lower, existing.name.clone());
            } else {
                d.layers.push(std_layer.clone());
                *created += 1;
                targets.insert(dst_lower, std_layer.name.clone());
            }
        } else if let Some(existing) = d.layer(dst) {
            targets.insert(dst_lower, existing.name.clone());
        } else {
            d.layers.push(Layer::new(dst));
            *created += 1;
            targets.insert(dst_lower, dst.clone());
        }
    }
    targets
}

fn entity_needs_update(
    e: &cadcraft_doc::Entity,
    canonical_map: &BTreeMap<String, String>,
    target_set: &HashSet<String>,
    attdef_layers: &HashMap<String, HashMap<String, String>>,
    force_by_layer: bool,
) -> bool {
    let layer_lower = e.common.layer.to_ascii_lowercase();
    if canonical_map.contains_key(&layer_lower) || (force_by_layer && target_set.contains(&layer_lower)) {
        return true;
    }
    if let EntityKind::Insert(ins) = &e.kind {
        return ins.attribs.iter().any(|attr| {
            let eff = attr
                .props
                .layer
                .as_deref()
                .unwrap_or_else(|| effective_attrib_layer(attdef_layers, &ins.block, &attr.tag, &e.common.layer))
                .to_ascii_lowercase();
            canonical_map.contains_key(&eff) || (force_by_layer && target_set.contains(&eff))
        });
    }
    false
}

fn store_needs_update(
    store: &EntityStore,
    canonical_map: &BTreeMap<String, String>,
    attdef_layers: &HashMap<String, HashMap<String, String>>,
    force_by_layer: bool,
) -> bool {
    let target_set: HashSet<String> = canonical_map.values().map(|s| s.to_ascii_lowercase()).collect();
    store.iter().any(|e| entity_needs_update(e, canonical_map, &target_set, attdef_layers, force_by_layer))
}

fn translate_store(
    store: &mut EntityStore,
    canonical_map: &BTreeMap<String, String>,
    attdef_layers: &HashMap<String, HashMap<String, String>>,
    force_by_layer: bool,
    stats: &mut TranslateStats,
) {
    let target_set: HashSet<String> = canonical_map.values().map(|s| s.to_ascii_lowercase()).collect();
    let handles: Vec<_> =
        store.iter().filter(|e| entity_needs_update(e, canonical_map, &target_set, attdef_layers, force_by_layer)).map(|e| e.handle).collect();

    for h in handles {
        store.modify(h, |e| {
            let orig_layer = e.common.layer.clone();
            let cur_lower = orig_layer.to_ascii_lowercase();
            let mut affected = false;
            if let Some(dst) = canonical_map.get(&cur_lower) {
                affected = true;
                if e.common.layer != *dst {
                    e.common.layer = dst.clone();
                    stats.objects_moved += 1;
                }
            } else if target_set.contains(&cur_lower) {
                affected = true;
            }
            if force_by_layer && affected {
                set_common_bylayer(e);
                stats.by_layer_reset += 1;
            }
            if let EntityKind::Insert(ins) = &mut e.kind {
                for attr in &mut ins.attribs {
                    let mut attr_affected = false;
                    if let Some(ref own) = attr.props.layer {
                        let own_lower = own.to_ascii_lowercase();
                        if let Some(dst) = canonical_map.get(&own_lower) {
                            attr_affected = true;
                            if own != dst {
                                attr.props.layer = Some(dst.clone());
                                stats.objects_moved += 1;
                            }
                        } else if target_set.contains(&own_lower) {
                            attr_affected = true;
                        }
                    } else {
                        let eff_lower = effective_attrib_layer(attdef_layers, &ins.block, &attr.tag, &orig_layer).to_ascii_lowercase();
                        if canonical_map.contains_key(&eff_lower) || target_set.contains(&eff_lower) {
                            attr_affected = true;
                        }
                    }
                    if force_by_layer && attr_affected && clear_attrib_overrides(&mut attr.props) {
                        stats.by_layer_reset += 1;
                    }
                }
            }
        });
    }
}

pub(super) fn clear_attrib_overrides(props: &mut cadcraft_doc::AttribProps) -> bool {
    let mut reset = false;
    if props.color.is_some_and(|c| c != Color::ByLayer) {
        props.color = Some(Color::ByLayer);
        reset = true;
    }
    if props.linetype.as_deref().is_some_and(|l| !l.eq_ignore_ascii_case("ByLayer")) {
        props.linetype = Some("ByLayer".into());
        reset = true;
    }
    if props.lineweight.is_some_and(|w| w != Lineweight::ByLayer) {
        props.lineweight = Some(Lineweight::ByLayer);
        reset = true;
    }
    reset
}

fn referenced_layers(d: &Drawing) -> HashSet<String> {
    let mut used = HashSet::new();
    let mut scan = |store: &EntityStore| {
        for e in store.iter() {
            used.insert(e.common.layer.to_ascii_lowercase());
            if let EntityKind::Insert(ins) = &e.kind {
                for attr in &ins.attribs {
                    if let Some(ref l) = attr.props.layer {
                        used.insert(l.to_ascii_lowercase());
                    }
                }
            }
        }
    };
    scan(&d.model);
    for layout in &d.layouts {
        scan(&layout.entities);
    }
    for block in d.blocks.values().filter(|b| b.xref_path.is_none()) {
        scan(&block.entities);
    }
    used
}

fn purge_translated_sources(d: &mut Drawing, canonical_map: &BTreeMap<String, String>) -> usize {
    let target_set: HashSet<String> = canonical_map.values().map(|s| s.to_ascii_lowercase()).collect();
    let still_used = referenced_layers(d);
    let clayer_lower = d.header.str("CLAYER", "0").to_ascii_lowercase();
    let remove_set: HashSet<String> = canonical_map
        .keys()
        .filter(|src| {
            *src != "0"
                && !src.eq_ignore_ascii_case("Defpoints")
                && !xref_layer(src)
                && *src != &clayer_lower
                && !target_set.contains(src.as_str())
                && !still_used.contains(src.as_str())
        })
        .cloned()
        .collect();
    let before = d.layers.len();
    d.layers.retain(|l| !remove_set.contains(&l.name.to_ascii_lowercase()));
    before.saturating_sub(d.layers.len())
}

fn prepare_mapping_write(
    cmd: &str,
    save_path: Option<&str>,
    mappings: &BTreeMap<String, String>,
    overwrite: bool,
) -> Result<Option<(String, Vec<u8>)>> {
    let Some(path_str) = save_path else { return Ok(None) };
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (mappings, overwrite, path_str);
        Err(bad(cmd, "saving mapping files to disk is not available in the web build"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let target = Path::new(path_str);
        crate::file_access::check_write(target).map_err(|e| bad(cmd, e))?;
        if target.exists() && !overwrite {
            return Err(bad(cmd, format!("{path_str} already exists (pass overwrite: true to replace it)")));
        }
        let payload = MappingFile { version: MAPPING_VERSION, mappings: mappings.clone() }.to_bytes(cmd)?;
        if payload.len() > MAX_MAPPING_FILE_BYTES {
            return Err(bad(cmd, format!("mapping preset exceeds {} MiB limit", MAX_MAPPING_FILE_BYTES >> 20)));
        }
        Ok(Some((path_str.to_string(), payload)))
    }
}

fn write_mapping_file(cmd: &str, path_str: &str, bytes: &[u8], overwrite: bool) -> Result<()> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (path_str, bytes, overwrite);
        Err(bad(cmd, "saving mapping files to disk is not available in the web build"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let target = Path::new(path_str);
        let res = if overwrite {
            crate::atomic_write::write_atomic_making_folders(target, bytes)
        } else {
            crate::atomic_write::write_new_making_folders(target, bytes)
        };
        res.map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                bad(cmd, format!("{path_str} already exists (pass overwrite: true to replace it)"))
            } else {
                bad(cmd, format!("cannot write {path_str}: {e}"))
            }
        })
    }
}
