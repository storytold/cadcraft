//! The Multi-Plot dialog (MULTIPLOT): batch plotting several sheets to PDF.
//!
//! The dialog lists layouts and sheet frames found in model space (`PDFBOOK`'s frame search),
//! lets the user pick the frames, check the sheets to plot and edit their paper, orientation and
//! device, preview a sheet in a large window, and save either one PDF per checked sheet or the
//! checked layouts as one merged multi-page PDF. Every plot goes through the engine's `plot`
//! command, so the dialog only reads the drawing and changes it through the same commands.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use cadcraft_doc::{Drawing, PageSetup, PlotterConfig, Space};
use cadcraft_engine::cmd::{Frame, FrameFindOptions, frame_books_with_options, publish_file_parts};
use cadcraft_geom::Bounds2;
use egui::TextureHandle;
use serde_json::{Value, json};

use super::{Action, CadApp, PageChoices, apply_page_change, device_label, no_drawing, plot_page, set_temp, style_label, temp};
use crate::Pick;
use crate::theme::Tokens;

/// Bumped each time MULTIPLOT opens its dialog, so it starts again from the drawing's sheets.
static MULTIPLOT_GEN: AtomicU32 = AtomicU32::new(0);

const MULTIPLOT_STATE_KEY: &str = "multiplot_state";

/// Most sheet frames one "Find Frames" search lists.
const MAX_FRAME_SHEETS: usize = 200;

/// Where a sheet comes from.
#[derive(Clone)]
enum SheetSource {
    /// A paper-space layout, by name.
    Layout(String),
    /// A model-space rectangle: the whole model extents, a plot window or a sheet frame.
    ModelWindow(Bounds2),
    /// A sheet frame found in model space (closed polyline on a standard paper).
    ModelFrame(Bounds2),
}

/// One sheet entry in the Multi-Plot dialog.
#[derive(Clone)]
struct MultiPlotSheet {
    enabled: bool,
    source: SheetSource,
    /// The sheet's page setup (paper, orientation, margins, device, plot style).
    page: PageSetup,
    preview_texture: Option<TextureHandle>,
    /// The drawing revision the cached preview was rendered at.
    preview_revision: Option<u64>,
}

/// A save held back until the user says whether existing PDF files may be replaced.
#[derive(Clone)]
struct PendingOverwrite {
    /// The output file typed or picked for the save.
    base: String,
    mode: MultiPlotOutput,
    /// The files the save would replace, as they are named on disk.
    files: Vec<String>,
}

/// The Multi-Plot dialog's settings until it closes.
#[derive(Clone)]
struct MultiPlotState {
    generation: u32,
    /// The drawing it was opened on: another drawing opens the dialog afresh.
    uid: Option<u64>,
    sheets: Vec<MultiPlotSheet>,
    frame_height: f64,
    unit: f64,
    output_path: String,
    /// Match only frames of exactly `frame_height` mm on a standard paper.
    exact_match: bool,
    aspect_tolerance: f64,
    min_size_mm: f64,
    max_size_mm: f64,
    show_preview_modal: bool,
    preview_modal_sheet: Option<usize>,
    pending_overwrite: Option<PendingOverwrite>,
}

/// The output button pressed in the dialog.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MultiPlotOutput {
    /// One PDF file per checked sheet.
    Individual,
    /// One multi-page PDF of the checked layouts.
    Merged,
}

/// Buttons pressed in a frame of the dialog, handled after it is drawn.
#[derive(Default)]
struct MultiPlotFlags {
    find_frames: bool,
    preview_all: bool,
    close: bool,
    save_each: bool,
    save_merged: bool,
}

/// Open the Multi-Plot dialog from the command line, a menu or the Plot dialog.
pub(super) fn open(app: &mut CadApp) {
    MULTIPLOT_GEN.fetch_add(1, Ordering::Relaxed);
    app.ui.dialog = Some("multiplot".into());
}

/// The drawing the dialog is on, for its saved state.
fn drawing_uid(app: &CadApp) -> Option<u64> {
    app.session.state().ok().map(|s| s.uid)
}

/// One frame's page setup: Model's own setup (its plot style table, lineweights, transparency
/// and device) with a plot window on the frame, fitted to the frame's paper. A frame matching
/// no standard paper gets a sheet of its own size. Like PDFBOOK, the frame takes the whole sheet
/// with no margins, so its paper is 1:1 and a dimension measured on it is right.
fn frame_page(d: &Drawing, frame: &Frame, unit: f64) -> PageSetup {
    let mut page = cadcraft_render::paper::model_page(d);
    page.plot_area = "window".into();
    page.plot_window = [frame.window.min.x, frame.window.min.y, frame.window.max.x, frame.window.max.y];
    page.scale_to_fit = true;
    page.center = true;
    page.margins_mm = [0.0; 4];
    page.landscape = frame.landscape;
    page.paper = frame.paper.to_string();
    if let Some(ps) = cadcraft_render::paper::paper_size(frame.paper) {
        page.paper = ps.name.into();
        page.width_mm = ps.width_mm;
        page.height_mm = ps.height_mm;
    } else {
        let (w, h) = ((frame.window.width() * unit).abs(), (frame.window.height() * unit).abs());
        if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
            // The sheet is kept portrait with an orientation flag: a wide frame (500 x 100 mm)
            // keeps its landscape orientation instead of printing on portrait paper.
            page.landscape = w > h;
            let (w, h) = (w.min(h), w.max(h));
            page.paper = format!("User ({w:.2} x {h:.2} MM)");
            page.width_mm = w;
            page.height_mm = h;
        }
    }
    page
}

/// A layout's sheet.
fn layout_sheet(name: &str, page: &PageSetup) -> MultiPlotSheet {
    MultiPlotSheet { enabled: true, source: SheetSource::Layout(name.to_string()), page: page.clone(), preview_texture: None, preview_revision: None }
}

/// A model-space sheet (the model extents, a frame) with its rectangle in model space.
fn model_sheet(page: PageSetup, bounds: Bounds2, frame: bool) -> MultiPlotSheet {
    let source = if frame { SheetSource::ModelFrame(bounds) } else { SheetSource::ModelWindow(bounds) };
    MultiPlotSheet { enabled: true, source, page, preview_texture: None, preview_revision: None }
}

/// The sheets a new dialog lists: Model (its extents) and every layout in tab order.
fn default_state(d: &Drawing, generation: u32, uid: Option<u64>) -> MultiPlotState {
    let mut ext = d.extents(&Space::Model);
    if ext.is_empty() {
        ext = Bounds2::new(cadcraft_geom::Vec2::ZERO, cadcraft_geom::Vec2::new(12.0, 9.0));
    }
    let mut model_page = plot_page(d, "Model");
    model_page.plot_area = "window".into();
    model_page.plot_window = [ext.min.x, ext.min.y, ext.max.x, ext.max.y];
    model_page.center = true;
    let mut sheets = vec![model_sheet(model_page, ext, false)];
    let mut layouts: Vec<&cadcraft_doc::Layout> = d.layouts.iter().collect();
    layouts.sort_by_key(|l| l.tab_order);
    sheets.extend(layouts.into_iter().map(|l| layout_sheet(&l.name, &l.page)));
    MultiPlotState {
        generation,
        uid,
        sheets,
        frame_height: 297.0,
        unit: 1.0,
        output_path: String::new(),
        exact_match: true,
        aspect_tolerance: 0.3,
        min_size_mm: 50.0,
        max_size_mm: 2000.0,
        show_preview_modal: false,
        preview_modal_sheet: None,
        pending_overwrite: None,
    }
}

/// Add every layout not already listed as a sheet.
fn add_layout_sheets(sheets: &mut Vec<MultiPlotSheet>, layouts: &[(String, PageSetup)]) -> usize {
    let existing: std::collections::HashSet<String> = sheets
        .iter()
        .filter_map(|s| match &s.source {
            SheetSource::Layout(name) => Some(name.clone()),
            _ => None,
        })
        .collect();
    let mut added = 0;
    for (name, page) in layouts {
        if !existing.contains(name) {
            sheets.push(layout_sheet(name, page));
            added += 1;
        }
    }
    added
}

/// Replace the frames of the last search with the found ones (so pressing Find Frames again
/// does not list every frame twice) and cap the list at [`MAX_FRAME_SHEETS`]. Returns how many
/// were added and whether the cap cut the search short.
fn add_frame_sheets(sheets: &mut Vec<MultiPlotSheet>, d: &Drawing, books: &[Vec<Frame>], unit: f64) -> (usize, bool) {
    sheets.retain(|s| !matches!(s.source, SheetSource::ModelFrame(_)));
    let mut added = 0;
    let mut capped = false;
    for f in books.iter().flatten() {
        if added >= MAX_FRAME_SHEETS {
            capped = true;
            break;
        }
        sheets.push(model_sheet(frame_page(d, f, unit), f.window, true));
        added += 1;
    }
    (added, capped)
}

/// After frames are found, only the found frame sheets stay checked. The Model sheet and the
/// layouts the dialog started with would otherwise add pages of their own to the batch (empty
/// layouts come out blank, and a checked Model sheet makes Save Merged PDF refuse the batch).
fn select_only_frames(sheets: &mut [MultiPlotSheet]) {
    for s in sheets {
        s.enabled = matches!(s.source, SheetSource::ModelFrame(_));
    }
}

/// Replace the listed frames with `books` and, when any were found, check only those frames.
/// A search that finds nothing leaves the user's checked sheets as they were.
fn apply_find_frames(sheets: &mut Vec<MultiPlotSheet>, d: &Drawing, books: &[Vec<Frame>], unit: f64) -> (usize, bool) {
    let (added, capped) = add_frame_sheets(sheets, d, books, unit);
    if added > 0 {
        select_only_frames(sheets);
    }
    (added, capped)
}

