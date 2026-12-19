//! Report rendering and deterministic ZIP/folder output for ETRANSMIT.

use std::fmt::Write as _;
use std::path::Path;

use craft_zip::{Compression, Writer};
use serde_json::{Value, json};

use super::super::bad;
use super::{DepEntry, DepStatus, PackageFormat, PackagedFile, TransmittalOptions, TransmittalPlan};
use crate::Result;

/// Format the deterministic plain-text transmittal report (`transmittal-report.txt`).
pub(in crate::cmd) fn render_report(plan: &TransmittalPlan, opts: &TransmittalOptions) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "CADCraft eTransmit Report");
    let _ = writeln!(out, "=======================");
    let _ = writeln!(out, "CADCraft: {}", crate::build_version());
    let _ = writeln!(out, "Root drawing: {}", plan.drawing_name);
    let _ = writeln!(
        out,
        "Options: format={}, pathMode={}, bindXrefs={}, purge={}, fonts={}, plotStyles={}, dataLinks={}",
        opts.format.as_str(),
        opts.path_mode.as_str(),
        opts.bind_xrefs.as_str(),
        opts.purge,
        opts.include_fonts,
        opts.include_plot_styles,
        opts.include_data_links
    );
    if let Some(notes) = &opts.notes {
        let _ = writeln!(out, "\nNotes:\n{notes}");
    }
    let _ = writeln!(
        out,
        "\nSummary: {} total ({} packaged, {} missing, {} refused, {} bytes)",
        plan.summary.total, plan.summary.found, plan.summary.missing, plan.summary.refused, plan.summary.total_bytes
    );

    let mut sorted: Vec<&DepEntry> = plan.files.iter().collect();
    sorted.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.stored_path.cmp(&b.stored_path)));

    let _ = writeln!(out, "\nFiles:");
    for entry in &sorted {
        write_dep_line(&mut out, entry);
    }

    if !plan.notes.is_empty() {
        let _ = writeln!(out, "\nWarnings:");
        for w in &plan.notes {
            let _ = writeln!(out, "- {w}");
        }
    }
    out
}

fn write_dep_line(out: &mut String, entry: &DepEntry) {
    let status = match entry.status {
        DepStatus::Found => "PACKAGED",
        DepStatus::Missing => "MISSING",
        DepStatus::Refused => "REFUSED",
    };
    let dest = entry.archive_path.as_deref().unwrap_or("-");
    let size = entry.bytes.map(|b| format!("{b} B")).unwrap_or_else(|| "-".into());
    let _ = write!(out, "- [{status}] ({}) `{}` -> `{dest}` ({size})", entry.kind.label(), entry.stored_path);
    if let Some(detail) = &entry.detail {
        let _ = write!(out, " — {detail}");
    }
    out.push('\n');
}

/// Build a deterministic ZIP archive containing `entries`.
pub(in crate::cmd) fn build_zip(cmd: &str, entries: &[PackagedFile]) -> Result<Vec<u8>> {
    let mut sorted: Vec<&PackagedFile> = entries.iter().collect();
    sorted.sort_by(|a, b| a.archive_path.cmp(&b.archive_path));

    let mut writer = Writer::new();
    for entry in sorted {
        if craft_zip::has_traversal_component(&entry.archive_path) {
            return Err(bad(cmd, format!("refusing unsafe archive path `{}`", entry.archive_path)));
        }
        writer
            .add(&entry.archive_path, &entry.bytes, Compression::Deflated)
            .map_err(|e| bad(cmd, format!("failed to add `{}` to archive: {e}", entry.archive_path)))?;
    }
    writer.finish().map_err(|e| bad(cmd, format!("failed to write ZIP archive: {e}")))
}

/// Write or deliver the packaged files according to [`PackageFormat`] and `out_path`.
pub(in crate::cmd) fn deliver_package(
    cmd: &str,
    plan: &TransmittalPlan,
    opts: &TransmittalOptions,
    out_path: Option<&str>,
    report: String,
) -> Result<Value> {
    match opts.format {
        PackageFormat::Zip => deliver_zip(cmd, plan, opts, out_path, report),
        PackageFormat::Folder => write_folder(cmd, plan, opts, out_path, report),
    }
}

