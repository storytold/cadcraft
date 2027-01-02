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
use egui::TextureHandle;
use serde_json::{Value, json};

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
                return Err(app.refuse_second_pick());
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
            Checkbox::new(Bind::bound(&mut state.true_size)).label(crate::tl!("True size for a laser cutter or CAM")).show(ui);
            ui.indent("cc_svg_true_size", |ui| {
                ui.weak(crate::tl!("In millimetres, without a margin, and only the layers that plot."));
                Checkbox::new(Bind::bound(&mut state.layer_groups)).label(crate::tl!("One group for each layer")).enabled(state.true_size).show(ui);
            });
            Checkbox::new(Bind::bound(&mut state.transparent)).label(crate::tl!("Transparent background")).show(ui);
            if let Some(error) = &state.error {
                let t = crate::theme::Tokens::get();
                let shown = ui.label(egui::RichText::new(crate::tf!("Export failed: {error}", error = error)).color(t.warn));
                // Focus stays on the Export SVG button, so the failure is announced.
                ui.ctx().accesskit_node_builder(shown.id, |node| node.set_live(egui::accesskit::Live::Assertive));
            }
            ui.horizontal(|ui| {
                let button = Button::new(crate::tl!("Export SVG")).show(ui);
                if state.focus {
                    button.response.request_focus();
                    state.focus = false;
                }
                export = button.clicked();
                cancel = Button::new(crate::tl!("Cancel")).show(ui).clicked();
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

fn no_picker(app: &mut CadApp, name: &str, example: &str) -> Result<Value, String> {
    let msg = format!("{name}: there is no file dialog here; run it with parameters, e.g. {example}");
    app.session.echo(msg.clone());
    Err(msg)
}

#[derive(Clone)]
struct Preview {
    generation: u32,
    shown: Result<(TextureHandle, String), String>,
}

/// A preview the Plot dialog asked for: its PLOT parameters (PNG output), a caption, and the
/// dialog to go back to (`plot`, or `exportpdf`).
#[derive(Clone)]
struct FromPlot {
    /// The preview it was asked for: one opened later by PREVIEW is not from the dialog.
    generation: u32,
    params: Value,
    info: String,
    dialog: &'static str,
}

const FROM_PLOT: &str = "cc_plot_preview_from_plot";

/// Show the Plot dialog's settings as they plot (PLOT with `params`, a PNG); Print... and Close
/// return to the dialog.
pub(crate) fn preview_plot(app: &mut CadApp, ctx: &egui::Context, params: Value, info: String, dialog: &'static str) {
    app.preview_generation = app.preview_generation.wrapping_add(1);
    let generation = app.preview_generation;
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(FROM_PLOT), FromPlot { generation, params, info, dialog }));
    app.ui.dialog = Some("preview".into());
}

/// The Plot dialog's request, when the current preview is the one it asked for.
fn from_plot(app: &CadApp, ctx: &egui::Context) -> Option<FromPlot> {
    ctx.data(|d| d.get_temp::<FromPlot>(egui::Id::unique(FROM_PLOT))).filter(|f| f.generation == app.preview_generation)
}

/// Render the plot preview of the current layout (or model), or of the Plot dialog's settings,
/// as a texture.
fn render(app: &mut CadApp, ctx: &egui::Context) -> Result<(TextureHandle, String), String> {
    if let Some(f) = from_plot(app, ctx) {
        let r = app.session.execute("plot", &f.params).map_err(|e| e.to_string())?;
        let png = r["data"].as_str().and_then(cadcraft_engine::cmd::file::base64_decode).ok_or("the preview has no image")?;
        let tex = preview_texture(ctx, &png)?;
        return Ok((tex, f.info));
    }
    let r = app.session.execute("preview", &json!({ "width": 1600 })).map_err(|e| e.to_string())?;
    let png = r["data"].as_str().and_then(cadcraft_engine::cmd::file::base64_decode).ok_or("the preview has no image")?;
    let tex = preview_texture(ctx, &png)?;
    let mut info = format!("{} · {}", r["layout"].as_str().unwrap_or(""), r["paper"].as_str().unwrap_or(""));
    if r["landscape"].as_bool() == Some(true) {
        info.push_str(" · landscape");
    }
    Ok((tex, info))
}