/// Handle "Find Frames": search model space with the dialog's frame options and add what it finds.
fn handle_find_frames(app: &mut CadApp, st: &mut MultiPlotState) {
    let opts = FrameFindOptions {
        frame_height: st.exact_match.then_some(st.frame_height),
        height_tolerance: if st.exact_match { 0.0005 } else { 10.0 },
        // Exact size only ignores the flexible size range (the controls are hidden too).
        min_size_mm: if st.exact_match { 0.0 } else { st.min_size_mm },
        max_size_mm: if st.exact_match { 0.0 } else { st.max_size_mm },
        find_all_rectangles: !st.exact_match,
        aspect_tolerance: st.aspect_tolerance,
        unit: st.unit,
    };
    let unit = st.unit;
    let (skipped, added, capped) = match app.session.doc() {
        Ok(d) => {
            let (books, skipped) = frame_books_with_options(d, opts);
            let (added, capped) = apply_find_frames(&mut st.sheets, d, &books, unit);
            (skipped, added, capped)
        }
        Err(e) => {
            app.session.echo(e.to_string());
            return;
        }
    };
    if skipped > 0 {
        app.session.echo(crate::tf!("Skipped {n} frames (size/aspect mismatch)", n = skipped));
    }
    if capped {
        app.session.echo(crate::tf!("Only the first {n} frames are listed", n = MAX_FRAME_SHEETS));
    }
    app.session.echo(crate::tf!("Added {n} sheet(s)", n = added));
}

/// The name shown for a sheet's source in the sheet list.
fn sheet_source_label(source: &SheetSource) -> String {
    match source {
        SheetSource::Layout(name) => format!("📄 {name}"),
        SheetSource::ModelWindow(b) => crate::tf!(
            "🖼 Model: Window ({x0},{y0})-({x1},{y1})",
            x0 = format!("{:.0}", b.min.x),
            y0 = format!("{:.0}", b.min.y),
            x1 = format!("{:.0}", b.max.x),
            y1 = format!("{:.0}", b.max.y)
        ),
        SheetSource::ModelFrame(b) => crate::tf!(
            "📐 Model: Frame ({x0},{y0})-({x1},{y1})",
            x0 = format!("{:.0}", b.min.x),
            y0 = format!("{:.0}", b.min.y),
            x1 = format!("{:.0}", b.max.x),
            y1 = format!("{:.0}", b.max.y)
        ),
    }
}

/// The `plot` parameters for one sheet: its page setup, and for a model-space sheet its window.
fn multiplot_sheet_params(sheet: &MultiPlotSheet) -> Option<Value> {
    let page = &sheet.page;
    let model = matches!(sheet.source, SheetSource::ModelWindow(_) | SheetSource::ModelFrame(_));
    let mut p = json!({
        "landscape": page.landscape,
        "fit": page.scale_to_fit,
        "lineweights": page.lineweights,
        "plotTransparency": page.plot_transparency,
        // A Model sheet whose saved page names a plotter this machine lacks (a file's `.pc3`)
        // goes to PDF, as the Plot dialog's Model OK does; a layout keeps its own device.
        "device": if model { super::plot_device(page) } else { device_label(page) },
    });
    let o = p.as_object_mut()?;
    if super::custom_sheet(page) {
        // Its device, size and margins: no paper name.
        o.insert("width".into(), json!(page.width_mm));
        o.insert("height".into(), json!(page.height_mm));
    } else {
        // A standard paper goes by its name (its units and the device's paper choice) with the
        // sheet's own margins, which plot_options keeps over the device paper's.
        o.insert("paper".into(), json!(page.paper));
    }
    o.insert("margins".into(), json!(page.margins_mm));
    match &sheet.source {
        SheetSource::Layout(name) => {
            o.insert("layout".into(), json!(name));
            if style_label(page) != "None" {
                o.insert("plotStyleTable".into(), json!(style_label(page)));
            }
            // The layout's saved fixed scale (fit: false only means 1:1 when no scale is given).
            if !page.scale_to_fit {
                o.insert("scale".into(), json!(page.scale));
            }
        }
        SheetSource::ModelWindow(b) | SheetSource::ModelFrame(b) => {
            o.insert("layout".into(), json!("Model"));
            o.insert("plotArea".into(), json!("window"));
            o.insert("window".into(), json!([[b.min.x, b.min.y], [b.max.x, b.max.y]]));
            o.insert("center".into(), json!(page.center));
            o.insert("plotStyleTable".into(), json!(style_label(page)));
            if !page.scale_to_fit {
                o.insert("scale".into(), json!(page.scale));
            }
            if matches!(&sheet.source, SheetSource::ModelFrame(_)) {
                // Detected frames are world-aligned: plot them in plan view, not turned by the
                // live Model view twist the engine otherwise sends.
                o.insert("modelView".into(), json!({ "twist": 0.0, "center": [0.0, 0.0] }));
            }
        }
    }
    Some(p)
}

/// The preview resolution of `page`: `max_px` across the sheet's long side, within the PNG
/// plotter's 50–300 dpi range.
fn preview_dpi(page: &PageSetup, max_px: f64) -> f64 {
    let long_mm = if page.width_mm.is_finite() && page.height_mm.is_finite() && page.width_mm > 0.0 && page.height_mm > 0.0 {
        page.width_mm.max(page.height_mm)
    } else {
        297.0
    };
    (max_px / (long_mm / 25.4)).clamp(50.0, 300.0)
}

/// A preview image of one sheet (a PNG plotted through the engine), at most about `max_px` pixels
/// on its long side.
fn generate_preview(app: &mut CadApp, params: &Value, page: &PageSetup, max_px: f64) -> Result<egui::ColorImage, String> {
    let dpi = preview_dpi(page, max_px);
    let mut p = params.clone();
    if let Some(o) = p.as_object_mut() {
        o.remove("path");
        // The device is off for a preview. A standard paper keeps its name, so the preview draws
        // in the paper's units; a sheet of the user's own size, or a plotter's paper that no
        // standard size names, goes by its own size.
        o.insert("device".into(), json!("None"));
        o.insert("output".into(), json!("png"));
        o.insert("resolution".into(), json!(dpi));
        if cadcraft_render::paper::paper_size(&page.paper).is_some() {
            o.insert("paper".into(), json!(page.paper));
        } else {
            o.remove("paper");
            o.insert("width".into(), json!(page.width_mm));
            o.insert("height".into(), json!(page.height_mm));
        }
        o.insert("margins".into(), json!(page.margins_mm));
    }
    let r = app.session.execute("plot", &p).map_err(|e| e.to_string())?;
    let png = r
        .get("data")
        .and_then(Value::as_str)
        .and_then(cadcraft_engine::cmd::file::base64_decode)
        .ok_or_else(|| "the preview has no image".to_string())?;
    let img = cadcraft_io::raster::decode(&png).map_err(|e| e.to_string())?;
    let (w, h) = (img.width(), img.height());
    // The PNG plotter draws no lower than 50 dpi, so a very large sheet comes out bigger than
    // asked: shrink it to max_px on its long side, which is all the preview shows.
    if f64::from(w.max(h)) <= max_px {
        return Ok(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.rgba()));
    }
    let k = max_px / f64::from(w.max(h));
    let fit = |v: u32| ((f64::from(v) * k).round() as u32).clamp(1, u32::MAX);
    let full = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(w, h, img.rgba()).ok_or("the preview is not an image")?;
    let small = image::imageops::resize(&full, fit(w), fit(h), image::imageops::FilterType::Triangle);
    Ok(egui::ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], small.as_raw()))
}

/// Whether a sheet's cached preview was rendered for the drawing's `revision`.
fn preview_current(sheet: &MultiPlotSheet, revision: u64) -> bool {
    sheet.preview_texture.is_some() && sheet.preview_revision == Some(revision)
}

/// Drop a sheet's cached preview (its settings changed).
fn invalidate_preview(sheet: &mut MultiPlotSheet) {
    sheet.preview_texture = None;
    sheet.preview_revision = None;
}

/// Generate (or regenerate) a sheet's preview texture.
fn refresh_preview(app: &mut CadApp, ctx: &egui::Context, sheet: &mut MultiPlotSheet, index: usize, max_px: f64, revision: u64) {
    let Some(params) = multiplot_sheet_params(sheet) else { return };
    match generate_preview(app, &params, &sheet.page, max_px) {
        Ok(image) => {
            sheet.preview_texture = Some(ctx.load_texture(format!("mp_preview_{index}"), image, egui::TextureOptions::LINEAR));
            sheet.preview_revision = Some(revision);
        }
        Err(e) => app.session.echo(crate::tf!("Preview failed: {error}", error = e)),
    }
}

/// Regenerate the previews of enabled sheets that have none or were rendered before the
/// drawing's current `revision`.
fn refresh_stale_previews(app: &mut CadApp, ctx: &egui::Context, sheets: &mut [MultiPlotSheet], revision: u64, max_px: f64) {
    for (i, sheet) in sheets.iter_mut().enumerate() {
        if sheet.enabled && !preview_current(sheet, revision) {
            refresh_preview(app, ctx, sheet, i, max_px, revision);
        }
    }
}

