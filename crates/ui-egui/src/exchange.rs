//! EXPORT, IMPORT, PUBLISH and PREVIEW from a menu, the tool bar or the command line: the first
//! three ask for a file, PREVIEW shows the plot in a window. Calls with parameters (scripts, the
//! control channel, MCP) never get here and never open a dialog: they run the engine commands.

use craft::behavior::ColumnWidth;
use craft::theme::variant::Tone;
use craft::ui::contract::{Bind, Props as _, Show, ShowContainer as _, Sizing};
use craft::ui::layout::GridFit;
use craft::ui::layout_components::{Grid, Row};
use craft::ui::style::TypeRole;

use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::dialog::Dialog;
use craft::ui::display::Text;
use craft::ui::runtime::focus::FocusRequest;
use craft::ui::text::{NumberField, TextField};
use egui::{Pos2, Rect, Sense, TextureHandle, Vec2, pos2, vec2};
use serde_json::{Value, json};

use crate::managers::PreviewRequest;
use crate::{CadApp, Pick};

/// Handle a typed or menu-invoked file exchange command (`id` may be an alias).
pub fn route(app: &mut CadApp, id: &str) -> Result<Value, String> {
    let title = app.session.state().map(|s| s.title.clone()).unwrap_or_default();
    let stem = std::path::Path::new(&title).file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.is_empty());
    let stem = stem.unwrap_or_else(|| "Drawing".into());
    match id {
        "preview" | "pre" => {
            app.preview_generation = app.preview_generation.wrapping_add(1);
            app.ui.dialog = Some("preview".into());
            Ok(Value::Null)
        }
        "import" | "imp" => app
            .pick_then(Pick::Open, |app, path| app.run("import", json!({ "path": path })))
            .unwrap_or_else(|| no_picker(app, "IMPORT", r#"import {"path": "parts.dxf"}"#)),
        "publish" => {
            if app.pending_pick.is_some() {
                return Err(app.refuse_pick("A file dialog is already open; answer it first.".into()));
            }
            app.ui.dialog = Some("publish".into());
            Ok(Value::Null)
        }
        "pdfimport" | "pdfi" => app
            .pick_then(Pick::Pdf, |app, path| {
                import_pdf_window(app, path);
                Ok(Value::Null)
            })
            .unwrap_or_else(|| no_picker(app, "PDFIMPORT", r#"pdfimport {"path": "plan.pdf", "page": 1}"#)),
        _ => app
            .pick_then(Pick::Save(format!("{stem}.svg")), |app, path| {
                if cadcraft_doc::Format::from_path(&path) == Some(cadcraft_doc::Format::Svg) {
                    export_svg_window(app, path);
                    return Ok(Value::Null);
                }
                let params = version_params(&app.ui, &path);
                app.run("export", params)
            })
            .unwrap_or_else(|| no_picker(app, "EXPORT", r#"export {"format": "svg"}"#)),
    }
}

/// A chosen PDF and the editable content requested from its page.
struct PdfImport {
    /// The drawing the window was opened for; the page goes there even if another is shown now.
    doc: Option<u64>,
    path: String,
    page: u32,
    scale: f64,
    at: [f64; 2],
    password: String,
    text: bool,
    fills: bool,
    lineweights: bool,
    focus_page: bool,
    error: Option<String>,
}

thread_local! {
    static PDF_PENDING: std::cell::RefCell<Option<PdfImport>> = const { std::cell::RefCell::new(None) };
}

/// Open the Import PDF window for the file `path` and the active drawing.
pub(crate) fn import_pdf_window(app: &mut CadApp, path: String) {
    let doc = app.session.state().ok().map(|s| s.uid);
    PDF_PENDING.with(|pending| {
        *pending.borrow_mut() = Some(PdfImport {
            doc,
            path,
            page: 1,
            scale: 1.0,
            at: [0.0, 0.0],
            password: String::new(),
            text: true,
            fills: true,
            lineweights: true,
            focus_page: true,
            error: None,
        });
    });
    app.ui.dialog = Some("pdfimport".into());
}

/// Show page and content options before adding the selected PDF page to the drawing.
pub fn pdf_dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let Some(mut state) = PDF_PENDING.with(|pending| pending.borrow_mut().take()) else {
        *open = false;
        return;
    };
    let name = std::path::Path::new(&state.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let (mut import, mut cancel) = (false, false);
    let height = if state.error.is_some() { 304.0 } else { 270.0 };
    let window = crate::dialogs::tool(
        ctx,
        egui::Id::unique("cc_pdf_import"),
        Dialog::new(crate::tl!("Import PDF")).opened(Bind::bound(open)).resizable(true).overlay(|o| o.size(egui::vec2(340.0, height))),
        |ui| {
            Text::new(name.to_string()).show(ui);
            ui.horizontal(|ui| {
                let label = Text::new(crate::tl!("Page number")).show(ui);
                let mut page = NumberField::named(crate::tl!("Page number"), Bind::given(f64::from(state.page)))
                    .range(1.0..=100_000.0)
                    .whole_only(true)
                    .max_decimals(0)
                    .sizing(Sizing::Content);
                if std::mem::take(&mut state.focus_page) {
                    page = page.request_focus(FocusRequest::Take);
                }
                let edit = page.show(ui).edit;
                edit.response.labelled_by(label.id);
                if let Some(value) = edit.events.landed() {
                    state.page = *value as u32;
                }
            });
            Row::new().show(ui, |ui, _| {
                let label = Text::new(crate::tl!("Scale factor")).show(ui);
                NumberField::named(crate::tl!("Scale factor"), Bind::bound(&mut state.scale))
                    .step(0.1)
                    .step_keeps_decimals()
                    .max_decimals(9)
                    .range(1e-9..=1e9)
                    .show(ui)
                    .edit
                    .response
                    .labelled_by(label.id);
            });
            Row::new().show(ui, |ui, _| {
                let label = Text::new(crate::tl!("Insertion X")).show(ui);
                NumberField::named(crate::tl!("Insertion X"), Bind::bound(&mut state.at[0]))
                    .step_keeps_decimals()
                    .max_decimals(9)
                    .range(-1e9..=1e9)
                    .show(ui)
                    .edit
                    .response
                    .labelled_by(label.id);
                let label = Text::new(crate::tl!("Insertion Y")).show(ui);
                NumberField::named(crate::tl!("Insertion Y"), Bind::bound(&mut state.at[1]))
                    .step_keeps_decimals()
                    .max_decimals(9)
                    .range(-1e9..=1e9)
                    .show(ui)
                    .edit
                    .response
                    .labelled_by(label.id);
            });
            Row::new().show(ui, |ui, _| {
                let label = Text::new(crate::tl!("Password")).show(ui);
                TextField::new(crate::tl!("Password"), Bind::bound(&mut state.password))
                    .limit(None)
                    .masked()
                    .sizing(Sizing::FillWidth)
                    .show(ui)
                    .response
                    .labelled_by(label.id);
            });
            Checkbox::new(Bind::bound(&mut state.text)).label(crate::tl!("Import text as TEXT")).show(ui);
            Checkbox::new(Bind::bound(&mut state.fills)).label(crate::tl!("Import filled shapes as solid hatches")).show(ui);
            Checkbox::new(Bind::bound(&mut state.lineweights)).label(crate::tl!("Use the PDF's line widths")).show(ui);
            Row::new().show(ui, |ui, _| {
                import = Button::new(crate::tl!("Import Page")).show(ui).clicked();
                cancel |= Button::new(crate::tl!("Cancel")).show(ui).clicked();
            });
            // Keep the retry button in place when a reader reports an error.
            if let Some(error) = &state.error {
                let shown = Text::new(crate::tf!("Import failed: {error}", error = error)).tone(Tone::Warn).show(ui);
                // Focus stays on the Import button, so the failure is announced.
                ui.ctx().accesskit_node_builder(shown.id, |node| node.set_live(egui::accesskit::Live::Assertive));
            }
        },
    );
    if window.escaped {
        cancel = true;
    }
    if import {
        let mut params = json!({ "path": state.path, "page": state.page, "scale": state.scale, "at": state.at, "text": state.text, "fills": state.fills, "lineweights": state.lineweights });
        if !state.password.is_empty() {
            params["password"] = json!(state.password);
        }
        let index = state.doc.and_then(|uid| app.session.docs.iter().position(|d| d.uid == uid));
        let result = match index {
            None => Err(crate::tl!("The drawing this window was opened for is closed; nothing was imported.").to_string()),
            Some(i) if i != app.session.active => app.run("document.switch", json!({ "index": i })).and_then(|_| app.run("pdfimport", params)),
            Some(_) => app.run("pdfimport", params),
        };
        match result {
            Ok(_) => *open = false,
            Err(error) => state.error = Some(error),
        }
    }
    if cancel {
        *open = false;
    }
    if *open {
        PDF_PENDING.with(|pending| *pending.borrow_mut() = Some(state));
    }
}

/// A chosen SVG file and how the drawing is written to it.
struct SvgExport {
    /// The drawing the window was opened for; it is the one written even if another is shown now.
    doc: Option<u64>,
    path: String,
    true_size: bool,
    /// One group per layer; only with `true_size`.
    layer_groups: bool,
    transparent: bool,
    focus: bool,
    error: Option<String>,
}

thread_local! {
    static SVG_PENDING: std::cell::RefCell<Option<SvgExport>> = const { std::cell::RefCell::new(None) };
}

/// Open the Export SVG window for the file `path` and the active drawing.
fn export_svg_window(app: &mut CadApp, path: String) {
    let doc = app.session.state().ok().map(|s| s.uid);
    SVG_PENDING.with(|pending| {
        *pending.borrow_mut() = Some(SvgExport { doc, path, true_size: false, layer_groups: false, transparent: false, focus: true, error: None });
    });
    app.ui.dialog = Some("exportsvg".into());
}

/// Ask how to write the chosen SVG file: a picture to look at, or one a cutter reads at its size.
pub fn svg_dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let Some(mut state) = SVG_PENDING.with(|pending| pending.borrow_mut().take()) else {
        *open = false;
        return;
    };
    let name = std::path::Path::new(&state.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let (mut export, mut cancel) = (false, false);
    egui::Window::new(crate::tl!("Export SVG")).id(egui::Id::unique("cc_svg_export")).open(open).collapsible(false).resizable(false).show(
        ctx,
        |ui| {
            ui.label(&name);
            ui.checkbox(&mut state.true_size, crate::tl!("True size for a laser cutter or CAM"));
            ui.indent("cc_svg_true_size", |ui| {
                ui.weak(crate::tl!("In millimetres, without a margin, and only the layers that plot."));
                ui.add_enabled_ui(state.true_size, |ui| ui.checkbox(&mut state.layer_groups, crate::tl!("One group for each layer")));
            });
            ui.checkbox(&mut state.transparent, crate::tl!("Transparent background"));
            if let Some(error) = &state.error {
                let t = crate::theme::Tokens::get();
                let shown = ui.label(egui::RichText::new(crate::tf!("Export failed: {error}", error = error)).color(t.warn));
                // Focus stays on the Export SVG button, so the failure is announced.
                ui.ctx().accesskit_node_builder(shown.id, |node| node.set_live(egui::accesskit::Live::Assertive));
            }
            ui.horizontal(|ui| {
                let button = ui.button(crate::tl!("Export SVG"));
                if state.focus {
                    button.request_focus();
                    state.focus = false;
                }
                export = button.clicked();
                cancel = ui.button(crate::tl!("Cancel")).clicked();
            });
        },
    );
    if crate::framework::escape_pressed(ctx) {
        cancel = true;
    }
    if export && !cancel {
        let background = if state.transparent { "transparent" } else { "white" };
        let params = json!({ "path": state.path, "trueSize": state.true_size, "layerGroups": state.true_size && state.layer_groups, "background": background });
        let index = state.doc.and_then(|uid| app.session.docs.iter().position(|d| d.uid == uid));
        let result = match index {
            None => Err(crate::tl!("The drawing this window was opened for is closed; nothing was exported.").to_string()),
            Some(i) if i != app.session.active => app.run("document.switch", json!({ "index": i })).and_then(|_| app.run("export", params)),
            Some(_) => app.run("export", params),
        };
        match result {
            Ok(_) => *open = false,
            Err(error) => state.error = Some(error),
        }
    }
    if cancel {
        *open = false;
    }
    if *open {
        SVG_PENDING.with(|pending| *pending.borrow_mut() = Some(state));
    }
}

/// SAVEAS or EXPORT parameters for a path picked in the Save or Export dialog: a DXF or DWG file is
/// written in the version chosen under File ▸ Default Save Format (#3213), whatever version the
/// drawing was read in; other formats have no version.
pub(crate) fn version_params(ui: &crate::UiState, path: &str) -> Value {
    let drawing_file = matches!(cadcraft_doc::Format::from_path(path), Some(cadcraft_doc::Format::Dxf | cadcraft_doc::Format::Dwg));
    match crate::SaveVersion::parse(&ui.save_version) {
        Some(v) if drawing_file => json!({ "path": path, "version": v.year() }),
        _ => json!({ "path": path }),
    }
}

/// Without a file dialog, say on the command line how to run the command with parameters.
fn no_picker(app: &mut CadApp, name: &str, example: &str) -> Result<Value, String> {
    let msg = format!("{name}: there is no file dialog here; run it with parameters, e.g. {example}");
    app.session.echo(msg.clone());
    Err(msg)
}

/// How far the preview can be zoomed in, as a multiple of the whole sheet fitting its area.
const MAX_ZOOM: f32 = 24.0;
/// How long (seconds) the view must rest before the part in view is drawn again in more detail.
const SETTLE: f64 = 0.15;

/// How the sheet's image sits in the preview area: `zoom` 1 fits the whole sheet, `pan` moves the
/// image's centre from the area's centre (points).
#[derive(Clone, Copy, Debug, PartialEq)]
struct PanZoom {
    zoom: f32,
    pan: Vec2,
}

impl Default for PanZoom {
    /// The whole sheet in view.
    fn default() -> Self {
        PanZoom { zoom: 1.0, pan: Vec2::ZERO }
    }
}

impl PanZoom {
    /// Points per image pixel when the whole image fits `area`.
    fn fit(area: Rect, image: Vec2) -> f32 {
        (area.width() / image.x.max(1.0)).min(area.height() / image.y.max(1.0)).max(1e-6)
    }

    /// Where the whole image is drawn.
    fn image_rect(&self, area: Rect, image: Vec2) -> Rect {
        Rect::from_center_size(area.center() + self.pan, image * (Self::fit(area, image) * self.zoom))
    }

    /// Keep the zoom in range and the image over the area: it can't be dragged away, and is
    /// centred along an axis where it is smaller than the area.
    fn clamp(&mut self, area: Rect, image: Vec2) {
        self.zoom = if self.zoom.is_finite() { self.zoom.clamp(1.0, MAX_ZOOM) } else { 1.0 };
        let size = image * (Self::fit(area, image) * self.zoom);
        let room = |image: f32, area: f32| ((image - area) / 2.0).max(0.0);
        let (rx, ry) = (room(size.x, area.width()), room(size.y, area.height()));
        self.pan =
            if self.pan.x.is_finite() && self.pan.y.is_finite() { vec2(self.pan.x.clamp(-rx, rx), self.pan.y.clamp(-ry, ry)) } else { Vec2::ZERO };
    }

    /// Zoom by `factor` about the screen point `at`, which stays over the same point of the image.
    fn zoom_at(&mut self, area: Rect, image: Vec2, at: Pos2, factor: f32) {
        if !(factor.is_finite() && factor > 0.0) {
            return;
        }
        let centre = self.image_rect(area, image).center();
        let zoom = (self.zoom * factor).clamp(1.0, MAX_ZOOM);
        let moved = at + (centre - at) * (zoom / self.zoom);
        self.zoom = zoom;
        self.pan = moved - area.center();
        self.clamp(area, image);
    }
}

/// The part of the image drawn at `shown` that is inside `area`, as fractions of the image from its
/// top-left corner `[x0, y0, x1, y1]`; `None` when none of it is.
fn visible_crop(area: Rect, shown: Rect) -> Option<[f32; 4]> {
    let v = area.intersect(shown);
    if shown.width() < 1.0 || shown.height() < 1.0 || v.width() < 1.0 || v.height() < 1.0 {
        return None;
    }
    let (w, h) = (shown.width(), shown.height());
    Some([(v.min.x - shown.min.x) / w, (v.min.y - shown.min.y) / h, (v.max.x - shown.min.x) / w, (v.max.y - shown.min.y) / h])
}

/// `crop` grown by a quarter of its size on each side (within the sheet): what is drawn in detail,
/// so that a small pan stays sharp.
fn with_margin(c: [f32; 4]) -> [f32; 4] {
    let (mx, my) = ((c[2] - c[0]) / 4.0, (c[3] - c[1]) / 4.0);
    [(c[0] - mx).max(0.0), (c[1] - my).max(0.0), (c[2] + mx).min(1.0), (c[3] + my).min(1.0)]
}

/// Whether crop `outer` covers crop `inner`.
fn covers(outer: [f32; 4], inner: [f32; 4]) -> bool {
    outer[0] <= inner[0] + 1e-4 && outer[1] <= inner[1] + 1e-4 && outer[2] >= inner[2] - 1e-4 && outer[3] >= inner[3] - 1e-4
}

/// The sheet as plotted: the whole of it drawn once, and what the preview needs to draw parts of it
/// again in more detail.
#[derive(Clone)]
struct Shown {
    base: TextureHandle,
    info: String,
    /// The sheet's width and height in mm, as plotted (the orientation applied).
    sheet_mm: Vec2,
    /// The `plot` parameters of the whole sheet.
    params: Value,
}

/// A part of the sheet drawn at the resolution of the screen it is shown on.
#[derive(Clone)]
struct Detail {
    tex: TextureHandle,
    /// The part, as fractions of the sheet from its top-left corner.
    crop: [f32; 4],
    /// The width in points the whole sheet had on screen when it was drawn.
    sheet_width: f32,
}

impl Detail {
    /// Whether it is drawn at the scale the sheet has on screen now.
    fn matches(&self, sheet_width: f32) -> bool {
        sheet_width > 0.0 && (self.sheet_width / sheet_width - 1.0).abs() < 0.01
    }
}

#[derive(Clone)]
struct Preview {
    generation: u32,
    document: (u64, Option<(u64, u64)>),
    shown: Result<Shown, String>,
    view: PanZoom,
    detail: Option<Detail>,
    /// When the view, or the size the sheet is drawn at, last changed (seconds), to draw in detail
    /// once it rests.
    changed: f64,
    /// Where the sheet was drawn last: a resized window changes it with the view unchanged.
    drawn: Rect,
    /// The part and scale last drawn in detail, so a failure is not retried every frame.
    tried: Option<([i32; 4], i32)>,
}

/// Where the preview the Plot dialog asked for is kept ([`PreviewRequest`]).
const FROM_PLOT: &str = "cc_plot_preview_from_plot";

/// Show the Plot dialog's settings as they plot (PLOT with the request's parameters, a PNG);
/// Print... and Close return to the dialog.
pub(crate) fn preview_plot(app: &mut CadApp, ctx: &egui::Context, request: PreviewRequest) {
    app.preview_generation = app.preview_generation.wrapping_add(1);
    let generation = app.preview_generation;
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(FROM_PLOT), (generation, request)));
    app.ui.dialog = Some("preview".into());
}

/// The Plot dialog's request, when the current preview is the one it asked for (one opened later
/// by PREVIEW is not from the dialog).
fn from_plot(app: &CadApp, ctx: &egui::Context) -> Option<PreviewRequest> {
    let (generation, request) = ctx.data(|d| d.get_temp::<(u32, PreviewRequest)>(egui::Id::unique(FROM_PLOT)))?;
    (generation == app.preview_generation).then_some(request)
}

/// Whether a preview the Plot dialog asked for is of another drawing than the one shown now (the
/// user switched drawings, or entered or left the Block Editor): it is not plotted with the
/// drawing shown, and Print... is off.
fn stale(app: &CadApp, request: Option<&PreviewRequest>) -> bool {
    request.is_some_and(|r| r.drawing != crate::managers::plot_drawing(app))
}

/// Plot `params` (a PNG) and load it as a texture called `name`.
fn plot_texture(app: &mut CadApp, ctx: &egui::Context, params: &Value, name: &str) -> Result<TextureHandle, String> {
    let r = app.session.execute("plot", params).map_err(|e| e.to_string())?;
    let png = r["data"].as_str().and_then(cadcraft_engine::cmd::file::base64_decode).ok_or("the preview has no image")?;
    preview_texture(ctx, &png, name)
}

fn preview_texture(ctx: &egui::Context, png: &[u8], name: &str) -> Result<TextureHandle, String> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("the preview is not a PNG".into());
    }
    let img = cadcraft_io::raster::decode(png).map_err(|e| e.to_string())?;
    let (w, h) = (img.width(), img.height());
    // A long sheet (a 5 m strip is 10000 pixels at the preview's least 50 dpi) is shown smaller
    // than the largest texture the graphics device takes, as it would be shown anyway.
    let side = u32::try_from(ctx.input(|i| i.max_texture_side)).unwrap_or(u32::MAX).max(1);
    if w.max(h) <= side {
        let size = [w as usize, h as usize];
        return Ok(ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied(size, img.rgba()), egui::TextureOptions::LINEAR));
    }
    let k = f64::from(side) / f64::from(w.max(h));
    let fit = |v: u32| ((f64::from(v) * k).round() as u32).clamp(1, side);
    let full = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(w, h, img.rgba()).ok_or("the preview is not an image")?;
    let small = image::imageops::resize(&full, fit(w), fit(h), image::imageops::FilterType::Triangle);
    let size = [small.width() as usize, small.height() as usize];
    Ok(ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied(size, small.as_raw()), egui::TextureOptions::LINEAR))
}

