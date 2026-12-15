//! Data model, schema validation, and bounded limits for `.cset` Sheet Sets.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::super::bad;
use crate::Result;

/// JSON schema marker required on every `.cset` sheet set file.
pub const CSET_MARKER: &str = "cadcraftSheetSet";
/// Supported `.cset` schema version.
pub const CSET_VERSION: u64 = 1;

/// Maximum subsets stored in one sheet set.
pub const MAX_SUBSETS: usize = 256;
/// Maximum sheets stored in one sheet set.
pub const MAX_SHEETS: usize = 1_000;
/// Maximum custom properties on a sheet set or individual sheet.
pub const MAX_CUSTOM_PROPS: usize = 256;
/// Maximum `.cset` file size read from disk (16 MiB).
pub const MAX_CSET_FILE_BYTES: usize = 16 << 20;
/// Maximum byte length of metadata/property text fields.
pub const MAX_TEXT_LEN: usize = 512;
/// Maximum byte length of drawing/root folder paths stored in a `.cset`.
pub const MAX_PATH_LEN: usize = 4096;

/// Hierarchical grouping node inside a [`SheetSet`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subset {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

/// One sheet entry pointing to a drawing file and optional paper-space layout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sheet {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subset_id: Option<String>,
    #[serde(default)]
    pub number: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub drawing_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    #[serde(default)]
    pub revision: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, String>,
}

/// Serialized `.cset` project document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetSet {
    #[serde(rename = "cadcraftSheetSet")]
    pub version: u64,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_setup_override: Option<String>,
    #[serde(default)]
    pub subsets: Vec<Subset>,
    #[serde(default)]
    pub sheets: Vec<Sheet>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, String>,
}

impl Default for SheetSet {
    fn default() -> Self {
        Self {
            version: CSET_VERSION,
            name: "New Sheet Set".into(),
            description: String::new(),
            root_folder: None,
            page_setup_override: None,
            subsets: Vec::new(),
            sheets: Vec::new(),
            properties: BTreeMap::new(),
        }
    }
}

/// Session-held sheet set state with disk path and dirty tracking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetSetState {
    pub file_path: Option<String>,
    pub dirty: bool,
    pub revision: u64,
    pub data: SheetSet,
}

impl SheetSetState {
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
    }
}

impl SheetSet {
    /// Parse and validate a `.cset` JSON payload strictly.
    pub fn from_bytes(cmd: &str, bytes: &[u8]) -> Result<Self> {
        let text = std::str::from_utf8(bytes).map_err(|_| bad(cmd, "sheet set file is not valid UTF-8"))?;
        let val: Value = serde_json::from_str(text).map_err(|e| bad(cmd, format!("invalid .cset JSON: {e}")))?;
        match val.get(CSET_MARKER).and_then(Value::as_u64) {
            Some(v) if v == CSET_VERSION => {}
            Some(v) => return Err(bad(cmd, format!("unsupported sheet set version {v}"))),
            None => return Err(bad(cmd, format!("not a CADCraft sheet set file (missing `{CSET_MARKER}`)"))),
        }
        let parsed: Self = serde_json::from_value(val).map_err(|e| bad(cmd, format!("invalid sheet set structure: {e}")))?;
        parsed.validate(cmd)?;
        Ok(parsed)
    }

