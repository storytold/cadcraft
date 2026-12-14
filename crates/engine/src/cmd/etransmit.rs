//! Package a drawing and its external dependencies into a self-contained transmittal (ETRANSMIT).
//!
//! Collects external references (including nested attachments), raster images, SHX shape/big
//! fonts, custom plot style tables, and CSV table data links, rewrites dependency paths on a
//! cloned drawing (never mutating the open drawing), generates a deterministic manifest report, and
//! writes either a ZIP archive (or base64 ZIP bytes) or an unpacked folder.

pub(in crate::cmd) mod collect;
pub(in crate::cmd) mod package;
#[cfg(test)]
mod tests;

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::file::SaveAs;
use super::{CommandSpec, bad, has_doc};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

/// Maximum packaged files allowed in a single transmittal (drawing, dependencies, and report).
pub(in crate::cmd) const MAX_PACKAGE_FILES: usize = 500;
/// Maximum uncompressed size of any single file packaged into a transmittal (128 MiB).
pub(super) const MAX_ENTRY_BYTES: usize = 128 << 20;
/// Maximum uncompressed size across all files in a transmittal (512 MiB).
pub(in crate::cmd) const MAX_TOTAL_BYTES: usize = 512 << 20;
/// Maximum byte length of caller-supplied transmittal notes (16 KiB).
pub(super) const MAX_NOTES_BYTES: usize = 16 << 10;
/// Fixed filename of the plain-text transmittal report at the package root.
pub(in crate::cmd) const REPORT_NAME: &str = "transmittal-report.txt";

/// How referenced dependency paths are arranged inside the package and written into drawings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PathMode {
    /// Group dependencies into standard subfolders (`Xrefs/`, `Images/`, `Fonts/`, `PlotStyles/`,
    /// `DataLinks/`) with the root drawing at the package root.
    #[default]
    Organized,
    /// Place all files directly in the package root.
    Flat,
    /// Keep relative paths inside the drawing folder when safe; place external files in organized
    /// subfolders without path traversal.
    Keep,
}

impl PathMode {
    fn parse(cmd: &str, p: &Value) -> Result<Self> {
        match p.get("pathMode") {
            None | Some(Value::Null) => Ok(Self::Organized),
            Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "organized" => Ok(Self::Organized),
                "flat" => Ok(Self::Flat),
                "keep" => Ok(Self::Keep),
                other => Err(bad(cmd, format!("unknown pathMode `{other}` (use organized, flat, or keep)"))),
            },
            Some(_) => Err(bad(cmd, "`pathMode` must be \"organized\", \"flat\", or \"keep\"")),
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Organized => "organized",
            Self::Flat => "flat",
            Self::Keep => "keep",
        }
    }
}

/// Whether loaded external references are bound into the root drawing instead of packaged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BindMode {
    #[default]
    None,
    Bind,
    Insert,
}

impl BindMode {
    fn parse(cmd: &str, p: &Value) -> Result<Self> {
        match p.get("bindXrefs") {
            None | Some(Value::Null) => Ok(Self::None),
            Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "none" => Ok(Self::None),
                "bind" => Ok(Self::Bind),
                "insert" => Ok(Self::Insert),
                other => Err(bad(cmd, format!("unknown bindXrefs `{other}` (use none, bind, or insert)"))),
            },
            Some(_) => Err(bad(cmd, "`bindXrefs` must be \"none\", \"bind\", or \"insert\"")),
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Bind => "bind",
            Self::Insert => "insert",
        }
    }
}

/// Output container format produced by `etransmit`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PackageFormat {
    #[default]
    Zip,
    Folder,
}

impl PackageFormat {
    fn parse(cmd: &str, p: &Value) -> Result<Self> {
        match p.get("format") {
            None | Some(Value::Null) => Ok(Self::Zip),
            Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "zip" => Ok(Self::Zip),
                "folder" => Ok(Self::Folder),
                other => Err(bad(cmd, format!("unknown format `{other}` (use zip or folder)"))),
            },
            Some(_) => Err(bad(cmd, "`format` must be \"zip\" or \"folder\"")),
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Folder => "folder",
        }
    }
}

/// Normalized parameters for `etransmit` and `etransmit.inspect`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::cmd) struct TransmittalOptions {
    pub format: PackageFormat,
    pub path_mode: PathMode,
    pub bind_xrefs: BindMode,
    pub purge: bool,
    pub include_fonts: bool,
    pub include_plot_styles: bool,
    pub include_data_links: bool,
    pub save_as: SaveAs,
    pub overwrite: bool,
    pub notes: Option<String>,
}