#[derive(Clone)]
struct PublishState {
    doc_uid: u64,
    excluded: std::collections::BTreeSet<String>,
    single_pdf: bool,
}

/// The Batch Publish window: pick which sheets to publish and whether to combine them into a
/// single multi-page PDF.
pub fn publish_dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    #[derive(Clone)]
    struct PublishSheet {
        name: String,
        paper: String,
        ctb: String,
    }

    let doc_uid = app.session.state().map(|s| s.uid).unwrap_or(0);
    let title = app.session.state().map(|s| s.title.clone()).unwrap_or_default();
    let stem = std::path::Path::new(&title)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Drawing".into());

    let mut sheets: Vec<PublishSheet> = Vec::new();
    if let Ok(st) = app.session.state() {
        if !st.doc.model.is_empty() {
            let ctb = st
                .doc
                .model_page
                .as_ref()
                .filter(|p| !cadcraft_doc::no_plot_style_table(&p.plot_style_table))
                .map(|p| p.plot_style_table.clone())
                .unwrap_or_else(|| crate::tl!("None").into());
            sheets.push(PublishSheet { name: "Model".into(), paper: crate::tl!("Extents").into(), ctb });
        }
        let mut layouts: Vec<&cadcraft_doc::Layout> = st.doc.layouts.iter().collect();
        layouts.sort_by_key(|l| l.tab_order);
        for l in layouts {
            let paper_name = if l.page.paper.trim().is_empty() { crate::tl!("Default") } else { l.page.paper.as_str() };
            let orient = if l.page.landscape { crate::tl!("Landscape") } else { crate::tl!("Portrait") };
            let ctb =
                if cadcraft_doc::no_plot_style_table(&l.page.plot_style_table) { crate::tl!("None").into() } else { l.page.plot_style_table.clone() };
            sheets.push(PublishSheet { name: l.name.clone(), paper: format!("{paper_name} · {orient}"), ctb });
        }
    }

    let id = egui::Id::unique("cc_publish_state");
    let mut state = ctx.data(|d| d.get_temp::<PublishState>(id)).filter(|s| s.doc_uid == doc_uid).unwrap_or_else(|| PublishState {
        doc_uid,
        excluded: std::collections::BTreeSet::new(),
        single_pdf: true,
    });
    let valid: std::collections::HashSet<&str> = sheets.iter().map(|s| s.name.as_str()).collect();
    state.excluded.retain(|name| valid.contains(name.as_str()));
    let selected_count = sheets.iter().filter(|s| !state.excluded.contains(&s.name)).count();

    let mut do_publish: Option<(Vec<String>, bool)> = None;
    let mut keep_open = *open;
    // Reserve the header and footer independently of the scrolling sheet list.
    // The list needs one row per sheet and one for its column headings.
    const LIST_HEIGHT: f32 = 260.0;
    let rows = (sheets.len() + 1) as f32;
    let height = 152.0 + (rows * 26.0).min(LIST_HEIGHT);
    let dialog = Dialog::new(crate::tl!("Batch Publish"))
        .opened(Bind::bound(&mut keep_open))
        .resizable(true)
        .overlay(|layer| layer.size(egui::vec2(520.0, height)));
    crate::dialogs::tool(ctx, egui::Id::unique("cc_batch_publish"), dialog, |ui| {
        ui.horizontal(|ui| {
            if Button::new(crate::tl!("Select All")).show(ui).clicked() {
                state.excluded.clear();
            }
            if Button::new(crate::tl!("Clear All")).show(ui).clicked() {
                state.excluded = sheets.iter().map(|s| s.name.clone()).collect();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                Text::new(crate::tf!("{selected}/{total} selected", selected = selected_count, total = sheets.len())).show(ui);
            });
        });
        crate::dialogs::rule(ui);
        egui::ScrollArea::both().max_height(LIST_HEIGHT).show(ui, |ui| {
            Grid::new(&[ColumnWidth::Content; 3]).fit(GridFit::Fixed).id_salt("publish_sheets_grid").show(ui, |ui, _| {
                Text::new(crate::tl!("Layout")).role(TypeRole::BodyStrong).show(ui);
                Text::new(crate::tl!("Page Setup")).role(TypeRole::BodyStrong).show(ui);
                Text::new(crate::tl!("Plot Style")).role(TypeRole::BodyStrong).show(ui);
                for s in &sheets {
                    let mut checked = !state.excluded.contains(&s.name);
                    if Checkbox::new(Bind::bound(&mut checked)).label(s.name.clone()).show(ui).response.changed() {
                        if checked {
                            state.excluded.remove(&s.name);
                        } else {
                            state.excluded.insert(s.name.clone());
                        }
                    }
                    Text::new(s.paper.clone()).show(ui);
                    Text::new(s.ctb.clone()).show(ui);
                }
            });
        });
        crate::dialogs::rule(ui);
        Checkbox::new(Bind::bound(&mut state.single_pdf)).label(crate::tl!("Publish to single multi-page PDF")).show(ui);
        ui.add_space(6.0);
        Row::new().show(ui, |ui, _| {
            let can_publish = selected_count > 0;
            if Button::new(crate::tl!("Publish...")).enabled(can_publish).show(ui).clicked() {
                let chosen: Vec<String> = sheets.iter().filter(|s| !state.excluded.contains(&s.name)).map(|s| s.name.clone()).collect();
                do_publish = Some((chosen, state.single_pdf));
            }
            if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                *open = false;
            }
        });
    });
    if !keep_open {
        *open = false;
    }
    ctx.data_mut(|d| d.insert_temp(id, state));
    if let Some((chosen, single_pdf)) = do_publish {
        *open = false;
        let res = app
            .pick_then(Pick::Save(format!("{stem}.pdf")), move |app, path| {
                app.run("publish", json!({ "path": path, "layouts": chosen, "singlePdf": single_pdf }))
            })
            .unwrap_or_else(|| no_picker(app, "PUBLISH", r#"publish {"path": "sheets.pdf", "singlePdf": true}"#));
        if let Err(err) = res {
            app.status = Some((err, crate::now_ms()));
        }
    }
}

/// Render the plot preview of the tab being shown, or of the Plot dialog's settings, as it plots
/// (page setup, plot style table, lineweights): the whole sheet at about 1600 pixels.
fn render(app: &mut CadApp, ctx: &egui::Context) -> Result<Shown, String> {
    let request = match from_plot(app, ctx) {
        Some(r) if stale(app, Some(&r)) => {
            return Err(
                crate::tl!("This preview is of another drawing than the one shown now. Close it and preview again from the Plot dialog.").to_string()
            );
        }
        Some(r) => r,
        None => crate::managers::current_preview(app)?,
    };
    let base = plot_texture(app, ctx, &request.params, "plot-preview")?;
    // The sheet's size as plotted comes with the request: a preview of one of several sheets
    // leaves the size to the layout's page setup, so its parameters don't hold it.
    Ok(Shown { base, info: request.info, sheet_mm: request.sheet_mm, params: request.params })
}

/// Draw the part `crop` of the sheet again at the resolution of the screen, where the whole sheet is
/// `sheet_width` points wide.
fn render_detail(app: &mut CadApp, ctx: &egui::Context, shown: &Shown, crop: [f32; 4], sheet_width: f32) -> Result<Detail, String> {
    // One image pixel per screen pixel: the sheet's pixel width over its width in inches.
    let pixels = f64::from(sheet_width) * f64::from(ctx.pixels_per_point());
    let dpi = (pixels / (f64::from(shown.sheet_mm.x) / 25.4)).clamp(50.0, 2400.0);
    let mut params = shown.params.clone();
    if let Some(o) = params.as_object_mut() {
        o.insert("resolution".into(), json!(dpi));
        o.insert("crop".into(), json!(crop));
    }
    let tex = plot_texture(app, ctx, &params, "plot-preview-detail")?;
    Ok(Detail { tex, crop, sheet_width })
}

/// The Plot Preview window: the sheet as it plots, with Print and Close. The mouse wheel zooms
/// about the pointer, dragging pans and a double click shows the whole sheet again; the part in
/// view is drawn again at the screen's resolution once the view rests.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let id = egui::Id::unique("cc_plot_preview");
    let generation = app.preview_generation;
    let now = ctx.input(|i| i.time);
    let document = (app.session.doc_epoch, app.session.state().ok().map(|s| (s.uid, s.revision)));
    let cached = ctx.data(|d| d.get_temp::<Preview>(id)).filter(|p| p.generation == generation && p.document == document);
    let mut pv = match cached {
        Some(p) => p,
        None => {
            // The first pass measures the preview and its footer in the host.
            ctx.request_discard("Plot Preview content changed");
            Preview {
                generation,
                document,
                shown: render(app, ctx),
                view: PanZoom::default(),
                detail: None,
                changed: now,
                drawn: Rect::NOTHING,
                tried: None,
            }
        }
    };
    let (mut close, mut print) = (false, false);
    let request = from_plot(app, ctx);
    let stale_request = stale(app, request.as_ref());
    let from_plot = request.map(|r| r.dialog);
    let exports = from_plot == Some("exportpdf");
    // What to draw in detail after the window: the part and the sheet's width on screen.
    let mut want: Option<([f32; 4], f32)> = None;
    let width = (ctx.content_rect().width() - 48.0).clamp(320.0, 900.0);
    // Leave room for the title, the paper description and the print actions.
    let height = (crate::dialogs::tool_height(ctx) - 150.0).clamp(160.0, 600.0);
    let window =
        crate::dialogs::tool(ctx, egui::Id::unique("Plot Preview"), Dialog::new(crate::tl!("Plot Preview")).opened(Bind::bound(open)), |ui| {
            match &pv.shown {
                Ok(shown) => {
                    let image = shown.base.size_vec2();
                    let mut view = pv.view;
                    let (mut zoom_out, mut fit, mut zoom_in) = (false, false, false);
                    ui.horizontal(|ui| {
                        ui.set_width(width);
                        Text::new(shown.info.clone()).show(ui);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            Text::new(format!("{:.0}%", view.zoom * 100.0)).show(ui);
                            fit = Button::new(crate::tl!("Fit")).tooltip(crate::tl!("The whole sheet (or double-click)")).show(ui).clicked();
                            zoom_in = Button::new("+").tooltip(crate::tl!("Zoom in (or the mouse wheel)")).show(ui).clicked();
                            zoom_out = Button::new("−").tooltip(crate::tl!("Zoom out")).show(ui).clicked();
                        });
                    });
                    let size = vec2(width, height);
                    let (area, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
                    let name = crate::tl!("Sheet preview (arrow keys move the view, + and − zoom)");
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
                    if resp.clicked() || resp.drag_started() {
                        resp.request_focus();
                    }
                    // With the keyboard: Tab reaches the sheet, the arrow keys move the view over it
                    // (Right shows more of its right side) and + and − zoom; Tab leaves it again.
                    if resp.has_focus() {
                        let arrows = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: false, escape: false };
                        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, arrows));
                        let step = area.width().min(area.height()) * 0.1;
                        ui.input(|i| {
                            let pressed = |k: egui::Key| i.key_pressed(k);
                            if pressed(egui::Key::ArrowLeft) {
                                view.pan.x += step;
                            }
                            if pressed(egui::Key::ArrowRight) {
                                view.pan.x -= step;
                            }
                            if pressed(egui::Key::ArrowUp) {
                                view.pan.y += step;
                            }
                            if pressed(egui::Key::ArrowDown) {
                                view.pan.y -= step;
                            }
                            zoom_in |= pressed(egui::Key::Plus) || pressed(egui::Key::Equals);
                            zoom_out |= pressed(egui::Key::Minus);
                        });
                    }
                    let hover = ui.input(|i| i.pointer.hover_pos()).filter(|p| area.contains(*p));
                    if resp.hovered() {
                        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
                        if let Some(at) = hover {
                            view.zoom_at(area, image, at, (scroll * 0.002).exp() * pinch);
                        }
                    }
                    if resp.dragged() {
                        view.pan += resp.drag_delta();
                    }
                    if resp.double_clicked() || fit {
                        view = PanZoom::default();
                    }
                    if zoom_in {
                        view.zoom_at(area, image, area.center(), 1.5);
                    }
                    if zoom_out {
                        view.zoom_at(area, image, area.center(), 1.0 / 1.5);
                    }
                    view.clamp(area, image);
                    if resp.dragged() || resp.hovered() {
                        ui.ctx().set_cursor_icon(if resp.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
                    }
                    let sheet = view.image_rect(area, image);
                    let painter = ui.painter_at(area);
                    painter.rect_filled(area, 0.0, egui::Color32::from_gray(70));
                    let full = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                    painter.image(shown.base.id(), sheet, full, egui::Color32::WHITE);
                    if let Some(d) = pv.detail.as_ref().filter(|d| d.matches(sheet.width())) {
                        let [x0, y0, x1, y1] = d.crop;
                        let (w, h) = (sheet.width(), sheet.height());
                        let part = Rect::from_min_max(sheet.min + vec2(x0 * w, y0 * h), sheet.min + vec2(x1 * w, y1 * h));
                        painter.image(d.tex.id(), part, full, egui::Color32::WHITE);
                    }
                    painter.rect_stroke(sheet, 0.0, egui::Stroke::new(1.0, egui::Color32::from_gray(120)), egui::StrokeKind::Outside);
                    if resp.has_focus() {
                        let t = crate::theme::Tokens::get();
                        painter.rect_stroke(area, 0.0, egui::Stroke::new(2.0, t.accent), egui::StrokeKind::Inside);
                    }
                    // A change of the view or of the size the sheet is drawn at (the window was resized)
                    // restarts the wait, so the detail is not drawn again at every step of a resize.
                    if view != pv.view || sheet != pv.drawn {
                        pv.changed = now;
                        pv.view = view;
                        pv.drawn = sheet;
                    }
                    // Drawn in detail when the sheet is shown larger than its image, once the view rests.
                    let larger = sheet.width() * ui.ctx().pixels_per_point() > image.x * 1.1;
                    if let Some(crop) = visible_crop(area, sheet).filter(|_| larger) {
                        let covered = pv.detail.as_ref().is_some_and(|d| d.matches(sheet.width()) && covers(d.crop, crop));
                        let key = (crop.map(|v| (v * 1000.0) as i32), sheet.width() as i32);
                        if !covered && pv.tried != Some(key) {
                            if now - pv.changed >= SETTLE {
                                want = Some((with_margin(crop), sheet.width()));
                                pv.tried = Some(key);
                            } else {
                                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(SETTLE));
                            }
                        }
                    } else {
                        pv.detail = None;
                        // Fit discarded the texture; the same zoom must be able to request it again.
                        pv.tried = None;
                    }
                }
                Err(e) => {
                    Text::new(e.to_string()).show(ui);
                }
            }
            ui.add_space(4.0);
            Row::new().show(ui, |ui, _| {
                let label = if exports { crate::tl!("Export to PDF...") } else { crate::tl!("Print...") };
                print = Button::new(label).enabled(!stale_request).show(ui).clicked();
                close = Button::new(crate::tl!("Close")).show(ui).clicked();
            });
        });
    if let (Some((crop, width)), Ok(shown)) = (want, pv.shown.as_ref()) {
        // A failure keeps the sheet as it is, and the part already drawn in detail, and is not
        // tried again for this view.
        if let Ok(detail) = render_detail(app, ctx, shown, crop, width) {
            pv.detail = Some(detail);
        }
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, pv));
    if window.escaped {
        close = true;
    }
    if close || print {
        *open = false;
    }
    if !*open {
        ctx.data_mut(|d| {
            d.remove::<Preview>(id);
            d.remove::<(u32, PreviewRequest)>(egui::Id::unique(FROM_PLOT));
        });
    }
    if let Some(dialog) = from_plot
        && !*open
    {
        // Back to the Plot dialog with its settings; Print... plots them (the dialog checks they
        // are still its settings for the drawing shown).
        crate::managers::set_flag(ctx, crate::managers::PLOT_NOW, print && !stale_request);
        app.ui.dialog = Some(dialog.into());
    } else if print {
        app.start("plot");
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use cadcraft_engine::Session;
    use serde_json::json;

    use crate::{CadApp, Pick, Services};

    /// An app whose file dialogs record what they were asked and cancel.
    fn app() -> (CadApp, Rc<RefCell<Vec<String>>>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let (a, b) = (asked.clone(), asked.clone());
        let services = Services {
            pick_open: Some(Box::new(move || {
                a.borrow_mut().push("open".into());
                None
            })),
            pick_save: Some(Box::new(move |name: &str| {
                b.borrow_mut().push(name.to_string());
                None
            })),
            ..Services::default()
        };
        (CadApp::new(Session::new(), services), asked)
    }

    #[test]
    fn plot_preview_reads_shared_png_and_rejects_other_bytes() {
        let ctx = egui::Context::default();
        let mut png = Vec::new();
        cadcraft_render::raster::write_rgba_png(&mut png, 1, 1, &[10, 20, 30, 255]).unwrap();
        let texture = super::preview_texture(&ctx, &png, "test-preview").unwrap();
        assert_eq!(texture.size(), [1, 1]);
        assert!(super::preview_texture(&ctx, b"not a PNG", "test-preview").is_err());
    }

    /// A long sheet's preview (a 5 m strip is 10000 pixels at the preview's least 50 dpi) is
    /// shown smaller than the largest texture the graphics device takes, not refused by it.
    #[test]
    fn a_long_sheet_preview_fits_the_largest_texture() {
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput { max_texture_side: Some(1024), ..Default::default() });
        for ((w, h), want) in [((5000, 20), [1024, 4]), ((20, 5000), [4, 1024]), ((8000, 1), [1024, 1]), ((1024, 10), [1024, 10])] {
            let mut png = Vec::new();
            cadcraft_render::raster::write_rgba_png(&mut png, w, h, &vec![200; (w * h * 4) as usize]).unwrap();
            assert_eq!(super::preview_texture(&ctx, &png, "test-preview").unwrap().size(), want, "{w} x {h}");
        }
        ctx.end_pass().textures_delta.clear();
    }

    #[test]
    fn typed_and_menu_commands_ask_json_calls_never_do() {
        let (mut app, asked) = app();
        app.start("export");
        app.cmdline("PUBLISH");
        assert_eq!(app.ui.dialog.as_deref(), Some("publish"));
        app.ui.dialog = None;
        app.start("imp");
        assert_eq!(*asked.borrow(), ["Drawing1.svg", "open"]);
        assert!(app.ui.dialog.is_none());
        app.cmdline("pre");
        assert_eq!(app.ui.dialog.as_deref(), Some("preview"));
        app.ui.dialog = None;
        app.start("preview");
        assert_eq!(app.ui.dialog.as_deref(), Some("preview"));
        app.ui.dialog = None;

        let _ = app.run("export", json!({ "format": "svg" }));
        let _ = app.run("import", json!({}));
        let _ = app.run("publish", json!({ "layouts": [] }));
        let r = app.run("preview", json!({ "width": 64 })).unwrap();
        assert!(r["data"].is_string());
        assert_eq!(asked.borrow().len(), 2, "JSON calls never open a file dialog");
        assert!(app.ui.dialog.is_none(), "nor the preview window");

        let e = app.run("share", json!({})).unwrap_err();
        assert!(e.contains("not available yet"), "{e}");
    }

    use egui::{Rect, Vec2, pos2, vec2};

    use super::{MAX_ZOOM, PanZoom, covers, visible_crop, with_margin};

    /// The preview area the zoom tests use.
    fn area() -> Rect {
        Rect::from_min_size(pos2(10.0, 20.0), vec2(800.0, 600.0))
    }

    const IMAGE: Vec2 = vec2(1600.0, 1000.0);

    /// The sheet fits the area and is centred until zoomed.
    #[test]
    fn the_sheet_fits_the_area_and_is_centred_until_zoomed() {
        let r = PanZoom::default().image_rect(area(), IMAGE);
        assert!((r.width() - 800.0).abs() < 1e-3 && (r.height() - 500.0).abs() < 1e-3, "fits by width: {r:?}");
        assert!((r.center() - area().center()).length() < 1e-3);
    }

    /// Zooming keeps the image point under the pointer in place.
    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut v = PanZoom::default();
        let at = pos2(430.0, 330.0);
        let r = v.image_rect(area(), IMAGE);
        let u = ((at.x - r.min.x) / r.width(), (at.y - r.min.y) / r.height());
        v.zoom_at(area(), IMAGE, at, 3.0);
        assert!((v.zoom - 3.0).abs() < 1e-5);
        let r = v.image_rect(area(), IMAGE);
        let now = pos2(r.min.x + u.0 * r.width(), r.min.y + u.1 * r.height());
        assert!((now - at).length() < 0.01, "the point under the pointer stayed: {now:?} vs {at:?}");
        // And back out: the whole sheet again, centred.
        v.zoom_at(area(), IMAGE, at, 1.0 / 3.0);
        assert_eq!(v, PanZoom::default());
    }

    /// The zoom is limited and the sheet stays over the area.
    #[test]
    fn zoom_is_limited_and_the_sheet_stays_over_the_area() {
        let mut v = PanZoom::default();
        v.zoom_at(area(), IMAGE, area().center(), 1e6);
        assert_eq!(v.zoom, MAX_ZOOM);
        v.zoom_at(area(), IMAGE, area().center(), 1e-6);
        assert_eq!(v.zoom, 1.0, "no further out than the whole sheet");
        // Dragged far away, the sheet still covers the area along the axes where it is larger.
        v.zoom_at(area(), IMAGE, area().center(), 4.0);
        v.pan = vec2(1e6, -1e6);
        v.clamp(area(), IMAGE);
        let r = v.image_rect(area(), IMAGE);
        assert!(
            r.min.x <= area().min.x + 1e-3 && r.max.x >= area().max.x - 1e-3 && r.min.y <= area().min.y + 1e-3 && r.max.y >= area().max.y - 1e-3,
            "{r:?}"
        );
        // Nonsense values change nothing or reset.
        let before = v;
        v.zoom_at(area(), IMAGE, area().center(), f32::NAN);
        v.zoom_at(area(), IMAGE, area().center(), -2.0);
        assert_eq!(v, before);
        v.pan = vec2(f32::NAN, 0.0);
        v.zoom = f32::INFINITY;
        v.clamp(area(), IMAGE);
        assert!(v.zoom == 1.0 && v.pan == Vec2::ZERO);
    }

    /// The part in view is what is drawn again in detail.
    #[test]
    fn the_visible_part_is_what_is_drawn_again_in_detail() {
        // Whole sheet in view: all of it.
        let whole = PanZoom::default().image_rect(area(), IMAGE);
        assert_eq!(visible_crop(area(), whole), Some([0.0, 0.0, 1.0, 1.0]));
        // Zoomed 4x on the centre: the middle eighth... of each side.
        let mut v = PanZoom::default();
        v.zoom_at(area(), IMAGE, area().center(), 4.0);
        let c = visible_crop(area(), v.image_rect(area(), IMAGE)).unwrap();
        assert!((c[0] - 0.375).abs() < 1e-4 && (c[2] - 0.625).abs() < 1e-4, "{c:?}");
        assert!(c[1] > 0.0 && c[3] < 1.0 && c[1] < c[3]);
        // The detail drawn covers it with a margin all round, within the sheet.
        let d = with_margin(c);
        assert!(covers(d, c) && !covers(c, d));
        assert!(d.iter().all(|v| (0.0..=1.0).contains(v)));
        assert_eq!(with_margin([0.0, 0.0, 1.0, 1.0]), [0.0, 0.0, 1.0, 1.0], "the margin stays inside the sheet");
        // Nothing of the sheet in the area: no part.
        let away = Rect::from_min_size(pos2(5000.0, 5000.0), vec2(100.0, 100.0));
        assert_eq!(visible_crop(area(), away), None);
    }

    /// The red-looking pixels of a plotted PNG, and its size.
    fn red_pixels(png: &[u8]) -> (usize, u32, u32) {
        let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).unwrap().to_rgba8();
        let red = img.pixels().filter(|p| p.0[0] > 180 && p.0[1] < 90 && p.0[2] < 90).count();
        (red, img.width(), img.height())
    }

    /// The preview draws the page setup's plot style table, and `None` overrides it.
    #[test]
    fn the_preview_draws_the_plot_style_table_of_the_page_setup() {
        let (mut app, _) = app();
        app.run("color", json!({ "color": 1 })).unwrap();
        app.run("line", json!({ "points": [[0, 0], [100, 60]] })).unwrap();
        app.run("mview", json!({ "layout": "Layout1" })).unwrap();
        app.run("layout.set", json!({ "name": "Layout1" })).unwrap();
        // The real plotter is called directly: the plot hook is global to the test process, which
        // other tests replace.
        let plot = |app: &CadApp, params: &serde_json::Value| {
            cadcraft_io::plotter::plot(app.session.doc().unwrap(), &cadcraft_doc::Space::Paper("Layout1".into()), params).unwrap()
        };
        let crate::managers::PreviewRequest { params, info, .. } = crate::managers::current_preview(&app).unwrap();
        assert!(info.starts_with("Layout1"), "{info}");
        let (plain, w, h) = red_pixels(&plot(&app, &params));
        assert!(plain > 50, "without a table the red line is drawn red ({plain} red pixels)");
        // The page setup's table is what the preview shows, as it is what plots.
        app.run("pagesetup", json!({ "layout": "Layout1", "plotStyleTable": "monochrome.ctb" })).unwrap();
        let mut params = crate::managers::current_preview(&app).unwrap().params;
        assert_eq!(red_pixels(&plot(&app, &params)).0, 0, "monochrome.ctb prints it black");
        // The Plot dialog's "None" is sent as such, so it overrides the layout's own table.
        params["plotStyleTable"] = json!("None");
        assert!(red_pixels(&plot(&app, &params)).0 > 50, "None overrides the page setup's table");
        // A crop is that part of the sheet, at the same scale.
        params["crop"] = json!([0.25, 0.25, 0.75, 0.75]);
        let (_, cw, ch) = red_pixels(&plot(&app, &params));
        assert!((i64::from(cw) - i64::from(w) / 2).abs() <= 1 && (i64::from(ch) - i64::from(h) / 2).abs() <= 1, "{cw}x{ch} of {w}x{h}");
    }

    type Done = Box<dyn FnOnce(Option<String>) + Send>;

    /// An app whose host shows its dialogs without waiting (macOS, #1527): the dialogs asked
    /// for, and the callback that answers the open one.
    fn deferred_app() -> (CadApp, Rc<RefCell<Vec<Pick>>>, Rc<RefCell<Option<Done>>>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let answer: Rc<RefCell<Option<Done>>> = Rc::default();
        let (log, slot) = (asked.clone(), answer.clone());
        let services = Services {
            pick_open: Some(Box::new(|| None)),
            pick_save: Some(Box::new(|_: &str| None)),
            pick_lisp: Some(Box::new(|_: &str| None)),
            start_pick: Some(Box::new(move |pick, done| {
                log.borrow_mut().push(pick);
                *slot.borrow_mut() = Some(done);
            })),
            ..Services::default()
        };
        (CadApp::new(Session::new(), services), asked, answer)
    }

    /// IMPORT PDF asks for the PDF picker (PDF files first) while IMPORT keeps the Open picker, on
    /// a host that shows its dialogs without waiting (macOS sheets, Linux threads).
    #[test]
    fn pdfimport_asks_for_the_pdf_picker_and_import_for_open() {
        let (mut app, asked, answer) = deferred_app();
        let ctx = egui::Context::default();
        app.start("pdfimport");
        assert_eq!(*asked.borrow(), [Pick::Pdf]);
        answer.borrow_mut().take().unwrap()(None);
        app.finish_pick(&ctx);
        app.cmdline("pdfi");
        assert_eq!(*asked.borrow(), [Pick::Pdf, Pick::Pdf], "the alias asks the same");
        answer.borrow_mut().take().unwrap()(None);
        app.finish_pick(&ctx);
        app.start("imp");
        assert_eq!(*asked.borrow(), [Pick::Pdf, Pick::Pdf, Pick::Open]);
    }

    /// On a host that blocks (Windows), PDFIMPORT calls the PDF picker, never the Open one, and
    /// falls back to the Open picker only where the host has no PDF picker (the web).
    #[test]
    fn pdfimport_calls_the_pdf_picker_and_falls_back_to_open() {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let (a, b) = (asked.clone(), asked.clone());
        let services = Services {
            pick_open: Some(Box::new(move || {
                a.borrow_mut().push("open");
                None
            })),
            pick_pdf: Some(Box::new(move || {
                b.borrow_mut().push("pdf");
                None
            })),
            ..Services::default()
        };
        let mut app = CadApp::new(Session::new(), services);
        app.start("pdfimport");
        app.start("imp");
        assert_eq!(*asked.borrow(), ["pdf", "open"]);

        let (mut app, asked) = app_without_pdf_picker();
        app.start("pdfimport");
        assert_eq!(*asked.borrow(), ["open"]);
    }

    /// [`app`] with the host's `pick_pdf` left unset.
    fn app_without_pdf_picker() -> (CadApp, Rc<RefCell<Vec<&'static str>>>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let a = asked.clone();
        let services = Services {
            pick_open: Some(Box::new(move || {
                a.borrow_mut().push("open");
                None
            })),
            ..Services::default()
        };
        (CadApp::new(Session::new(), services), asked)
    }

    #[test]
    fn export_writes_drawing_files_in_the_default_save_version() {
        // #3213: File ▸ Default Save Format ▸ 2000 makes Export write an R2000 DXF or DWG.
        let ui = crate::UiState { save_version: "2000".into(), ..crate::UiState::default() };
        assert_eq!(super::version_params(&ui, "/tmp/plan.dxf"), json!({ "path": "/tmp/plan.dxf", "version": "2000" }));
        assert_eq!(super::version_params(&ui, "/tmp/plan.DWG"), json!({ "path": "/tmp/plan.DWG", "version": "2000" }));
        // Images and PDF have no version.
        assert_eq!(super::version_params(&ui, "/tmp/plan.svg"), json!({ "path": "/tmp/plan.svg" }));
        assert_eq!(super::version_params(&ui, "/tmp/plan.pdf"), json!({ "path": "/tmp/plan.pdf" }));
    }

    fn status(app: &CadApp) -> &str {
        app.status.as_ref().map(|(s, _)| s.as_str()).unwrap_or_default()
    }

    fn uid(app: &CadApp) -> u64 {
        app.session.state().unwrap().uid
    }

    /// What a command says about the answer of such a dialog is in the interface language too.
    #[test]
    fn a_deferred_dialog_answers_in_the_interface_language() {
        let (mut app, _, answer) = deferred_app();
        app.run("ui.language", json!({ "lang": "es" })).unwrap();
        app.pick_then(crate::Pick::Open, |_, _| Err(crate::tl!("Cancel").to_string())).unwrap().unwrap();
        answer.borrow_mut().take().unwrap()(Some("plan.dxf".into()));
        app.finish_pick(&egui::Context::default());
        assert_eq!(status(&app), crate::i18n::with_language("es", || crate::tl!("Cancel").to_string()));
        assert_ne!(status(&app), "Cancel");
    }

    /// Where the host shows its dialogs without waiting (macOS, #1527), the command acts on the
    /// path in a later frame, and no second dialog opens while one is up.
    #[test]
    fn a_deferred_dialog_acts_when_its_answer_arrives() {
        let (mut app, asked, answer) = deferred_app();
        let ctx = egui::Context::default();

        // Cancelled: nothing happens, and the next command may ask again.
        app.start("export");
        assert_eq!(*asked.borrow(), [Pick::Save("Drawing1.svg".into())]);
        answer.borrow_mut().take().unwrap()(None);
        app.finish_pick(&ctx);
        assert!(app.pending_pick.is_none());

        app.start("imp");
        app.finish_pick(&ctx);
        assert!(app.pending_pick.is_some() && app.status.is_none(), "nothing runs before the answer");
        // A second dialog is refused, and says so: in the status bar for a typed or menu
        // command, and as an error for a programmatic call.
        app.start("publish");
        assert!(status(&app).contains("already open"), "{:?}", app.status);
        let e = app.run("ui.open", json!(null)).unwrap_err();
        assert!(e.contains("already open"), "{e}");
        assert_eq!(asked.borrow().len(), 2, "no second dialog while one is open");
        app.status = None;
        let missing = std::env::temp_dir().join(format!("cadcraft-missing-{}.dxf", std::process::id()));
        answer.borrow_mut().take().unwrap()(Some(missing.to_string_lossy().to_string()));
        app.finish_pick(&ctx);
        assert!(app.pending_pick.is_none());
        assert!(app.status.is_some(), "IMPORT ran with the picked file and reported its error");
    }

    /// A dialog's answer acts on the drawing that asked for it, even when another drawing was
    /// made active before it arrived (a control-channel `document.switch` runs before the answer
    /// in the same frame): Save As must not write the other drawing to the chosen file.
    #[test]
    fn a_deferred_dialog_acts_on_the_drawing_that_asked() {
        let (mut app, _, answer) = deferred_app();
        let ctx = egui::Context::default();
        app.run("new", json!({})).unwrap();
        app.run("document.switch", json!({ "index": 0 })).unwrap();
        let first = uid(&app);
        let acted_on = Rc::new(RefCell::new(None));
        let seen = acted_on.clone();
        let r = app.pick_then(Pick::Save("Drawing1.dxf".into()), move |app, path| {
            *seen.borrow_mut() = Some((uid(app), path));
            Ok(json!(null))
        });
        assert_eq!(r, Some(Ok(json!(null))));

        app.run("document.switch", json!({ "index": 1 })).unwrap();
        assert_ne!(uid(&app), first);
        answer.borrow_mut().take().unwrap()(Some("a.dxf".into()));
        app.finish_pick(&ctx);
        assert_eq!(*acted_on.borrow(), Some((first, "a.dxf".to_string())));
        assert_eq!(app.session.active, 0, "the drawing that asked is shown again");
    }

    /// The drawing that asked was closed before the answer: nothing is done, and the status bar
    /// says so. A dialog that opens a drawing (OPEN, NEW from a template) still acts.
    #[test]
    fn a_deferred_dialog_for_a_closed_drawing_does_nothing() {
        let (mut app, _, answer) = deferred_app();
        let ctx = egui::Context::default();
        app.run("new", json!({})).unwrap();
        let ran = Rc::new(RefCell::new(0));
        let r1 = ran.clone();
        let _ = app.pick_then(Pick::Save("Drawing2.svg".into()), move |_, _| {
            *r1.borrow_mut() += 1;
            Ok(json!(null))
        });
        app.run("close", json!({ "index": 1 })).unwrap();
        answer.borrow_mut().take().unwrap()(Some("b.svg".into()));
        app.finish_pick(&ctx);
        assert_eq!(*ran.borrow(), 0, "the closed drawing's export did not run on another drawing");
        assert!(app.pending_pick.is_none());
        assert!(app.status.as_ref().is_some_and(|(s, _)| s.contains("closed") && s.contains("b.svg")), "{:?}", app.status);

        app.run("new", json!({})).unwrap();
        let r2 = ran.clone();
        let _ = app.pick_then_open(Pick::Open, move |_, _| {
            *r2.borrow_mut() += 1;
            Ok(json!(null))
        });
        app.run("close", json!({ "index": 1 })).unwrap();
        answer.borrow_mut().take().unwrap()(Some("c.dxf".into()));
        app.finish_pick(&ctx);
        assert_eq!(*ran.borrow(), 1, "OPEN goes on whichever drawing closed meanwhile");
    }

    /// The host dropped the answer (its dialog thread could not start): the status bar says
    /// the dialog could not be shown, unlike a cancelled dialog, and the next one may open.
    #[test]
    fn a_dialog_that_never_answers_is_reported() {
        let services =
            Services { pick_save: Some(Box::new(|_: &str| None)), start_pick: Some(Box::new(|_, done| drop(done))), ..Services::default() };
        let mut app = CadApp::new(Session::new(), services);
        app.start("export");
        app.finish_pick(&egui::Context::default());
        assert!(app.pending_pick.is_none());
        assert!(status(&app).contains("could not be shown"), "{:?}", app.status);
    }

    /// With no drawing open, a dialog bound to the active drawing is not shown: its answer could
    /// otherwise save or export a drawing opened while it was up.
    #[test]
    fn a_bound_dialog_needs_an_open_drawing() {
        let (mut app, asked, _) = deferred_app();
        app.run("close", json!({ "index": 0 })).unwrap();
        assert!(app.session.state().is_err());
        app.start("ui.saveas.pick");
        let r = app.run("ui.saveas.pick", json!(null));
        assert!(asked.borrow().is_empty(), "no dialog");
        assert!(app.pending_pick.is_none());
        assert!(r.is_err() && app.status.is_some(), "{r:?} {:?}", app.status);
        // OPEN needs no drawing.
        app.start("ui.open");
        assert_eq!(*asked.borrow(), [Pick::Open]);
    }

    /// A command started while APPLOAD's dialog was open (a control request, say) keeps
    /// running; APPLOAD is refused and says to run it again.
    #[test]
    fn appload_does_not_cancel_a_command_started_meanwhile() {
        let (mut app, asked, answer) = deferred_app();
        let ctx = egui::Context::default();
        app.start("appload");
        assert!(matches!(asked.borrow().as_slice(), [Pick::Lisp(_)]));
        app.start("line");
        assert!(app.session.prompting());
        answer.borrow_mut().take().unwrap()(Some("routine.lsp".into()));
        app.finish_pick(&ctx);
        assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("line"), "LINE was not cancelled");
        assert!(status(&app).starts_with("APPLOAD: another command started"), "{:?}", app.status);
    }

    /// A preview the Plot dialog asked for in one drawing is not plotted with another drawing
    /// shown since, and its Print... sends nothing back to the Plot dialog (#2171 review).
    #[test]
    fn a_plot_preview_is_bound_to_its_drawing() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let request = crate::managers::PreviewRequest {
            params: json!({ "layout": "Model", "output": "png", "resolution": 50 }),
            info: "Model · A4".into(),
            sheet_mm: egui::vec2(297.0, 210.0),
            drawing: crate::managers::plot_drawing(&app),
            dialog: "plot",
        };
        super::preview_plot(&mut app, &ctx, request);
        app.run("new", json!({})).unwrap();
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            let mut open = true;
            super::dialog(&mut app, &ui.ctx().clone(), &mut open);
        });
        out.textures_delta.clear();
        let shown = ctx.data(|d| d.get_temp::<super::Preview>(egui::Id::unique("cc_plot_preview"))).and_then(|p| p.shown.err());
        assert!(
            shown.as_deref().is_some_and(|e| e.contains("another drawing")),
            "the other drawing is not plotted with the preview's settings: {shown:?}"
        );
        assert!(super::stale(&app, super::from_plot(&app, &ctx).as_ref()), "Print... is off");
    }

    #[test]
    fn publish_keeps_sheet_actions_visible() {
        use egui::accesskit::Role;
        use egui_kittest::kittest::{NodeT, Queryable};
        let (mut app, _) = app();
        for sheet in 3..=20 {
            app.run("layout.new", json!({ "name": format!("Layout{sheet}") })).unwrap();
        }
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(egui::vec2(900.0, 600.0))
            .build_ui_state(|ui, app: &mut CadApp| super::publish_dialog(app, ui.ctx(), &mut true), app);
        h.run_steps(4);
        let dialog = h.get_by_role_and_label(Role::Dialog, "Batch Publish").rect();
        for action in ["Publish...", "Cancel"] {
            let button = h.get_by_role_and_label(Role::Button, action).rect();
            assert!(
                button.height() >= 20.0 && dialog.contains_rect(button),
                "{action} must stay visible below a long list of sheets, got {button:?} in {dialog:?}"
            );
        }
        h.get_by_label("Clear All").click();
        h.run_steps(3);
        assert!(h.get_by_label("Publish...").accesskit_node().is_disabled());
    }

    #[test]
    fn publish_dialog_lists_paper_space_layouts() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        let mut open = true;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::exchange::publish_dialog(&mut app, ui.ctx(), &mut open);
        });
        out.textures_delta.clear();
        let id = egui::Id::unique("cc_publish_state");
        let mut state = ctx.data(|d| d.get_temp::<crate::exchange::PublishState>(id)).expect("publish state stored");
        assert!(state.excluded.is_empty(), "all layouts selected by default, excluded: {:?}", state.excluded);

        state.excluded.insert("Layout1".into());
        ctx.data_mut(|d| d.insert_temp(id, state));
        app.run("layout.new", json!({ "name": "Layout3" })).unwrap();

        let mut out2 = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::exchange::publish_dialog(&mut app, ui.ctx(), &mut open);
        });
        out2.textures_delta.clear();
        let state2 = ctx.data(|d| d.get_temp::<crate::exchange::PublishState>(id)).expect("publish state stored");
        assert!(state2.excluded.contains("Layout1"), "excluded layout stays excluded");
        assert!(!state2.excluded.contains("Layout3"), "newly added layout is checked by default");
    }
}
