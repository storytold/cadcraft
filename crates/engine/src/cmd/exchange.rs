//! Moving drawings in and out: EXPORT (DXF, DWG, SVG, PNG, JPEG or PDF), IMPORT (the objects of another
//! DXF/DWG file or a PDF page), PREVIEW (a picture of the plot) and PUBLISH (plot several sheets at once).
//! ATTACH, SHARE and 3DORBIT are registered so the tool bar and command line say they are not
//! available yet.
//!
//! Files go through the host's io hooks ([`super::file::io`]) like OPEN and SAVEAS, so the engine
//! stays I/O-agnostic; the JSON forms never open dialogs (the UI asks for files when these
//! commands come from a menu, the tool bar or the command line).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::merge::Renames;

use cadcraft_color::Rgb;
use cadcraft_doc::{Drawing, Entity, EntityKind, Space};
use cadcraft_geom::{Bounds2, Mat3, Vec2};
use cadcraft_render::paper::{self, Sheet};
use cadcraft_render::raster::{RasterOptions, View};
use serde_json::{Value, json};

use super::file::{ImageBackground, ImageOptions, LayeredImageOptions};
use super::file::{base64_decode, base64_encode, io};
use super::{CommandSpec, bad, point_value, str_param};

use crate::{EngineError, Result, Session};

/// Formats EXPORT writes (the io layer picks the writer from the extension).
pub const EXPORT_FORMATS: &[&str] = &["dxf", "dwg", "svg", "png", "jpg", "jpeg", "pdf"];
/// Default and largest plot preview width, in pixels.
const PREVIEW_PX: u64 = 1200;
const MAX_PREVIEW_PX: u64 = 4096;
/// Most sheets one PUBLISH plots.
const MAX_SHEETS: usize = 256;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("import", "Import...", run_import)
            .menu(&["File", "Import..."])
            .alias(&["imp"])
            .params("{path | data: base64, name?: \"x.dwg\"} (DXF or DWG; PDF pages can be imported too), at?: [x,y] (default 0,0), scale?: (default 1) → {imported, handles, layers, styles, blocks, skipped: how many objects kept as read (which cannot be moved or scaled) were left out because `at` or `scale` placed the import elsewhere, zoomed: whether the view moved to the imported objects, which it does only when none of their boxes is in view}"),
        CommandSpec::new("pdfimport", "Import PDF...", run_pdfimport)
            .menu(&["File", "Import PDF..."])
            .alias(&["pdfi"])
            .params("{path | data: base64, name?: \"x.pdf\", page?: 1.. (default 1), password?, at?: [x,y] (default 0,0), scale?: (default 1), text?: true, fills?: true, lineweights?: true} → {imported, handles, layers, pages, page, warnings?, zoomed}: vector paths, fills and supported text become editable objects; raster images and other unsupported content are reported. A scanned PDF has no editable vector content"),
        CommandSpec::new("export", "Export...", run_export)
            .menu(&["File", "Export..."])
            .alias(&["exp"])
            .params("{path? (else returns base64 `data`), format?: dxf|dwg|svg|png|jpg|pdf (default: the path's extension), version?: 2000|2004|2007|2010|2013|2018 (DXF and DWG; default: the drawing's own), binary?: false (DXF only), background?: white|transparent (SVG only; page background only, opaque entities such as WIPEOUT still paint as before; default white), trueSize?: false (SVG only; width and height in mm at the drawing's own size, no margin, only layers that plot, for laser cutters and other CAM; the units come from INSUNITS, and a unitless drawing counts as mm), layerGroups?: false (with trueSize only; the objects of each layer in one group named after it, as Inkscape layers, the layers in the order they are first drawn, so where objects of different layers overlap another one may be on top)} → {format, bytes, version? (DXF and DWG), path? | data, warnings?: what an image draws short of the drawing}")
            .noundo(),
        CommandSpec::new("preview", "Plot Preview", run_preview)
            .menu(&["File", "Plot Preview"])
            .alias(&["pre"])
            .params("{layout?: current|\"Model\", paper?, landscape?, fit?, scale?, center?: bool, offset?: [x,y] mm (a layout's saved window or extents), lineweights?, plotTransparency?, width?: pixels (default 1200)} → {data: base64 PNG, width, height, layout, paper}")
            .noundo(),
        CommandSpec::new("publish", "Batch Publish...", run_publish)
            .menu(&["File", "Batch Publish..."])
            .params("{path?: \"NAME.pdf\", layouts?: [name | \"Model\"] (default: non-empty \"Model\" then paper layouts in tab order), singlePdf?: bool (default false), strict?: bool (default false; true: when an xref is missing from a sheet, fail before anything is written)} → singlePdf false: writes NAME-<sheet>.pdf per sheet or returns base64 `data` in each `sheets` entry ({sheets, message}); singlePdf true: one combined multi-page PDF ({path? | data, pages, bytes} as exportpdf). Both add missingXrefs: [{name, path (null for a nested xref), status: Not Found|Unresolved|Not loaded, sheets: [name]}], also said in `warnings`; an xref unloaded with -XREF is not listed")
            .noundo(),
        CommandSpec::new("pdfbook", "Sheet Books to PDF...", run_pdfbook)
            .menu(&["File", "Sheet Books to PDF..."])
            .alias(&["printpdf", "pdfb"])
            .params("{path?: \"DIR/NAME^NAME2.pdf\" (default: the drawing's file; a `^` splits the name into one book name per row of frames; else returns base64 `data` per book), names?: [book names], frameHeight?: mm (default 297), unit?: mm per drawing unit (default 1), findAll?: bool (any closed rectangle, not only one of the frame height), minSize?: mm (default 50, findAll), maxSize?: mm (default 2000, findAll), aspectTolerance?: 0..1 (default 0.3, findAll; 0 gives a non-paper rectangle the paper `Custom`)} → {books: [{name, pages, bytes, path? | data}], skipped}: closed rectangles of the frame height in model space are sheet frames; each row (same lower edge, bottom to top) is one PDF, its frames left to right one page each on the paper (any standard size — ISO, JIS, ANSI — either orientation) they match; skipped counts frames on no standard paper (the exact search) or closed polylines passed over (findAll)")
            .noundo(),
        CommandSpec::new("multiplot", "Multi-Plot...", run_multiplot)
            .menu(&["File", "Multi-Plot..."])
            .alias(&["mp"])
            .params("{frameHeight?: mm (default 297), unit?: mm per drawing unit (default 1), findAll?: bool, minSize?: mm, maxSize?: mm, aspectTolerance?: 0..1} → (from the menu, toolbar or command line) opens the Multi-Plot dialog; the JSON form runs the dialog's frame search and returns {frames: [{window, paper, landscape}], skipped}")
            .noundo(),
        CommandSpec::new("attach", "Attach", |s, p| match str_param(p, "path").map(extension) {
            Some(e) if super::image::is_image_ext(&e) => super::image::run_imageattach(s, p),
            _ => Err(EngineError::Other("ATTACH is not available yet for this file: only raster images (PNG, JPEG, BMP, TIFF; see IMAGEATTACH) can be attached, PDF/DWF/DGN underlays can't be shown yet".into())),
        })
        .params("{path: image file, …} as IMAGEATTACH; other file types are not available yet"),
        CommandSpec::new("share", "Share", |_, _| {
            Err(EngineError::Other("SHARE is not available yet: there is no online service to share through; EXPORT or PUBLISH the drawing and send the file".into()))
        })
        .params("not available yet")
        .noundo(),
        CommandSpec::new("3dorbit", "Orbit", |_, _| Err(EngineError::Other("3DORBIT is not available yet: CADCraft draws in 2D (plan view) only".into())))
            .alias(&["3do", "orbit"])
            .params("not available yet")
            .noundo(),
    ]
}

fn extension(path: &str) -> String {
    std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Write `bytes` to `path` through a temporary file, so a failed write keeps the old file.
fn write_file(cmd: &str, path: &str, bytes: &[u8]) -> Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Exclusively create a fresh temporary file and rename it into place so a planted
        // `<path>.cadcraft-tmp` symlink cannot redirect the export write (CWE-59).
        crate::file_access::check_write(path).map_err(|e| bad(cmd, e))?;
        crate::atomic_write::write_atomic_making_folders(std::path::Path::new(path), bytes).map_err(|e| bad(cmd, format!("{path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    {
        deliver_file(cmd, path, bytes, super::file::deliver())
    }
}

/// No file system on the web: hand the bytes to the host's delivery hook (a browser download)
/// named after `path`, like SAVE and TABLEEXPORT do. EXPORT and PLOT (PUBLISH, EXPORTPDF) use it.
#[cfg(any(test, target_arch = "wasm32"))]
pub(super) fn deliver_file(cmd: &str, path: &str, bytes: &[u8], hook: Option<super::file::DeliverHook>) -> Result<()> {
    let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string());
    let mime = match extension(&name).as_str() {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    };
    let deliver = hook.ok_or_else(|| bad(cmd, "files can't be written in this build; omit `path` to get the file as base64 `data`"))?;
    deliver(&name, mime, bytes, super::file::Delivery::Export).map_err(|e| bad(cmd, format!("{name}: {e}")))
}

// ---------- EXPORT ----------

fn run_export(s: &mut Session, p: &Value) -> Result<Value> {
    let hooks = io().ok_or_else(|| bad("export", "file formats are not available in this build"))?;
    let path = str_param(p, "path");
    let format = match str_param(p, "format") {
        Some(f) => f.trim().trim_start_matches('.').to_ascii_lowercase(),
        None => path.map(extension).unwrap_or_default(),
    };
    if !EXPORT_FORMATS.contains(&format.as_str()) {
        return Err(bad("export", "`format` must be dxf, dwg, svg, png, jpg or pdf (or give a `path` with one of those extensions)"));
    }
    let file = format!("export.{format}");
    // DXF and DWG take SAVEAS's version and binary options; the drawing keeps its own version and
    // name (an export is not a save).
    let opts = super::file::save_options("export", p)?;
    let drawing_format = matches!(format.as_str(), "dxf" | "dwg");
    if opts.version.is_some() && !drawing_format {
        return Err(bad("export", "`version` applies to DXF and DWG files only"));
    }
    if opts.binary && format != "dxf" {
        return Err(bad("export", "`binary` applies to DXF files only"));
    }
    let asked_background = p.get("background").filter(|v| !v.is_null());
    let background = match asked_background {
        None => ImageBackground::White,
        Some(Value::String(s)) => ImageBackground::parse(s).ok_or_else(|| bad("export", "`background` must be white or transparent"))?,
        Some(_) => return Err(bad("export", "`background` must be white or transparent")),
    };
    if asked_background.is_some() && format != "svg" {
        return Err(bad("export", "`background` applies to SVG files only"));
    }
    let true_size = match p.get("trueSize").filter(|v| !v.is_null()) {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("export", "`trueSize` must be true or false"))?,
    };
    if true_size && format != "svg" {
        return Err(bad("export", "`trueSize` applies to SVG files only"));
    }
    let layer_groups = match p.get("layerGroups").filter(|v| !v.is_null()) {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("export", "`layerGroups` must be true or false"))?,
    };
    if layer_groups && !true_size {
        return Err(bad("export", "`layerGroups` needs `trueSize`"));
    }
    super::file::update_room_labels(s)?;
    let state = s.state()?;
    let mut d = state.shown_drawing();
    // A drawing file records the tab that was shown, as a save does. In the Block Editor an export
    // is of the drawing being edited (the block's objects, in model space), not of the drawing outside
    // it: it opens on Model, whatever `$TILEMODE` the drawing outside it was read with.
    if drawing_format {
        if state.block_editor().is_some() {
            std::sync::Arc::make_mut(&mut d).header.set_i64("TILEMODE", 1);
        } else if let Some(tab) = super::file::on_shown_tab(state) {
            d = std::sync::Arc::new(tab);
        }
        if let Some(name) = state.edited_key() {
            crate::blockedit::copies::for_export(&mut d, name);
        }
    }
    let d: &Drawing = &d;
    let image = LayeredImageOptions {
        image: ImageOptions { background, true_size: if true_size { Some(1.0 / units_per_mm(d)) } else { None } },
        layer_groups,
    };
    let (bytes, mut notes) = if opts.version.is_some() || opts.binary {
        let w =
            super::file::write_as().ok_or_else(|| bad("export", "exporting at a chosen version or as binary DXF is not available in this build"))?;
        (w(d, &file, &opts).map_err(|e| bad("export", e))?, Vec::new())
    } else {
        super::file::write_noted_layered(hooks, d, &file, image).map_err(|e| bad("export", e))?
    };
    if true_size && d.header.i64("INSUNITS", 0) == 0 {
        notes.push("The drawing has no insertion unit, so one drawing unit was written as 1 mm. Set the unit with UNITS for another size.".into());
    }
    let folder = path.and_then(super::file::new_folder);
    let mut r = match path {
        Some(path) => {
            write_file("export", path, &bytes)?;
            json!({ "path": path, "format": format, "bytes": bytes.len(), "message": format!("Exported to {path}") })
        }
        None => json!({ "data": base64_encode(&bytes), "format": format, "bytes": bytes.len() }),
    };
    if let (Some(v), Some(o)) = (opts.version, r.as_object_mut()) {
        o.insert("version".into(), json!(v.year()));
    }
    super::file::report_new_folder(s, &mut r, folder);
    super::file::report_loss(s, &mut r, d, &file, opts.version);
    super::file::report_notes(s, &mut r, notes);
    Ok(r)
}

// ---------- IMPORT ----------

/// A PDF page reader installed by the app that links the PDF library.
pub type PdfImportHook = fn(&[u8], &Value) -> std::result::Result<(Drawing, usize), String>;

static PDF_IMPORT: std::sync::OnceLock<PdfImportHook> = std::sync::OnceLock::new();

/// Install the PDF page reader used by OPEN, IMPORT and PDFIMPORT.
pub fn set_pdf_import(hook: PdfImportHook) {
    let _ = PDF_IMPORT.set(hook);
}

pub(super) fn is_pdf(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-")
}