/// Classification of an entry in the transmittal manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DepKind {
    Drawing,
    Xref,
    Image,
    Font,
    PlotStyle,
    DataLink,
}

impl DepKind {
    pub(super) fn subfolder(self) -> &'static str {
        match self {
            Self::Drawing => "",
            Self::Xref => "Xrefs",
            Self::Image => "Images",
            Self::Font => "Fonts",
            Self::PlotStyle => "PlotStyles",
            Self::DataLink => "DataLinks",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Drawing => "drawing",
            Self::Xref => "xref",
            Self::Image => "image",
            Self::Font => "font",
            Self::PlotStyle => "plotStyle",
            Self::DataLink => "dataLink",
        }
    }
}

/// Resolution status of a discovered dependency.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DepStatus {
    Found,
    Missing,
    Refused,
}

/// One discovered file or external dependency in a transmittal manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepEntry {
    pub kind: DepKind,
    pub stored_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archive_path: Option<String>,
    pub status: DepStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Aggregate file counts and byte total for a transmittal plan.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanSummary {
    pub total: usize,
    pub found: usize,
    pub missing: usize,
    pub refused: usize,
    pub total_bytes: usize,
}

/// In-memory transmittal plan returned by `collect::plan`.
pub(in crate::cmd) struct TransmittalPlan {
    pub drawing_name: String,
    pub files: Vec<DepEntry>,
    pub summary: PlanSummary,
    pub notes: Vec<String>,
    pub entries: Vec<PackagedFile>,
}

/// One file payload ready to be written into the ZIP or folder output.
#[derive(Clone, Debug)]
pub(in crate::cmd) struct PackagedFile {
    pub archive_path: String,
    pub bytes: Vec<u8>,
}

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("etransmit", "eTransmit...", run_etransmit)
            .menu(&["File", "eTransmit..."])
            .params(
                "{path?: output .zip or folder path (omit for base64 ZIP / browser download), format?: \"zip\"|\"folder\" (default \"zip\"), pathMode?: \"organized\"|\"flat\"|\"keep\" (default \"organized\"), bindXrefs?: \"none\"|\"bind\"|\"insert\" (default \"none\"), purge?: bool, includeFonts?: bool (default true), includePlotStyles?: bool (default true), includeDataLinks?: bool (default true), version?: 2000|2004|2007|2010|2013|2018, binary?: bool, portableFonts?: bool, overwrite?: bool, notes?: string} → {path?, format, files, summary, report, data?}",
            )
            .enabled(has_doc)
            .interactive(|_| Ok(Box::new(ETransmitM)))
            .noundo(),
        CommandSpec::new("etransmit.inspect", "Inspect Transmittal", run_inspect)
            .params(
                "{pathMode?: \"organized\"|\"flat\"|\"keep\", bindXrefs?: \"none\"|\"bind\"|\"insert\", purge?: bool, includeFonts?: bool, includePlotStyles?: bool, includeDataLinks?: bool, version?: 2000|2004|2007|2010|2013|2018, binary?: bool, portableFonts?: bool, notes?: string} → {drawing, files, summary, report}",
            )
            .enabled(has_doc)
            .noundo(),
    ]
}

fn strict_bool(cmd: &str, p: &Value, key: &str, default: bool) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    }
}

pub(in crate::cmd) fn parse_options(cmd: &str, p: &Value) -> Result<TransmittalOptions> {
    let format = PackageFormat::parse(cmd, p)?;
    let path_mode = PathMode::parse(cmd, p)?;
    let bind_xrefs = BindMode::parse(cmd, p)?;
    let purge = strict_bool(cmd, p, "purge", false)?;
    let include_fonts = strict_bool(cmd, p, "includeFonts", true)?;
    let include_plot_styles = strict_bool(cmd, p, "includePlotStyles", true)?;
    let include_data_links = strict_bool(cmd, p, "includeDataLinks", true)?;
    let overwrite = strict_bool(cmd, p, "overwrite", false)?;
    let save_as = super::file::save_options(cmd, p)?;
    let notes = match p.get("notes") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            if s.len() > MAX_NOTES_BYTES {
                return Err(bad(cmd, format!("`notes` exceeds {MAX_NOTES_BYTES} bytes")));
            }
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Some(_) => return Err(bad(cmd, "`notes` must be a string")),
    };
    Ok(TransmittalOptions { format, path_mode, bind_xrefs, purge, include_fonts, include_plot_styles, include_data_links, save_as, overwrite, notes })
}