/// One PDF path per checked sheet, named `<stem>_<part>.pdf` beside `base`. Each sheet's part
/// is its layout name, or `Model_1`, `Model_2`… for model-space sheets; PUBLISH's naming rules
/// (sanitized, reserved without case across the whole batch) keep a layout named `Model_1` and
/// the first Model sheet from sharing a file.
fn multiplot_individual_paths(base: &str, sheets: &[MultiPlotSheet]) -> Vec<String> {
    let pb = std::path::Path::new(base);
    let stem = pb.file_stem().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).unwrap_or("MultiPlot");
    let dir = pb.parent().filter(|p| !p.as_os_str().is_empty()).map(PathBuf::from).unwrap_or_default();
    let mut model_count = 0;
    let names: Vec<String> = sheets
        .iter()
        .filter(|s| s.enabled)
        .map(|s| match &s.source {
            SheetSource::Layout(name) => name.clone(),
            SheetSource::ModelWindow(_) | SheetSource::ModelFrame(_) => {
                model_count += 1;
                format!("Model_{model_count}")
            }
        })
        .collect();
    publish_file_parts(&names).into_iter().map(|part| dir.join(format!("{stem}_{part}.pdf")).to_string_lossy().to_string()).collect()
}

/// The checked sheets as layout names for one merged multi-page PDF, or `None` when a checked
/// sheet is a model window or frame: only layouts merge into one PDF.
fn merged_pdf_layouts(sheets: &[MultiPlotSheet]) -> Option<Vec<String>> {
    let enabled: Vec<&MultiPlotSheet> = sheets.iter().filter(|s| s.enabled).collect();
    if enabled.is_empty() {
        return None;
    }
    enabled
        .iter()
        .map(|s| match &s.source {
            SheetSource::Layout(name) => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// Whether `path` names a PDF file: Multi-Plot writes PDFs only, and `plot` takes its format
/// from the extension.
fn is_pdf_path(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// The files a save of `sheets` to `base` would write that already exist on disk: every checked
/// sheet's PDF for Save Individual PDFs (the file dialog only warns about `base`, which that
/// save never writes), the merged PDF itself for Save Merged PDF.
fn existing_outputs(base: &str, mode: MultiPlotOutput, sheets: &[MultiPlotSheet]) -> Vec<String> {
    if !is_pdf_path(base) {
        return Vec::new();
    }
    let targets: Vec<String> = match mode {
        MultiPlotOutput::Individual => multiplot_individual_paths(base, sheets),
        MultiPlotOutput::Merged => vec![base.to_string()],
    };
    targets.into_iter().filter(|p| std::path::Path::new(p).exists()).collect()
}

/// The question to ask before a save to `base` would replace existing files, or `None` when
/// every target is new (or the path is not a PDF, which the save itself refuses).
fn overwrite_pending(base: &str, mode: MultiPlotOutput, sheets: &[MultiPlotSheet]) -> Option<PendingOverwrite> {
    let files = existing_outputs(base, mode, sheets);
    (!files.is_empty()).then(|| PendingOverwrite { base: base.to_string(), mode, files })
}

/// Save the checked sheets through the `plot` command: one PDF each, or the layouts merged (on
/// each layout's own saved page setup). Existing files are only replaced when `overwrite` is
/// true: without it the save writes nothing and says which files are in the way. Returns whether
/// at least one file was written.
fn save_multiplot(app: &mut CadApp, base: &str, mode: MultiPlotOutput, sheets: &[MultiPlotSheet], overwrite: bool) -> bool {
    if !is_pdf_path(base) {
        app.session.echo(crate::tl!("Multi-Plot saves PDF files only: choose a .pdf output file."));
        return false;
    }
    let existing = existing_outputs(base, mode, sheets);
    if !overwrite && !existing.is_empty() {
        let names: Vec<String> = existing.iter().take(3).cloned().collect();
        app.session.echo(crate::tf!(
            "Not saved: {n} file(s) already exist ({names}). Confirm overwrite to replace them.",
            n = existing.len(),
            names = names.join(", ")
        ));
        return false;
    }
    match mode {
        MultiPlotOutput::Individual => {
            let paths = multiplot_individual_paths(base, sheets);
            let checked: Vec<&MultiPlotSheet> = sheets.iter().filter(|s| s.enabled).collect();
            let (mut saved, mut failed) = (0, 0);
            for (sheet, path) in checked.iter().zip(paths) {
                let Some(mut params) = multiplot_sheet_params(sheet) else {
                    failed += 1;
                    continue;
                };
                params["path"] = Value::String(path.clone());
                // EXPORTPDF takes the sheet's device for its paper and orientation but always
                // writes PDF, so a sheet whose device is PNG or SVG still saves as PDF instead
                // of being refused against the .pdf path.
                match app.run("exportpdf", params) {
                    Ok(_) => saved += 1,
                    Err(e) => {
                        app.session.echo(crate::tf!("Failed to save {name}: {error}", name = path, error = e));
                        failed += 1;
                    }
                }
            }
            app.session.echo(crate::tf!("Saved individual PDFs: {saved} succeeded, {failed} failed", saved = saved, failed = failed));
            saved > 0
        }
        MultiPlotOutput::Merged => {
            let Some(names) = merged_pdf_layouts(sheets) else {
                app.session
                    .echo(crate::tl!("Merged PDF supports layouts only. Use Save Individual PDFs when frame or model window sheets are included."));
                return false;
            };
            match app.run("plot", json!({ "layouts": names, "path": base })) {
                Ok(r) => {
                    if let Some(p) = r.get("path").and_then(Value::as_str) {
                        app.session.echo(crate::tf!("Saved multi-page PDF: {path}", path = p));
                    }
                    true
                }
                Err(e) => {
                    app.session.echo(crate::tf!("PDF save failed: {error}", error = e));
                    false
                }
            }
        }
    }
}

/// Close the Multi-Plot dialog after a save started from it: only when it is still the dialog
/// that started the save (same generation), not one reopened while the file picker was open.
fn close_after_save(app: &mut CadApp, started_generation: u32) {
    if app.ui.dialog.as_deref() == Some("multiplot") && MULTIPLOT_GEN.load(Ordering::Relaxed) == started_generation {
        app.ui.dialog = None;
    }
}

/// Ask where to save (when the path field is empty) and save the checked sheets. The dialog
/// stays open, with its settings, when nothing was saved (a refused mode, a bad path, existing
/// files not confirmed, a failed or cancelled save).
fn finish_save(app: &mut CadApp, ctx: &egui::Context, open: &mut bool, st: &mut MultiPlotState, mode: MultiPlotOutput) {
    let enabled: Vec<MultiPlotSheet> = st.sheets.iter().filter(|s| s.enabled).cloned().collect();
    if enabled.is_empty() {
        app.session.echo(crate::tl!("No sheets to plot (none checked)"));
        return;
    }
    // Refused before asking for a path: merged output takes layouts only.
    if matches!(mode, MultiPlotOutput::Merged) && merged_pdf_layouts(&enabled).is_none() {
        app.session.echo(crate::tl!("Merged PDF supports layouts only. Use Save Individual PDFs when frame or model window sheets are included."));
        return;
    }
    let path = st.output_path.trim().to_string();
    if !path.is_empty() {
        if let Some(pending) = overwrite_pending(&path, mode, &enabled) {
            st.pending_overwrite = Some(pending);
            ctx.request_repaint();
            return;
        }
        if save_multiplot(app, &path, mode, &enabled, false) {
            *open = false;
        }
        return;
    }
    let generation = st.generation;
    let state_ctx = ctx.clone();
    let picked = app.pick_then(Pick::Save("MultiPlot.pdf".to_string()), move |app, path| {
        // The picked file itself (asked about by the file dialog) is not the only file the save
        // writes: Save Individual PDFs writes `<stem>_<part>.pdf` beside it. Existing targets get
        // the dialog's own Overwrite question instead of being replaced silently.
        if let Some(pending) = overwrite_pending(&path, mode, &enabled) {
            if let Some(mut cur) = temp::<MultiPlotState>(&state_ctx, MULTIPLOT_STATE_KEY) {
                cur.pending_overwrite = Some(pending);
                set_temp(&state_ctx, MULTIPLOT_STATE_KEY, cur);
            }
            state_ctx.request_repaint();
            return Ok(json!({ "saved": false, "pending": true }));
        }
        let saved = save_multiplot(app, &path, mode, &enabled, false);
        // A file dialog's answer arrives after this frame: close the Multi-Plot dialog only
        // when it is the one that started the save, so a refused or failed save leaves it open
        // and a dialog reopened while the picker was up is not closed.
        if saved {
            close_after_save(app, generation);
        }
        Ok(json!({ "saved": saved }))
    });
    // A host with a synchronous picker runs the callback above at once: take the question it
    // stored into this frame's dialog state, so the modal shows and the state is kept.
    if st.pending_overwrite.is_none()
        && let Some(pending) = temp::<MultiPlotState>(ctx, MULTIPLOT_STATE_KEY).and_then(|t| t.pending_overwrite)
    {
        st.pending_overwrite = Some(pending);
        ctx.request_repaint();
    }
    match picked {
        None => app.session.echo(crate::tl!("A file dialog is not available in this build; type an output file path.")),
        Some(Ok(v)) if v.get("saved").and_then(Value::as_bool) == Some(true) => *open = false,
        // Pending (the answer comes later), a question waiting, or nothing saved: keep the dialog open.
        Some(Ok(_)) => {}
        Some(Err(e)) => app.session.echo(e),
    }
}

/// How many existing files the overwrite question lists by name.
const MAX_LISTED_FILES: usize = 8;

/// Ask before a save replaces existing PDF files: lists the files it would replace. Overwrite
/// saves (replacing them); Cancel (what Escape does) keeps them and the dialog open.
fn draw_overwrite_modal(ctx: &egui::Context, app: &mut CadApp, open: &mut bool, st: &mut MultiPlotState) {
    let Some(pending) = st.pending_overwrite.clone() else { return };
    let t = Tokens::get();
    let mut answer = None;
    crate::modal::instant(ctx, egui::Id::unique("cc_multiplot_overwrite")).show(ctx, |ui| {
        ui.set_width(420.0);
        let title = if pending.files.len() == 1 {
            crate::tl!("1 output file already exists").to_string()
        } else {
            crate::tf!("{n} output files already exist", n = pending.files.len())
        };
        ui.label(egui::RichText::new(title).strong());
        ui.add_space(4.0);
        for f in pending.files.iter().take(MAX_LISTED_FILES) {
            let name = std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.clone());
            ui.label(name);
        }
        if pending.files.len() > MAX_LISTED_FILES {
            ui.label(crate::tf!("…and {n} more", n = pending.files.len() - MAX_LISTED_FILES));
        }
        ui.add_space(4.0);
        ui.label(egui::RichText::new(crate::tl!("Overwrite replaces these files. Cancel keeps them and saves nothing.")).color(t.text_dim));
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let size = egui::vec2(96.0, 22.0);
            let overwrite = ui.add(egui::Button::new(egui::RichText::new(crate::tl!("Overwrite")).color(t.text)).fill(t.accent).min_size(size));
            if overwrite.clicked() {
                answer = Some(true);
            }
            if ui.add(egui::Button::new(crate::tl!("Cancel")).min_size(size)).clicked() {
                answer = Some(false);
            }
        });
        if crate::framework::escape_pressed(ui.ctx()) {
            answer = Some(false);
        }
    });
    match answer {
        Some(true) => {
            st.pending_overwrite = None;
            let enabled: Vec<MultiPlotSheet> = st.sheets.iter().filter(|s| s.enabled).cloned().collect();
            if save_multiplot(app, &pending.base, pending.mode, &enabled, true) {
                *open = false;
            }
        }
        Some(false) => {
            st.pending_overwrite = None;
            app.session.echo(crate::tl!("Not saved: the existing files were kept."));
        }
        None => {}
    }
}

/// The paper names a device offers (the standard sizes for "None").
fn sheet_paper_names(choices: &PageChoices, device: &str) -> Vec<String> {
    if let Some(dev) = choices.devices.iter().find(|d| d.name.eq_ignore_ascii_case(device)) {
        dev.papers.iter().map(|p| p.name.clone()).collect()
    } else {
        cadcraft_render::PAPER_SIZES.iter().map(|p| p.name.to_string()).collect()
    }
}

/// The device names the sheet list offers: "None" and every plotter.
fn sheet_device_names(choices: &PageChoices) -> Vec<String> {
    std::iter::once("None".to_string()).chain(choices.devices.iter().map(|d: &PlotterConfig| d.name.clone())).collect()
}

/// The box a sheet's thumbnail fits in on its row of the list.
const THUMBNAIL_BOX: egui::Vec2 = egui::Vec2::new(64.0, 48.0);

/// The size a preview texture of `tex_px` pixels is drawn at in the list: its own aspect kept,
/// fitted inside `max` (never enlarged past its pixels).
fn thumbnail_size(tex_px: [usize; 2], max: egui::Vec2) -> egui::Vec2 {
    let w = tex_px[0].max(1) as f32;
    let h = tex_px[1].max(1) as f32;
    let k = (max.x / w).min(max.y / h).min(1.0);
    egui::Vec2::new((w * k).max(1.0), (h * k).max(1.0))
}

fn draw_toolbar(ui: &mut egui::Ui, st: &mut MultiPlotState, layouts: &[(String, PageSetup)], flags: &mut MultiPlotFlags) {
    ui.horizontal(|ui| {
        flags.find_frames =
            ui.button(crate::tl!("Find Frames")).on_hover_text(crate::tl!("Add sheet frames (closed polylines) found in model space")).clicked();
        if ui.button(crate::tl!("Add Layouts")).on_hover_text(crate::tl!("Add layouts not already in the list as sheets")).clicked() {
            add_layout_sheets(&mut st.sheets, layouts);
        }
        if ui.button(crate::tl!("Clear All")).clicked() {
            st.sheets.clear();
        }
        ui.separator();
        flags.preview_all = ui.button(crate::tl!("Preview All")).on_hover_text(crate::tl!("Generate previews for each sheet")).clicked();
    });
}

fn draw_frame_options(ui: &mut egui::Ui, st: &mut MultiPlotState) {
    ui.horizontal_wrapped(|ui| {
        ui.label(crate::tl!("Frame height (mm):"));
        ui.add(egui::DragValue::new(&mut st.frame_height).speed(1.0).suffix(" mm"));
        ui.label(crate::tl!("Unit (mm/unit):"));
        ui.add(egui::DragValue::new(&mut st.unit).speed(0.1).range(0.001..=10000.0));
        ui.separator();
        ui.checkbox(&mut st.exact_match, crate::tl!("Exact size only"));
        if !st.exact_match {
            ui.label(crate::tl!("Aspect tolerance:"));
            ui.add(egui::DragValue::new(&mut st.aspect_tolerance).speed(0.01).range(0.0..=1.0).suffix("x"));
            ui.label(crate::tl!("Min (mm):"));
            ui.add(egui::DragValue::new(&mut st.min_size_mm).speed(1.0).range(10.0..=5000.0));
            ui.label(crate::tl!("Max (mm):"));
            ui.add(egui::DragValue::new(&mut st.max_size_mm).speed(1.0).range(100.0..=10000.0));
        }
    });
}

fn draw_paper_combo(ui: &mut egui::Ui, index: usize, sheet: &mut MultiPlotSheet, choices: &PageChoices) {
    let mut paper = sheet.page.paper.clone();
    let names = sheet_paper_names(choices, device_label(&sheet.page));
    egui::ComboBox::from_id_salt(("mp_paper", index)).selected_text(&paper).width(140.0).show_ui(ui, |ui| {
        for name in &names {
            ui.selectable_value(&mut paper, name.clone(), name);
        }
    });
    if paper != sheet.page.paper {
        apply_page_change(&mut sheet.page, "paper", &json!(paper));
        invalidate_preview(sheet);
    }
}

fn draw_device_combo(ui: &mut egui::Ui, index: usize, sheet: &mut MultiPlotSheet, choices: &PageChoices) {
    let mut device = device_label(&sheet.page).to_string();
    let names = sheet_device_names(choices);
    egui::ComboBox::from_id_salt(("mp_device", index)).selected_text(&device).width(140.0).show_ui(ui, |ui| {
        for name in &names {
            ui.selectable_value(&mut device, name.clone(), name);
        }
    });
    if !device.eq_ignore_ascii_case(device_label(&sheet.page)) {
        apply_page_change(&mut sheet.page, "device", &json!(device));
        invalidate_preview(sheet);
    }
}

fn draw_orientation(ui: &mut egui::Ui, sheet: &mut MultiPlotSheet) {
    let mut landscape = sheet.page.landscape;
    let label = if landscape { crate::tl!("Landscape") } else { crate::tl!("Portrait") };
    if ui.checkbox(&mut landscape, label).changed() {
        apply_page_change(&mut sheet.page, "landscape", &json!(landscape));
        invalidate_preview(sheet);
    }
}

/// One row of the sheet list: check box, source, paper, orientation, device and the preview and
/// remove buttons. Returns the sheet to preview and the sheet to remove.
fn draw_sheet_row(
    ui: &mut egui::Ui,
    app: &mut CadApp,
    ctx: &egui::Context,
    index: usize,
    sheet: &mut MultiPlotSheet,
    choices: &PageChoices,
) -> (Option<usize>, Option<usize>) {
    let name = sheet_source_label(&sheet.source);
    let check = ui.checkbox(&mut sheet.enabled, "");
    let (enabled, checked) = (check.enabled(), sheet.enabled);
    check.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, checked, crate::tf!("Plot {name}", name = &name)));
    ui.label(&name);
    draw_paper_combo(ui, index, sheet, choices);
    draw_orientation(ui, sheet);
    draw_device_combo(ui, index, sheet, choices);
    let mut preview = None;
    ui.horizontal(|ui| {
        // The cached preview as a thumbnail, so Preview All (and Preview) show in the list
        // which sheets they rendered instead of only filling a picture nothing displays.
        if let Some(tex) = &sheet.preview_texture {
            let size = thumbnail_size(tex.size(), THUMBNAIL_BOX);
            ui.add(egui::Image::new((tex.id(), size)).alt_text(crate::tf!("Preview of {name}", name = &name)));
        }
        if ui.button(crate::tl!("Preview")).on_hover_text(crate::tl!("Open a large preview (ESC closes)")).clicked() {
            let revision = app.session.state().ok().map_or(0, |s| s.revision);
            if !preview_current(sheet, revision) {
                refresh_preview(app, ctx, sheet, index, 800.0, revision);
            }
            preview = Some(index);
        }
    });
    let mut remove = None;
    let remove_button = ui.small_button("✕").on_hover_text(crate::tl!("Remove"));
    let enabled = remove_button.enabled();
    remove_button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, crate::tf!("✕ Remove {name}", name = &name)));
    if remove_button.clicked() {
        remove = Some(index);
    }
    ui.end_row();
    (preview, remove)
}