/// Read a PDF's first page as a metric drawing when this host has installed a PDF reader.
pub(super) fn open_pdf(bytes: &[u8]) -> Option<std::result::Result<Drawing, String>> {
    if !is_pdf(bytes) {
        return None;
    }
    let read = PDF_IMPORT.get()?;
    Some(read(bytes, &json!({ "unit": 25.4 / 72.0 })).and_then(|(drawing, _)| {
        if drawing.model.is_empty() {
            let notes = drawing.read_notes.join("; ");
            let message = if notes.is_empty() {
                "PDF page 1 has no editable vector content; scanned drawings need manual tracing".to_string()
            } else {
                format!("PDF page 1 has no editable vector content; scanned drawings need manual tracing. {notes}")
            };
            Err(message)
        } else {
            Ok(drawing)
        }
    }))
}

/// Read an import source from a path or base64 data.
fn source_file(cmd: &str, p: &Value, default_name: &str) -> Result<(Vec<u8>, String)> {
    if let Some(path) = str_param(p, "path") {
        return Ok((read_file(path)?, path.to_string()));
    }
    let data = str_param(p, "data").ok_or_else(|| bad(cmd, "`path` or `data` (base64) is required"))?;
    Ok((base64_decode(data).ok_or_else(|| bad(cmd, "invalid base64"))?, str_param(p, "name").unwrap_or(default_name).to_string()))
}

/// Parse the optional insertion point and scale shared by import commands.
fn placement(cmd: &str, p: &Value) -> Result<(Vec2, f64)> {
    let at = match p.get("at") {
        Some(v) => point_value(v).ok_or_else(|| bad(cmd, "`at` must be a point [x, y]"))?,
        None => Vec2::ZERO,
    };
    let scale = match p.get("scale") {
        Some(v) => {
            v.as_f64().filter(|k| k.is_finite() && (1e-9..=1e9).contains(&k.abs())).ok_or_else(|| bad(cmd, "`scale` must be a non-zero number"))?
        }
        None => 1.0,
    };
    Ok((at, scale))
}

fn source_name(name: &str) -> String {
    std::path::Path::new(name).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

fn run_import(s: &mut Session, p: &Value) -> Result<Value> {
    let (at, scale) = placement("import", p)?;
    let (bytes, name) = source_file("import", p, "import.dxf")?;
    if is_pdf(&bytes) {
        return import_pdf(s, "import", p, &bytes, &name, at, scale);
    }
    let hooks = io().ok_or_else(|| bad("import", "file formats are not available in this build"))?;
    let mut src = (hooks.read)(&bytes, &name).map_err(|e| bad("import", e))?;
    let notes = super::blocks::roomtag::receive(&mut src).notes();
    let imported = import_drawing(s, &src, at, scale, &source_name(&name))?;
    notes.into_iter().for_each(|n| s.echo(n));
    Ok(imported)
}

/// Convert millimetres to the current drawing's `$INSUNITS`.
pub(crate) fn units_per_mm(d: &Drawing) -> f64 {
    match d.header.i64("INSUNITS", 4) {
        1 => 1.0 / 25.4,
        2 => 1.0 / 304.8,
        3 => 1.0 / 1_609_344.0,
        5 => 0.1,
        6 => 0.001,
        7 => 1e-6,
        8 => 39_370.078_74,
        9 => 39.370_078_74,
        10 => 1.0 / 914.4,
        11 => 1e7,
        12 => 1e6,
        13 => 1e3,
        14 => 0.01,
        15 => 1e-4,
        16 => 1e-5,
        17 => 1e-12,
        18 => 1.0 / 1.495_978_707e14,
        19 => 1.0 / 9.460_730_472_580_8e18,
        20 => std::f64::consts::PI / (648_000.0 * 1.495_978_707e14),
        // US survey units: a survey foot is 1200/3937 m.
        21 => 3937.0 / 1_200_000.0,
        22 => 3937.0 / 100_000.0,
        23 => 3937.0 / 3_600_000.0,
        24 => 3937.0 / 6_336_000_000.0,
        _ => 1.0,
    }
}

fn run_pdfimport(s: &mut Session, p: &Value) -> Result<Value> {
    let (at, scale) = placement("pdfimport", p)?;
    let (bytes, name) = source_file("pdfimport", p, "import.pdf")?;
    if !is_pdf(&bytes) {
        return Err(bad("pdfimport", format!("{} is not a PDF file", source_name(&name))));
    }
    import_pdf(s, "pdfimport", p, &bytes, &name, at, scale)
}

fn import_pdf(s: &mut Session, cmd: &str, p: &Value, bytes: &[u8], name: &str, at: Vec2, scale: f64) -> Result<Value> {
    let read = PDF_IMPORT.get().ok_or_else(|| bad(cmd, "PDF import is not available in this build"))?;
    let unit = 25.4 / 72.0 * units_per_mm(s.doc()?);
    let mut options = serde_json::Map::new();
    options.insert("unit".into(), json!(unit));
    for key in ["page", "password", "text", "fills", "lineweights"] {
        if let Some(value) = p.get(key) {
            options.insert(key.into(), value.clone());
        }
    }
    let (source, pages) = read(bytes, &Value::Object(options)).map_err(|e| bad(cmd, e))?;
    let page = p.get("page").and_then(Value::as_u64).unwrap_or(1);
    if source.model.is_empty() {
        let detail = source.read_notes.join("; ");
        let message = if detail.is_empty() {
            "the selected PDF page has no editable vector content; scanned drawings need manual tracing".to_string()
        } else {
            format!("the selected PDF page has no editable vector content; scanned drawings need manual tracing. {detail}")
        };
        return Err(bad(cmd, message));
    }
    let warnings = source.read_notes.clone();
    let mut result = import_drawing(s, &source, at, scale, &source_name(name))?;
    if let Some(object) = result.as_object_mut() {
        object.insert("pages".into(), json!(pages));
        object.insert("page".into(), json!(page));
        object.insert("warnings".into(), json!(warnings));
        let imported = object.get("imported").and_then(Value::as_u64).unwrap_or(0);
        let mut message = format!("{imported} objects imported from page {page} of {pages} of {}", source_name(name));
        if !source.read_notes.is_empty() {
            message.push_str(". Some PDF content was omitted or approximated. See the command history for details.");
            for note in &source.read_notes {
                s.echo(note.clone());
            }
        }
        object.insert("message".into(), json!(message));
    }
    Ok(result)
}

/// Copy `src`'s model space into the current space (scaled about the origin, then moved to
/// `at`), with the layers, linetypes, styles and blocks it needs (each block with its record's
/// extension dictionary).
fn import_drawing(s: &mut Session, src: &Drawing, at: Vec2, scale: f64, file: &str) -> Result<Value> {
    use super::blocks::roomtag;
    // The copied dynamic blocks no longer know the blocks they came from.
    roomtag::check_copy(src, "import", src.model.iter().map(AsRef::as_ref))?;
    let m = Mat3::scale(scale, scale).then(Mat3::translate(at));
    let moved = at != Vec2::ZERO || scale != 1.0;
    let space = s.space();
    let mut copied = Vec::new();
    let mut d = s.doc()?.clone();
    let own_dim_styles: BTreeSet<String> = d.dim_styles.iter().map(|t| t.name.to_ascii_lowercase()).collect();
    let (layers, styles) = merge_tables(&mut d, src);
    let renames = Renames::new(crate::cmd::merge::block_renames(&d, src, None));
    crate::cmd::merge::rename_style_arrows(&mut d, &own_dim_styles, &renames);
    for (from, to) in &renames.exact {
        let Some(b) = src.blocks.get(from) else { continue };
        let mut nb = (**b).clone();
        nb.name = to.clone();
        crate::cmd::merge::remap_array_refs(&mut nb, &renames);
        nb.entities = Default::default();
        let mut objects = BTreeMap::new();
        for e in b.entities.iter() {
            let c = adopt(&mut d, e, &renames);
            objects.insert(e.handle, c.handle);
            nb.entities.push(c);
        }
        d.blocks.insert(to.clone(), Arc::new(nb));
        copied.push(crate::cmd::merge::CopiedBlock { from: from.clone(), to: to.clone(), objects });
    }
    roomtag::check_reused_definitions(&d, src, "import", src.model.iter().map(AsRef::as_ref), &renames)?;
    roomtag::check_transferred_blocks(&d, "import", renames.exact.values())?;
    let mut handles = Vec::new();
    let mut placed = BTreeMap::new();
    let mut skipped = 0;
    for e in src.model.iter() {
        // An object kept only as read (an arc length dimension, a 3D solid) cannot be moved or
        // scaled: placed elsewhere it would stay where it was in its own drawing, so it is left out.
        if moved && !e.kind.transforms() {
            skipped += 1;
            continue;
        }
        let old = e.handle;
        let mut e = adopt(&mut d, e, &renames);
        roomtag::check_transfer(&d, "import", [&e])?;
        placed.insert(old, e.handle);
        if moved {
            e.kind.transform(&m);
        }
        d.ensure_layer(&e.common.layer);
        handles.push(e.handle);
        if let Some(st) = d.space_mut(&space) {
            st.push(e);
        }
    }
    // After the model space's objects: a dictionary's link to one of them follows it to its copy.
    let cleared = crate::cmd::merge::adopt_record_xdicts(&mut d, src, &copied, &placed);
    roomtag::relink(&mut d, &placed.into_iter().collect::<Vec<_>>());
    let notes = renames.case_notes(&d);
    *s.doc_mut()? = d;
    notes.into_iter().for_each(|n| s.echo(n));
    s.set_selection(handles.clone());
    // The objects as ZOOM Extents counts them: none on a frozen layer.
    let d = s.doc()?;
    let mut cache = cadcraft_doc::BlockBoundsCache::default();
    let boxes: Vec<Bounds2> = handles
        .iter()
        .filter_map(|h| d.entity(*h))
        .filter(|e| d.in_extents(e))
        .map(|e| cadcraft_doc::extent_bounds_cached(d, e, &mut cache))
        .collect();
    let zoomed = super::view::bring_into_view(s, &boxes)?;
    Ok(json!({
        "imported": handles.len(),
        "zoomed": zoomed,
        "handles": handles.iter().map(|h| h.hex()).collect::<Vec<_>>(),
        "layers": layers,
        "styles": styles,
        "blocks": renames.exact.len(),
        "clearedReferences": cleared,
        "skipped": skipped,
        "message": format!("{} objects imported from {file}{}{}", handles.len(), skipped_note(skipped), cleared_note(cleared)),
    }))
}

/// What a message adds when `n` objects that cannot be moved or scaled were left out of an import
/// placed away from the origin or scaled.
fn skipped_note(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => "; 1 object that cannot be moved or scaled was left out".to_string(),
        n => format!("; {n} objects that cannot be moved or scaled were left out"),
    }
}

/// What a message adds when copying the blocks' extension dictionaries removed `n` links (to
/// objects of the source drawing that were not copied).
pub(super) fn cleared_note(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => "; 1 link in the blocks' extension dictionaries pointed at an object that was not copied and was removed".to_string(),
        n => format!("; {n} links in the blocks' extension dictionaries pointed at objects that were not copied and were removed"),
    }
}