    pub fn validate(&self, cmd: &str) -> Result<()> {
        if self.name.trim().is_empty() || self.name.len() > MAX_TEXT_LEN {
            return Err(bad(cmd, "sheet set `name` must be non-empty and bounded"));
        }
        if self.description.len() > MAX_TEXT_LEN {
            return Err(bad(cmd, format!("sheet set `description` exceeds {MAX_TEXT_LEN} bytes")));
        }
        if self.page_setup_override.as_ref().is_some_and(|ps| ps.len() > MAX_TEXT_LEN) {
            return Err(bad(cmd, format!("sheet set `pageSetupOverride` exceeds {MAX_TEXT_LEN} bytes")));
        }
        if self.subsets.len() > MAX_SUBSETS {
            return Err(bad(cmd, format!("at most {MAX_SUBSETS} subsets allowed")));
        }
        if self.sheets.len() > MAX_SHEETS {
            return Err(bad(cmd, format!("at most {MAX_SHEETS} sheets allowed")));
        }
        if self.properties.len() > MAX_CUSTOM_PROPS {
            return Err(bad(cmd, format!("at most {MAX_CUSTOM_PROPS} custom properties allowed")));
        }
        if self.root_folder.as_ref().is_some_and(|rf| rf.len() > MAX_PATH_LEN) {
            return Err(bad(cmd, "sheet set `rootFolder` exceeds maximum path length"));
        }
        validate_props(cmd, "sheet set", &self.properties)?;
        let mut parent_by_id = std::collections::HashMap::with_capacity(self.subsets.len());
        for sub in &self.subsets {
            if !valid_id(&sub.id) || sub.name.trim().is_empty() || sub.name.len() > MAX_TEXT_LEN {
                return Err(bad(cmd, format!("invalid subset id or name `{}`", sub.id)));
            }
            if parent_by_id.insert(sub.id.as_str(), sub.parent_id.as_deref()).is_some() {
                return Err(bad(cmd, format!("duplicate subset id `{}`", sub.id)));
            }
        }
        for sub in &self.subsets {
            let mut cursor = sub.parent_id.as_deref();
            let mut seen = HashSet::new();
            seen.insert(sub.id.as_str());
            while let Some(pid) = cursor {
                let Some(next) = parent_by_id.get(pid) else {
                    return Err(bad(cmd, format!("subset `{}` references missing parent `{pid}`", sub.id)));
                };
                if !seen.insert(pid) {
                    return Err(bad(cmd, format!("subset hierarchy contains a cycle involving `{}`", sub.id)));
                }
                cursor = *next;
            }
        }
        let mut sheet_ids = HashSet::new();
        for sh in &self.sheets {
            if !valid_id(&sh.id) || !sheet_ids.insert(sh.id.clone()) {
                return Err(bad(cmd, format!("invalid or duplicate sheet id `{}`", sh.id)));
            }
            if sh.drawing_path.trim().is_empty() {
                return Err(bad(cmd, format!("sheet `{}` has an empty `drawingPath`", sh.id)));
            }
            if sh.drawing_path.len() > MAX_PATH_LEN {
                return Err(bad(cmd, format!("sheet `{}` `drawingPath` exceeds maximum length", sh.id)));
            }
            if sh.title.len() > MAX_TEXT_LEN
                || sh.number.len() > MAX_TEXT_LEN
                || sh.description.len() > MAX_TEXT_LEN
                || sh.revision.len() > MAX_TEXT_LEN
                || sh.layout.as_ref().is_some_and(|l| l.len() > MAX_TEXT_LEN)
            {
                return Err(bad(cmd, format!("sheet `{}` metadata text exceeds {MAX_TEXT_LEN} bytes", sh.id)));
            }
            if let Some(sid) = &sh.subset_id
                && !parent_by_id.contains_key(sid.as_str())
            {
                return Err(bad(cmd, format!("sheet `{}` references unknown subset `{sid}`", sh.id)));
            }
            if sh.properties.len() > MAX_CUSTOM_PROPS {
                return Err(bad(cmd, format!("sheet `{}` exceeds {MAX_CUSTOM_PROPS} custom properties", sh.id)));
            }
            validate_props(cmd, &format!("sheet `{}`", sh.id), &sh.properties)?;
        }
        Ok(())
    }

    pub fn next_subset_id(&self) -> String {
        next_unique_id("sub", self.subsets.iter().map(|s| s.id.as_str()))
    }

    pub fn next_sheet_id(&self) -> String {
        next_unique_id("sh", self.sheets.iter().map(|s| s.id.as_str()))
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id == id.trim() && id.len() <= MAX_TEXT_LEN
}

fn validate_props(cmd: &str, scope: &str, props: &BTreeMap<String, String>) -> Result<()> {
    for (k, v) in props {
        if k.trim().is_empty() || k.len() > MAX_TEXT_LEN || v.len() > MAX_TEXT_LEN {
            return Err(bad(cmd, format!("{scope} custom property `{k}` must be non-empty and at most {MAX_TEXT_LEN} bytes")));
        }
    }
    Ok(())
}

fn next_unique_id<'a>(prefix: &str, existing: impl Iterator<Item = &'a str>) -> String {
    let used: HashSet<&str> = existing.collect();
    let mut n = 1usize;
    loop {
        let candidate = format!("{prefix}-{n}");
        if !used.contains(candidate.as_str()) {
            return candidate;
        }
        n += 1;
    }
}