fn run_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "etransmit.inspect";
    let opts = parse_options(cmd, p)?;
    let plan = collect::plan(s, cmd, &opts, false)?;
    let report = package::render_report(&plan, &opts);
    Ok(json!({
        "drawing": plan.drawing_name,
        "files": plan.files,
        "summary": plan.summary,
        "report": report,
    }))
}

pub(in crate::cmd) fn parse_out_path(cmd: &str, p: &Value) -> Result<Option<String>> {
    match p.get("path") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(v)) => {
            let trimmed = v.trim();
            if trimmed.is_empty() {
                return Err(bad(cmd, "`path` must be a non-empty string"));
            }
            Ok(Some(trimmed.to_string()))
        }
        Some(_) => Err(bad(cmd, "`path` must be a non-empty string")),
    }
}

fn run_etransmit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "etransmit";
    let opts = parse_options(cmd, p)?;
    let out_path = parse_out_path(cmd, p)?;
    if opts.format == PackageFormat::Folder && out_path.is_none() {
        return Err(bad(cmd, "pass `path` for folder packages"));
    }
    let mut plan = collect::plan(s, cmd, &opts, true)?;
    let report = package::render_report(&plan, &opts);
    plan.add_report(cmd, &report)?;
    package::deliver_package(cmd, &plan, &opts, out_path.as_deref(), report)
}

/// Interactive prompt wrapper for `ETRANSMIT`.
struct ETransmitM;

impl Interactive for ETransmitM {
    fn name(&self) -> &'static str {
        "ETRANSMIT"
    }

    fn prompt(&self, _: &Session) -> Prompt {
        Prompt::new("Transmittal archive path (.zip or folder)", Accept::TEXT)
    }

    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if matches!(i, Input::Cancel | Input::Enter) {
            return Ok(Step::Cancel);
        }
        let Input::Text(t) = i else { return Ok(Step::Continue) };
        let t = t.trim();
        if t.is_empty() {
            return Ok(Step::Cancel);
        }
        let format = if t.to_ascii_lowercase().ends_with(".zip") { "zip" } else { "folder" };
        match run_etransmit(s, &json!({ "path": t, "format": format })) {
            Ok(val) => {
                let count = val.get("summary").and_then(|s| s.get("found")).and_then(Value::as_u64).unwrap_or(0);
                s.echo(format!("ETRANSMIT wrote {count} file(s) to {t}."));
                Ok(Step::Done)
            }
            Err(EngineError::BadParams { msg, .. }) => {
                s.echo(msg);
                Ok(Step::Done)
            }
            Err(e) => Err(e),
        }
    }
}

/// Compute a POSIX relative path from `from_file` (an archive path like `"Xrefs/arch.dxf"`)
/// to `to_file` (an archive path like `"Images/logo.png"` -> `"../Images/logo.png"`).
pub(super) fn relative_archive_path(from_file: &str, to_file: &str) -> String {
    let from_parts: Vec<&str> = from_file.split('/').filter(|s| !s.is_empty()).collect();
    let to_parts: Vec<&str> = to_file.split('/').filter(|s| !s.is_empty()).collect();
    let from_dir = from_parts.split_last().map_or(&[][..], |(_, d)| d);
    let mut common = 0usize;
    while common < from_dir.len() && common + 1 < to_parts.len() && from_dir[common] == to_parts[common] {
        common += 1;
    }
    let mut out = Vec::with_capacity(from_dir.len() - common + to_parts.len() - common);
    out.resize(from_dir.len() - common, "..");
    out.extend_from_slice(&to_parts[common..]);
    out.join("/")
}

/// Extract a clean UTF-8 filename from either Windows or POSIX path separators.
pub(in crate::cmd) fn stored_file_name(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).unwrap_or("file").to_string()
}

/// Normalize a path string into forward-slash relative segments if it has no traversal,
/// drive prefixes, or leading slashes.
pub(in crate::cmd) fn safe_relative_archive_path(raw: &str) -> Option<String> {
    let normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty() || normalized.starts_with('/') {
        return None;
    }
    if normalized.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let mut parts = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        parts.push(seg);
    }
    let joined = parts.join("/");
    (!joined.is_empty() && !craft_zip::has_traversal_component(&joined)).then_some(joined)
}

/// Normalize a filesystem path for cycle/dedup tracking when `canonicalize` is unavailable.
pub(super) fn normalized_key(path: &Path) -> std::path::PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    path.to_path_buf()
}