fn draw_sheet_grid(ui: &mut egui::Ui, app: &mut CadApp, ctx: &egui::Context, st: &mut MultiPlotState, choices: &PageChoices) {
    egui::ScrollArea::vertical().id_salt("multiplot_sheets_scroll").max_height(300.0).show(ui, |ui| {
        egui::Grid::new("multiplot_sheets").num_columns(6).spacing([10.0, 4.0]).striped(true).min_row_height(50.0).show(ui, |ui| {
            for heading in [
                crate::tl!("Plot"),
                crate::tl!("Name / Source"),
                crate::tl!("Paper"),
                crate::tl!("Orientation"),
                crate::tl!("Device"),
                crate::tl!("Preview"),
            ] {
                ui.strong(heading);
            }
            ui.end_row();
            let (mut to_remove, mut to_preview) = (None, None);
            for (i, sheet) in st.sheets.iter_mut().enumerate() {
                let (preview, remove) = draw_sheet_row(ui, app, ctx, i, sheet, choices);
                to_preview = to_preview.or(preview);
                to_remove = to_remove.or(remove);
            }
            if let Some(i) = to_remove {
                st.sheets.remove(i);
            }
            if let Some(i) = to_preview {
                st.show_preview_modal = true;
                st.preview_modal_sheet = Some(i);
            }
        });
    });
}

