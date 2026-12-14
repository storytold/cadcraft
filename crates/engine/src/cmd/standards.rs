//! CAD Standards (`STANDARDS`, `CHECKSTANDARDS`) and Layer Translator (`LAYTRANS`).
//!
//! References one or more standard drawings (`.dws`/`.dwt`/`.dwg`/`.dxf`), audits layers,
//! text styles, dimension styles, linetypes, and optional entity `ByLayer` overrides against
//! them, applies undoable standards fixes, and translates/purges layers with reusable mapping
//! presets.

mod audit;
mod laytrans;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use cadcraft_doc::Drawing;
use serde_json::{Value, json};

use super::{CommandSpec, bad, has_doc, str_param};
use crate::{Result, Session};

/// Maximum number of standards files attached to one drawing.
pub(super) const MAX_STANDARDS: usize = 32;
/// Maximum byte size of a single standards drawing file (128 MiB).
pub(super) const MAX_STANDARD_FILE_BYTES: usize = 128 << 20;
/// Maximum number of layer mappings processed in one LAYTRANS invocation.
pub(super) const MAX_MAPPINGS: usize = 10_000;
/// Maximum byte size of a layer mapping preset JSON file (4 MiB).
pub(super) const MAX_MAPPING_FILE_BYTES: usize = 4 << 20;
/// Maximum number of entity handles returned on a single non-standard symbol violation.
pub(super) const MAX_OFFENDER_HANDLES: usize = 500;
/// JSON marker and schema version for saved LAYTRANS mapping presets.
pub(super) const MAPPING_MARKER: &str = "cadcraftLayerMapping";
pub(super) const MAPPING_VERSION: u64 = 1;

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("standards", "Configure Standards...", run_standards)
            .menu(&["Tools", "CAD Standards", "Configure..."])
            .params(
                "{action?: \"list\"|\"add\"|\"remove\"|\"set\"|\"clear\" (default \"list\"), path?: standards file (.dws/.dwt/.dwg/.dxf), paths?: [paths]} → {standards}",
            )
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("checkstandards", "Check Standards...", audit::run_checkstandards)
            .menu(&["Tools", "CAD Standards", "Check..."])
            .params(
                "{standards?: path|[paths] (default: drawing's STANDARDS list), categories?: [\"layers\"|\"textStyles\"|\"dimStyles\"|\"linetypes\"], checkByLayer?: bool (default false), checkNonStandard?: bool (default true), fix?: bool (default false), fixIds?: [ids], ignoreIds?: [ids]} → {standards, violations, ignored, fixed, summary}",
            )
            .enabled(has_doc),
        CommandSpec::new("laytrans", "Layer Translator...", laytrans::run_laytrans)
            .menu(&["Tools", "CAD Standards", "Layer Translator..."])
            .params(
                "{map?: {from: to}, standards?: path|[paths], mapSameNames?: bool, mappingFile?: path, saveMapping?: path, forceByLayer?: bool (default false), translateBlocks?: bool (default true), purge?: bool (default true), overwrite?: bool (default false)} → {translated, objectsMoved, blocksUpdated, layersCreated, layersPurged, byLayerReset, savedMapping?}",
            )
            .enabled(has_doc),
    ]
}

fn path_identity(raw: &str) -> PathBuf {
    let p = Path::new(raw);
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(canon) = std::fs::canonicalize(p) {
        return canon;
    }
    p.to_path_buf()
}