fn preview_texture(ctx: &egui::Context, png: &[u8]) -> Result<TextureHandle, String> {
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
        return Ok(ctx.load_texture("plot-preview", egui::ColorImage::from_rgba_unmultiplied(size, img.rgba()), egui::TextureOptions::LINEAR));
    }
    let k = f64::from(side) / f64::from(w.max(h));
    let fit = |v: u32| ((f64::from(v) * k).round() as u32).clamp(1, side);
    let full = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(w, h, img.rgba()).ok_or("the preview is not an image")?;
    let small = image::imageops::resize(&full, fit(w), fit(h), image::imageops::FilterType::Triangle);
    let size = [small.width() as usize, small.height() as usize];
    Ok(ctx.load_texture("plot-preview", egui::ColorImage::from_rgba_unmultiplied(size, small.as_raw()), egui::TextureOptions::LINEAR))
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

/// The Plot Preview window: the sheet as it plots, with Print and Close.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let id = egui::Id::unique("cc_plot_preview");
    let generation = app.preview_generation;
    let cached = ctx.data(|d| d.get_temp::<Preview>(id)).filter(|p| p.generation == generation);
    let preview = match cached {
        Some(p) => p,
        None => {
            let p = Preview { generation, shown: render(app, ctx) };
            // The first pass measures the preview and its footer in the host.
            ctx.request_discard("Plot Preview content changed");
            ctx.data_mut(|d| d.insert_temp(id, p.clone()));
            p
        }
    };
    let (mut close, mut print) = (false, false);
    let from_plot = from_plot(app, ctx).map(|f| f.dialog);
    let exports = from_plot == Some("exportpdf");
    let window = crate::dialogs::tool(ctx, egui::Id::unique("Plot Preview"), Dialog::new("Plot Preview").opened(Bind::bound(open)), |ui| {
        match &preview.shown {
            Ok((tex, info)) => {
                Text::new(info.to_string()).show(ui);
                let size = tex.size_vec2();
                // Leave room for the title, paper description and print actions.
                let section_gap = craft::ui::runtime::env::Env::of(ui).tokens.tokens().space.gap.section;
                let height = (crate::dialogs::tool_height(ctx) - 100.0 - section_gap).clamp(1.0, 540.0);
                let k = (760.0 / size.x).min(height / size.y).min(1.0);
                crate::framework::preview(ui, tex, size * k);
            }
            Err(e) => {
                Text::new(e.to_string()).show(ui);
            }
        }
        ui.add_space(4.0);
        Row::new().show(ui, |ui, _| {
            print = Button::new(if exports { crate::tl!("Export to PDF...") } else { "Print..." }).show(ui).clicked();
            close = Button::new("Close").show(ui).clicked();
        });
    });
    if window.escaped {
        close = true;
    }
    if close || print {
        *open = false;
    }
    if !*open {
        ctx.data_mut(|d| {
            d.remove::<Preview>(id);
            d.remove::<FromPlot>(egui::Id::unique(FROM_PLOT));
        });
    }
    if let Some(dialog) = from_plot
        && !*open
    {
        // Back to the Plot dialog with its settings; Print... plots them.
        crate::managers::set_flag(ctx, crate::managers::PLOT_NOW, print);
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
        let texture = super::preview_texture(&ctx, &png).unwrap();
        assert_eq!(texture.size(), [1, 1]);
        assert!(super::preview_texture(&ctx, b"not a PNG").is_err());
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
            assert_eq!(super::preview_texture(&ctx, &png).unwrap().size(), want, "{w} x {h}");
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
        let raised = Rc::new(std::cell::Cell::new(false));
        let flag = raised.clone();
        app.services.raise_pick = Some(Box::new(move || flag.set(true)));
        app.start("publish");
        assert!(raised.replace(false));
        assert!(status(&app).contains("already open"), "{:?}", app.status);
        let e = app.run("ui.open", json!(null)).unwrap_err();
        assert!(e.contains("already open"), "{e}");
        assert!(raised.get());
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
