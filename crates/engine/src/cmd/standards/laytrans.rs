//! Layer Translator (`LAYTRANS`): map and convert drawing layers to company standard layers
//! with optional entity `ByLayer` normalization, source layer purging, and JSON mapping presets.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use cadcraft_doc::{Drawing, EntityStore, Layer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::bad;
use super::super::layer::merge::{rename_in_viewports, xref_layer};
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
    map: BTreeMap<String, String>,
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

fn parse_map_param(cmd: &str, p: &Value) -> Result<BTreeMap<String, String>> {
    let Some(val) = p.get("map").filter(|v| !v.is_null()) else {
        return Ok(BTreeMap::new());
    };
    let obj = val.as_object().ok_or_else(|| bad(cmd, "`map` must be an object of { fromLayer: toLayer }"))?;
    if obj.len() > MAX_MAPPINGS {
        return Err(bad(cmd, format!("`map` exceeds {MAX_MAPPINGS} entries")));
    }
    let mut out = BTreeMap::new();
    for (k, v) in obj {
        let target = v.as_str().ok_or_else(|| bad(cmd, format!("target layer for `{k}` must be a string")))?;
        validate_layer_pair(cmd, k, target)?;
        out.insert(k.trim().to_string(), target.trim().to_string());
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

    let mut raw_mappings = BTreeMap::new();
    if let Some(ref mf) = opts.mapping_file {
        let path = resolve_standard_path(cmd, host.as_deref(), mf)?;
        let bytes = read_capped_bytes(cmd, &path, MAX_MAPPING_FILE_BYTES)?;
        let file = MappingFile::from_bytes(cmd, &bytes)?;
        for (src, dst) in file.mappings {
            validate_layer_pair(cmd, &src, &dst)?;
            raw_mappings.insert(src, dst);
        }
    }
    if opts.map_same_names {
        for layer in &st.drawing().layers {
            if !xref_layer(&layer.name)
                && let Some(std_layer) = std_tables.layers.get(&layer.name.to_ascii_lowercase())
            {
                raw_mappings.entry(layer.name.clone()).or_insert_with(|| std_layer.name.clone());
            }
        }
    }
    for (src, dst) in &opts.map {
        raw_mappings.insert(src.clone(), dst.clone());
    }

    if raw_mappings.is_empty() {
        return Err(bad(cmd, "no layer mappings provided (pass `map`, `mappingFile`, or `standards` with matching layer names)"));
    }
    if raw_mappings.len() > MAX_MAPPINGS {
        return Err(bad(cmd, format!("too many layer mappings (limit {MAX_MAPPINGS})")));
    }

    let save_target = prepare_mapping_write(cmd, opts.save_mapping.as_deref(), &raw_mappings, opts.overwrite)?;

    let mut lower_map: BTreeMap<String, String> = BTreeMap::new();
    for (src, dst) in &raw_mappings {
        lower_map.insert(src.to_ascii_lowercase(), dst.clone());
    }

    let d = s.doc_mut()?;
    let stats = apply_translation(d, &std_tables, &lower_map, opts.translate_blocks, opts.force_by_layer, opts.purge);

    if let Some((path, bytes)) = &save_target {
        write_mapping_file(cmd, path, bytes)?;
    }

    Ok(json!({
        "translated": raw_mappings,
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

    let canonical_map: BTreeMap<String, String> = lower_map
        .iter()
        .map(|(src, dst)| (src.clone(), resolved_targets.get(&dst.to_ascii_lowercase()).cloned().unwrap_or_else(|| dst.clone())))
        .collect();

    translate_store(&mut d.model, &canonical_map, force_by_layer, &mut stats);
    for layout in &mut d.layouts {
        translate_store(&mut layout.entities, &canonical_map, force_by_layer, &mut stats);
    }
    if translate_blocks {
        let block_names: Vec<String> = d.blocks.values().filter(|b| b.xref_path.is_none()).map(|b| b.name.clone()).collect();
        for key in block_names {
            if let Some(blk) = d.blocks.get_mut(&key)
                && store_needs_update(&blk.entities, &canonical_map, force_by_layer)
            {
                let mut inner = TranslateStats::default();
                translate_store(&mut Arc::make_mut(blk).entities, &canonical_map, force_by_layer, &mut inner);
                stats.objects_moved += inner.objects_moved;
                stats.by_layer_reset += inner.by_layer_reset;
                if inner.objects_moved > 0 || inner.by_layer_reset > 0 {
                    stats.blocks_updated += 1;
                }
            }
        }
    }

    for (src_lower, dst_name) in &canonical_map {
        rename_in_viewports(d, src_lower, dst_name);
        if !src_lower.eq_ignore_ascii_case(dst_name) {
            d.rename_proxy_layer(src_lower, dst_name);
        }
    }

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

fn store_needs_update(store: &EntityStore, canonical_map: &BTreeMap<String, String>, force_by_layer: bool) -> bool {
    let target_set: HashSet<String> = canonical_map.values().map(|s| s.to_ascii_lowercase()).collect();
    store.iter().any(|e| {
        let layer_lower = e.common.layer.to_ascii_lowercase();
        canonical_map.contains_key(&layer_lower) || (force_by_layer && target_set.contains(&layer_lower))
    })
}

fn translate_store(store: &mut EntityStore, canonical_map: &BTreeMap<String, String>, force_by_layer: bool, stats: &mut TranslateStats) {
    let target_set: HashSet<String> = canonical_map.values().map(|s| s.to_ascii_lowercase()).collect();
    let handles: Vec<_> = store
        .iter()
        .filter(|e| {
            let l = e.common.layer.to_ascii_lowercase();
            canonical_map.contains_key(&l) || (force_by_layer && target_set.contains(&l))
        })
        .map(|e| e.handle)
        .collect();

    for h in handles {
        store.modify(h, |e| {
            let cur_lower = e.common.layer.to_ascii_lowercase();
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
        });
    }
}

fn purge_translated_sources(d: &mut Drawing, canonical_map: &BTreeMap<String, String>) -> usize {
    let target_set: HashSet<String> = canonical_map.values().map(|s| s.to_ascii_lowercase()).collect();
    let clayer_lower = d.header.str("CLAYER", "0").to_ascii_lowercase();
    let remove_set: HashSet<String> = canonical_map
        .keys()
        .filter(|src| {
            *src != "0" && !src.eq_ignore_ascii_case("Defpoints") && !xref_layer(src) && *src != &clayer_lower && !target_set.contains(src.as_str())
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
        Ok(Some((path_str.to_string(), payload)))
    }
}

fn write_mapping_file(cmd: &str, path_str: &str, bytes: &[u8]) -> Result<()> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (path_str, bytes);
        Err(bad(cmd, "saving mapping files to disk is not available in the web build"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::atomic_write::write_atomic_making_folders(Path::new(path_str), bytes).map_err(|e| bad(cmd, format!("cannot write {path_str}: {e}")))
    }
}