fn run_standards(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "standards";
    let action = str_param(p, "action").map(|v| v.trim().to_ascii_lowercase()).unwrap_or_else(|| "list".into());
    match action.as_str() {
        "list" => {
            let st = s.state()?;
            Ok(json!({ "standards": st.standards }))
        }
        "clear" => {
            let st = s.state_mut()?;
            st.standards.clear();
            Ok(json!({ "standards": st.standards }))
        }
        "add" => {
            let inputs = path_list_param(cmd, p, "path", "paths")?;
            if inputs.is_empty() {
                return Err(bad(cmd, "pass `path` or `paths` to add"));
            }
            let st = s.state()?;
            let next = collect_standards(cmd, st.path.as_deref(), st.standards.clone(), &inputs)?;
            let st = s.state_mut()?;
            st.standards = next;
            Ok(json!({ "standards": st.standards }))
        }
        "set" => {
            let inputs = path_list_param(cmd, p, "path", "paths")?;
            let host = s.state()?.path.clone();
            let next = collect_standards(cmd, host.as_deref(), Vec::new(), &inputs)?;
            let st = s.state_mut()?;
            st.standards = next;
            Ok(json!({ "standards": st.standards }))
        }
        "remove" => {
            let inputs = path_list_param(cmd, p, "path", "paths")?;
            if inputs.is_empty() {
                return Err(bad(cmd, "pass `path` or `paths` to remove"));
            }
            let host = s.state()?.path.clone();
            let mut target_strings = Vec::with_capacity(inputs.len() * 2);
            let mut target_ids = Vec::with_capacity(inputs.len() * 2);
            for raw in &inputs {
                target_strings.push(raw.clone());
                target_ids.push(path_identity(raw));
                if let Ok(path) = resolve_standard_path(cmd, host.as_deref(), raw) {
                    let s = path.to_string_lossy().into_owned();
                    target_ids.push(path_identity(&s));
                    target_strings.push(s);
                }
            }
            let st = s.state_mut()?;
            st.standards.retain(|existing| !target_strings.iter().any(|t| existing == t) && !target_ids.contains(&path_identity(existing)));
            Ok(json!({ "standards": st.standards }))
        }
        other => Err(bad(cmd, format!("unknown action `{other}` (use list, add, remove, set, or clear)"))),
    }
}

fn collect_standards(cmd: &str, host: Option<&str>, mut next: Vec<String>, inputs: &[String]) -> Result<Vec<String>> {
    let mut seen_ids: Vec<PathBuf> = next.iter().map(|s| path_identity(s)).collect();
    for raw in inputs {
        let path = resolve_standard_path(cmd, host, raw)?;
        ensure_readable_standard_file(cmd, &path)?;
        let item = path.to_string_lossy().into_owned();
        let id = path_identity(&item);
        if !seen_ids.contains(&id) {
            if next.len() >= MAX_STANDARDS {
                return Err(bad(cmd, format!("at most {MAX_STANDARDS} standards files may be attached")));
            }
            seen_ids.push(id);
            next.push(item);
        }
    }
    Ok(next)
}

/// Return the deduplicated layer names defined across the given standards drawing paths.
pub fn standard_layer_names(s: &Session, paths: &[String]) -> Result<Vec<String>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let host = s.state()?.path.clone();
    let loaded = load_standard_drawings("laytrans", host.as_deref(), paths)?;
    let tables = audit::merge_standard_tables(&loaded);
    Ok(tables.layers.values().map(|l| l.name.clone()).collect())
}

pub(super) fn path_list_param(cmd: &str, p: &Value, single_key: &str, list_key: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    if single_key == list_key {
        if let Some(v) = p.get(single_key)
            && !v.is_null()
        {
            match v {
                Value::String(s) => {
                    let t = s.trim();
                    if !t.is_empty() {
                        out.push(t.to_string());
                    }
                }
                Value::Array(arr) => push_string_array(cmd, list_key, arr, &mut out)?,
                _ => return Err(bad(cmd, format!("`{single_key}` must be a path or array of paths"))),
            }
        }
        return Ok(out);
    }
    if let Some(v) = p.get(single_key)
        && !v.is_null()
    {
        let s = v.as_str().ok_or_else(|| bad(cmd, format!("`{single_key}` must be a string")))?;
        let t = s.trim();
        if !t.is_empty() {
            out.push(t.to_string());
        }
    }
    if let Some(v) = p.get(list_key)
        && !v.is_null()
    {
        let arr = v.as_array().ok_or_else(|| bad(cmd, format!("`{list_key}` must be an array of paths")))?;
        push_string_array(cmd, list_key, arr, &mut out)?;
    }
    Ok(out)
}