/// The bytes of the file to import, held to the automation roots.
fn read_file(_path: &str) -> Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::file_access::check_read(_path).map_err(|e| bad("import", e))?;
        crate::capped_read::read_capped(std::path::Path::new(_path), crate::cmd::file::MAX_DRAWING_BYTES)
            .map_err(|e| bad("import", format!("{_path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    Err(bad("import", "paths are not available on the web; pass `data`"))
}

/// Add the source's layers, linetypes and styles that this drawing doesn't have (a name that
/// exists keeps this drawing's definition). Returns how many layers and how many other records were added.
fn merge_tables(d: &mut Drawing, src: &Drawing) -> (usize, usize) {
    use crate::cmd::merge::merge_named as merge;
    let layers = merge(&mut d.layers, &src.layers, |l| &l.name);
    let others = merge(&mut d.linetypes, &src.linetypes, |l| &l.name)
        + merge(&mut d.text_styles, &src.text_styles, |t| &t.name)
        + merge(&mut d.dim_styles, &src.dim_styles, |t| &t.name)
        + merge(&mut d.mleader_styles, &src.mleader_styles, |t| &t.name)
        + merge(&mut d.table_styles, &src.table_styles, |t| &t.name);
    (layers, others)
}

/// A copy of a source entity for this drawing: a fresh handle, block references renamed, and
/// links to other source objects (associative dimension points) dropped.
fn adopt(d: &mut Drawing, e: &Entity, renames: &Renames) -> Entity {
    let mut e = e.clone();
    e.handle = d.new_handle();
    super::blocks::roomtag::cut(&mut e);
    if let EntityKind::Dimension(dm) = &mut e.kind {
        dm.assoc.clear();
    }
    crate::cmd::merge::rename_object_blocks(&mut e, renames);
    e
}

// ---------- PREVIEW ----------

/// The space a plot command works on: `layout` ("Model" or a layout name) or the current one.
fn plot_space(cmd: &str, s: &Session, p: &Value) -> Result<Space> {
    Ok(match str_param(p, "layout") {
        Some(n) if n.eq_ignore_ascii_case("model") => Space::Model,
        Some(n) => Space::Paper(s.doc()?.layout(n).map(|l| l.name.clone()).ok_or_else(|| bad(cmd, format!("no layout `{n}`")))?),
        None => s.space(),
    })
}

/// Paper units per drawing unit, as the PDF plotter computes it.
fn plot_scale(b: &Bounds2, sheet: &Sheet, fit: bool, scale: Option<f64>) -> f64 {
    if let Some(s) = scale
        && !fit
    {
        return s;
    }
    if !fit || b.is_empty() {
        return 1.0;
    }
    let s = (sheet.printable.width() / b.width().max(1e-12)).min(sheet.printable.height() / b.height().max(1e-12));
    if s.is_finite() && s > 0.0 { s } else { 1.0 }
}

fn run_preview(s: &mut Session, p: &Value) -> Result<Value> {
    let space = plot_space("preview", s, p)?;
    let live_model_view = s.state().ok().and_then(|st| st.live_model_view());
    let d = s.doc()?;
    let mut page = match space.layout() {
        Some(n) => d.layout(n).map(|l| l.page.clone()).unwrap_or_default(),
        // Model space plots on ISO A4 (metric) or ANSI A, like the PDF plotter.
        None => paper::model_page(d),
    };
    if let Some(name) = str_param(p, "paper") {
        let ps = paper::paper_size(name).ok_or_else(|| bad("preview", format!("unknown paper size `{name}`")))?;
        page.paper = ps.name.into();
        page.width_mm = ps.width_mm;
        page.height_mm = ps.height_mm;
    }
    // A model-space plot takes its units from the paper it was given (a layout keeps its page setup's).
    if matches!(space, Space::Model) {
        paper::apply_model_paper_units(&mut page);
    }
    if let Some(l) = p.get("landscape").and_then(Value::as_bool) {
        page.landscape = l;
    }
    // A layout's saved page setup (plot window, scale to fit, scale, centring) applies unless the call says otherwise (#2493).
    // An explicit `fit: false` without a `scale` asks for the plain 1:1 plot. A `scale` that isn't a
    // positive number (null, 0, text) is no scale, as in the PDF.
    let given_scale = p.get("scale").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0);
    let plain = p.get("fit").and_then(Value::as_bool) == Some(false) && given_scale.is_none();
    // An explicit plot offset (millimetres) must be a finite pair within the limit, as for a plot.
    let valid_offset = |o: [f64; 2]| o.iter().all(|v| v.is_finite() && v.abs() <= cadcraft_render::paper::MAX_PLOT_OFFSET_MM);
    let explicit_offset = match p.get("offset") {
        None => None,
        Some(raw) => {
            let pair = raw.as_array().filter(|a| a.len() == 2).and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?]));
            let max = cadcraft_render::paper::MAX_PLOT_OFFSET_MM;
            Some(
                pair.filter(|o| valid_offset(*o))
                    .ok_or_else(|| bad("preview", format!("plot offset must contain exactly two finite values from -{max} to {max} mm")))?,
            )
        }
    };
    let saved = if space.is_paper() && !plain { cadcraft_render::paper::saved_plot(&page) } else { Default::default() };
    let sheet = Sheet::from_page(&page, paper::page_unit_mm(d, &page));
    let lineweights = p.get("lineweights").and_then(Value::as_bool).unwrap_or(if space.is_paper() { page.lineweights } else { true });
    let transparency = super::plotters::plot_transparency(s, p).unwrap_or(page.plot_transparency);
    // A saved scale to fit applies only when the call gives neither `fit` nor `scale`, as in the PDF.
    let fit = p.get("fit").and_then(Value::as_bool).unwrap_or(matches!(space, Space::Model) || (saved.fit && given_scale.is_none()));
    let scale = given_scale.or(saved.scale);
    let width = p.get("width").and_then(Value::as_u64).unwrap_or(PREVIEW_PX).clamp(16, MAX_PREVIEW_PX);
    let height = ((width as f64) * sheet.size.y / sheet.size.x).round();
    let height = if height.is_finite() { (height as u64).clamp(16, MAX_PREVIEW_PX) } else { width };
    let px_per_paper_unit = width as f64 / sheet.size.x;
    // Curves are flattened to about half a pixel.
    let est = plot_scale(&saved.window.unwrap_or_else(|| d.extents(&space)), &sheet, fit, scale);
    let tol = 0.5 / (px_per_paper_unit * est);
    let mut ropts = cadcraft_render::Options {
        tolerance: if tol.is_finite() && tol > 0.0 { tol } else { 0.01 },
        min_dash: 0.0,
        text: true,
        fill: true,
        lineweights,
        transparency,
        ..Default::default()
    };
    // The preview turns with the Model tab's live view (the active tile's on a tiled Model tab),
    // as the PDF/PNG plots do.
    let twist = if matches!(space, Space::Model) {
        match live_model_view {
            Some(v) => Drawing::model_plot_twist(v.twist, v.center),
            None => d.active_model_view_twist(),
        }
    } else {
        None
    };
    if let Some((t, c)) = twist {
        ropts.view_twist = t;
        ropts.view_center = c;
    }
    let list = cadcraft_render::build_plot(d, &space, &ropts);
    let b = saved.window.unwrap_or(list.bounds);
    // Paper point q shows drawing point (q - to) / k + from.
    let (from, k, to) = if saved.window.is_some() || saved.extents {
        // A saved window or the layout's extents, fitted or at a saved scale: the centre (or the
        // corner, moved by the saved plot offset) on the printable area's (#3821).
        // The call's `center` and `offset` win over the saved ones, as in the PDF and PNG plots.
        // An offset without a `center` is placed there, over the saved centring.
        let c = p.get("center").and_then(Value::as_bool).unwrap_or(saved.center && explicit_offset.is_none());
        // A saved offset the PDF and PNG plots would refuse (either value not finite or past the
        // limit) counts as none, the pair as a whole.
        let saved_offset = if valid_offset(page.plot_offset) { page.plot_offset } else { [0.0; 2] };
        let offset_mm = explicit_offset.unwrap_or(saved_offset);
        let offset = if c { Vec2::ZERO } else { Vec2::new(offset_mm[0] / sheet.unit_mm, offset_mm[1] / sheet.unit_mm) };
        let from = if b.is_empty() {
            Vec2::ZERO
        } else if c {
            b.center()
        } else {
            b.min
        };
        (from, plot_scale(&b, &sheet, fit, scale), if c { sheet.printable.center() } else { sheet.printable.min + offset })
    } else if fit || space == Space::Model {
        (if b.is_empty() { Vec2::ZERO } else { b.center() }, plot_scale(&b, &sheet, fit, scale), sheet.printable.center())
    } else {
        (Vec2::ZERO, plot_scale(&b, &sheet, fit, scale), paper::layout_offset(&page, sheet.unit_mm))
    };
    let world = Bounds2::new((Vec2::ZERO - to) / k + from, (sheet.size - to) / k + from);
    if ![world.min.x, world.min.y, world.max.x, world.max.y].iter().all(|v| v.is_finite()) {
        return Err(bad("preview", "the drawing is too large to preview at this scale"));
    }
    let (w, h) = (u32::try_from(width).unwrap_or(1), u32::try_from(height).unwrap_or(1));
    let view = View::fit(&world, w, h, 0.0);
    let px_per_mm = (px_per_paper_unit / sheet.unit_mm) as f32;
    let ro = RasterOptions {
        background: Rgb(255, 255, 255),
        hairline: 1.0,
        point_scale: 1.0,
        px_per_mm: if lineweights && px_per_mm.is_finite() { px_per_mm } else { 0.0 },
        antialias: true,
    };
    let mut pm = cadcraft_render::raster::render(&list, &view, &ro).ok_or_else(|| bad("preview", "rendering the preview failed"))?;
    // A placed plot (fitted, or a saved window) shows only inside the printable area, as the PDF and PNG plots clip it.
    if fit || saved.window.is_some() || saved.extents || space == Space::Model {
        // The view may scale and centre the sheet (the height cap), so map the printable corners
        // (paper point q shows drawing point (q - to) / k + from) through it.
        let screen = |q: Vec2| {
            let (x, y) = view.to_screen((q - to) / k + from);
            (f64::from(x), f64::from(y))
        };
        // A saved window shows only what lies inside it (#3087): the printable area cut to the
        // window on paper, the same area the PDF and PNG plots clip to.
        let Bounds2 { min, max } = paper::plot_area(&sheet.printable, saved.window.as_ref().map(|w| (w, from, k, to)));
        let (a, b) = (screen(Vec2::new(min.x, max.y)), screen(Vec2::new(max.x, min.y)));
        cadcraft_render::raster::blank_outside_pixels(&mut pm, a, b);
    }
    let png = cadcraft_render::raster::encode_png(&pm).ok_or_else(|| bad("preview", "rendering the preview failed"))?;
    let layout = space.tab_name();
    Ok(json!({ "data": base64_encode(&png), "width": w, "height": h, "layout": layout, "paper": page.paper, "landscape": page.landscape }))
}

// ---------- PUBLISH ----------

/// A layout name made safe for a file name.
pub fn file_part(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') { c } else { '_' }).collect()
}

/// Give each sheet its own output name. Reserve the original names so a suffix cannot take
/// the name of a later sheet, and compare without case for case-insensitive filesystems.
pub fn publish_file_parts(sheets: &[String]) -> Vec<String> {
    let parts: Vec<_> = sheets.iter().map(|name| file_part(name)).collect();
    let reserved: BTreeSet<_> = parts.iter().map(|part| part.to_lowercase()).collect();
    let mut used = BTreeSet::new();
    parts
        .into_iter()
        .map(|part| {
            if used.insert(part.to_lowercase()) {
                return part;
            }
            let mut number = 2;
            loop {
                let candidate = format!("{part}-{number}");
                let key = candidate.to_lowercase();
                if !reserved.contains(&key) && used.insert(key) {
                    return candidate;
                }
                number += 1;
            }
        })
        .collect()
}

/// List the xrefs `missing` from the published sheets in the reply, and warn about them.
fn report_missing_xrefs(s: &mut Session, r: &mut Value, missing: &[Value]) {
    if let Some(o) = r.as_object_mut() {
        o.insert("missingXrefs".into(), json!(missing));
    }
    if !missing.is_empty() {
        super::file::report_notes(s, r, vec![format!("External references missing from the published sheets: {}", xref_list(missing))]);
    }
}

/// Missing xrefs as text: `site (Not Found), plan|part (Unresolved)`.
fn xref_list(missing: &[Value]) -> String {
    let text = |x: &Value| format!("{} ({})", x["name"].as_str().unwrap_or_default(), x["status"].as_str().unwrap_or_default());
    missing.iter().map(text).collect::<Vec<_>>().join(", ")
}

fn run_publish(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let sheets: Vec<String> = match p.get("layouts") {
        Some(v) => {
            let a = v.as_array().ok_or_else(|| bad("publish", "`layouts` must be a list of layout names"))?;
            a.iter()
                .map(|n| {
                    let n = n.as_str().ok_or_else(|| bad("publish", "`layouts` must be a list of layout names"))?;
                    if n.eq_ignore_ascii_case("model") {
                        return Ok("Model".to_string());
                    }
                    d.layout(n).map(|l| l.name.clone()).ok_or_else(|| bad("publish", format!("no layout `{n}`")))
                })
                .collect::<Result<_>>()?
        }
        None => {
            let mut layouts: Vec<_> = d.layouts.iter().collect();
            layouts.sort_by_key(|l| l.tab_order);
            let model = (!d.model.is_empty()).then(|| "Model".to_string());
            model.into_iter().chain(layouts.iter().map(|l| l.name.clone())).collect()
        }
    };
    if sheets.is_empty() {
        return Err(bad("publish", "there are no sheets to publish"));
    }
    if sheets.len() > MAX_SHEETS {
        return Err(bad("publish", format!("at most {MAX_SHEETS} sheets can be published at once")));
    }
    let single_pdf = match p.get("singlePdf") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad("publish", "`singlePdf` must be a boolean")),
    };
    let strict = match p.get("strict") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad("publish", "`strict` must be a boolean")),
    };
    let missing = super::blocks::xref::missing_on(d, &sheets);
    if strict && !missing.is_empty() {
        return Err(EngineError::Other(format!("nothing was published: external references are missing: {}", xref_list(&missing))));
    }
    if single_pdf {
        let mut q = json!({ "layouts": sheets });
        if let Some(path) = str_param(p, "path") {
            q["path"] = json!(path);
        }
        let mut r = s.execute("exportpdf", &q).map_err(|e| match e {
            crate::EngineError::BadParams { msg, .. } => bad("publish", msg),
            other => other,
        })?;
        report_missing_xrefs(s, &mut r, &missing);
        return Ok(r);
    }
    let base = str_param(p, "path").map(|path| {
        let pb = std::path::Path::new(path);
        let stem = pb.file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Drawing".into());
        (pb.parent().map(std::path::Path::to_path_buf).unwrap_or_default(), stem)
    });
    let file_parts = publish_file_parts(&sheets);
    let mut out = Vec::new();
    for (name, part) in sheets.iter().zip(file_parts) {
        let mut q = json!({ "layout": name });
        if let Some((dir, stem)) = &base {
            q["path"] = json!(dir.join(format!("{stem}-{part}.pdf")).to_string_lossy());
        }
        let mut r = s.execute("plot", &q).map_err(|e| bad("publish", format!("{name}: {e}")))?;
        if let Some(o) = r.as_object_mut() {
            o.insert("layout".into(), json!(name));
        }
        out.push(r);
    }
    let message = match &base {
        Some(_) => format!("Published {} sheet(s): {}", out.len(), out.iter().filter_map(|r| r["path"].as_str()).collect::<Vec<_>>().join(", ")),
        None => format!("Published {} sheet(s)", out.len()),
    };
    let mut r = json!({ "sheets": out, "message": message });
    report_missing_xrefs(s, &mut r, &missing);
    Ok(r)
}

// ---------- PDFBOOK ----------

/// Frame sizes match a paper to this many millimetres.
const FRAME_TOL_MM: f64 = 0.5;
/// Most frames one PDFBOOK looks at.
const MAX_FRAMES: usize = 100_000;

/// A sheet frame found in model space.
#[derive(Clone, Debug)]
pub struct Frame {
    /// The frame's rectangle in model space.
    pub window: Bounds2,
    /// The standard paper name the frame fits.
    pub paper: &'static str,
    /// Whether the frame matches its paper in landscape orientation (for a frame on no standard
    /// paper, whether the frame itself is wider than tall).
    pub landscape: bool,
}

/// Options for [`frame_books_with_options`]: which closed polylines in model space count as
/// sheet frames and which paper each one gets.
#[derive(Clone, Debug, Default)]
pub struct FrameFindOptions {
    /// Frame height to match (mm). `None` matches any size.
    pub frame_height: Option<f64>,
    /// Tolerance for the `frame_height` match (mm).
    pub height_tolerance: f64,
    /// Smallest frame side accepted (mm); 0 means no lower bound.
    pub min_size_mm: f64,
    /// Largest frame side accepted (mm); 0 means no upper bound.
    pub max_size_mm: f64,
    /// Accept any closed rectangle, not only one matching a standard paper.
    pub find_all_rectangles: bool,
    /// How far a rectangle's aspect ratio may differ from a paper's (0.0 exact, 1.0 any).
    pub aspect_tolerance: f64,
    /// Millimetres per drawing unit.
    pub unit: f64,
}

impl FrameFindOptions {
    /// Match frames of the exact height (mm, within 0.0005 mm) on a standard paper; `unit` is
    /// millimetres per drawing unit.
    pub fn exact(frame_height: f64, unit: f64) -> Self {
        Self { frame_height: Some(frame_height), height_tolerance: 0.0005, unit, ..Self::default() }
    }