fn deliver_zip(cmd: &str, plan: &TransmittalPlan, opts: &TransmittalOptions, out_path: Option<&str>, report: String) -> Result<Value> {
    let zip_bytes = build_zip(cmd, &plan.entries)?;
    if let Some(path_str) = out_path {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = opts;
            deliver_web_zip(cmd, path_str, &zip_bytes)?;
            return Ok(json!({
                "path": path_str,
                "format": "zip",
                "files": plan.files,
                "summary": plan.summary,
                "report": report,
                "bytes": zip_bytes.len(),
                "data": super::super::file::base64_encode(&zip_bytes),
            }));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let target = Path::new(path_str);
            crate::file_access::check_write(target).map_err(|e| bad(cmd, e))?;
            write_package_file(cmd, target, &zip_bytes, opts.overwrite)?;
            return Ok(json!({
                "path": path_str,
                "format": "zip",
                "files": plan.files,
                "summary": plan.summary,
                "report": report,
                "bytes": zip_bytes.len(),
            }));
        }
    }

    if let Some(deliver) = super::super::file::deliver() {
        let name = default_zip_name(&plan.drawing_name);
        deliver(&name, "application/zip", &zip_bytes).map_err(|e| bad(cmd, e))?;
    }
    Ok(json!({
        "format": "zip",
        "files": plan.files,
        "summary": plan.summary,
        "report": report,
        "bytes": zip_bytes.len(),
        "data": super::super::file::base64_encode(&zip_bytes),
    }))
}

#[cfg(target_arch = "wasm32")]
fn deliver_web_zip(cmd: &str, name: &str, bytes: &[u8]) -> Result<()> {
    if let Some(deliver) = super::super::file::deliver() {
        deliver(name, "application/zip", bytes).map_err(|e| bad(cmd, e))?;
    }
    Ok(())
}

fn write_folder(cmd: &str, plan: &TransmittalPlan, opts: &TransmittalOptions, out_path: Option<&str>, report: String) -> Result<Value> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (plan, opts, out_path, report);
        Err(bad(cmd, "folder packages are not available in the web build; use format: \"zip\""))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path_str = out_path.ok_or_else(|| bad(cmd, "pass `path` for folder packages"))?;
        let root = Path::new(path_str);
        if root.exists() && !root.is_dir() {
            return Err(bad(cmd, format!("{path_str} exists and is not a folder")));
        }

        let mut sorted: Vec<&PackagedFile> = plan.entries.iter().collect();
        sorted.sort_by(|a, b| a.archive_path.cmp(&b.archive_path));

        for entry in &sorted {
            if craft_zip::has_traversal_component(&entry.archive_path) {
                return Err(bad(cmd, format!("refusing unsafe archive path `{}`", entry.archive_path)));
            }
            let target = root.join(&entry.archive_path);
            crate::file_access::check_write(&target).map_err(|e| bad(cmd, e))?;
            if target.exists() && !opts.overwrite {
                return Err(bad(cmd, format!("{} already exists (pass overwrite: true to replace it)", target.display())));
            }
        }

        for entry in sorted {
            let target = root.join(&entry.archive_path);
            write_package_file(cmd, &target, &entry.bytes, opts.overwrite)?;
        }

        Ok(json!({
            "path": path_str,
            "format": "folder",
            "files": plan.files,
            "summary": plan.summary,
            "report": report,
        }))
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_package_file(cmd: &str, target: &Path, bytes: &[u8], overwrite: bool) -> Result<()> {
    let res = if overwrite {
        crate::atomic_write::write_atomic_making_folders(target, bytes)
    } else {
        crate::atomic_write::write_new_making_folders(target, bytes)
    };
    res.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            bad(cmd, format!("{} already exists (pass overwrite: true to replace it)", target.display()))
        } else {
            bad(cmd, format!("cannot write {}: {e}", target.display()))
        }
    })
}

fn default_zip_name(drawing_name: &str) -> String {
    let stem = Path::new(drawing_name).file_stem().and_then(|s| s.to_str()).unwrap_or("transmittal");
    format!("{stem}-etransmit.zip")
}
