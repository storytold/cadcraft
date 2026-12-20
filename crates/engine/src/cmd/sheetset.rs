//! Sheet Set Manager (`SHEETSET` / `SSM`): versioned `.cset` project organization across
//! multiple drawings, custom properties, batch PDF publishing, attribute synchronization, and
//! multi-drawing eTransmit packaging.

pub mod model;
mod ops;

pub use model::{Sheet, SheetSet, SheetSetState, Subset};

use serde_json::{Value, json};

use super::{CommandSpec, always, bad, str_param};
use crate::{EngineError, Result, Session};

/// Build the `SHEETSET` command specification.
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("sheetset", "Sheet Set Manager...", run_sheetset)
            .menu(&["File", "Sheet Set Manager..."])
            .alias(&["ssm"])
            .enabled(always)
            .params(
                "{action?: \"info\"|\"new\"|\"open\"|\"save\"|\"close\"|\"updateMeta\"|\"addSubset\"|\"removeSubset\"|\"addSheet\"|\"updateSheet\"|\"removeSheet\"|\"reorderSheets\"|\"renumber\"|\"setProperty\"|\"syncAttributes\"|\"publish\"|\"etransmit\" (default \"info\"), ...} → {open, path?, dirty, sheetSet?}",
            )
            .noundo(),
    ]
}

fn run_sheetset(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheetset";
    let action = str_param(p, "action").map(str::trim).filter(|a| !a.is_empty()).unwrap_or("info");
    match action.to_ascii_lowercase().as_str() {
        "info" => Ok(ops::info_json(s)),
        "new" => ops::run_new(s, cmd, p),
        "open" => ops::run_open(s, cmd, p),
        "save" => ops::run_save(s, cmd, p),
        "close" => {
            s.sheet_set = None;
            Ok(json!({ "closed": true, "open": false }))
        }
        "updatemeta" => ops::run_update_meta(s, cmd, p),
        "addsubset" => ops::run_add_subset(s, cmd, p),
        "removesubset" => ops::run_remove_subset(s, cmd, p),
        "addsheet" => ops::run_add_sheet(s, cmd, p),
        "updatesheet" => ops::run_update_sheet(s, cmd, p),
        "removesheet" => ops::run_remove_sheet(s, cmd, p),
        "reordersheets" => ops::run_reorder_sheets(s, cmd, p),
        "renumber" => ops::run_renumber(s, cmd, p),
        "setproperty" => ops::run_set_property(s, cmd, p),
        "syncattributes" => ops::run_sync_attributes(s, cmd, p),
        "publish" => ops::run_publish_sheetset(s, cmd, p),
        "etransmit" => ops::run_etransmit_sheetset(s, cmd, p),
        other => Err(bad(cmd, format!("unknown action `{other}`"))),
    }
}

pub(super) fn req_str(cmd: &str, p: &Value, key: &str) -> Result<String> {
    req_bounded_str(cmd, p, key, model::MAX_TEXT_LEN)
}

pub(super) fn opt_str(cmd: &str, p: &Value, key: &str) -> Result<Option<String>> {
    opt_bounded_str(cmd, p, key, model::MAX_TEXT_LEN)
}

pub(super) fn req_path_str(cmd: &str, p: &Value, key: &str) -> Result<String> {
    req_bounded_str(cmd, p, key, model::MAX_PATH_LEN)
}

pub(super) fn opt_path_str(cmd: &str, p: &Value, key: &str) -> Result<Option<String>> {
    opt_bounded_str(cmd, p, key, model::MAX_PATH_LEN)
}

fn req_bounded_str(cmd: &str, p: &Value, key: &str, max_len: usize) -> Result<String> {
    match p.get(key) {
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Err(bad(cmd, format!("`{key}` cannot be empty")));
            }
            if trimmed.len() > max_len {
                return Err(bad(cmd, format!("`{key}` exceeds {max_len} bytes")));
            }
            Ok(trimmed.to_string())
        }
        _ => Err(bad(cmd, format!("pass non-empty string `{key}`"))),
    }
}

fn opt_bounded_str(cmd: &str, p: &Value, key: &str, max_len: usize) -> Result<Option<String>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.len() > max_len {
                return Err(bad(cmd, format!("`{key}` exceeds {max_len} bytes")));
            }
            Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
        }
        Some(_) => Err(bad(cmd, format!("`{key}` must be a string"))),
    }
}

pub(super) fn strict_bool(cmd: &str, p: &Value, key: &str, default: bool) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    }
}

pub(super) fn map_engine_err(cmd: &str, err: EngineError) -> EngineError {
    match err {
        EngineError::BadParams { msg, .. } | EngineError::Other(msg) => bad(cmd, msg),
        other => other,
    }
}