fn push_string_array(cmd: &str, key: &str, arr: &[Value], out: &mut Vec<String>) -> Result<()> {
    if arr.len() > MAX_STANDARDS {
        return Err(bad(cmd, format!("at most {MAX_STANDARDS} paths allowed")));
    }
    for item in arr {
        let s = item.as_str().ok_or_else(|| bad(cmd, format!("each item in `{key}` must be a string")))?;
        let t = s.trim();
        if !t.is_empty() {
            out.push(t.to_string());
        }
    }
    Ok(())
}

pub(super) fn strict_bool(cmd: &str, p: &Value, key: &str, default: bool) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    }
}

pub(super) fn string_array_param(cmd: &str, p: &Value, key: &str, max: usize) -> Result<Vec<String>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(arr)) => {
            if arr.len() > max {
                return Err(bad(cmd, format!("`{key}` exceeds {max} entries")));
            }
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or_else(|| bad(cmd, format!("`{key}` entries must be strings")))?;
                out.push(s.to_string());
            }
            Ok(out)
        }
        Some(_) => Err(bad(cmd, format!("`{key}` must be an array of strings"))),
    }
}

pub(super) struct LoadedStandard {
    pub path: String,
    pub drawing: Drawing,
}

/// Resolve a user-supplied standard/mapping path cleanly via `doc_path` + `file_access::check_read`.
pub(super) fn resolve_standard_path(cmd: &str, host: Option<&str>, raw: &str) -> Result<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(bad(cmd, "path cannot be empty"));
    }
    let host_path = host.map(Path::new);
    let resolved = match crate::doc_path::resolve(trimmed, host_path) {
        Ok(p) => p,
        Err(crate::doc_path::Refused::Invalid) if host_path.is_none() => {
            let p = Path::new(trimmed);
            if p.as_os_str().is_empty() {
                return Err(bad(cmd, format!("{trimmed}: invalid path")));
            }
            std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
        }
        Err(refused) => return Err(bad(cmd, format!("{trimmed}: {refused}"))),
    };
    crate::file_access::check_read(&resolved).map_err(|e| bad(cmd, e))?;
    Ok(resolved)
}

fn ensure_readable_standard_file(cmd: &str, path: &Path) -> Result<()> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        Err(bad(cmd, "reading standards files from disk is not available in the web build"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if !path.is_file() {
            return Err(bad(cmd, format!("{}: standards file not found", path.display())));
        }
        Ok(())
    }
}

pub(super) fn load_standard_drawings(cmd: &str, host: Option<&str>, raw_paths: &[String]) -> Result<Vec<LoadedStandard>> {
    if raw_paths.len() > MAX_STANDARDS {
        return Err(bad(cmd, format!("at most {MAX_STANDARDS} standards files allowed")));
    }
    let hooks = super::file::io().ok_or_else(|| bad(cmd, "file formats are not available in this build"))?;
    let mut loaded = Vec::with_capacity(raw_paths.len());
    for raw in raw_paths {
        let path = resolve_standard_path(cmd, host, raw)?;
        let bytes = read_capped_bytes(cmd, &path, MAX_STANDARD_FILE_BYTES)?;
        let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("standard.dws");
        let drawing = (hooks.read)(&bytes, fname).map_err(|e| bad(cmd, format!("{}: {e}", path.display())))?;
        loaded.push(LoadedStandard { path: path.to_string_lossy().into_owned(), drawing });
    }
    Ok(loaded)
}

pub(super) fn read_capped_bytes(cmd: &str, path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::capped_read::read_capped(path, max_bytes).map_err(|e| bad(cmd, format!("{}: {e}", path.display())))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (path, max_bytes);
        Err(bad(cmd, "reading files from disk is not available in the web build"))
    }
}