    /// Find any rectangle from 50 to 2000 mm on a side, taking the standard paper whose aspect
    /// ratio is within 30 % (`Unknown` when none is that close).
    pub fn flexible(unit: f64) -> Self {
        Self {
            frame_height: None,
            height_tolerance: 10.0,
            min_size_mm: 50.0,
            max_size_mm: 2000.0,
            find_all_rectangles: true,
            aspect_tolerance: 0.3,
            unit,
        }
    }
}

/// The options [`frame_books_with_options`] takes (the same type as [`FrameFindOptions`]).
pub type FrameFindOptionsInternal = FrameFindOptions;

/// The standard paper (ISO, JIS or ANSI) a frame of `w` x `h` mm fits (either orientation), and whether
/// it is landscape.
pub fn paper_for(w: f64, h: f64) -> Option<(&'static str, bool)> {
    cadcraft_render::PAPER_SIZES.iter().find_map(|p| {
        let (pw, ph) = (p.width_mm, p.height_mm);
        if (pw - w).abs() <= FRAME_TOL_MM && (ph - h).abs() <= FRAME_TOL_MM {
            Some((p.name, false))
        } else if (ph - w).abs() <= FRAME_TOL_MM && (pw - h).abs() <= FRAME_TOL_MM {
            Some((p.name, true))
        } else {
            None
        }
    })
}

/// Sheet frames grouped into books: rows of equal lower edge, bottom to top, each left to right.
/// Closed polylines of the exact `frame_height` (mm) on a standard paper are frames.
pub fn frame_books(d: &Drawing, frame_height: f64, unit: f64) -> (Vec<Vec<Frame>>, usize) {
    frame_books_with_options(d, FrameFindOptions { frame_height: Some(frame_height), height_tolerance: 0.0005, unit, ..FrameFindOptions::default() })
}

/// Whether a closed lightweight polyline is an axis-aligned rectangle: four geometric corners,
/// straight edges (no bulges) and every edge running along X or Y. Redundant collinear vertices
/// that subdivide a straight edge (as PLINE keeps them) are removed before counting corners.
fn is_axis_aligned_rectangle(pl: &cadcraft_doc::LwPolyline, b: &Bounds2) -> bool {
    if pl.vertices.iter().any(|v| v.bulge.abs() > 1e-9) {
        return false;
    }
    // Tolerance for an edge lying along an axis, relative to the frame's own size.
    let tol = 1e-6 * b.width().max(b.height()).max(f64::MIN_POSITIVE);
    let mut pts: Vec<Vec2> = pl.vertices.iter().map(|v| v.p).collect();
    // Zero-length edges (repeated points) are not corners either.
    pts.dedup_by(|p, q| p.dist(*q) <= tol);
    while pts.len() > 1 && pts[0].dist(pts[pts.len() - 1]) <= tol {
        pts.pop();
    }
    // Drop a vertex in the middle of a straight edge: collinear with its neighbours and lying
    // between them, not a corner.
    let mut removed = true;
    while removed && pts.len() > 4 {
        removed = false;
        let n = pts.len();
        for i in 0..n {
            let (prev, cur, next) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
            let (a, c) = (cur - prev, next - cur);
            if a.cross(c).abs() <= tol * (a.len() + c.len()) && a.dot(c) > 0.0 {
                pts.remove(i);
                removed = true;
                break;
            }
        }
    }
    if pts.len() != 4 {
        return false;
    }
    (0..4).all(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % 4]);
        let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
        (dy <= tol && dx > tol) || (dx <= tol && dy > tol)
    })
}