fn draw_output_row(ui: &mut egui::Ui, st: &mut MultiPlotState) {
    ui.horizontal(|ui| {
        ui.label(crate::tl!("Output file:"));
        ui.add(egui::TextEdit::singleline(&mut st.output_path).desired_width(280.0)).on_hover_text(crate::tl!("Leave empty to choose when saving"));
    });
}

fn draw_preview_modal(ctx: &egui::Context, st: &mut MultiPlotState) {
    if !st.show_preview_modal {
        return;
    }
    let Some(sheet) = st.preview_modal_sheet.and_then(|i| st.sheets.get(i)).cloned() else {
        st.show_preview_modal = false;
        st.preview_modal_sheet = None;
        return;
    };
    let mut show = st.show_preview_modal;
    let mut close = false;
    egui::Window::new(crate::tl!("Preview"))
        .id(egui::Id::unique("multiplot_preview"))
        .open(&mut show)
        .collapsible(false)
        .resizable(true)
        .default_size(egui::Vec2::new(800.0, 600.0))
        .show(ctx, |ui| {
            if let Some(tex) = &sheet.preview_texture {
                let available = ui.available_size();
                let size = egui::Vec2::new(tex.size()[0] as f32, tex.size()[1] as f32);
                let scale = (available.x / size.x.max(1.0)).min(available.y / size.y.max(1.0)).min(1.0);
                if scale.is_finite() && scale > 0.0 {
                    ui.add(egui::Image::new((tex.id(), size * scale)));
                }
            } else {
                ui.label(crate::tl!("No preview yet. Press Preview to generate one."));
            }
            ui.separator();
            if ui.button(crate::tl!("Close")).clicked() {
                close = true;
            }
        });
    if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        show = false;
    }
    st.show_preview_modal = show;
    if !show {
        st.preview_modal_sheet = None;
    }
}

/// The Multi-Plot dialog: list and edit sheets, find frames, preview and batch plot to PDF.
pub(super) fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Action {
    let uid = drawing_uid(app);
    let Ok(d) = app.session.doc() else {
        no_drawing(ctx, crate::tl!("Multi-Plot"), open);
        return None;
    };
    let generation = MULTIPLOT_GEN.load(Ordering::Relaxed);
    let layouts: Vec<(String, PageSetup)> = {
        let mut v: Vec<(u32, String, PageSetup)> = d.layouts.iter().map(|l| (l.tab_order, l.name.clone(), l.page.clone())).collect();
        v.sort_by_key(|l| l.0);
        v.into_iter().map(|l| (l.1, l.2)).collect()
    };
    let choices = PageChoices::new(ctx, d);
    let mut st = temp::<MultiPlotState>(ctx, MULTIPLOT_STATE_KEY)
        .filter(|s| s.generation == generation && s.uid == uid)
        .unwrap_or_else(|| default_state(d, generation, uid));
    let mut flags = MultiPlotFlags::default();
    egui::Window::new(crate::tl!("Multi-Plot"))
        .id(egui::Id::unique("multiplot_window"))
        .open(open)
        .collapsible(false)
        .resizable(true)
        .default_width(760.0)
        .show(ctx, |ui| {
            draw_toolbar(ui, &mut st, &layouts, &mut flags);
            ui.separator();
            draw_frame_options(ui, &mut st);
            ui.separator();
            draw_sheet_grid(ui, app, ctx, &mut st, &choices);
            ui.separator();
            draw_output_row(ui, &mut st);
            ui.label(egui::RichText::new(crate::tl!("Merged PDF uses each layout's own saved page setup.")).weak());
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    flags.close = ui.button(crate::tl!("Close")).clicked();
                    flags.save_each = ui
                        .button(crate::tl!("Save Individual PDFs"))
                        .on_hover_text(crate::tl!("Save each checked sheet as a separate PDF file"))
                        .clicked();
                    flags.save_merged = ui
                        .button(crate::tl!("Save Merged PDF"))
                        .on_hover_text(crate::tl!("Save the checked layouts as one multi-page PDF"))
                        .clicked();
                });
            });
        });
    if flags.close {
        *open = false;
    }
    if flags.find_frames {
        handle_find_frames(app, &mut st);
    }
    if flags.preview_all {
        let revision = app.session.state().ok().map_or(0, |s| s.revision);
        refresh_stale_previews(app, ctx, &mut st.sheets, revision, 800.0);
    }
    if flags.save_each || flags.save_merged {
        finish_save(app, ctx, open, &mut st, if flags.save_each { MultiPlotOutput::Individual } else { MultiPlotOutput::Merged });
    }
    draw_overwrite_modal(ctx, app, open, &mut st);
    draw_preview_modal(ctx, &mut st);
    set_temp(ctx, MULTIPLOT_STATE_KEY, st);
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_engine::Session;

    fn bounds(x0: f64, y0: f64, x1: f64, y1: f64) -> Bounds2 {
        Bounds2::new(cadcraft_geom::Vec2::new(x0, y0), cadcraft_geom::Vec2::new(x1, y1))
    }

    fn sheet(enabled: bool, source: SheetSource) -> MultiPlotSheet {
        MultiPlotSheet { enabled, source, page: PageSetup::default(), preview_texture: None, preview_revision: None }
    }

    #[test]
    fn individual_pdfs_name_layouts_and_number_model_sheets_apart() {
        let sheets = vec![
            sheet(true, SheetSource::Layout("Sheet A".into())),
            sheet(false, SheetSource::ModelFrame(bounds(0.0, 0.0, 210.0, 297.0))),
            sheet(true, SheetSource::ModelFrame(bounds(0.0, 0.0, 210.0, 297.0))),
            sheet(true, SheetSource::ModelWindow(bounds(0.0, 0.0, 100.0, 100.0))),
            sheet(true, SheetSource::ModelFrame(bounds(300.0, 0.0, 510.0, 297.0))),
        ];
        assert_eq!(
            multiplot_individual_paths("/tmp/out/Plan.pdf", &sheets).into_iter().map(|s| s.replace('\\', "/")).collect::<Vec<_>>(),
            vec!["/tmp/out/Plan_Sheet A.pdf", "/tmp/out/Plan_Model_1.pdf", "/tmp/out/Plan_Model_2.pdf", "/tmp/out/Plan_Model_3.pdf"]
        );
        // Disabled sheets get no file, and no number.
        let sheets = vec![
            sheet(false, SheetSource::ModelFrame(bounds(0.0, 0.0, 210.0, 297.0))),
            sheet(true, SheetSource::ModelFrame(bounds(0.0, 0.0, 210.0, 297.0))),
        ];
        assert_eq!(multiplot_individual_paths("C:\\work\\Plan.pdf", &sheets), vec!["C:\\work\\Plan_Model_1.pdf"]);
    }

    #[test]
    fn individual_pdfs_sanitize_layout_names_and_use_a_default_stem() {
        let sheets = vec![sheet(true, SheetSource::Layout("A:B/C*D?\"E<F>G|H".into()))];
        assert_eq!(multiplot_individual_paths("Plan.pdf", &sheets), vec!["Plan_A_B_C_D__E_F_G_H.pdf"]);
        assert_eq!(
            multiplot_individual_paths("/out/Plan.pdf", &[sheet(true, SheetSource::Layout("L1".into()))])
                .into_iter()
                .map(|s| s.replace('\\', "/"))
                .collect::<Vec<_>>(),
            vec!["/out/Plan_L1.pdf"]
        );
    }

    #[test]
    fn individual_pdfs_reserve_names_across_the_batch() {
        // A layout named Model_1 and the first Model sheet would share Plan_Model_1.pdf; the
        // later one is numbered. Layouts differing only by case never share a file either.
        let sheets = vec![
            sheet(true, SheetSource::Layout("Model_1".into())),
            sheet(true, SheetSource::ModelFrame(bounds(0.0, 0.0, 210.0, 297.0))),
            sheet(true, SheetSource::Layout("Sheet A".into())),
            sheet(true, SheetSource::Layout("sheet a".into())),
        ];
        assert_eq!(
            multiplot_individual_paths("Plan.pdf", &sheets),
            vec!["Plan_Model_1.pdf", "Plan_Model_1-2.pdf", "Plan_Sheet A.pdf", "Plan_sheet a-2.pdf"]
        );
    }

    #[test]
    fn merged_pdf_takes_only_layouts() {
        let layouts = vec![sheet(true, SheetSource::Layout("Layout1".into())), sheet(true, SheetSource::Layout("Layout2".into()))];
        assert_eq!(merged_pdf_layouts(&layouts), Some(vec!["Layout1".to_string(), "Layout2".to_string()]));
        // A disabled model sheet is ignored; an enabled one blocks the merge.
        let mixed = vec![sheet(true, SheetSource::Layout("Layout1".into())), sheet(false, SheetSource::ModelFrame(bounds(0.0, 0.0, 210.0, 297.0)))];
        assert_eq!(merged_pdf_layouts(&mixed), Some(vec!["Layout1".to_string()]));
        let mixed = vec![sheet(true, SheetSource::Layout("Layout1".into())), sheet(true, SheetSource::ModelWindow(bounds(0.0, 0.0, 100.0, 100.0)))];
        assert_eq!(merged_pdf_layouts(&mixed), None);
        assert_eq!(merged_pdf_layouts(&[]), None, "nothing checked: nothing to merge");
    }

    #[test]
    fn the_dialog_draws_the_model_and_layouts_and_the_command_opens_it() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        assert!(super::super::route(&mut app, "multiplot", &Value::Null).is_some());
        assert_eq!(app.ui.dialog.as_deref(), Some("multiplot"));
        let mut open = true;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            dialog(&mut app, ui.ctx(), &mut open);
        });
        out.textures_delta.clear();
        assert!(open, "the dialog stays open while drawing");
        let st = temp::<MultiPlotState>(&ctx, MULTIPLOT_STATE_KEY).unwrap();
        assert!(st.sheets.iter().any(|s| matches!(s.source, SheetSource::ModelWindow(_))), "Model is listed first");
        assert!(st.sheets.iter().filter(|s| matches!(s.source, SheetSource::Layout(_))).count() >= 1, "layouts are listed");
        // The command's JSON form returns the frames the dialog's search finds for scripts.
        let r = app.session.execute("multiplot", &json!({})).unwrap();
        assert!(r["frames"].is_array() && r["skipped"].is_number());
        assert!(r["message"].as_str().is_some_and(|m| m.contains("Multi-Plot")));
    }

    #[test]
    fn frame_page_uses_the_matched_paper_or_the_frame_size() {
        let d = Drawing::new_metric();
        let paper = Frame { window: bounds(0.0, 0.0, 420.0, 297.0), paper: "ISO A3 (297.00 x 420.00 MM)", landscape: true };
        let page = frame_page(&d, &paper, 1.0);
        assert_eq!((page.paper.as_str(), page.width_mm, page.height_mm, page.landscape), ("ISO A3 (297.00 x 420.00 MM)", 297.0, 420.0, true));
        assert_eq!((page.plot_area.as_str(), page.scale_to_fit), ("window", true));
        assert_eq!(page.margins_mm, [0.0; 4], "a frame fills its paper: no margins shrink it below 1:1");
        // A frame that matched no standard paper gets a sheet of its own measured size.
        let custom = Frame { window: bounds(0.0, 0.0, 500.0, 1000.0), paper: "Unknown", landscape: false };
        let page = frame_page(&d, &custom, 0.1);
        assert!(page.paper.starts_with("User (") && page.paper.contains("50.00 x 100.00"), "{}", page.paper);
        assert_eq!((page.width_mm, page.height_mm, page.landscape), (50.0, 100.0, false));
        assert_eq!(page.margins_mm, [0.0; 4]);
        // A wide frame keeps its landscape orientation instead of printing on portrait paper.
        let wide = Frame { window: bounds(0.0, 0.0, 500.0, 100.0), paper: "Custom", landscape: false };
        let page = frame_page(&d, &wide, 1.0);
        assert!(page.paper.starts_with("User (") && page.paper.contains("100.00 x 500.00"), "{}", page.paper);
        assert!(page.landscape, "a 500 x 100 frame is landscape");
    }

    /// A frame sheet starts from Model's saved page setup: its plot style table, lineweights,
    /// transparency and device, with only the frame's window, paper and orientation of its own.
    /// Starting from defaults made frame PDFs colourful and thick and cleared Model's table.
    #[test]
    fn frame_page_inherits_model_plot_settings() {
        let mut d = Drawing::new_metric();
        d.model_page = Some(PageSetup {
            plot_style_table: "monochrome.ctb".into(),
            lineweights: false,
            plot_transparency: true,
            device: "CADCraft PDF".into(),
            ..cadcraft_render::paper::default_model_page(&d)
        });
        let frame = Frame { window: bounds(0.0, 0.0, 420.0, 297.0), paper: "ISO A3 (297.00 x 420.00 MM)", landscape: true };
        let page = frame_page(&d, &frame, 1.0);
        assert_eq!(page.plot_style_table, "monochrome.ctb", "the frame plots with Model's table");
        assert!(!page.lineweights, "Model's lineweights off reach the frame");
        assert!(page.plot_transparency);
        assert_eq!(page.device, "CADCraft PDF");
        // The sheet is the frame's: window, paper, orientation and no margins.
        assert_eq!((page.plot_area.as_str(), page.scale_to_fit), ("window", true));
        assert_eq!(page.plot_window, [0.0, 0.0, 420.0, 297.0]);
        assert_eq!((page.width_mm, page.height_mm, page.landscape, page.margins_mm), (297.0, 420.0, true, [0.0; 4]));
    }

    #[test]
    fn find_frames_replaces_its_frames_and_caps_the_list() {
        let d = Drawing::new_metric();
        let mut sheets = vec![sheet(true, SheetSource::ModelWindow(bounds(0.0, 0.0, 10.0, 10.0)))];
        let found = vec![vec![
            Frame { window: bounds(0.0, 0.0, 210.0, 297.0), paper: "ISO A4 (210.00 x 297.00 MM)", landscape: false },
            Frame { window: bounds(300.0, 0.0, 510.0, 297.0), paper: "ISO A4 (210.00 x 297.00 MM)", landscape: false },
        ]];
        let (added, capped) = add_frame_sheets(&mut sheets, &d, &found, 1.0);
        assert_eq!((added, capped), (2, false));
        // Pressing Find Frames again replaces the two frames rather than adding them twice.
        let (added, _) = add_frame_sheets(&mut sheets, &d, &found, 1.0);
        assert_eq!(added, 2);
        assert_eq!(sheets.iter().filter(|s| matches!(s.source, SheetSource::ModelFrame(_))).count(), 2);
        assert_eq!(sheets.iter().filter(|s| matches!(s.source, SheetSource::ModelWindow(_))).count(), 1, "other sheets stay");
        // More frames than the cap are cut to MAX_FRAME_SHEETS.
        let many = vec![
            (0..MAX_FRAME_SHEETS + 5)
                .map(|i| Frame {
                    window: bounds(i as f64 * 300.0, 0.0, i as f64 * 300.0 + 210.0, 297.0),
                    paper: "ISO A4 (210.00 x 297.00 MM)",
                    landscape: false,
                })
                .collect::<Vec<_>>(),
        ];
        let (added, capped) = add_frame_sheets(&mut sheets, &d, &many, 1.0);
        assert_eq!((added, capped), (MAX_FRAME_SHEETS, true));
    }

    /// Finding frames checks only those frames: the Model sheet and layouts (empty ones give
    /// blank pages) are unticked. A search that finds nothing keeps the checked sheets.
    #[test]
    fn finding_frames_checks_only_the_frames() {
        let d = Drawing::new_metric();
        let mut sheets = vec![
            sheet(true, SheetSource::ModelWindow(bounds(0.0, 0.0, 1000.0, 700.0))),
            sheet(true, SheetSource::Layout("Layout1".into())),
            sheet(true, SheetSource::Layout("Layout2".into())),
        ];
        let frames = vec![vec![
            Frame { window: bounds(0.0, 0.0, 420.0, 297.0), paper: "ISO A3 (297.00 x 420.00 MM)", landscape: true },
            Frame { window: bounds(500.0, 0.0, 920.0, 297.0), paper: "ISO A3 (297.00 x 420.00 MM)", landscape: true },
            Frame { window: bounds(1000.0, 0.0, 1297.0, 420.0), paper: "ISO A3 (297.00 x 420.00 MM)", landscape: false },
        ]];
        let (added, _) = apply_find_frames(&mut sheets, &d, &frames, 1.0);
        assert_eq!(added, 3);
        let checked: Vec<bool> = sheets.iter().map(|s| s.enabled).collect();
        assert_eq!(checked, vec![false, false, false, true, true, true], "only the three frames stay ticked");
        // A second search that finds nothing does not wipe the selection.
        let (added, _) = apply_find_frames(&mut sheets, &d, &[], 1.0);
        assert_eq!(added, 0);
        assert!(!sheets[0].enabled && !sheets[1].enabled, "the Model sheet and layouts stay unticked");
    }

    #[test]
    fn preview_resolution_follows_the_sheet_size() {
        let a4 = PageSetup { width_mm: 210.0, height_mm: 297.0, ..PageSetup::default() };
        // 800 px across A4's 297 mm (11.7 in) is about 68 dpi, not 300.
        let dpi = preview_dpi(&a4, 800.0);
        assert!((dpi - 800.0 / (297.0 / 25.4)).abs() < 1e-9, "{dpi}");
        // Small sheets cap at 300 dpi; very large ones floor at the plotter's 50 dpi.
        let small = PageSetup { width_mm: 40.0, height_mm: 50.0, ..PageSetup::default() };
        assert_eq!(preview_dpi(&small, 800.0), 300.0);
        let big = PageSetup { width_mm: 1000.0, height_mm: 2000.0, ..PageSetup::default() };
        assert_eq!(preview_dpi(&big, 800.0), 50.0);
    }

    #[test]
    fn only_pdf_output_paths_are_accepted() {
        assert!(is_pdf_path("/tmp/out.pdf") && is_pdf_path("C:\\out\\Plan.PDF"));
        assert!(!is_pdf_path("/tmp/out.png") && !is_pdf_path("/tmp/out") && !is_pdf_path(""));
    }

    #[test]
    fn sheet_params_carry_the_window_and_page_setup() {
        let mut p = PageSetup {
            paper: "ISO A3 (297.00 x 420.00 MM)".into(),
            width_mm: 297.0,
            height_mm: 420.0,
            margins_mm: [1.0, 2.0, 3.0, 4.0],
            landscape: true,
            scale_to_fit: false,
            scale: 0.5,
            center: true,
            plot_style_table: "monochrome.ctb".into(),
            ..PageSetup::default()
        };
        p.device = "CADCraft PDF".into();
        let base = sheet(true, SheetSource::ModelFrame(bounds(1.0, 2.0, 421.0, 299.0)));
        let mut sheet = MultiPlotSheet { page: p.clone(), ..base };
        let params = multiplot_sheet_params(&sheet).unwrap();
        assert_eq!(params["layout"], "Model");
        assert_eq!(params["plotArea"], "window");
        assert_eq!(params["window"], json!([[1.0, 2.0], [421.0, 299.0]]));
        assert_eq!(params["device"], "CADCraft PDF");
        assert_eq!(params["paper"], json!("ISO A3 (297.00 x 420.00 MM)"), "a standard sheet keeps its paper name and units: {params}");
        assert!(params.get("width").is_none() && params.get("height").is_none(), "{params}");
        assert_eq!(params["margins"], json!([1.0, 2.0, 3.0, 4.0]));
        assert_eq!(params["landscape"], json!(true));
        assert_eq!(params["fit"], json!(false));
        assert_eq!(params["scale"], json!(0.5));
        assert_eq!(params["center"], json!(true));
        assert_eq!(params["plotStyleTable"], "monochrome.ctb");
        assert_eq!(params["modelView"], json!({ "twist": 0.0, "center": [0.0, 0.0] }), "a detected frame plots in plan view");
        // A Model window (the model extents, not a detected frame) keeps the Model view.
        sheet.source = SheetSource::ModelWindow(bounds(1.0, 2.0, 421.0, 299.0));
        assert!(multiplot_sheet_params(&sheet).unwrap().get("modelView").is_none());
        // A layout sheet plots by its layout name and keeps its saved fixed scale.
        sheet.source = SheetSource::Layout("Layout1".into());
        let params = multiplot_sheet_params(&sheet).unwrap();
        assert_eq!(params["layout"], "Layout1");
        assert_eq!(params["scale"], json!(0.5));
        assert_eq!(params["paper"], json!("ISO A3 (297.00 x 420.00 MM)"));
        assert_eq!(params["margins"], json!([1.0, 2.0, 3.0, 4.0]));
        assert!(params.get("window").is_none() && params.get("plotArea").is_none());
    }

    /// A detected frame on a standard paper fills that paper with no margins (not the paper's
    /// 5 mm printing margins, which shrank an A3 frame to 96.6 %), sent as zero margins, and
    /// plots in plan view.
    #[test]
    fn standard_frame_page_fills_its_paper_with_no_margins() {
        let d = Drawing::new_metric();
        let frame = Frame { window: bounds(0.0, 0.0, 420.0, 297.0), paper: "ISO A3 (297.00 x 420.00 MM)", landscape: true };
        let page = frame_page(&d, &frame, 1.0);
        assert_eq!(page.margins_mm, [0.0; 4]);
        let mut sheet = sheet(true, SheetSource::ModelFrame(frame.window));
        sheet.page = page;
        let params = multiplot_sheet_params(&sheet).unwrap();
        assert_eq!(params["paper"], json!("ISO A3 (297.00 x 420.00 MM)"), "{params}");
        assert!(params.get("width").is_none() && params.get("height").is_none(), "{params}");
        assert_eq!(params["margins"], json!([0.0, 0.0, 0.0, 0.0]));
        assert_eq!(params["modelView"], json!({ "twist": 0.0, "center": [0.0, 0.0] }));
    }

    /// An A3 frame plotted with its sheet's parameters fills the 420 mm sheet 1:1: the frame's
    /// border reaches both edges of the page (with the paper's 5 mm margins it was 96.6 % wide).
    /// The frame's sheet also carries Model's monochrome table, so a red line plots black.
    #[test]
    fn an_a3_frame_plots_one_to_one_and_with_model_plot_styles() {
        let mut d = Drawing::new_metric();
        let mut add = |kind: cadcraft_doc::EntityKind, color: cadcraft_color::Color| {
            d.add(&Space::Model, cadcraft_doc::Common { color, ..Default::default() }, kind).unwrap();
        };
        let corners = [(0.0, 0.0), (420.0, 0.0), (420.0, 297.0), (0.0, 297.0)];
        for (i, &(x0, y0)) in corners.iter().enumerate() {
            let (x1, y1) = corners[(i + 1) % corners.len()];
            add(
                cadcraft_doc::EntityKind::Line(cadcraft_doc::Line {
                    a: cadcraft_geom::Vec3::new(x0, y0, 0.0),
                    b: cadcraft_geom::Vec3::new(x1, y1, 0.0),
                }),
                cadcraft_color::Color::Index(7),
            );
        }
        add(
            cadcraft_doc::EntityKind::Line(cadcraft_doc::Line {
                a: cadcraft_geom::Vec3::new(40.0, 150.0, 0.0),
                b: cadcraft_geom::Vec3::new(380.0, 150.0, 0.0),
            }),
            cadcraft_color::Color::Index(1),
        );
        d.model_page =
            Some(PageSetup { plot_style_table: "monochrome.ctb".into(), lineweights: false, ..cadcraft_render::paper::default_model_page(&d) });
        let frame = Frame { window: bounds(0.0, 0.0, 420.0, 297.0), paper: "ISO A3 (297.00 x 420.00 MM)", landscape: true };
        let mut sheet = sheet(true, SheetSource::ModelFrame(frame.window));
        sheet.page = frame_page(&d, &frame, 1.0);
        let mut params = multiplot_sheet_params(&sheet).unwrap();
        params["output"] = json!("png");
        params["resolution"] = json!(50);
        params["device"] = json!("None");
        let png = cadcraft_io::plotter::plot(&d, &Space::Model, &params).unwrap();
        let img = cadcraft_io::raster::decode(&png).unwrap();
        let (w, h) = (img.width(), img.height());
        let rgba = img.rgba();
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (w, 0, h, 0);
        let mut red = 0usize;
        for y in 0..h {
            for x in 0..w {
                let p = &rgba[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize];
                if p[..3].iter().all(|&v| v < 128) {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                } else if p[0] > 180 && p[1] < 100 && p[2] < 100 {
                    red += 1;
                }
            }
        }
        let drawn_w = f64::from(max_x + 1 - min_x) / f64::from(w);
        let drawn_h = f64::from(max_y + 1 - min_y) / f64::from(h);
        assert!(drawn_w > 0.99 && drawn_h > 0.99, "the A3 frame fills its sheet 1:1: {drawn_w:.3} x {drawn_h:.3} of {w}x{h}");
        assert_eq!(red, 0, "Model's monochrome table plots the red line black");
    }

    fn fake_plot(_: &Drawing, _: &Space, opts: &Value) -> Result<Vec<u8>, String> {
        if opts.get("output").and_then(Value::as_str) == Some("png") {
            let raster = cadcraft_doc::Raster::new(4, 4, vec![255; 4 * 4 * 4]).ok_or("bad test raster")?;
            return cadcraft_io::raster::encode_png(&raster).map_err(|e| e.to_string());
        }
        Ok(b"%PDF-1.4 test".to_vec())
    }

    /// Save Individual PDFs writes PDF even when a sheet's chosen device is PNG or SVG (the
    /// dialog is PDF-only), instead of refusing that device against the .pdf path.
    #[test]
    fn individual_save_writes_pdf_for_a_sheet_with_a_png_device() {
        use cadcraft_engine::cmd::file::{IoHooks, io, set_io};
        set_io(IoHooks { read: |_, _| Err("no reader in tests".into()), write: |_, _| Err("no writer in tests".into()), plot: Some(fake_plot) });
        if io().and_then(|h| h.plot).is_none() {
            return;
        }
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let a4 = cadcraft_render::paper_size("A4").unwrap();
        let page = PageSetup {
            device: "CADCraft PNG".into(),
            paper: a4.name.into(),
            width_mm: a4.width_mm,
            height_mm: a4.height_mm,
            margins_mm: a4.margins_mm(),
            landscape: true,
            ..PageSetup::default()
        };
        let sheets = vec![MultiPlotSheet {
            enabled: true,
            source: SheetSource::Layout("Layout1".into()),
            page,
            preview_texture: None,
            preview_revision: None,
        }];
        let base = std::env::temp_dir().join(format!("cadcraft-multiplot-test-{}.pdf", std::process::id()));
        let base = base.to_string_lossy().to_string();
        let path = multiplot_individual_paths(&base, &sheets)[0].clone();
        let _ = std::fs::remove_file(&path);
        assert!(save_multiplot(&mut app, &base, MultiPlotOutput::Individual, &sheets, false), "the PNG-device sheet still saves as PDF");
        assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF"));
        let _ = std::fs::remove_file(&path);
    }

    /// Save Individual PDFs refuses to replace existing target files unless overwrite is
    /// confirmed: what the file dialog warns about (`<stem>.pdf`) is not the file this mode
    /// writes (`<stem>_<part>.pdf`). With overwrite the file is replaced.
    #[test]
    fn existing_individual_pdfs_are_not_replaced_without_confirmation() {
        use cadcraft_engine::cmd::file::{IoHooks, io, set_io};
        set_io(IoHooks { read: |_, _| Err("no reader in tests".into()), write: |_, _| Err("no writer in tests".into()), plot: Some(fake_plot) });
        if io().and_then(|h| h.plot).is_none() {
            return;
        }
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let sheets = vec![
            sheet(true, SheetSource::ModelFrame(bounds(0.0, 0.0, 210.0, 297.0))),
            sheet(true, SheetSource::ModelFrame(bounds(300.0, 0.0, 510.0, 297.0))),
        ];
        let dir = std::env::temp_dir().join(format!("cadcraft-multiplot-overwrite-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("batch.pdf").to_string_lossy().to_string();
        let paths = multiplot_individual_paths(&base, &sheets);
        std::fs::write(&paths[1], b"old").unwrap();
        assert_eq!(existing_outputs(&base, MultiPlotOutput::Individual, &sheets), vec![paths[1].clone()]);
        assert!(overwrite_pending(&base, MultiPlotOutput::Individual, &sheets).is_some());
        assert_eq!(overwrite_pending(&base, MultiPlotOutput::Merged, &sheets).map(|p| p.files.len()), None, "the merged file itself is new");
        // Not confirmed: nothing is written, the existing file keeps its content.
        assert!(!save_multiplot(&mut app, &base, MultiPlotOutput::Individual, &sheets, false));
        assert_eq!(std::fs::read(&paths[1]).unwrap(), b"old");
        assert!(!std::path::Path::new(&paths[0]).exists(), "no file is written when the save is refused");
        // Confirmed: both are written and the old file is replaced.
        assert!(save_multiplot(&mut app, &base, MultiPlotOutput::Individual, &sheets, true));
        assert!(std::fs::read(&paths[1]).unwrap().starts_with(b"%PDF"));
        assert!(std::fs::read(&paths[0]).unwrap().starts_with(b"%PDF"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The merged PDF replaces its own file only when overwrite is confirmed.
    #[test]
    fn an_existing_merged_pdf_is_not_replaced_without_confirmation() {
        use cadcraft_engine::cmd::file::{IoHooks, io, set_io};
        set_io(IoHooks { read: |_, _| Err("no reader in tests".into()), write: |_, _| Err("no writer in tests".into()), plot: Some(fake_plot) });
        if io().and_then(|h| h.plot).is_none() {
            return;
        }
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let sheets = vec![sheet(true, SheetSource::Layout("Layout1".into()))];
        let dir = std::env::temp_dir().join(format!("cadcraft-multiplot-merged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("batch.pdf").to_string_lossy().to_string();
        std::fs::write(&base, b"old").unwrap();
        assert_eq!(existing_outputs(&base, MultiPlotOutput::Merged, &sheets), vec![base.clone()]);
        assert!(!save_multiplot(&mut app, &base, MultiPlotOutput::Merged, &sheets, false));
        assert_eq!(std::fs::read(&base).unwrap(), b"old");
        assert!(save_multiplot(&mut app, &base, MultiPlotOutput::Merged, &sheets, true));
        assert!(std::fs::read(&base).unwrap().starts_with(b"%PDF"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Saving frame sheets leaves Model's plot style table as it was: the frames plot with it
    /// (and send it back to the plot), so Model keeps it instead of being cleared to None.
    #[test]
    fn saving_a_frame_keeps_models_plot_style_table() {
        use cadcraft_engine::cmd::file::{IoHooks, io, set_io};
        set_io(IoHooks { read: |_, _| Err("no reader in tests".into()), write: |_, _| Err("no writer in tests".into()), plot: Some(fake_plot) });
        if io().and_then(|h| h.plot).is_none() {
            return;
        }
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.session.execute("pagesetup", &json!({ "layout": "Model", "plotStyleTable": "monochrome.ctb" })).unwrap();
        let frame = Frame { window: bounds(0.0, 0.0, 420.0, 297.0), paper: "ISO A3 (297.00 x 420.00 MM)", landscape: true };
        let sheets = {
            let d = app.session.doc().unwrap();
            vec![model_sheet(frame_page(d, &frame, 1.0), frame.window, true)]
        };
        let dir = std::env::temp_dir().join(format!("cadcraft-multiplot-table-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("batch.pdf").to_string_lossy().to_string();
        assert!(save_multiplot(&mut app, &base, MultiPlotOutput::Individual, &sheets, false));
        let table = app.session.doc().unwrap().model_page.as_ref().map(|p| p.plot_style_table.clone()).unwrap_or_default();
        assert_eq!(table, "monochrome.ctb", "saving a frame leaves Model's plot style table alone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The dialog draws a cached preview as a thumbnail and the Overwrite question, and stays
    /// open (with the question waiting) when no answer is clicked.
    #[test]
    fn the_dialog_draws_preview_thumbnails_and_the_overwrite_question() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        open(&mut app);
        let mut open_flag = true;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            dialog(&mut app, ui.ctx(), &mut open_flag);
        });
        out.textures_delta.clear();
        let mut st = temp::<MultiPlotState>(&ctx, MULTIPLOT_STATE_KEY).unwrap();
        let tex = ctx.load_texture(
            "mp_thumb",
            egui::ColorImage::from_rgba_unmultiplied([2, 1], &[0, 0, 0, 255, 255, 255, 255, 255]),
            egui::TextureOptions::LINEAR,
        );
        st.sheets[0].preview_texture = Some(tex);
        st.pending_overwrite =
            Some(PendingOverwrite { base: "batch.pdf".into(), mode: MultiPlotOutput::Individual, files: vec!["/tmp/batch_Model_1.pdf".into()] });
        set_temp(&ctx, MULTIPLOT_STATE_KEY, st);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            dialog(&mut app, ui.ctx(), &mut open_flag);
        });
        out.textures_delta.clear();
        assert!(open_flag, "the dialog stays open while the question waits");
        let st = temp::<MultiPlotState>(&ctx, MULTIPLOT_STATE_KEY).unwrap();
        assert!(st.pending_overwrite.is_some(), "no answer was clicked, so the question stays");
    }

    /// A cached preview is drawn as a thumbnail in the sheet list, keeping its aspect inside the
    /// box (and never enlarged past its own pixels).
    #[test]
    fn thumbnails_keep_the_preview_aspect_inside_the_box() {
        let box_size = egui::Vec2::new(64.0, 48.0);
        let wide = thumbnail_size([800, 566], box_size);
        assert!((wide.x - 64.0).abs() < 1e-4 && (wide.x / wide.y - 800.0 / 566.0).abs() < 1e-3, "{wide:?}");
        let tall = thumbnail_size([566, 800], box_size);
        assert!((tall.y - 48.0).abs() < 1e-4 && (tall.x / tall.y - 566.0 / 800.0).abs() < 1e-3, "{tall:?}");
        let small = thumbnail_size([20, 10], box_size);
        assert_eq!((small.x, small.y), (20.0, 10.0), "a tiny preview is not enlarged past its pixels");
    }

    /// A save that started from one Multi-Plot dialog does not close a dialog reopened while the
    /// file picker was up (a later generation).
    #[test]
    fn save_closes_only_the_dialog_that_started_it() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        open(&mut app);
        let started = MULTIPLOT_GEN.load(Ordering::Relaxed);
        assert_eq!(app.ui.dialog.as_deref(), Some("multiplot"));
        close_after_save(&mut app, started);
        assert_eq!(app.ui.dialog, None, "the dialog that started the save closes");
        open(&mut app);
        assert_eq!(app.ui.dialog.as_deref(), Some("multiplot"));
        assert_eq!(MULTIPLOT_GEN.load(Ordering::Relaxed), started + 1);
        close_after_save(&mut app, started);
        assert_eq!(app.ui.dialog.as_deref(), Some("multiplot"), "a reopened dialog stays open");
        // A dialog of another kind is left alone too.
        app.ui.dialog = Some("plot".into());
        let now = MULTIPLOT_GEN.load(Ordering::Relaxed);
        close_after_save(&mut app, now);
        assert_eq!(app.ui.dialog.as_deref(), Some("plot"));
    }

    /// Previews carry the drawing revision they were rendered at: a drawing edit makes them
    /// stale, and Preview All regenerates them.
    #[test]
    fn previews_follow_the_drawing_revision() {
        use cadcraft_engine::cmd::file::{IoHooks, io, set_io};
        set_io(IoHooks { read: |_, _| Err("no reader in tests".into()), write: |_, _| Err("no writer in tests".into()), plot: Some(fake_plot) });
        if io().and_then(|h| h.plot).is_none() {
            return;
        }
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let mut sheets = vec![sheet(true, SheetSource::Layout("Layout1".into()))];
        let old = app.session.state().unwrap().revision;
        let tex = ctx.load_texture("mp_stale", egui::ColorImage::from_rgba_unmultiplied([1, 1], &[0, 0, 0, 255]), egui::TextureOptions::LINEAR);
        sheets[0].preview_texture = Some(tex);
        sheets[0].preview_revision = Some(old);
        assert!(preview_current(&sheets[0], old));
        // An edit bumps the drawing revision: the cached preview is now stale.
        let _ = app.session.doc_mut().unwrap();
        let new = app.session.state().unwrap().revision;
        assert_ne!(old, new);
        assert!(!preview_current(&sheets[0], new));
        refresh_stale_previews(&mut app, &ctx, &mut sheets, new, 200.0);
        assert!(preview_current(&sheets[0], new), "Preview All regenerates the stale preview");
        // A sheet edit drops the preview and its revision.
        invalidate_preview(&mut sheets[0]);
        assert!(sheets[0].preview_texture.is_none() && sheets[0].preview_revision.is_none());
        // Disabled sheets are not regenerated.
        let mut off = vec![sheet(false, SheetSource::Layout("Layout1".into()))];
        refresh_stale_previews(&mut app, &ctx, &mut off, new, 200.0);
        assert!(!preview_current(&off[0], new));
    }
}