/// The standard paper whose aspect ratio is closest to the `w` x `h` frame, within `tolerance`
/// of the frame's own aspect ratio (so both orientations are measured from the frame's side),
/// and whether the paper is landscape. `None` when no standard paper is that close.
fn closest_paper_by_aspect(w: f64, h: f64, tolerance: f64) -> Option<(&'static str, bool)> {
    let target = w / h;
    let mut best: Option<(f64, &'static str, bool)> = None;
    for p in cadcraft_render::PAPER_SIZES {
        let candidates = [(p.width_mm / p.height_mm, false), (p.height_mm / p.width_mm, true)];
        for (aspect, landscape) in candidates {
            let err = (aspect - target).abs() / target;
            if err <= tolerance && best.is_none_or(|(e, _, _)| err < e) {
                best = Some((err, p.name, landscape));
            }
        }
    }
    best.map(|(_, name, landscape)| (name, landscape))
}

/// Sheet frames grouped into books as [`frame_books`], with the frame height, size and paper
/// matching chosen by `opts`. The exact-height search counts only a frame of the frame height
/// on no standard paper in `skipped`, as PDFBOOK always has; the flexible search counts every
/// closed polyline it passes over.
pub fn frame_books_with_options(d: &Drawing, opts: FrameFindOptionsInternal) -> (Vec<Vec<Frame>>, usize) {
    let mut found: Vec<(i64, f64, Frame)> = Vec::new();
    let mut skipped = 0;
    let count_skips = opts.find_all_rectangles;
    for e in d.model.iter().take(MAX_FRAMES) {
        let EntityKind::LwPolyline(pl) = &e.kind else { continue };
        if !pl.closed {
            continue;
        }
        let b = cadcraft_doc::entity_bounds(d, e, 0);
        if b.is_empty() || !b.width().is_finite() || !b.height().is_finite() {
            continue;
        }
        // A flexible search takes only real rectangles: not triangles, hexagons, polylines with
        // arc segments or rotated four-corner shapes.
        if opts.find_all_rectangles && !is_axis_aligned_rectangle(pl, &b) {
            skipped += 1;
            continue;
        }
        let (w, h) = (b.width() * opts.unit, b.height() * opts.unit);
        // Height matching (if frame_height specified); either orientation counts.
        if let Some(fh) = opts.frame_height
            && (h - fh).abs() > opts.height_tolerance
            && (w - fh).abs() > opts.height_tolerance
        {
            if count_skips {
                skipped += 1;
            }
            continue;
        }
        // Size filtering. 0 is "no bound": an exact frame-height search sets no size limits.
        let too_small = w < opts.min_size_mm || h < opts.min_size_mm;
        let too_big = opts.max_size_mm > 0.0 && (w > opts.max_size_mm || h > opts.max_size_mm);
        if too_small || too_big {
            if count_skips {
                skipped += 1;
            }
            continue;
        }
        // Paper matching (unless find_all_rectangles).
        let (paper, landscape) = if opts.find_all_rectangles {
            match paper_for(w, h) {
                Some(p) => p,
                None if opts.aspect_tolerance > 0.0 => closest_paper_by_aspect(w, h, opts.aspect_tolerance).unwrap_or(("Unknown", w > h)),
                None => ("Custom", w > h),
            }
        } else {
            match paper_for(w, h) {
                Some(p) => p,
                None => {
                    skipped += 1;
                    continue;
                }
            }
        };
        let row = (b.min.y * 1000.0).round();
        if row.is_finite() && row.abs() < 9e15 {
            found.push((row as i64, b.min.x, Frame { window: b, paper, landscape }));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut books: Vec<Vec<Frame>> = Vec::new();
    let mut last = None;
    for (row, _, f) in found {
        if last != Some(row) {
            books.push(Vec::new());
            last = Some(row);
        }
        if let Some(b) = books.last_mut() {
            b.push(f);
        }
    }
    (books, skipped)
}

/// Most page-by-entity renderings one PDFBOOK may ask for: every page draws the whole model through
/// its window, so the work is the frames times the model's objects as [`model_visits`] counts them
/// (1,000 sheets of a 500,000-object drawing). Only the first level of block contents is counted: a
/// nested reference is one object here, and what it expands to is bounded per page by the
/// renderer's own block-expansion limit, not by this one.
const MAX_BOOK_WORK: u64 = 500_000_000;

/// Copies per axis of a MINSERT array that the renderer draws at most (`crates/render/src/blocks.rs`
/// clamps rows and columns to `1..=10_000`).
const MAX_ARRAY_AXIS: u32 = 10_000;

/// Objects one page draws: the model's objects, and for each block reference its block's direct
/// contents once per array cell (as the renderer clamps the array) plus the reference's own
/// attributes, drawn once. A nested reference inside a block counts as one object.
fn model_visits(d: &Drawing) -> usize {
    d.model
        .iter()
        .map(|e| match &e.kind {
            EntityKind::Insert(i) => d.block(&i.block).map_or(1, |b| {
                let cells = (i.rows.clamp(1, MAX_ARRAY_AXIS) as usize).saturating_mul(i.cols.clamp(1, MAX_ARRAY_AXIS) as usize);
                b.entities.len().saturating_mul(cells).saturating_add(i.attribs.len()).saturating_add(1)
            }),
            _ => 1,
        })
        .fold(0usize, usize::saturating_add)
}

/// Whether `frames` pages of a model with `entities` objects stay within [`MAX_BOOK_WORK`].
fn book_work_fits(frames: usize, entities: usize) -> bool {
    (frames as u64).saturating_mul(entities as u64) <= MAX_BOOK_WORK
}

/// The frame search options of a PDFBOOK or MULTIPLOT call: `frameHeight` (default 297) and
/// `unit` (default 1) for the exact-height search; `findAll` switches to the flexible search,
/// where `minSize` (default 50), `maxSize` (default 2000) and `aspectTolerance` (default 0.3)
/// apply instead.
fn frame_options(p: &Value) -> FrameFindOptions {
    // `unit` and `frameHeight` must be positive; `minSize`/`maxSize` keep 0 as "no bound".
    let num = |k: &str, default: f64| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(default);
    let size = |k: &str, default: f64| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(default);
    let unit = num("unit", 1.0);
    if p.get("findAll").and_then(Value::as_bool).unwrap_or(false) {
        let mut opts = FrameFindOptions::flexible(unit);
        opts.min_size_mm = size("minSize", opts.min_size_mm);
        opts.max_size_mm = size("maxSize", opts.max_size_mm);
        if let Some(t) = p.get("aspectTolerance").and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= 0.0) {
            opts.aspect_tolerance = t;
        }
        opts
    } else {
        FrameFindOptions::exact(num("frameHeight", 297.0), unit)
    }
}

/// One page of a PDFBOOK book for a sheet frame. A frame matching a standard paper keeps its
/// paper name; a fallback frame (paper `Custom` or `Unknown`) gets the dimensions measured from
/// its rectangle in millimetres instead, as the plot has no paper named that to look up.
fn frame_page_json(f: &Frame, unit: f64) -> Value {
    let mut pg = json!({
        "window": [[f.window.min.x, f.window.min.y], [f.window.max.x, f.window.max.y]],
        "paper": f.paper,
        "landscape": f.landscape,
    });
    if paper::paper_size(f.paper).is_none() {
        let w = f.window.width().abs() * unit;
        let h = f.window.height().abs() * unit;
        if w.is_finite()
            && h.is_finite()
            && w > 0.0
            && h > 0.0
            && let Some(o) = pg.as_object_mut()
        {
            o.remove("paper");
            o.insert("width".into(), json!(w.min(h)));
            o.insert("height".into(), json!(w.max(h)));
            o.insert("landscape".into(), json!(w > h));
        }
    }
    pg
}

fn run_pdfbook(s: &mut Session, p: &Value) -> Result<Value> {
    if io().and_then(|h| h.plot).is_none() {
        return Err(bad("pdfbook", "plotting is not available in this build"));
    }
    let opts = frame_options(p);
    let unit = opts.unit;
    let (books, skipped) = frame_books_with_options(s.doc()?, opts);
    if books.is_empty() {
        return Err(bad("pdfbook", "no sheet frames (closed rectangles) in model space".to_string()));
    }
    let sheets: usize = books.iter().map(Vec::len).sum();
    if !book_work_fits(sheets, model_visits(s.doc()?)) {
        return Err(bad(
            "pdfbook",
            format!("{sheets} sheets of a model this large are too much work for one command; plot part of the drawing at a time"),
        ));
    }
    let target = str_param(p, "path").map(str::to_string).or_else(|| s.try_state().and_then(|st| st.path.clone()));
    let pb = target.as_deref().map(std::path::Path::new);
    let dir = pb.and_then(std::path::Path::parent).map(std::path::Path::to_path_buf).unwrap_or_default();
    let stem = pb
        .and_then(std::path::Path::file_stem)
        .map(|x| x.to_string_lossy().to_string())
        .filter(|x| !x.is_empty())
        .unwrap_or_else(|| "Drawing".into());
    let names: Vec<String> = match p.get("names").and_then(Value::as_array) {
        Some(a) => a.iter().filter_map(|n| n.as_str().map(str::to_string)).collect(),
        None => stem.split('^').map(str::to_string).collect(),
    };
    let write = pb.is_some();
    let mut out = Vec::new();
    for (i, frames) in books.iter().enumerate() {
        // A row without its own name is numbered after the drawing.
        let name = names.get(i).map(|n| file_part(n)).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("{}-{}", file_part(&stem), i + 1));
        let pages: Vec<Value> = frames.iter().map(|f| frame_page_json(f, unit)).collect();
        // A book is always a PDF: the pages and the reply count depend on the PDF renderer, and a
        // saved Model PNG/SVG device must not turn it into one image.
        let mut q = json!({ "layout": "Model", "output": "pdf", "pages": pages, "margins": [0, 0, 0, 0] });
        if write {
            q["path"] = json!(dir.join(format!("{name}.pdf")).to_string_lossy());
        }
        let mut r = s.execute("plot", &q).map_err(|e| bad("pdfbook", format!("{name}: {e}")))?;
        if let Some(o) = r.as_object_mut() {
            o.insert("name".into(), json!(name));
            o.insert("pages".into(), json!(frames.len()));
        }
        out.push(r);
    }
    let message = format!("Plotted {} book(s), {} sheet(s)", out.len(), books.iter().map(Vec::len).sum::<usize>());
    Ok(json!({ "books": out, "skipped": skipped, "message": message }))
}

/// MULTIPLOT command: the UI opens the Multi-Plot dialog; the JSON form (CLI, automation) runs
/// the same frame search the dialog's Find Frames does and returns the frames it found.
fn run_multiplot(s: &mut Session, p: &Value) -> Result<Value> {
    let (books, skipped) = frame_books_with_options(s.doc()?, frame_options(p));
    let frames: Vec<Value> = books
        .iter()
        .flatten()
        .map(|f| {
            json!({
                "window": [[f.window.min.x, f.window.min.y], [f.window.max.x, f.window.max.y]],
                "paper": f.paper,
                "landscape": f.landscape,
            })
        })
        .collect();
    let message =
        format!("Found {} frame(s) in model space; the Multi-Plot dialog opens from File > Multi-Plot... or the MULTIPLOT command", frames.len());
    Ok(json!({ "frames": frames, "skipped": skipped, "message": message }))
}

#[cfg(test)]
mod tests {
    use cadcraft_doc::{Block, Circle, Common, Handle, Insert, Layer, Line};
    use cadcraft_geom::Vec3;

    use super::super::file::{Delivery, IoHooks, set_io};

    use super::super::resolve_alias;
    use super::*;
    use serde_json::json;

    static DELIVERED: std::sync::Mutex<Vec<(String, String, usize)>> = std::sync::Mutex::new(Vec::new());

    fn record(name: &str, mime: &str, bytes: &[u8], delivery: Delivery) -> std::result::Result<(), String> {
        assert_eq!(delivery, Delivery::Export);
        DELIVERED.lock().map_err(|e| e.to_string())?.push((name.into(), mime.into(), bytes.len()));
        Ok(())
    }

    #[test]
    fn a_book_is_bounded_by_pages_times_objects() {
        assert!(book_work_fits(1_000, 500_000));
        assert!(!book_work_fits(100_000, 100_000));
        assert!(!book_work_fits(usize::MAX, usize::MAX));
    }

    /// An array larger than the renderer draws counts as the copies it draws, without overflowing.
    #[test]
    fn a_huge_array_counts_the_copies_the_renderer_draws() {
        let visits = |rows: u32, cols: u32| {
            let mut d = Drawing::default();
            let mut b = Block::new("B");
            for n in 0..2 {
                b.entities.push(Entity::new(Handle(100 + n), EntityKind::Line(Line { a: Vec3::default(), b: Vec3::new(1.0, 0.0, 0.0) })));
            }
            d.blocks.insert(b.name.clone(), Arc::new(b));
            d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "B".into(), rows, cols, ..Insert::default() })).unwrap();
            model_visits(&d)
        };
        assert!(visits(10_000, 10_000) > visits(1, 1));
        assert_eq!(visits(u32::MAX, u32::MAX), visits(10_000, 10_000));
    }

    #[test]
    fn web_export_delivers_a_download_instead_of_writing_a_path() {
        deliver_file("export", "Drawing1.svg", b"<svg/>", Some(record)).unwrap();
        deliver_file("export", "dir/Plan.pdf", b"%PDF", Some(record)).unwrap();
        let got = DELIVERED.lock().unwrap().clone();
        assert_eq!(got, [("Drawing1.svg".to_string(), "image/svg+xml".to_string(), 6), ("Plan.pdf".to_string(), "application/pdf".to_string(), 4)]);
        let e = deliver_file("export", "a.svg", b"x", None).unwrap_err().to_string();
        assert!(e.contains("base64"), "{e}");
    }

    /// A copied array block renamed for a layout collision keeps its array
    /// source pointing at the renamed block (ARRAYEDIT reset reads it back).
    #[test]
    fn imported_array_source_follows_the_block_rename() {
        let mut src_block = Block::new("B");
        src_block.array = Some(cadcraft_doc::ArrayParams {
            source: "B".into(),
            kind: cadcraft_doc::ArrayKind::Rect(cadcraft_doc::RectArray {
                cols: 2,
                rows: 1,
                col_spacing: 5.0,
                row_spacing: 5.0,
                axis_angle: 0.0,
                row_elevation: 0.0,
            }),
            levels: 1,
            level_spacing: 0.0,
            replaced: Vec::new(),
            editing: None,
        });
        let mut src = Drawing::new_metric();
        src.blocks.insert("B".into(), std::sync::Arc::new(src_block));
        src.model.push(Entity::new(Handle(0x910), EntityKind::Insert(Insert { block: "B".into(), ..Default::default() })));
        let mut s = Session::new();
        let mut second = cadcraft_doc::Layout::new("Second", 2);
        second.block_name = Some("B".into());
        s.doc_mut().unwrap().layouts.push(second);
        import_drawing(&mut s, &src, Vec2::ZERO, 1.0, "test.dxf").unwrap();
        let d = s.doc().unwrap();
        let copied = d.block("B1").expect("the renamed array block");
        assert_eq!(copied.array.as_ref().map(|a| a.source.as_str()), Some("B1"), "array source follows the rename");
    }

    fn fake_plot(_: &Drawing, space: &Space, opts: &Value) -> std::result::Result<Vec<u8>, String> {
        // Same output as the layout tests' stand-in: whichever test installs first wins.
        Ok(format!("%PDF-1.4 fake {space:?} {opts}").into_bytes())
    }

    /// Install stand-in io hooks; true when they are the ones installed (the hooks are
    /// process-wide, and other tests install writers that always fail).
    fn our_hooks() -> bool {
        set_io(IoHooks {
            read: |_, _| Err("no reader in tests".into()),
            write: |d, name| Ok(if name == "probe.test" { b"exchange".to_vec() } else { format!("{name}:{}", d.model.len()).into_bytes() }),
            plot: Some(fake_plot),
        });
        io().is_some_and(|h| (h.write)(&Drawing::new_imperial(), "probe.test").is_ok_and(|b| b == b"exchange"))
    }

    fn session() -> Session {
        let mut s = Session::new();
        s.cmdline("line 0,0 100,0").unwrap();
        s.cmdline("").unwrap();
        s.cmdline("circle 50,25 20").unwrap();
        s
    }

    fn scanned_pdf(_: &[u8], _: &Value) -> std::result::Result<(Drawing, usize), String> {
        let mut drawing = Drawing::new_metric();
        drawing.read_notes.push("PDF: 1 raster image was not imported".into());
        Ok((drawing, 1))
    }

    #[test]
    fn scanned_pdf_does_not_open_or_import_as_an_empty_drawing() {
        set_pdf_import(scanned_pdf);
        let data = base64_encode(b"%PDF-1.7 synthetic scan");
        let mut s = Session::new();
        let before = s.doc().unwrap().model.len();
        let open = s.execute("open", &json!({ "data": data, "name": "scan.pdf" })).unwrap_err().to_string();
        assert!(open.contains("no editable vector content") && open.contains("raster image"), "{open}");
        let import = s.execute("pdfimport", &json!({ "data": data, "name": "scan.pdf" })).unwrap_err().to_string();
        assert!(import.contains("manual tracing") && import.contains("raster image"), "{import}");
        assert_eq!(s.doc().unwrap().model.len(), before, "no empty drawing was opened or imported");
    }

    #[test]
    fn survey_units_convert_like_their_international_counterparts() {
        let per_mm = |insunits: i64| {
            let mut d = Drawing::new_metric();
            d.header.set_i64("INSUNITS", insunits);
            units_per_mm(&d)
        };
        // Survey feet, inches, yards and miles beside feet, inches, yards and miles.
        for (survey, international) in [(21, 2), (22, 1), (23, 10), (24, 3)] {
            let ratio = per_mm(survey) / per_mm(international);
            // The survey unit is two parts per million longer.
            assert!(ratio < 1.0 && ratio > 1.0 - 1e-5, "INSUNITS {survey}: {ratio}");
        }
    }

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("cadcraft-exchange-{}-{name}", std::process::id()))
    }

    #[test]
    fn export_writes_the_chosen_format_and_is_not_save_as() {
        let ours = our_hooks();
        let mut s = session();
        assert!(s.execute("export", &json!({})).is_err(), "a format or a path is required");
        assert!(s.execute("export", &json!({ "path": "x.txt" })).is_err());
        assert!(s.execute("export", &json!({ "format": "exe" })).is_err());
        assert!(s.execute("export", &json!({ "format": "svg", "background": "canvas" })).is_err(), "unknown background");
        assert!(s.execute("export", &json!({ "format": "png", "background": "transparent" })).is_err(), "SVG only");
        if !ours {
            return;
        }
        let r = s.execute("export", &json!({ "format": ".SVG" })).unwrap();
        assert_eq!(r["format"], "svg");
        assert_eq!(base64_decode(r["data"].as_str().unwrap()).unwrap(), b"export.svg:2");
        let path = temp("out.png");
        let ps = path.to_string_lossy().to_string();
        let r = s.execute("export", &json!({ "path": ps })).unwrap();
        assert_eq!(r["format"], "png");
        assert_eq!(std::fs::read(&path).unwrap(), b"export.png:2");
        let _ = std::fs::remove_file(&path);
        for format in ["jpg", "jpeg"] {
            let r = s.execute("export", &json!({ "format": format })).unwrap();
            assert_eq!(base64_decode(r["data"].as_str().unwrap()).unwrap(), format!("export.{format}:2").into_bytes());
        }
        let st = s.state().unwrap();
        assert!(st.path.is_none() && st.title == "Drawing1", "the drawing keeps its name");
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> EntityKind {
        EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })
    }

    fn block(name: &str, r: f64) -> Arc<Block> {
        let mut b = Block::new(name);
        b.entities.push(Entity::new(Handle(0x100), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: r })));
        Arc::new(b)
    }

    fn insert(name: &str) -> EntityKind {
        EntityKind::Insert(Insert {
            block: name.into(),
            insert: Vec3::ZERO,
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        })
    }

    #[test]
    fn import_brings_objects_with_their_layers_and_blocks() {
        let mut src = Drawing::new_imperial();
        src.layers.push(Layer::new("WALLS"));
        src.blocks.insert("PART".into(), block("PART", 1.0));
        src.blocks.insert("NEW".into(), block("NEW", 2.0));
        src.blocks.insert("*U1".into(), block("*U1", 3.0));
        let walls = Common { layer: "WALLS".into(), ..Common::default() };
        src.add(&Space::Model, walls, line((0.0, 0.0), (10.0, 0.0))).unwrap();
        for b in ["PART", "NEW", "*U1"] {
            src.add(&Space::Model, Common::default(), insert(b)).unwrap();
        }

        let mut s = session();
        s.doc_mut().unwrap().blocks.insert("PART".into(), block("PART", 5.0));
        s.doc_mut().unwrap().blocks.insert("*U1".into(), block("*U1", 6.0));
        let r = import_drawing(&mut s, &src, Vec2::new(100.0, 0.0), 2.0, "parts.dxf").unwrap();
        assert_eq!(r["imported"], 4);
        assert_eq!(r["message"], "4 objects imported from parts.dxf");
        let d = s.doc().unwrap();
        assert_eq!(d.model.len(), 6);
        assert!(d.layer("WALLS").is_some());
        let mut handles: Vec<Handle> = d.model.handles();
        handles.sort();
        handles.dedup();
        assert_eq!(handles.len(), 6, "imported objects get handles of their own");
        let imported: Vec<&Entity> = d.model.iter().skip(2).map(|e| &**e).collect();
        match &imported[0].kind {
            EntityKind::Line(l) => {
                assert_eq!((l.a.x, l.b.x), (100.0, 120.0), "scaled about the origin, then moved");
                assert_eq!(imported[0].common.layer, "WALLS");
            }
            k => panic!("expected the line, got {k:?}"),
        }
        let names: Vec<String> =
            imported.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.block.clone()) } else { None }).collect();
        assert_eq!(names, ["PART", "NEW", "*U2"], "same-named blocks keep ours; generated ones get a new name");
        let radius = |n: &str| match d.block(n).and_then(|b| b.entities.iter().next().map(|e| e.kind.clone())) {
            Some(EntityKind::Circle(c)) => c.radius,
            _ => 0.0,
        };
        assert_eq!((radius("PART"), radius("NEW"), radius("*U1"), radius("*U2")), (5.0, 2.0, 6.0, 3.0));
        assert_eq!(s.selection().len(), 4);
        s.execute("undo", &json!({})).unwrap();

        // The JSON form checks its parameters before reading anything.
        our_hooks();
        for p in [json!({}), json!({ "data": "%%" }), json!({ "data": "", "scale": 0 }), json!({ "data": "", "at": "x" })] {
            assert!(s.execute("import", &p).is_err(), "{p}");
        }
    }

    /// IMPORT keeps the source's coordinates, so a drawing far from the view landed off screen
    /// and left the canvas blank, with no sign of what was added (#2174). The view now moves to
    /// the imported objects when none of them is in view, and stays when some of them are.
    #[test]
    fn import_brings_its_objects_into_view_when_none_of_them_is_in_it() {
        let from = |a: (f64, f64), b: (f64, f64)| {
            let mut src = Drawing::new_imperial();
            src.add(&Space::Model, Common::default(), line(a, b)).unwrap();
            src
        };
        let start = |twist: f64| {
            let mut s = session();
            s.viewport_px = (1500.0, 1000.0);
            s.state_mut().unwrap().set_view_quiet(crate::View { center: Vec2::new(50.0, 25.0), height: 60.0, twist });
            s
        };
        // Whether the view shows all of box `b`: both as they sit on the screen, turned by the
        // view's twist, the view over the 3:2 drawing area above.
        let shows = |s: &Session, b: Bounds2| {
            let v = s.state().unwrap().view();
            let c = v.center.rotate(v.twist);
            let half = Vec2::new(v.height * 1.5, v.height) * 0.5;
            Bounds2::new(c - half, c + half).contains_box(&Bounds2::from_points(b.corners().map(|p| p.rotate(v.twist))))
        };

        // Far from the view: the view moves to show all of it.
        let mut s = start(0.0);
        let far = Bounds2::new(Vec2::new(-3280.0, 6950.0), Vec2::new(-3215.0, 6963.0));
        let r = import_drawing(&mut s, &from((-3280.0, 6950.0), (-3215.0, 6963.0)), Vec2::ZERO, 1.0, "far.dxf").unwrap();
        assert_eq!(r["zoomed"], true);
        assert!(shows(&s, far), "the view {:?} shows {far:?}", s.state().unwrap().view());

        // Partly in view already: the view stays.
        let mut s = start(0.0);
        let before = s.state().unwrap().view();
        let r = import_drawing(&mut s, &from((90.0, 0.0), (900.0, 0.0)), Vec2::ZERO, 1.0, "near.dxf").unwrap();
        assert_eq!((r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(false), before));

        // In view only as a turned view sees it: 35 above the centre is past the top of the
        // plain view (30 up), but a quarter turn lays it across, within 45 of the centre.
        let mut s = start(std::f64::consts::FRAC_PI_2);
        let before = s.state().unwrap().view();
        let r = import_drawing(&mut s, &from((50.0, 60.0), (50.0, 62.0)), Vec2::ZERO, 1.0, "turned.dxf").unwrap();
        assert_eq!((r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(false), before));

        // Out of view as a turned view sees it: a line across, 75 below the centre, which the
        // quarter turn stands upright 75 to the side, past the 45 the view reaches. Taken
        // unturned, its length of 100 would reach into the view.
        let mut s = start(std::f64::consts::FRAC_PI_2);
        let r = import_drawing(&mut s, &from((0.0, -50.0), (100.0, -50.0)), Vec2::ZERO, 1.0, "across.dxf").unwrap();
        let across = Bounds2::new(Vec2::new(0.0, -50.0), Vec2::new(100.0, -50.0));
        assert_eq!(r["zoomed"], true);
        assert!(shows(&s, across), "the view {:?} shows {across:?}", s.state().unwrap().view());

        // One object on each side of the view: together their box covers it, but neither is in
        // it, so the view moves to show both.
        let mut s = start(0.0);
        let mut src = from((-1000.0, -1000.0), (-990.0, -990.0));
        src.add(&Space::Model, Common::default(), line((1000.0, 1000.0), (1010.0, 1010.0))).unwrap();
        let r = import_drawing(&mut s, &src, Vec2::ZERO, 1.0, "apart.dxf").unwrap();
        let both = Bounds2::new(Vec2::new(-1000.0, -1000.0), Vec2::new(1010.0, 1010.0));
        assert_eq!(r["zoomed"], true);
        assert!(shows(&s, both), "the view {:?} shows {both:?}", s.state().unwrap().view());

        // A lone point far away, which has no size to fit, is centred at the same zoom.
        let mut s = start(0.0);
        let before = s.state().unwrap().view();
        let mut src = Drawing::new_imperial();
        let at = Vec2::new(-3000.0, 7000.0);
        let point = cadcraft_doc::Point { p: Vec3::new(at.x, at.y, 0.0), angle: 0.0 };
        src.add(&Space::Model, Common::default(), EntityKind::Point(point)).unwrap();
        let r = import_drawing(&mut s, &src, Vec2::ZERO, 1.0, "point.dxf").unwrap();
        let v = s.state().unwrap().view();
        assert_eq!((r["zoomed"].as_bool(), v.center, v.height), (Some(true), at, before.height));

        // Objects on a frozen layer are not drawn, and ZOOM Extents leaves them out: the view
        // does not move to them.
        let mut s = start(0.0);
        let before = s.state().unwrap().view();
        let mut src = Drawing::new_imperial();
        let mut frozen = cadcraft_doc::Layer::new("FROZEN");
        frozen.frozen = true;
        src.layers.push(frozen);
        let on_frozen = Common { layer: "FROZEN".into(), ..Common::default() };
        src.add(&Space::Model, on_frozen, line((-3280.0, 6950.0), (-3215.0, 6963.0))).unwrap();
        let r = import_drawing(&mut s, &src, Vec2::ZERO, 1.0, "frozen.dxf").unwrap();
        assert_eq!((r["imported"].as_u64(), r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(1), Some(false), before));

        // Objects out to the limits of a number, which no view can hold with a margin around
        // them, leave the view where it was, and the result says so.
        let mut s = start(0.0);
        let before = s.state().unwrap().view();
        let r = import_drawing(&mut s, &from((-f64::MAX, 1e300), (f64::MAX, 1e300)), Vec2::ZERO, 1.0, "huge.dxf").unwrap();
        assert_eq!((r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(false), before));
        // The same in a view turned an eighth of a turn, and objects whose box with its margin
        // still fits in a number but whose corners, turned, don't: turning loses corners to the
        // overflow, and what is left is not the objects' box (review of #3792).
        let turned = [((-f64::MAX, 1e300), (f64::MAX, 1e300)), ((1.2e308, 1.3e308), (1.3e308, 1.3e308))].map(|(a, b)| {
            let mut s = start(std::f64::consts::FRAC_PI_4);
            let before = s.state().unwrap().view();
            let r = import_drawing(&mut s, &from(a, b), Vec2::ZERO, 1.0, "huge.dxf").unwrap();
            (r["zoomed"].as_bool(), s.state().unwrap().view() == before)
        });
        assert_eq!(turned, [(Some(false), true); 2]);
        // Objects whose box fits, on a canvas so narrow (1 pixel wide, 1000 high) that the view
        // holding their width would be taller than any number: the view is refused, stays, and
        // the result says so.
        let mut s = start(0.0);
        s.viewport_px = (1.0, 1000.0);
        let before = s.state().unwrap().view();
        let r = import_drawing(&mut s, &from((1e306, 0.0), (2e306, 0.0)), Vec2::ZERO, 1.0, "wide.dxf").unwrap();
        assert_eq!((r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(false), before));

        // Through a layout viewport the view is the viewport's, which is part of the drawing.
        let mut s = start(0.0);
        s.execute("layout.new", &json!({ "name": "L" })).unwrap();
        s.execute("layout.set", &json!({ "name": "L" })).unwrap();
        s.execute("mspace", &json!({})).unwrap();
        let before = s.state().unwrap().view();
        let r = import_drawing(&mut s, &from((-3280.0, 6950.0), (-3215.0, 6963.0)), Vec2::ZERO, 1.0, "far.dxf").unwrap();
        assert_eq!((r["zoomed"].as_bool(), s.state().unwrap().view()), (Some(false), before));
    }

    /// A view turned an eighth of a turn covers a diamond of the world. A box beside the diamond
    /// can still overlap the square that encloses the diamond, so judging by that square left such
    /// an import off screen (review of #3792).
    #[test]
    fn import_beside_a_turned_view_is_brought_into_view() {
        // A square view of height 2 centred on (10, 5); the line's ends are given from that centre.
        let import = |a: (f64, f64), b: (f64, f64)| {
            let mut s = session();
            s.viewport_px = (1000.0, 1000.0);
            let v = crate::View { center: Vec2::new(10.0, 5.0), height: 2.0, twist: std::f64::consts::FRAC_PI_4 };
            s.state_mut().unwrap().set_view_quiet(v);
            let mut src = Drawing::new_imperial();
            src.add(&Space::Model, Common::default(), line((a.0 + 10.0, a.1 + 5.0), (b.0 + 10.0, b.1 + 5.0))).unwrap();
            let r = import_drawing(&mut s, &src, Vec2::ZERO, 1.0, "turned.dxf").unwrap();
            (r["zoomed"].as_bool(), s.state().unwrap().view() != v)
        };
        // From its centre the view shows |x| + |y| <= 1.41 of the world, so it reaches x = 1.41
        // at most. A box from x = 1.6 is beside it, though the turned box's own enclosure on the
        // screen overlaps the view.
        assert_eq!(import((1.6, -1.0), (3.0, 1.0)), (Some(true), true));
        // A box from x = 1.2 holds (1.2, 0), inside the view near its corner: the view stays.
        assert_eq!(import((1.2, -0.2), (2.5, 0.2)), (Some(false), false));
        // A line across from (0, 1.2), inside the view: on the screen it runs up at an eighth of
        // a turn, and only its box turned with it there reaches the view.
        assert_eq!(import((0.0, 1.2), (3.0, 1.2)), (Some(false), false));
    }

    #[test]
    fn preview_draws_the_sheet_as_it_plots() {
        let mut s = session();
        let r = s.execute("preview", &json!({ "width": 400 })).unwrap();
        assert_eq!((r["layout"].as_str(), r["width"].as_u64()), (Some("Model"), Some(400)));
        // Model space plots on ANSI A landscape in an imperial drawing.
        assert_eq!(r["height"], 309);
        let png = base64_decode(r["data"].as_str().unwrap()).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert_eq!(png.get(16..24), Some(&[0, 0, 1, 144, 0, 0, 1, 53][..]), "IHDR is 400 x 309");
        let r = s.execute("preview", &json!({ "layout": "layout1", "paper": "A4", "landscape": true, "width": 600 })).unwrap();
        assert_eq!((r["layout"].as_str(), r["width"].as_u64(), r["height"].as_u64()), (Some("Layout1"), Some(600), Some(424)));
        assert_eq!(r["paper"], "ISO A4 (210.00 x 297.00 MM)");
        // The bare B5 is the ISO size it always was; the JIS sheet needs its explicit name, and the
        // Japanese postcards resolve by their names and their Japanese spelling.
        let r = s.execute("preview", &json!({ "layout": "layout1", "paper": "B5", "landscape": false, "width": 400 })).unwrap();
        assert_eq!(r["paper"], "ISO B5 (176.00 x 250.00 MM)");
        assert_eq!((r["width"].as_u64(), r["height"].as_u64()), (Some(400), Some(568)));
        let r = s.execute("preview", &json!({ "layout": "layout1", "paper": "B5 (JIS)", "landscape": false, "width": 400 })).unwrap();
        assert_eq!(r["paper"], "JIS B5 (182.00 x 257.00 MM)");
        assert_eq!((r["width"].as_u64(), r["height"].as_u64()), (Some(400), Some(565)));
        let r = s.execute("preview", &json!({ "layout": "layout1", "paper": "はがき", "landscape": false, "width": 200 })).unwrap();
        assert_eq!(r["paper"], "Japanese Postcard (100.00 x 148.00 MM)");
        assert_eq!(r["height"], 296);
        assert!(s.execute("preview", &json!({ "layout": "Nope" })).is_err());
        assert!(s.execute("preview", &json!({ "paper": "Nope" })).is_err());
        for p in [json!({ "scale": -1, "fit": false }), json!({ "scale": 1e-300, "fit": false }), json!({ "width": -5 }), json!({ "width": 1e30 })] {
            let _ = s.execute("preview", &p);
        }
    }

    #[test]
    fn preview_applies_an_explicit_layout_scale() {
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[1.0, 1.0], [5.0, 1.0]] })).unwrap();
        let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
        let default = png(&mut s, json!({ "layout": "Layout1", "width": 200 }));
        assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 200, "fit": false, "scale": 1 })), default, "scale 1 is the 1:1 default");
        assert_ne!(png(&mut s, json!({ "layout": "Layout1", "width": 200, "fit": false, "scale": 0.5 })), default, "scale 0.5 is not 1:1");
    }

    /// A layout's saved page setup (plot window, scale to fit) shapes its preview by default, as
    /// it shapes the PDF; `fit: false` still gives the plain 1:1 sheet (#2493).
    #[test]
    fn preview_uses_the_layouts_saved_page_setup_by_default() {
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[20.0, 5.0], [836.0, 589.0]] })).unwrap();
        s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [0, 0, 0, 0] })).unwrap();
        let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
        let unsaved = png(&mut s, json!({ "layout": "Layout1", "width": 200 }));
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        page.plot_area = "window".into();
        page.plot_window = [20.0, 5.0, 836.0, 589.0];
        page.scale_to_fit = true;
        let saved = png(&mut s, json!({ "layout": "Layout1", "width": 200 }));
        assert_ne!(saved, unsaved, "the saved window and scale to fit change the preview");
        assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 200, "fit": false })), unsaved, "fit: false is the plain 1:1 sheet");
    }

    /// With a saved plot window the preview follows the page setup's centring (fitted or not) and an
    /// explicit `scale` beats a saved scale to fit, as in the PDF.
    /// A placed saved window shows only inside the printable area, as the PDF and PNG plots clip it:
    /// geometry in the margin leaves the preview unchanged.
    #[test]
    fn preview_clips_a_saved_window_to_the_printable_area() {
        let build = |margin_line: bool| {
            let mut s = Session::new();
            s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
            s.execute("line", &json!({ "points": [[0.0, 30.0], [100.0, 30.0]] })).unwrap();
            if margin_line {
                s.execute("line", &json!({ "points": [[-3.0, 0.0], [-3.0, 60.0]] })).unwrap();
            }
            s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10] })).unwrap();
            let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
            page.plot_area = "window".into();
            page.plot_window = [0.0, 0.0, 100.0, 60.0];
            page.scale_to_fit = true;
            page.center = true;
            s.execute("preview", &json!({ "layout": "Layout1", "width": 600 })).unwrap()["data"].as_str().unwrap_or_default().to_string()
        };
        assert_eq!(build(true), build(false), "a line in the margin is clipped away");
    }

    /// A saved window shows only what lies inside it, even where its shape leaves printable paper
    /// beside it (#3087): the window (0,0)-(60,100) fitted on A4 landscape is 114 mm wide, and a
    /// line 10 units left of it would land inside the printable area.
    #[test]
    fn preview_clips_a_saved_window_to_the_window() {
        let build = |outside_line: bool| {
            let mut s = Session::new();
            s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
            s.execute("line", &json!({ "points": [[0.0, 50.0], [60.0, 50.0]] })).unwrap();
            if outside_line {
                s.execute("line", &json!({ "points": [[-10.0, 0.0], [-10.0, 100.0]] })).unwrap();
            }
            s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10] })).unwrap();
            let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
            page.plot_area = "window".into();
            page.plot_window = [0.0, 0.0, 60.0, 100.0];
            page.scale_to_fit = true;
            page.center = true;
            s.execute("preview", &json!({ "layout": "Layout1", "width": 600 })).unwrap()["data"].as_str().unwrap_or_default().to_string()
        };
        assert_eq!(build(true), build(false), "a line beside the window is clipped away");
    }

    /// With fit to paper off the preview of a saved window is cut to the window too (#3858): the
    /// window (0,0)-(100,20) at 1:2 is 50 x 10 mm in the middle of the sheet, and a line 40 units
    /// left of it and one 30 units above it would both land on printable paper.
    #[test]
    fn preview_clips_a_saved_window_at_a_fixed_scale() {
        let build = |outside_lines: bool| {
            let mut s = Session::new();
            s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
            s.execute("line", &json!({ "points": [[0.0, 10.0], [100.0, 10.0]] })).unwrap();
            if outside_lines {
                s.execute("line", &json!({ "points": [[-40.0, 0.0], [-40.0, 60.0]] })).unwrap();
                s.execute("line", &json!({ "points": [[0.0, 50.0], [100.0, 50.0]] })).unwrap();
            }
            s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10] })).unwrap();
            let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
            page.plot_area = "window".into();
            page.plot_window = [0.0, 0.0, 100.0, 20.0];
            page.center = true;
            let call = json!({ "layout": "Layout1", "width": 600, "fit": false, "scale": 0.5 });
            s.execute("preview", &call).unwrap()["data"].as_str().unwrap_or_default().to_string()
        };
        assert_eq!(build(true), build(false), "lines beside and above the window are clipped away");
    }

    /// On a tall sheet the height cap makes the view scale and centre the sheet in the image; the
    /// printable clip must follow it, so ink in the margin is still blanked.
    #[test]
    fn preview_clip_follows_the_view_when_the_height_cap_applies() {
        let build = |margin_line: bool| {
            let mut s = Session::new();
            s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
            s.execute("line", &json!({ "points": [[0.0, 50.0], [100.0, 50.0]] })).unwrap();
            if margin_line {
                s.execute("line", &json!({ "points": [[-2.6, 0.0], [-2.6, 100.0]] })).unwrap();
            }
            s.execute("pagesetup", &json!({ "layout": "Layout1", "margins": [10, 10, 10, 10] })).unwrap();
            let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
            page.width_mm = 210.0;
            page.height_mm = 1200.0;
            page.landscape = false;
            page.plot_area = "window".into();
            page.plot_window = [0.0, 0.0, 100.0, 100.0];
            page.scale_to_fit = true;
            page.center = true;
            s.execute("preview", &json!({ "layout": "Layout1", "width": 1000 })).unwrap()["data"].as_str().unwrap_or_default().to_string()
        };
        assert_eq!(build(true), build(false), "a line in the margin is clipped away on a tall sheet");
    }

    /// Hostile saved setups (a degenerate or far-away window, a scale of 0 or not finite) fall back
    /// to the plain preview and never panic, and a layout with no saved setup previews exactly as
    /// the plain 1:1 sheet does.
    #[test]
    fn preview_survives_hostile_saved_setups_and_default_is_unchanged() {
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[20.0, 5.0], [200.0, 100.0]] })).unwrap();
        s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true })).unwrap();
        let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
        let call = json!({ "layout": "Layout1", "width": 200 });
        let plain = png(&mut s, json!({ "layout": "Layout1", "width": 200, "fit": false }));
        assert_eq!(png(&mut s, call.clone()), plain, "no saved setup: the default preview is the plain sheet");
        let set = |s: &mut Session, window: [f64; 4], scale: f64, fit: bool| {
            let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
            page.plot_area = "window".into();
            page.plot_window = window;
            page.scale = scale;
            page.scale_to_fit = fit;
        };
        let good = [0.0, 0.0, 100.0, 60.0];
        let (nan, inf) = (f64::NAN, f64::INFINITY);
        for window in [[5.0, 5.0, 5.0, 40.0], [5.0, 5.0, 40.0, 5.0], [nan, 0.0, 10.0, 10.0], [0.0, 0.0, inf, 10.0]] {
            set(&mut s, window, 1.0, true);
            assert_eq!(png(&mut s, call.clone()), plain, "{window:?}: a degenerate window changes nothing");
        }
        for scale in [0.0, -2.0, nan, inf] {
            set(&mut s, good, scale, false);
            let _ = png(&mut s, call.clone());
            set(&mut s, [5.0, 5.0, 5.0, 40.0], scale, false);
            assert_eq!(png(&mut s, call.clone()), plain, "{scale}: an unusable saved scale is ignored");
        }
        set(&mut s, [1e9, 1e9, 1e9 + 10.0, 1e9 + 10.0], 1.0, true);
        let _ = png(&mut s, call.clone());
        set(&mut s, [-1e300, -1e300, 1e300, 1e300], 1.0, true);
        let _ = png(&mut s, call.clone());
    }

    /// A saved extents plot area follows the page setup's centring and plot offset in the preview,
    /// as in the PDF and PNG plots (#3821), and the plain 1:1 sheet does not.
    #[test]
    fn preview_places_saved_extents_by_the_centre_flag_and_the_plot_offset() {
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[0.0, 0.0], [100.0, 0.0]] })).unwrap();
        s.execute("line", &json!({ "points": [[0.0, 0.0], [0.0, 60.0]] })).unwrap();
        s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10] })).unwrap();
        let setup = |s: &mut Session, area: &str, center: bool, offset: [f64; 2]| {
            let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
            page.plot_area = area.into();
            page.center = center;
            page.plot_offset = offset;
        };
        let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
        let call = json!({ "layout": "Layout1", "width": 300 });
        setup(&mut s, "layout", false, [0.0; 2]);
        let sheet = png(&mut s, call.clone());
        setup(&mut s, "extents", true, [0.0; 2]);
        let centred = png(&mut s, call.clone());
        setup(&mut s, "extents", false, [0.0; 2]);
        let corner = png(&mut s, call.clone());
        setup(&mut s, "extents", false, [20.0, 15.0]);
        let offset = png(&mut s, call.clone());
        assert_ne!(centred, sheet, "centred extents leave the sheet origin");
        assert_ne!(centred, corner, "the centre flag decides");
        assert_ne!(corner, offset, "the plot offset moves the extents");
        assert_ne!(corner, sheet, "the printable corner is not the sheet corner");
        setup(&mut s, "extents", true, [20.0, 15.0]);
        assert_eq!(png(&mut s, call.clone()), centred, "the plot offset is ignored while centred");
        assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "fit": false })), sheet, "fit: false is the plain sheet");
        // A scale that is no positive number is no scale: still the plain sheet, as in the PDF.
        for bad in [json!(null), json!(0), json!(-2), json!("1:2")] {
            let got = png(&mut s, json!({ "layout": "Layout1", "width": 300, "fit": false, "scale": bad }));
            assert_eq!(got, sheet, "fit: false with scale {bad}");
        }
        assert_ne!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "fit": false, "scale": 1 })), sheet, "an explicit scale 1 is placed");
    }

    /// A saved offset the plots refuse counts as none as a pair, and the call's own `center` and
    /// `offset` win over the saved ones, as in the PDF and PNG plots (#3821).
    #[test]
    fn preview_takes_the_offset_as_a_pair_and_the_calls_centre_and_offset_over_the_saved_ones() {
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[0.0, 0.0], [100.0, 0.0]] })).unwrap();
        s.execute("line", &json!({ "points": [[0.0, 0.0], [0.0, 60.0]] })).unwrap();
        s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10] })).unwrap();
        let setup = |s: &mut Session, center: bool, offset: [f64; 2]| {
            let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
            page.plot_area = "extents".into();
            page.center = center;
            page.plot_offset = offset;
        };
        let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
        let call = json!({ "layout": "Layout1", "width": 300 });
        setup(&mut s, false, [0.0; 2]);
        let corner = png(&mut s, call.clone());
        // One bad value drops the whole pair, not that value only.
        setup(&mut s, false, [5.0, 1e12]);
        assert_eq!(png(&mut s, call.clone()), corner, "a pair with a bad value is no offset");
        setup(&mut s, false, [f64::NAN, 15.0]);
        assert_eq!(png(&mut s, call.clone()), corner);
        // The call's offset and centring beat the saved ones.
        setup(&mut s, false, [20.0, 15.0]);
        let saved = png(&mut s, call.clone());
        assert_ne!(saved, corner);
        assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "offset": [0, 0] })), corner, "the call's offset");
        setup(&mut s, true, [0.0; 2]);
        let centred = png(&mut s, call.clone());
        assert_eq!(
            png(&mut s, json!({ "layout": "Layout1", "width": 300, "center": false, "offset": [20, 15] })),
            saved,
            "the call's centring and offset"
        );
        setup(&mut s, false, [20.0, 15.0]);
        assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "center": true })), centred, "the call's centring");
        assert!(centred != saved && centred != corner, "centring moves the extents");
        // An offset alone beats the saved centring; `center: true` keeps it.
        setup(&mut s, true, [0.0; 2]);
        assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "offset": [20, 15] })), saved, "an offset without center");
        assert_eq!(png(&mut s, json!({ "layout": "Layout1", "width": 300, "center": true, "offset": [20, 15] })), centred, "center: true");
        // A malformed offset is refused as a plot refuses it.
        for bad in [json!([1]), json!([1, 2, 3]), json!([null, 0]), json!([100_001, 0]), json!(null), json!("1,2")] {
            let r = s.execute("preview", &json!({ "layout": "Layout1", "width": 300, "offset": bad }));
            assert!(r.is_err(), "offset {bad}");
        }
    }

    #[test]
    fn preview_honours_saved_centering_and_an_explicit_scale() {
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[20.0, 5.0], [836.0, 589.0]] })).unwrap();
        s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": "A4", "landscape": true, "margins": [0, 0, 0, 0] })).unwrap();
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        page.plot_area = "window".into();
        page.plot_window = [20.0, 5.0, 400.0, 200.0];
        page.scale_to_fit = true;
        let png = |s: &mut Session, p: Value| s.execute("preview", &p).unwrap()["data"].as_str().unwrap_or_default().to_string();
        let set_center = |s: &mut Session, c: bool| s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page.center = c;
        set_center(&mut s, true);
        let centred = png(&mut s, json!({ "layout": "Layout1", "width": 200 }));
        set_center(&mut s, false);
        // The window is fitted by width, so only the other axis shows where it sits.
        let corner = png(&mut s, json!({ "layout": "Layout1", "width": 200 }));
        assert_ne!(corner, centred, "a saved centre: false puts the fitted window at the printable corner");
        let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        page.center = true;
        let by_scale = png(&mut s, json!({ "layout": "Layout1", "width": 200, "scale": 0.5 }));
        assert_ne!(by_scale, centred, "an explicit scale is not the fitted plot");
        assert_eq!(
            by_scale,
            png(&mut s, json!({ "layout": "Layout1", "width": 200, "fit": false, "scale": 0.5 })),
            "scale decides, not the saved fit"
        );
    }
    #[test]
    fn pdfbook_collects_frames_into_one_pdf_per_row() {
        our_hooks();
        if io().and_then(|h| h.plot).is_none() {
            return;
        }
        let mut s = Session::new();
        // Row 1 (y = 0): A4, A3 landscape (drawn right to left); row 2 (y = 400): one A4; a stray rectangle.
        for c in ["pline 210,0 420,0 420,297 210,297 c", "pline 0,0 210,0 210,297 0,297 c", "pline 420,0 840,0 840,297 420,297 c"] {
            s.cmdline(c).unwrap();
            s.cmdline("").unwrap();
        }
        s.cmdline("pline 0,400 210,400 210,697 0,697 c").unwrap();
        s.cmdline("").unwrap();
        s.cmdline("pline 0,900 50,900 50,950 0,950 c").unwrap();
        s.cmdline("").unwrap();
        // `a^b.pdf` names one book per row, both in the folder of the path.
        let dir = crate::temp_dir::TempDir::new("pdfbook");
        let r = s.execute("pdfbook", &json!({ "path": dir.path_str("a^b.pdf") }));
        let r = r.unwrap();
        let books = r["books"].as_array().unwrap();
        assert_eq!(books.len(), 2);
        assert_eq!(books[0]["pages"], 3);
        assert_eq!(books[1]["pages"], 1);
        let first = dir.join("a.pdf");
        let text = String::from_utf8(std::fs::read(&first).unwrap()).unwrap();
        let (a4, a3) = (text.find("ISO A4").unwrap(), text.find("ISO A3").unwrap());
        assert!(a4 < a3, "frames go left to right: {text}");
        assert!(text.contains("\"landscape\":true"));
        assert!(dir.join("b.pdf").is_file(), "the second row's book is written beside the first");
        // No frames: an error, not a panic.
        assert!(Session::new().execute("pdfbook", &json!({})).is_err());
    }

    /// Close a rectangle polyline in the model space of `s`.
    fn frame(s: &mut Session, x0: f64, y0: f64, x1: f64, y1: f64) {
        s.cmdline(&format!("pline {x0},{y0} {x1},{y0} {x1},{y1} {x0},{y1} c")).unwrap();
        s.cmdline("").unwrap();
    }

    #[test]
    fn exact_frame_search_matches_either_orientation_on_a_standard_paper() {
        let mut s = Session::new();
        // Portrait A4, landscape A3 (drawn 420 x 297) and portrait A3 (297 x 420), then a
        // 500 x 400 rectangle (not the frame height) and a 500 x 297 rectangle of the frame
        // height on no standard paper.
        frame(&mut s, 0.0, 0.0, 210.0, 297.0);
        frame(&mut s, 420.0, 0.0, 840.0, 297.0);
        frame(&mut s, 0.0, 400.0, 297.0, 820.0);
        frame(&mut s, 0.0, 900.0, 500.0, 1300.0);
        frame(&mut s, 0.0, 1400.0, 500.0, 1697.0);
        let (books, skipped) = frame_books(s.doc().unwrap(), 297.0, 1.0);
        let frames: Vec<&Frame> = books.iter().flatten().collect();
        assert_eq!(frames.len(), 3, "the 500 x 400 and 500 x 297 rectangles are not frames");
        assert_eq!(skipped, 1, "the exact search counts only a frame of the frame height on no paper");
        let papers: Vec<(&str, bool)> = frames.iter().map(|f| (f.paper, f.landscape)).collect();
        assert_eq!(papers[0], ("ISO A4 (210.00 x 297.00 MM)", false));
        assert_eq!(papers[1], ("ISO A3 (297.00 x 420.00 MM)", true));
        assert_eq!(frames[1].window.min.x, 420.0, "frames in a row run left to right");
    }

    #[test]
    fn flexible_frame_search_accepts_other_rectangles_but_respects_size_limits() {
        let mut s = Session::new();
        frame(&mut s, 0.0, 0.0, 210.0, 297.0);
        frame(&mut s, 0.0, 500.0, 500.0, 1000.0);
        frame(&mut s, 0.0, 1200.0, 20.0, 1220.0);
        let (books, skipped) = crate::cmd::exchange::frame_books_with_options(s.doc().unwrap(), FrameFindOptions::flexible(1.0));
        let frames: Vec<&Frame> = books.iter().flatten().collect();
        assert_eq!(frames.len(), 2, "the 20 mm square is below the minimum size");
        assert_eq!(skipped, 1);
        assert!(!frames.iter().any(|f| f.paper == "Unknown"));
        // A square 500 x 500 mm with a tight aspect tolerance matches no paper; it is still a frame.
        let mut s = Session::new();
        frame(&mut s, 0.0, 0.0, 500.0, 500.0);
        let opts = FrameFindOptions { aspect_tolerance: 0.05, ..FrameFindOptions::flexible(1.0) };
        let (books, _) = crate::cmd::exchange::frame_books_with_options(s.doc().unwrap(), opts);
        let found: Vec<&Frame> = books.iter().flatten().collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].paper, "Unknown");
        // Without aspect matching, a non-paper rectangle is reported as Custom.
        let opts = FrameFindOptions { aspect_tolerance: 0.0, ..FrameFindOptions::flexible(1.0) };
        let (books, _) = crate::cmd::exchange::frame_books_with_options(s.doc().unwrap(), opts);
        assert_eq!(books.iter().flatten().next().map(|f| f.paper), Some("Custom"));
    }

    #[test]
    fn flexible_frame_search_rejects_non_rectangles() {
        let mut s = Session::new();
        // A closed triangle and a rotated square (four vertices, but its edges are not along the
        // axes) are no sheet frames; the axis-aligned rectangle beside them is.
        s.cmdline("pline 0,0 200,0 0,200 c").unwrap();
        s.cmdline("").unwrap();
        s.cmdline("pline 300,0 400,100 300,200 200,100 c").unwrap();
        s.cmdline("").unwrap();
        frame(&mut s, 500.0, 0.0, 710.0, 297.0);
        let (books, skipped) = frame_books_with_options(s.doc().unwrap(), FrameFindOptions::flexible(1.0));
        let frames: Vec<&Frame> = books.iter().flatten().collect();
        assert_eq!(frames.len(), 1, "only the rectangle is a frame");
        assert_eq!(skipped, 2, "the triangle and the rotated square are skipped");
    }

    #[test]
    fn flexible_frame_search_counts_geometric_corners_not_stored_vertices() {
        let mut s = Session::new();
        // PLINE keeps the redundant collinear vertex at (105, 0): still a four-corner A4 frame.
        s.cmdline("pline 0,0 105,0 210,0 210,297 0,297 c").unwrap();
        s.cmdline("").unwrap();
        let (books, skipped) = frame_books_with_options(s.doc().unwrap(), FrameFindOptions::flexible(1.0));
        let frames: Vec<&Frame> = books.iter().flatten().collect();
        assert_eq!(frames.len(), 1, "the subdivided rectangle is a frame");
        assert_eq!(skipped, 0);
        assert_eq!(frames[0].paper, "ISO A4 (210.00 x 297.00 MM)");
        // A four-vertex rectangle with a curved (bulge) edge is still rejected.
        let mut s = Session::new();
        let vertices = [(0.0, 0.0, 0.5), (210.0, 0.0, 0.0), (210.0, 297.0, 0.0), (0.0, 297.0, 0.0)]
            .into_iter()
            .map(|(x, y, bulge)| cadcraft_geom::PolyVertex { p: Vec2::new(x, y), bulge, start_width: 0.0, end_width: 0.0 })
            .collect();
        s.doc_mut()
            .unwrap()
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices, closed: true, const_width: 0.0, elevation: 0.0, plinegen: false }),
            )
            .unwrap();
        let (books, skipped) = frame_books_with_options(s.doc().unwrap(), FrameFindOptions::flexible(1.0));
        assert_eq!(books.iter().flatten().count(), 0, "a curved edge is no rectangle");
        assert_eq!(skipped, 1);
    }

    #[test]
    fn flexible_frame_search_takes_the_closest_paper_aspect() {
        // 220 x 280 mm: A0's aspect is within 30 % (the old first match took A0), but ANSI A is
        // much closer. The same frame turned landscape takes ANSI A landscape.
        let mut s = Session::new();
        frame(&mut s, 0.0, 0.0, 220.0, 280.0);
        let (books, _) = frame_books_with_options(s.doc().unwrap(), FrameFindOptions::flexible(1.0));
        let f = books.iter().flatten().next().unwrap();
        assert!(f.paper.starts_with("ANSI A"), "closest aspect, got {}", f.paper);
        assert!(!f.landscape);
        let mut s = Session::new();
        frame(&mut s, 0.0, 0.0, 280.0, 220.0);
        let (books, _) = frame_books_with_options(s.doc().unwrap(), FrameFindOptions::flexible(1.0));
        let f = books.iter().flatten().next().unwrap();
        assert!(f.paper.starts_with("ANSI A"), "closest aspect, got {}", f.paper);
        assert!(f.landscape);
    }

    #[test]
    fn frame_size_limits_bound_what_counts_as_a_frame() {
        let mut s = Session::new();
        frame(&mut s, 0.0, 0.0, 210.0, 297.0);
        frame(&mut s, 420.0, 0.0, 840.0, 297.0);
        let base = FrameFindOptions::flexible(1.0);
        let (books, _) = frame_books_with_options(s.doc().unwrap(), FrameFindOptions { max_size_mm: 300.0, ..base.clone() });
        assert_eq!(books.iter().flatten().count(), 1, "the 420 mm wide A3 is over the maximum");
        assert_eq!(books[0][0].paper, "ISO A4 (210.00 x 297.00 MM)");
        let (books, skipped) = frame_books_with_options(s.doc().unwrap(), FrameFindOptions { min_size_mm: 250.0, ..base });
        assert_eq!(books.iter().flatten().count(), 1, "the 210 mm wide A4 is under the minimum");
        assert_eq!(books[0][0].paper, "ISO A3 (297.00 x 420.00 MM)");
        assert_eq!(skipped, 1);
        // The exact search keeps its old count: a size limit rejects without counting skipped.
        let exact = FrameFindOptions { min_size_mm: 250.0, ..FrameFindOptions::exact(297.0, 1.0) };
        let (books, skipped) = frame_books_with_options(s.doc().unwrap(), exact);
        assert_eq!(books.iter().flatten().count(), 1);
        assert_eq!(skipped, 0);
    }

    #[test]
    fn frame_size_options_keep_zero_as_an_unbounded_limit() {
        let mut s = Session::new();
        frame(&mut s, 0.0, 0.0, 20.0, 20.0);
        frame(&mut s, 0.0, 100.0, 2500.0, 900.0);
        // Defaults: the 20 mm square is under minSize 50 and the 2500 mm frame is over maxSize 2000.
        let r = s.execute("multiplot", &json!({ "findAll": true })).unwrap();
        assert_eq!(r["frames"].as_array().unwrap().len(), 0);
        // minSize 0 is no lower bound; maxSize 0 is no upper bound.
        let r = s.execute("multiplot", &json!({ "findAll": true, "minSize": 0 })).unwrap();
        assert_eq!(r["frames"].as_array().unwrap().len(), 1);
        let r = s.execute("multiplot", &json!({ "findAll": true, "minSize": 0, "maxSize": 0 })).unwrap();
        assert_eq!(r["frames"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn pdfbook_gives_fallback_frames_their_measured_size() {
        if !our_hooks() {
            return;
        }
        let mut s = Session::new();
        // Two frames on no standard paper at aspectTolerance 0: a 500 x 500 square and a
        // 500 x 100 landscape rectangle.
        frame(&mut s, 0.0, 0.0, 500.0, 500.0);
        frame(&mut s, 0.0, 600.0, 500.0, 700.0);
        let r = s.execute("pdfbook", &json!({ "findAll": true, "aspectTolerance": 0 })).unwrap();
        let books = r["books"].as_array().unwrap();
        assert_eq!(books.len(), 2);
        let opts = |i: usize| String::from_utf8(base64_decode(books[i]["data"].as_str().unwrap()).unwrap()).unwrap();
        let square = opts(0);
        assert!(square.contains("\"width\":500.0") && square.contains("\"height\":500.0"), "{square}");
        assert!(!square.contains("\"paper\":\"Custom\"") && !square.contains("\"paper\":\"Unknown\""), "{square}");
        let wide = opts(1);
        assert!(wide.contains("\"width\":100.0") && wide.contains("\"height\":500.0") && wide.contains("\"landscape\":true"), "{wide}");
    }

    #[test]
    fn multiplot_reports_the_frames_its_search_finds() {
        let mut s = Session::new();
        frame(&mut s, 0.0, 0.0, 500.0, 400.0);
        let r = s.execute("multiplot", &json!({})).unwrap();
        assert_eq!(r["frames"].as_array().unwrap().len(), 0, "500 x 400 is no standard frame at 297 mm");
        let r = s.execute("multiplot", &json!({ "findAll": true })).unwrap();
        let frames = r["frames"].as_array().unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["window"], json!([[0.0, 0.0], [500.0, 400.0]]));
        assert!(frames[0]["paper"].as_str().is_some_and(|p| p != "Unknown" && p != "Custom"));
        assert_eq!(r["skipped"], 0);
        assert!(r["message"].as_str().is_some_and(|m| m.contains("Multi-Plot")));
    }

    #[test]
    fn pdfbook_can_find_any_rectangle() {
        our_hooks();
        if io().and_then(|h| h.plot).is_none() {
            return;
        }
        let mut s = Session::new();
        frame(&mut s, 0.0, 0.0, 500.0, 400.0);
        assert!(s.execute("pdfbook", &json!({})).is_err(), "no standard-paper frame at 297 mm");
        let r = s.execute("pdfbook", &json!({ "findAll": true })).unwrap();
        assert_eq!(r["books"].as_array().unwrap().len(), 1);
        assert_eq!(r["books"][0]["pages"], 1);
    }

    /// PDFBOOK always plots a PDF book, even when Model's saved page setup names a PNG device:
    /// with no path the frames must still be the pages of one PDF, not a single image.
    #[test]
    fn pdfbook_plots_a_pdf_even_with_a_saved_png_model_device() {
        // Any other test module's stand-in plotter echoes the same options; only a build with
        // no plotter at all skips. Install ours when none is in place.
        let _ = our_hooks();
        if io().and_then(|h| h.plot).is_none() {
            return;
        }
        let mut s = Session::new();
        let a4 = cadcraft_render::paper_size("A4").unwrap();
        s.doc_mut().unwrap().model_page = Some(cadcraft_doc::PageSetup {
            device: "CADCraft PNG".into(),
            paper: a4.name.into(),
            width_mm: a4.width_mm,
            height_mm: a4.height_mm,
            ..cadcraft_doc::PageSetup::default()
        });
        frame(&mut s, 0.0, 0.0, 210.0, 297.0);
        frame(&mut s, 300.0, 0.0, 510.0, 297.0);
        let r = s.execute("pdfbook", &json!({})).unwrap();
        assert_eq!(r["books"].as_array().unwrap().len(), 1, "one row is one book");
        let book = &r["books"][0];
        assert_eq!(book["pages"], 2, "the reply counts both frames");
        assert_eq!(book["format"], "pdf", "the book is a PDF, not the saved PNG device: {book}");
        let data = base64_decode(book["data"].as_str().unwrap()).unwrap();
        assert!(data.starts_with(b"%PDF-"), "a PDF header: {:?}", &data[..data.len().min(16)]);
        let text = String::from_utf8(data).unwrap();
        assert!(text.contains("\"output\":\"pdf\""), "the plotter is asked for PDF: {text}");
        assert!(text.contains("\"window\":[[0.0,0.0],[210.0,297.0]]"), "the first page is in the book: {text}");
        assert!(text.contains("\"window\":[[300.0,0.0],[510.0,297.0]]"), "the second page is in the book: {text}");
    }

    #[test]
    fn publish_plots_every_sheet() {
        our_hooks();
        let mut s = session();
        if io().and_then(|h| h.plot).is_none() {
            return;
        }
        let r = s.execute("publish", &json!({})).unwrap();
        let sheets: Vec<&str> = r["sheets"].as_array().unwrap().iter().filter_map(|x| x["layout"].as_str()).collect();
        assert_eq!(sheets, ["Model", "Layout1", "Layout2"]);
        let base = temp("set.pdf");
        let r = s.execute("publish", &json!({ "path": base.to_string_lossy(), "layouts": ["layout2", "MODEL"] })).unwrap();
        for (sheet, name) in r["sheets"].as_array().unwrap().iter().zip(["Layout2", "Model"]) {
            let path = temp(&format!("set-{name}.pdf"));
            assert_eq!(sheet["path"].as_str(), Some(path.to_string_lossy().as_ref()));
            let text = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
            assert!(text.starts_with("%PDF") && text.contains(if name == "Model" { "Model" } else { "Paper(\"Layout2\")" }));
            let _ = std::fs::remove_file(&path);
        }
        assert!(r["message"].as_str().unwrap().starts_with("Published 2 sheet(s)"));
        for p in [json!({ "layouts": [] }), json!({ "layouts": ["Nope"] }), json!({ "layouts": "Layout1" }), json!({ "layouts": [1] })] {
            assert!(s.execute("publish", &p).is_err(), "{p}");
        }
    }

    #[test]
    fn publish_rejects_non_boolean_single_pdf_and_avoids_double_prefix() {
        let mut s = session();
        for bad_val in [json!("true"), json!(1)] {
            let err = s.execute("publish", &json!({ "layouts": ["Layout1"], "singlePdf": bad_val })).unwrap_err().to_string();
            assert!(err.contains("singlePdf"), "{err}");
        }
        let err = s.execute("publish", &json!({ "layouts": ["Layout1"], "singlePdf": true, "path": "" })).unwrap_err().to_string();
        assert!(err.starts_with("invalid parameters for `publish`: "), "expected publish BadParams error: {err}");
        assert!(!err.contains("`exportpdf`"), "should not mention exportpdf in publish error: {err}");
        assert_eq!(err.matches("invalid parameters for").count(), 1, "should not double-prefix BadParams error: {err}");
    }

    #[test]
    fn attach_share_and_orbit_say_they_are_not_available_yet() {
        let mut s = session();
        for c in ["attach", "share", "3dorbit", "orbit"] {
            let e = s.execute(&resolve_alias(c), &Value::Null).unwrap_err().to_string();
            assert!(e.contains("not available yet"), "{c}: {e}");
        }
    }
}
