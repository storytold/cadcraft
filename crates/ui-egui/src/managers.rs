//! Style and settings dialogs opened from the menus: Linetype Manager, Point Style, Text Style,
//! Dimension Style, Table Style, Multileader Style, Page Setup Manager, Plot, Constraint Settings and Named
//! Viewports.
//!
//! Typed or chosen from a menu (no parameters) these commands open their dialog; JSON calls run
//! the command. The dialogs read the drawing and change it only through the same commands
//! (`app.run`), so every change is undoable and scriptable.

use craft::behavior::ColumnWidth;
use craft::theme::variant::Tone;
use craft::ui::layout::GridFit;
use craft::ui::layout_components::{Grid, Row};

use craft::ui::buttons::Button;
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Entry, Props as _, Show, ShowContainer, Sizing, TooltipSpec, Trigger};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, TextField};
use egui::{Sense, Stroke, vec2};
use serde_json::{Value, json};

use crate::parametric::{expr_field, named_expr_field};
use crate::theme::Tokens;
use crate::{CadApp, Pick};

/// The Block Attribute Manager (BATTMAN).
mod battman;
/// The Dimension Style Manager (DIMSTYLE).
mod dimstyle;
/// The native Linetype Manager.
pub(crate) mod linetype;
/// The Multiline Style Manager (MLSTYLE).
mod mlstyle;
/// The Multi-Plot dialog (MULTIPLOT): sheet frames, layouts and batch PDF saving.
mod multiplot;
/// Named Viewports (View > Viewports > Named Viewports...).
mod named_vports;
/// The scale rows of the Plot dialog and the Page Setup Manager.
mod plot_scale;
/// The Text Style dialog (STYLE) and dockable manager.
pub(crate) mod textstyle;
pub(crate) use textstyle::fonts as installed_fonts;

/// Open a manager for a typed or menu-invoked command. `None` if `id` has no manager here or the
/// call carries parameters.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !params.is_null() && !matches!(id, "ui.panel.textstyles" | "ui.panel.linetypes") {
        return None;
    }
    // Both the command and the Window menu raise the same native panel. Outside a drawing
    // workspace, keep the ordinary dialog available, as STYLESMANAGER does.
    if matches!(id, "style" | "st" | "ui.panel.textstyles") {
        if app.ui.start_tab || app.opening.busy() || app.session.docs.is_empty() {
            // Automation must not unexpectedly open the fallback dialog.
            if !params.is_null() {
                return Some(Err("Text Style Manager requires an active drawing workspace.".into()));
            }
            app.ui.dialog = Some("textstyle".into());
            return Some(Ok(Value::Null));
        }
        if app.ui.dialog.as_deref() == Some("textstyle") {
            app.ui.dialog = None;
        }
        return Some(crate::docking::command(app, false, &json!({"operation":"open","panel":"textStyles"})));
    }
    if matches!(id, "linetype" | "lt" | "ltype" | "ui.panel.linetypes") {
        if app.ui.start_tab || app.opening.busy() || app.session.docs.is_empty() {
            if !params.is_null() {
                return Some(Err("Linetype Manager requires an active drawing workspace.".into()));
            }
            app.ui.dialog = Some("linetype".into());
            return Some(Ok(Value::Null));
        }
        if app.ui.dialog.as_deref() == Some("linetype") {
            app.ui.dialog = None;
        }
        return Some(crate::docking::command(app, false, &json!({"operation":"open","panel":"linetypes"})));
    }
    let dialog = match id {
        "battman" => "battman",
        "ddptype" | "ptype" => "ptype",
        "dimstyle" | "dimstyle.dimension" | "d" | "dst" | "ddim" => "dimstyle",
        "tablestyle" | "ts" => "tablestyle",
        "mleaderstyle" | "mls" => "mleaderstyle",
        "mlstyle" => "mlstyle",
        "pagesetup" => "pagesetup",
        "constraintsettings" | "csettings" => "csettings",
        "vports.named" => "namedvports",
        // Export to PDF offers the same settings before it asks for the file.
        "plot" | "print" | "exportpdf" => {
            app.plot_generation = app.plot_generation.wrapping_add(1);
            plot_dialog(id == "exportpdf")
        }
        "multiplot" | "mp" => {
            multiplot::open(app);
            return Some(Ok(Value::Null));
        }
        _ => return None,
    };
    app.ui.dialog = Some(dialog.into());
    Some(Ok(Value::Null))
}

/// Show the dialog named `name`; closes it (`open = false`) if it isn't one of these.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, name: &str, open: &mut bool) {
    let action = match name {
        "battman" => battman::dialog(app, ctx, open),
        "linetype" => linetype(app, ctx, open),
        "ptype" => point_style(app, ctx, open),
        "textstyle" => textstyle::dialog(app, ctx, open),
        "dimstyle" => dimstyle::dialog(app, ctx, open),
        "tablestyle" => table_style(app, ctx, open),
        "mleaderstyle" => mleader_style(app, ctx, open),
        "mlstyle" => mlstyle::dialog(app, ctx, open),
        "pagesetup" => page_setup(app, ctx, open),
        "csettings" => constraint_settings(app, ctx, open),
        "namedvports" => named_vports::dialog(app, ctx, open),
        "plot" | "exportpdf" => plot(app, ctx, open, name == "exportpdf"),
        "multiplot" => multiplot::dialog(app, ctx, open),
        _ => {
            *open = false;
            None
        }
    };
    if let Some((cmd, p)) = action {
        // Errors are echoed on the command line by `run`.
        let r = app.run(cmd, p);
        if let Ok(v) = r
            && let Some(ignored) = v.get("ignored").and_then(Value::as_array)
            && !ignored.is_empty()
        {
            let names: Vec<_> = ignored.iter().filter_map(Value::as_str).collect();
            set_temp(ctx, &format!("{cmd}_err"), Some(format!("Ignored invalid value for: {}", names.join(", "))));
        }
    }
}

/// A command to run after the dialog is drawn.
type Action = Option<(&'static str, Value)>;

fn fmt_num(v: f64) -> String {
    let s = format!("{v:.4}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

fn parse_num_field(ui: &mut egui::Ui, id: impl egui::AsIdSalt, v: f64, label: Option<egui::Id>) -> Option<Result<f64, ()>> {
    expr_field(ui, ui.make_persistent_id(id), &fmt_num(v), label).map(|t| t.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or(()))
}

/// A number field that commits on Enter or focus loss.
///
/// `label` is the visible label's widget id (see [`expr_field`]).
fn num_field(ui: &mut egui::Ui, id: impl egui::AsIdSalt, v: f64, label: Option<egui::Id>) -> Option<f64> {
    parse_num_field(ui, id, v, label).and_then(Result::ok)
}

fn temp<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, id: &str) -> Option<T> {
    ctx.data_mut(|d| d.get_temp::<T>(egui::Id::unique(id)))
}

fn set_temp<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, id: &str, v: T) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(id), v));
}

fn no_drawing(ctx: &egui::Context, title: &str, open: &mut bool) {
    crate::dialogs::tool(ctx, egui::Id::unique(title), Dialog::new(title.to_string()).opened(Bind::bound(open)), |ui| {
        Text::new("Open a drawing first.").show(ui);
    });
}

/// The model space of the drawing `sample` makes, drawn at `size` on the drawing area's color. The
/// picture is kept under `id` until `key` (what the sample depends on), the size or the color changes.
fn sample_picture(
    ui: &mut egui::Ui,
    id: &'static str,
    key: u64,
    size: egui::Vec2,
    sample: impl FnOnce() -> Option<cadcraft_engine::Session>,
) -> egui::Response {
    let (w, h) = (size.x.max(16.0) as u32, size.y.max(16.0) as u32);
    let bg = Tokens::get().canvas;
    let key = (key, bg.to_array());
    let slot = egui::Id::unique((id, w, h));
    let cached = ui.data(|m| m.get_temp::<((u64, [u8; 4]), egui::TextureHandle)>(slot)).filter(|(k, _)| *k == key).map(|(_, t)| t);
    let texture = cached.or_else(|| {
        let image = draw_model(sample()?.doc().ok()?, w, h, bg)?;
        let t = ui.ctx().load_texture(id, image, egui::TextureOptions::LINEAR);
        ui.data_mut(|m| m.insert_temp(slot, (key, t.clone())));
        Some(t)
    });
    match texture {
        Some(t) => ui.image((t.id(), size)),
        None => ui.allocate_response(size, Sense::hover()),
    }
}

/// Model space of `d` fitted into `w` × `h` pixels on `bg`.
fn draw_model(d: &cadcraft_doc::Drawing, w: u32, h: u32, bg: egui::Color32) -> Option<egui::ColorImage> {
    use cadcraft_engine::render::{self, raster};
    let list = render::build(d, &cadcraft_doc::Space::Model, &render::Options::default());
    let view = raster::View::fit(&list.bounds, w, h, 0.06);
    let background = cadcraft_color::Rgb(bg.r(), bg.g(), bg.b());
    let png = raster::render_png(&list, &view, &raster::RasterOptions { background, ..Default::default() })?;
    let img = image::load_from_memory(&png).ok()?.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

// ---------- Linetype Manager ----------

/// Linetype Manager: current linetype and global scale, loaded linetypes, and load/current actions; returns the command to run after drawing.
fn linetype(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Action {
    let t = Tokens::get();
    let Ok(d) = app.session.doc() else {
        no_drawing(ctx, "Linetype Manager", open);
        return None;
    };
    let current = d.header.str("CELTYPE", "ByLayer");
    let ltscale = d.header.f64("LTSCALE", 1.0);
    let mut rows: Vec<(String, String, Vec<f64>)> =
        vec![("ByLayer".into(), String::new(), Vec::new()), ("ByBlock".into(), String::new(), Vec::new())];
    rows.extend(
        d.linetypes
            .iter()
            .filter(|l| !l.name.eq_ignore_ascii_case("ByLayer") && !l.name.eq_ignore_ascii_case("ByBlock"))
            .map(|l| (l.name.clone(), l.description.clone(), l.pattern.iter().map(|e| e.length).collect())),
    );
    let library: Vec<String> = cadcraft_doc::library::standard_linetypes().into_iter().map(|l| l.name).filter(|n| d.linetype(n).is_none()).collect();
    let mut sel = temp::<String>(ctx, "ltmgr_sel").filter(|s| rows.iter().any(|r| r.0.eq_ignore_ascii_case(s))).unwrap_or_else(|| current.clone());
    let mut action = None;
    let mut pick_lin = false;
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("Linetype Manager"),
        Dialog::new("Linetype Manager").opened(Bind::bound(open)).resizable(true).overlay(|layer| layer.size(vec2(520.0, 380.0))),
        |ui| {
            Row::new().show(ui, |ui, _| {
                let load = Button::new(crate::tl!("Load...")).show(ui);
                Menu::new(crate::tl!("Load...")).id_salt("ltmgr_load").opened_by(&load, Trigger::Click).show(ui, |ui, _| {
                    if library.is_empty() {
                        Text::new(crate::tl!("Every library linetype is loaded.")).show(ui);
                    } else if MenuItem::new(crate::tl!("All")).show(ui).ran {
                        action = Some(("linetype", json!({"load":"*"})));
                    }
                    for n in &library {
                        if MenuItem::new(n.to_string()).show(ui).ran {
                            action = Some(("linetype", json!({"load":n})));
                        }
                    }
                    if app.services.pick_open.is_some() {
                        craft::ui::display::Divider::horizontal().show(ui);
                        pick_lin |= MenuItem::new(crate::tl!("From File...")).show(ui).ran;
                    }
                });
                let is_current = sel.eq_ignore_ascii_case(&current);
                if Button::new("Current").enabled(!is_current).tooltip("Draw new objects with the selected linetype").show(ui).clicked() {
                    action = Some(("linetype", json!({ "current": sel })));
                }
            });
            Text::new(format!("Current linetype: {current}")).shade(Shade::Muted).show(ui);
            crate::dialogs::rule(ui);
            egui::ScrollArea::vertical().max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("ltmgr_grid").striped(true).min_col_width(120.0).num_columns(3).spacing(vec2(16.0, 4.0)).show(ui, |ui| {
                    for h in ["Linetype", "Appearance", "Description"] {
                        Text::new(h.to_string()).role(TypeRole::BodyStrong).show(ui);
                    }
                    ui.end_row();
                    for (name, desc, pattern) in &rows {
                        let r = crate::dialogs::choice(ui, name, sel.eq_ignore_ascii_case(name), name.eq_ignore_ascii_case(&current));
                        if r.clicks > 0 {
                            sel = name.clone();
                        }
                        if r.clicks == 2 {
                            action = Some(("linetype", json!({ "current": name })));
                        }
                        let (rect, _) = ui.allocate_exact_size(vec2(120.0, 14.0), Sense::hover());
                        if !matches!(name.as_str(), "ByLayer" | "ByBlock") {
                            draw_pattern(ui.painter(), rect, pattern, Stroke::new(1.5, t.text));
                        }
                        Text::new(desc.to_string()).shade(Shade::Muted).show(ui);
                        ui.end_row();
                    }
                });
            });
            crate::dialogs::rule(ui);
            Row::new().show(ui, |ui, _| {
                let label = Text::new("Global scale factor").show(ui);
                if let Some(v) = num_field(ui, "ltmgr_scale", ltscale, Some(label.id)).filter(|v| *v > 0.0) {
                    action = Some(("ltscale", json!({ "scale": v })));
                }
            });
        },
    );
    set_temp(ctx, "ltmgr_sel", sel);
    // The user's .lin file, asked for once the window is drawn. Errors are echoed by `run`.
    if pick_lin {
        let _ = app.pick_then(Pick::Open, |app, path| app.run("linetype", json!({ "load": "*", "file": path })));
    }
    action
}

/// A linetype sample: dashes (positive lengths), gaps (negative) and dots (zero), two repeats.
fn draw_pattern(p: &egui::Painter, rect: egui::Rect, pattern: &[f64], stroke: Stroke) {
    let y = rect.center().y;
    let total: f64 = pattern.iter().map(|l| l.abs()).sum();
    if pattern.is_empty() || !total.is_finite() || total <= 0.0 {
        p.line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], stroke);
        return;
    }
    let k = f64::from(rect.width()) / (total * 2.0);
    let mut x = f64::from(rect.left());
    for l in pattern.iter().cycle().take(400) {
        if x >= f64::from(rect.right()) {
            break;
        }
        let len = l.abs() * k;
        if *l > 0.0 {
            let end = (x + len).min(f64::from(rect.right()));
            p.line_segment([egui::pos2(x as f32, y), egui::pos2(end as f32, y)], stroke);
        } else if *l == 0.0 {
            p.circle_filled(egui::pos2(x as f32, y), stroke.width, stroke.color);
        }
        x += len.max(1.0);
    }
}

// ---------- Point Style ----------

/// PDMODE values in dialog order: four rows of five.
const PDMODES: [i64; 20] = [0, 1, 2, 3, 4, 32, 33, 34, 35, 36, 64, 65, 66, 67, 68, 96, 97, 98, 99, 100];

/// The point glyph for a PDMODE, as drawn by the point style tiles.
fn draw_point(p: &egui::Painter, c: egui::Pos2, r: f32, mode: i64, stroke: Stroke) {
    let line = |a: egui::Vec2, b: egui::Vec2| p.line_segment([c + a, c + b], stroke);
    match mode & 7 {
        0 => {
            p.circle_filled(c, stroke.width, stroke.color);
        }
        2 => {
            line(vec2(-r, 0.0), vec2(r, 0.0));
            line(vec2(0.0, -r), vec2(0.0, r));
        }
        3 => {
            line(vec2(-r, -r), vec2(r, r));
            line(vec2(-r, r), vec2(r, -r));
        }
        4 => {
            line(vec2(0.0, 0.0), vec2(0.0, -r));
        }
        _ => {}
    }
    if mode & 32 != 0 {
        p.circle_stroke(c, r * 0.7, stroke);
    }
    if mode & 64 != 0 {
        p.rect_stroke(egui::Rect::from_center_size(c, vec2(r * 1.4, r * 1.4)), 0.0, stroke, egui::StrokeKind::Middle);
    }
}

/// Point Style dialog for the PDMODE/PDSIZE presets; returns the `ddptype` action.
fn point_style(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Action {
    let t = Tokens::get();
    let Ok(d) = app.session.doc() else {
        no_drawing(ctx, "Point Style", open);
        return None;
    };
    let (mode, pdsize) = (d.header.i64("PDMODE", 0), d.header.f64("PDSIZE", 0.0));
    // PDSIZE 0 is 5% of the screen, negative a percentage of the screen, positive drawing units.
    let rel = pdsize <= 0.0;
    let size = if pdsize == 0.0 { 5.0 } else { pdsize.abs() };
    let set = |m: i64, size: f64, rel: bool| Some(("ddptype", json!({ "pdmode": m, "pdsize": if rel { -size } else { size } })));
    let mut action = None;
    crate::dialogs::tool(ctx, egui::Id::unique("Point Style"), Dialog::new("Point Style").opened(Bind::bound(open)), |ui| {
        egui::Grid::new("ptype_grid").spacing(vec2(6.0, 6.0)).show(ui, |ui| {
            for (i, v) in PDMODES.iter().enumerate() {
                let (rect, r) = ui.allocate_exact_size(vec2(44.0, 36.0), Sense::click());
                let fill = if *v == mode {
                    t.accent
                } else if r.hovered() {
                    t.control_hover
                } else {
                    t.control
                };
                ui.painter().rect_filled(rect, 3.0, fill);
                draw_point(ui.painter(), rect.center(), 9.0, *v, Stroke::new(1.5, t.text));
                if r.on_hover_text(format!("PDMODE {v}")).clicked() && *v != mode {
                    action = set(*v, size, rel);
                }
                if i % 5 == 4 {
                    ui.end_row();
                }
            }
        });
        ui.add_space(6.0);
        Row::new().show(ui, |ui, _| {
            let label = Text::new("Point Size").show(ui);
            if let Some(v) = num_field(ui, "ptype_size", size, Some(label.id)).filter(|v| *v > 0.0) {
                action = set(mode, v, rel);
            }
            Text::new((if rel { "%" } else { "units" }).to_string()).show(ui);
        });
        let mut relative = rel;
        RadioGroup::new(crate::tl!("Point Size"), Bind::bound(&mut relative)).show(ui, |ui, _| {
            Radio::new(true).label(crate::tl!("Set Size Relative to Screen")).show(ui);
            Radio::new(false).label(crate::tl!("Set Size in Absolute Units")).show(ui);
        });
        if relative != rel {
            action = set(mode, size, relative);
        }
    });
    action
}

// ---------- Text Style, Table Style and Multileader Style ----------

/// Numerical validation rule for style properties.
#[derive(Clone, Copy)]
enum NumRule {
    /// Values must be 0 or greater (default for dimensions and sizes).
    NonNegative,
    /// Values must be strictly greater than 0 (e.g. text height).
    Positive,
}

impl NumRule {
    fn validate(self, v: f64) -> Result<f64, &'static str> {
        match self {
            NumRule::NonNegative if v < 0.0 => Err("must be 0 or greater"),
            NumRule::Positive if v <= 0.0 => Err("must be greater than 0"),
            _ => Ok(v),
        }
    }
}

/// One editable style property.
enum Field {
    Num(&'static str, &'static str, f64, NumRule),
    Bool(&'static str, &'static str, bool),
    Choice(&'static str, &'static str, String, std::sync::Arc<[String]>),
}

struct Style {
    name: String,
    fields: Vec<Field>,
}

fn table_style(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Action {
    let Ok(d) = app.session.doc() else {
        no_drawing(ctx, "Table Style", open);
        return None;
    };
    let mut styles: Vec<Style> = d
        .table_styles
        .iter()
        .map(|s| Style {
            name: s.name.clone(),
            fields: vec![
                Field::Num("textHeight", "Text height", s.text_height, NumRule::Positive),
                Field::Num("margin", "Cell margin", s.margin, NumRule::NonNegative),
                Field::Bool("title", "Title row", s.title),
                Field::Bool("header", "Header row", s.header),
            ],
        })
        .collect();
    if styles.is_empty() {
        let s = cadcraft_doc::TableStyle::default();
        styles.push(Style { name: s.name, fields: Vec::new() });
    }
    let current = d.header.str("CTABLESTYLE", "Standard");
    style_manager(ctx, open, "Table Style", "tablestyle", &current, &styles)
}

fn mleader_style(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Action {
    let Ok(d) = app.session.doc() else {
        no_drawing(ctx, "Multileader Style", open);
        return None;
    };
    // One list shared by every row: a copy per style multiplied the two counts.
    let text_styles: std::sync::Arc<[String]> = d.text_styles.iter().map(|s| s.name.clone()).collect();
    let mut styles: Vec<Style> = d
        .mleader_styles
        .iter()
        .map(|s| Style {
            name: s.name.clone(),
            fields: vec![
                Field::Num("arrowSize", "Arrowhead size", s.arrow_size, NumRule::NonNegative),
                Field::Num("textHeight", "Text height", s.text_height, NumRule::Positive),
                Field::Num("landingGap", "Landing gap", s.landing_gap, NumRule::NonNegative),
                Field::Num("dogleg", "Landing length", s.dogleg, NumRule::NonNegative),
                Field::Choice("textStyle", "Text style", s.text_style.clone(), std::sync::Arc::clone(&text_styles)),
            ],
        })
        .collect();
    if styles.is_empty() {
        let s = cadcraft_doc::MLeaderStyle::default();
        styles.push(Style { name: s.name, fields: Vec::new() });
    }
    let current = d.header.str("CMLEADERSTYLE", "Standard");
    style_manager(ctx, open, "Multileader Style", "mleaderstyle", &current, &styles)
}

/// A style list (set current, new) beside the selected style's properties. `cmd` takes
/// `{name, <field>: value, current?}`.
fn style_manager(ctx: &egui::Context, open: &mut bool, title: &str, cmd: &'static str, current: &str, styles: &[Style]) -> Action {
    let sel_key = format!("{cmd}_sel");
    let new_key = format!("{cmd}_new");
    let err_key = format!("{cmd}_err");
    let mut sel = temp::<String>(ctx, &sel_key).filter(|s| styles.iter().any(|x| x.name == *s)).unwrap_or_else(|| current.to_string());
    let mut new_name = temp::<String>(ctx, &new_key).unwrap_or_default();
    let mut err_msg = temp::<Option<String>>(ctx, &err_key).flatten().or_else(|| temp::<String>(ctx, &err_key));
    let mut action = None;
    crate::dialogs::tool(
        ctx,
        egui::Id::unique(title),
        Dialog::new(title.to_string())
            .opened(Bind::bound(open))
            .resizable(true)
            .overlay(|layer| layer.size(vec2(540.0, if cmd == "tablestyle" { 214.0 } else { 242.0 }))),
        |ui| {
            Text::new(format!("Current style: {current}")).shade(Shade::Muted).show(ui);
            crate::dialogs::rule(ui);
            ui.columns(2, |cols| {
                let [left, right] = cols else { return };
                Text::new("Styles").role(TypeRole::BodyStrong).show(left);
                egui::ScrollArea::vertical().id_salt((cmd, "list")).max_height(200.0).auto_shrink([false, true]).show(left, |ui| {
                    for s in styles {
                        if crate::dialogs::choice(ui, &s.name, s.name == sel, s.name.eq_ignore_ascii_case(current)).clicks > 0 {
                            sel = s.name.clone();
                            err_msg = None;
                        }
                    }
                });
                if Button::new("Set Current").enabled(!sel.eq_ignore_ascii_case(current)).show(left).clicked() {
                    action = Some((cmd, json!({ "name": sel })));
                    err_msg = None;
                }
                left.horizontal(|ui| {
                    TextField::new(crate::tl!("New style name"), Bind::bound(&mut new_name))
                        .limit(None)
                        .placeholder(crate::tl!("New style name"))
                        .width_chars(13)
                        .tooltip("New style name")
                        .show(ui);
                    let name = new_name.trim().to_string();
                    let ok = !name.is_empty() && !styles.iter().any(|s| s.name.eq_ignore_ascii_case(&name));
                    if Button::new("New").enabled(ok).show(ui).clicked() {
                        action = Some((cmd, json!({ "name": name, "current": false })));
                        sel = name;
                        new_name.clear();
                        err_msg = None;
                    }
                });
                Text::new(format!("Properties of {sel}")).role(TypeRole::BodyStrong).show(right);
                if let Some(err) = &err_msg {
                    Text::new(err.to_string()).tone(Tone::Warn).show(right);
                }
                let Some(style) = styles.iter().find(|s| s.name == sel) else { return };
                egui::ScrollArea::vertical().id_salt((cmd, "props_scroll")).max_height(200.0).auto_shrink([false, true]).show(right, |right| {
                    egui::Grid::new((cmd, "props")).num_columns(2).min_col_width(100.0).spacing(vec2(10.0, 6.0)).show(right, |ui| {
                        for f in &style.fields {
                            let change = match f {
                                Field::Num(key, label, v, rule) => {
                                    let field_label = Text::new((*label).to_string()).show(ui);
                                    if let Some(parsed) = parse_num_field(ui, (cmd, &style.name, *key), *v, Some(field_label.id)) {
                                        match parsed {
                                            Ok(raw) => match rule.validate(raw) {
                                                Ok(valid) => {
                                                    err_msg = None;
                                                    Some((*key, json!(valid)))
                                                }
                                                Err(why) => {
                                                    err_msg = Some(format!("{label}: {why}"));
                                                    None
                                                }
                                            },
                                            Err(()) => {
                                                err_msg = Some(format!("{label}: Enter a valid number"));
                                                None
                                            }
                                        }
                                    } else {
                                        None
                                    }
                                }
                                Field::Bool(key, label, v) => {
                                    Text::new("").show(ui);
                                    let mut b = *v;
                                    Checkbox::new(Bind::bound(&mut b)).label((*label).to_string()).show(ui).response.changed().then(|| {
                                        err_msg = None;
                                        (*key, json!(b))
                                    })
                                }
                                Field::Choice(key, label, v, choices) => {
                                    Text::new((*label).to_string()).show(ui);
                                    let options = choices.iter().map(|c| Entry::new(c.clone(), c.clone())).collect::<Vec<_>>();
                                    let choice = crate::framework::select(*label, Bind::given(v.clone()), &options)
                                        .id_salt((cmd, *key))
                                        .sizing(Sizing::Content)
                                        .unlisted_label(v.clone())
                                        .show(ui);
                                    choice.events.committed().filter(|c| *c != v).map(|c| {
                                        err_msg = None;
                                        (*key, json!(c))
                                    })
                                }
                            };
                            if let Some((key, v)) = change {
                                action = Some((cmd, json!({ "name": style.name, key: v, "current": false })));
                            }
                            ui.end_row();
                        }
                    });
                });
            });
        },
    );
    set_temp(ctx, &sel_key, sel);
    set_temp(ctx, &new_key, new_name);
    set_temp(ctx, &err_key, err_msg);
    action
}

// ---------- Page Setup Manager ----------

/// Page Setup Manager over layouts sorted by tab order; returns the selected setup command.
fn page_setup(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Action {
    let uid = drawing_uid(app);
    let Ok(d) = app.session.doc() else {
        no_drawing(ctx, "Page Setup Manager", open);
        return None;
    };
    let mut layouts: Vec<(u32, String, cadcraft_doc::PageSetup)> = d.layouts.iter().map(|l| (l.tab_order, l.name.clone(), l.page.clone())).collect();
    layouts.sort_by_key(|l| l.0);
    let shown = app.session.layout_space().layout().map(str::to_string);
    let mut sel = temp::<String>(ctx, "pagesetup_sel")
        .filter(|s| layouts.iter().any(|l| l.1 == *s))
        .or(shown)
        .or_else(|| layouts.first().map(|l| l.1.clone()))
        .unwrap_or_default();
    // The layouts a change applies to: `sel` (the one whose settings are shown) and the others
    // picked with Ctrl / Shift.
    let mut chosen = temp::<Vec<String>>(ctx, "pagesetup_picked").unwrap_or_default();
    chosen.retain(|n| layouts.iter().any(|l| l.1 == *n));
    if !chosen.contains(&sel) {
        chosen = vec![sel.clone()];
    }
    // Where a Shift-click's range starts: the last layout clicked without Shift.
    let mut anchor = temp::<String>(ctx, "pagesetup_anchor").filter(|a| layouts.iter().any(|l| l.1 == *a)).unwrap_or_else(|| sel.clone());
    let mut action = None;
    let mut menu = None;
    let choices = PageChoices::new(ctx, d);
    // A manager opened afresh (not drawn the pass before) starts without the text its size fields
    // held: their ids carry the pass it opened in.
    let pass = ctx.cumulative_pass_nr();
    let mut opened = temp::<u64>(ctx, "pagesetup_opened").unwrap_or_default();
    if temp::<u64>(ctx, "pagesetup_pass").is_none_or(|p| p + 1 < pass) {
        opened = pass;
        set_temp(ctx, "pagesetup_opened", pass);
    }
    set_temp(ctx, "pagesetup_pass", pass);
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("Page Setup Manager"),
        Dialog::new("Page Setup Manager").least_width(craft::ui::contract::LeastWidth::Points(682)).opened(Bind::bound(open)).resizable(true),
        |ui| {
            if layouts.is_empty() {
                Text::new("This drawing has no layouts.").show(ui);
                return;
            }
            ui.columns(2, |cols| {
                let [left, right] = cols else { return };
                Text::new("Layouts").role(TypeRole::BodyStrong).show(left);
                // Another layout is shown from the next pass: this one's fields first keep what was
                // typed in them when the click took their focus.
                let mut clicked = None;
                egui::ScrollArea::vertical().id_salt("pagesetup_list").max_height(200.0).auto_shrink([false, true]).show(left, |ui| {
                    for (_, name, _) in &layouts {
                        if crate::dialogs::choice(ui, name, chosen.contains(name), false).clicks > 0 {
                            let order: Vec<&str> = layouts.iter().map(|l| l.1.as_str()).collect();
                            let (mut c, mut s, mut a) = (chosen.clone(), sel.clone(), anchor.clone());
                            click_layout(&mut c, &mut s, &mut a, &order, name, ui.input(|i| i.modifiers));
                            clicked = Some((c, s, a));
                        }
                    }
                });
                if Button::new(crate::tl!("Select all")).tooltip(crate::tl!("Ctrl+click or Shift+click pick several layouts")).show(left).clicked() {
                    clicked = Some((layouts.iter().map(|l| l.1.clone()).collect(), sel.clone(), anchor.clone()));
                }
                let Some((_, name, page)) = layouts.iter().find(|l| l.1 == sel) else { return };
                Text::new(format!("Page setup of {name}")).role(TypeRole::BodyStrong).show(right);
                if chosen.len() > 1 {
                    Text::new(crate::tf!("{n} layouts selected: a change applies to all of them", n = chosen.len())).shade(Shade::Muted).show(right);
                }
                // The Plot dialog picks another plot area and stores it with Apply to Layout; here a stored one is shown.
                let unit_mm = cadcraft_render::paper::page_unit_mm(d, page);
                let rows = PageRows {
                    device: true,
                    areas: &["layout"],
                    scale: unit_mm,
                    center: true,
                    paper_mm: Some(unit_mm == 1.0),
                    unit_mm,
                    svg_note: svg_note(page, &choices.devices),
                };
                egui::Grid::new("pagesetup_grid").num_columns(2).min_col_width(88.0).spacing(vec2(10.0, 6.0)).show(right, |ui| {
                    if let Some((k, v)) =
                        page_rows(ui, egui::Id::unique(("pagesetup", uid, name, opened)), page, &rows, &choices, None, chosen.len() > 1)
                    {
                        if k == NEW_TABLE || k == EDIT_TABLE {
                            menu = Some(((k, v), name.clone()));
                        } else {
                            action = Some(("pagesetup", pagesetup_change(&chosen, name, k, v)));
                        }
                    }
                });
                let (w, h) = if page.landscape { (page.height_mm, page.width_mm) } else { (page.width_mm, page.height_mm) };
                Text::new(format!("{w:.1} × {h:.1} mm")).shade(Shade::Muted).show(right);
                if let Some((c, s, a)) = clicked {
                    (chosen, sel, anchor) = (c, s, a);
                    ctx.request_repaint();
                }
            });
        },
    );
    set_temp(ctx, "pagesetup_anchor", anchor);
    set_temp(ctx, "pagesetup_sel", sel);
    set_temp(ctx, "pagesetup_picked", chosen);
    if !*open {
        // Closed: opened again, even on the next pass, it starts afresh.
        ctx.data_mut(|d| d.remove::<u64>(egui::Id::unique("pagesetup_pass")));
    }
    if let Some((change, layout)) = menu {
        plot_style_menu(app, ctx, &change, crate::plotstyles::Assign::Page(layout), "pagesetup");
    }
    action
}

/// A click on layout `name` in the Page Setup Manager's list: Ctrl (or Cmd) adds or removes it,
/// Shift picks the range from the last plain or Ctrl-clicked layout (`anchor`) to it, a plain click
/// picks just that one. `sel` is the layout whose settings are shown, `order` the layouts in tab order.
fn click_layout(picked: &mut Vec<String>, sel: &mut String, anchor: &mut String, order: &[&str], name: &str, modifiers: egui::Modifiers) {
    if modifiers.shift {
        let (a, b) = (order.iter().position(|n| *n == anchor.as_str()), order.iter().position(|n| *n == name));
        if let (Some(a), Some(b)) = (a, b) {
            let (lo, hi) = (a.min(b), a.max(b));
            *picked = order.get(lo..=hi).unwrap_or_default().iter().map(|n| n.to_string()).collect();
            // The layout clicked last is the one whose settings are shown, as for any click.
            *sel = name.to_string();
        }
    } else if modifiers.command || modifiers.ctrl {
        if let Some(i) = picked.iter().position(|n| n == name) {
            // The last one stays: something must be shown.
            if picked.len() > 1 {
                picked.remove(i);
                if sel == name {
                    *sel = picked.last().cloned().unwrap_or_default();
                }
            }
        } else {
            picked.push(name.to_string());
            *sel = name.to_string();
        }
    } else {
        *picked = vec![name.to_string()];
        *sel = name.to_string();
    }
    // A click without Shift starts the next Shift range.
    if !modifiers.shift {
        *anchor = sel.clone();
    }
}

/// The `pagesetup` parameters for one changed setting: for the layout shown, or, with several
/// picked, for all of them in one step.
fn pagesetup_change(picked: &[String], shown: &str, key: &str, value: Value) -> Value {
    let mut params = if picked.len() > 1 { json!({ "layouts": picked }) } else { json!({ "layout": shown }) };
    if let Some(o) = params.as_object_mut() {
        match (key, value) {
            // A custom size: `width`, `height` and `landscape` together.
            ("size", Value::Object(size)) => o.extend(size),
            (k, v) => {
                o.insert(k.into(), v);
            }
        }
    }
    params
}

/// [`page_rows`] asks for the Plot Style Manager: its New window, the new table then used here
/// ("New..." in the plot style table menu).
const NEW_TABLE: &str = "plotStyleTable.new";
/// [`page_rows`] asks for the Plot Style Manager on the chosen table (its Edit... button).
const EDIT_TABLE: &str = "plotStyleTable.edit";

/// Open the Plot Style Manager for a [`page_rows`] change that asks for it ([`NEW_TABLE`],
/// [`EDIT_TABLE`]); `assign` is where a new table is used and `back` the dialog to come back to.
/// Returns whether `change` was one of them.
fn plot_style_menu(app: &mut CadApp, ctx: &egui::Context, change: &(&str, Value), assign: crate::plotstyles::Assign, back: &str) -> bool {
    match change.0 {
        NEW_TABLE => crate::plotstyles::open_from(app, ctx, None, Some(assign), Some(back)),
        EDIT_TABLE => crate::plotstyles::open_from(app, ctx, change.1.as_str(), None, Some(back)),
        _ => return false,
    }
    true
}

/// Use `name` as the open Plot dialog's plot style table (a table New... in its menu made).
pub(crate) fn set_plot_style_table(ctx: &egui::Context, name: &str) {
    if let Some(mut st) = temp::<PlotState>(ctx, "plot_state") {
        st.page.plot_style_table = name.to_string();
        set_temp(ctx, "plot_state", st);
    }
}

/// The plot style table an open Plot dialog has chosen.
pub(crate) fn plot_dialog_table(ctx: &egui::Context) -> Option<String> {
    temp::<PlotState>(ctx, "plot_state").map(|st| st.page.plot_style_table)
}

/// The table `from` was renamed `to`: an open Plot dialog that chose it follows.
pub(crate) fn rename_plot_style_table(ctx: &egui::Context, from: &str, to: &str) {
    if let Some(st) = temp::<PlotState>(ctx, "plot_state").filter(|st| st.page.plot_style_table.trim().eq_ignore_ascii_case(from.trim())) {
        let mut st = st;
        st.page.plot_style_table = to.to_string();
        set_temp(ctx, "plot_state", st);
    }
}

/// Which page-setup rows a dialog shows.
struct PageRows {
    /// The printer/plotter; Export to PDF has none.
    device: bool,
    /// Plot area choices (`plotArea` values).
    areas: &'static [&'static str],
    /// Millimetres per paper unit of the scale.
    scale: f64,
    center: bool,
    /// Effective paper units (`Some(true)` = millimetres, `Some(false)` = inches) for the layout's
    /// page setup, or `None` to hide the row (the Plot dialog).
    paper_mm: Option<bool>,
    /// Millimetres per unit of a custom sheet's width and height fields: the layout's paper units,
    /// millimetres on Model (a custom Model sheet is a millimetre sheet).
    unit_mm: f64,
    /// What the device leaves out of these settings ([`svg_note`]).
    svg_note: Option<&'static str>,
}

/// The temp ids of a custom sheet's width and height fields: the text being typed, or typed and
/// no size. [`page_rows`] drops it when the units or the device change.
fn size_ids(salt: egui::Id) -> [egui::Id; 2] {
    [salt.with("size_width"), salt.with("size_height")]
}

/// A size typed in `unit_mm` units, in millimetres, if it is one from 1 to 5080 mm.
fn size_mm(text: &str, unit_mm: f64) -> Option<f64> {
    text.trim().parse::<f64>().ok().map(|v| v * unit_mm).filter(|v| v.is_finite() && (1.0..=cadcraft_doc::MAX_PAPER_MM).contains(v))
}

/// Whether a custom sheet's width or height field holds text that is no size.
fn size_invalid(ctx: &egui::Context, salt: egui::Id, unit_mm: f64) -> bool {
    ctx.data_mut(|d| size_ids(salt).iter().any(|id| d.get_temp::<String>(*id).is_some_and(|t| size_mm(&t, unit_mm).is_none())))
}

/// Width and height rows of a custom sheet, as it lies on the page, in `unit_mm` units. Returns
/// the new size as a `size` change (`width` and `height` mm, `landscape` from the typed shape).
/// Text that is no size from 1 to 5080 mm stays in its field with an error, announced, until it
/// is corrected; the dialog's other actions wait for it.
fn size_rows(ui: &mut egui::Ui, page: &cadcraft_doc::PageSetup, unit_mm: f64, ids: [egui::Id; 2]) -> Option<Value> {
    let max = cadcraft_doc::MAX_PAPER_MM;
    let inches = unit_mm != 1.0;
    let sheet = if page.landscape { [page.height_mm, page.width_mm] } else { [page.width_mm, page.height_mm] };
    let labels = if inches { [crate::tl!("Width (in)"), crate::tl!("Height (in)")] } else { [crate::tl!("Width (mm)"), crate::tl!("Height (mm)")] };
    let mut out = None;
    let mut wrong = false;
    for (i, label) in labels.into_iter().enumerate() {
        let label_id = Text::new(label).show(ui).id;
        let id = ids[i];
        let held = ui.data_mut(|d| d.get_temp::<String>(id));
        let mut buf = held.clone().unwrap_or_else(|| fmt_num(sheet[i] / unit_mm));
        let field = TextField::new(label, Bind::bound(&mut buf)).id(id.with("te")).limit(None).submits().show(ui);
        field.response.labelled_by(label_id);
        let focused = crate::framework::text_field_active(ui.ctx(), id.with("te"));
        let finished = field.submitted || field.events.committed().is_some() || (!focused && held.is_some());
        if field.escaped || (finished && buf.trim() == fmt_num(sheet[i] / unit_mm)) {
            // Left as shown: the size stays exactly as it is, not as rounded for display.
            ui.data_mut(|d| d.remove::<String>(id));
        } else if finished {
            match size_mm(&buf, unit_mm) {
                Some(v) => {
                    ui.data_mut(|d| d.remove::<String>(id));
                    if (v - sheet[i]).abs() > 1e-9 {
                        let mut next = sheet;
                        next[i] = v;
                        let landscape = if next[0] == next[1] { page.landscape } else { next[0] > next[1] };
                        out = Some(json!({ "width": next[0].min(next[1]), "height": next[0].max(next[1]), "landscape": landscape }));
                    }
                }
                None => {
                    ui.data_mut(|d| d.insert_temp(id, buf));
                }
            }
        } else if focused || held.is_some() {
            ui.data_mut(|d| d.insert_temp(id, buf));
        }
        // The error shows once the field is left, not while a size is being typed.
        wrong |= !focused && ui.data_mut(|d| d.get_temp::<String>(id)).is_some_and(|t| size_mm(&t, unit_mm).is_none());
        ui.end_row();
    }
    if wrong {
        Text::new("").show(ui);
        let text = if inches {
            crate::tf!("Type a size from {min} to {max} in", min = fmt_num(1.0 / 25.4), max = fmt_num(max / 25.4))
        } else {
            crate::tf!("Type a size from {min} to {max} mm", min = 1, max = fmt_num(max))
        };
        let shown = Text::new(text.to_string()).tone(Tone::Warn).show(ui);
        ui.ctx().accesskit_node_builder(shown.id, |node| node.set_live(egui::accesskit::Live::Polite));
        ui.end_row();
    }
    out
}

/// The devices, plot style tables and scales the page-setup rows offer.
struct PageChoices {
    devices: std::sync::Arc<Vec<cadcraft_doc::PlotterConfig>>,
    styles: Vec<String>,
    scales: Vec<cadcraft_doc::AnnoScale>,
}

impl PageChoices {
    fn new(ctx: &egui::Context, d: &cadcraft_doc::Drawing) -> Self {
        PageChoices { devices: device_choices(ctx), styles: cadcraft_doc::plot_style_table_names(d), scales: plot_scale::offered(&d.scales) }
    }
}

/// The plotter devices (built-in, system printers, then the user's files), read again at most
/// every 2 s: the dialogs ask every frame and user devices are files. System printers are listed
/// in the background; while that runs the list is kept only [`DEVICES_PENDING_MS`] and the dialog
/// redraws then, so they appear soon after it ends without the files read every frame.
fn device_choices(ctx: &egui::Context) -> std::sync::Arc<Vec<cadcraft_doc::PlotterConfig>> {
    use cadcraft_engine::cmd::plotters::{devices, system_printers_pending};
    cached_devices(ctx, crate::now_ms(), system_printers_pending, devices)
}

/// How long the device list is kept (ms), and while system printers are being listed.
const DEVICES_MS: f64 = 2000.0;
const DEVICES_PENDING_MS: f64 = 250.0;

/// [`device_choices`] at `now` (ms), with `load` reading the devices and `pending` telling
/// whether system printers are being listed.
fn cached_devices(
    ctx: &egui::Context,
    now: f64,
    pending: impl FnOnce() -> bool,
    load: impl FnOnce() -> Vec<cadcraft_doc::PlotterConfig>,
) -> std::sync::Arc<Vec<cadcraft_doc::PlotterConfig>> {
    /// When the list was made, how long it is kept (ms), and the list.
    type Cached = (f64, f64, std::sync::Arc<Vec<cadcraft_doc::PlotterConfig>>);
    if let Some((at, ttl, list)) = temp::<Cached>(ctx, "plot_devices")
        && now - at < ttl
    {
        return list;
    }
    let list = std::sync::Arc::new(load());
    let ttl = if pending() {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(DEVICES_PENDING_MS / 1000.0));
        DEVICES_PENDING_MS
    } else {
        DEVICES_MS
    };
    set_temp::<Cached>(ctx, "plot_devices", (now, ttl, list.clone()));
    list
}

/// A page setup's device, or `"None"` (plot to PDF on the page's paper).
fn device_label(page: &cadcraft_doc::PageSetup) -> &str {
    if page.device.trim().is_empty() { "None" } else { page.device.as_str() }
}

/// The device the Plot dialog sends for `page`: its saved device when this machine has it.
/// A file's Model page may name a plotter that is not installed here (an AutoCAD `.pc3` name),
/// which the engine refuses as unknown: that Model page plots to PDF (`"None"`), as Model did
/// before it kept a page setup. A system printer still being listed is kept, so the plot waits
/// for it and finds it.
fn plot_device(page: &cadcraft_doc::PageSetup) -> &str {
    let label = device_label(page);
    if label == "None" || cadcraft_engine::cmd::plotters::find_device(label).is_some() {
        return label;
    }
    // A file's Model page may name an AutoCAD plotter (a `.pc3` file): it is no device of this
    // machine, listed or not, so that Model page plots to PDF ("None").
    if label.to_ascii_lowercase().ends_with(".pc3") {
        return "None";
    }
    // Another name still being listed may be a system printer: keep it so the plot waits for it.
    if cadcraft_engine::cmd::plotters::system_printers_pending() { label } else { "None" }
}

/// `page`'s paper when it is a standard paper of the page's own size. A printer paper named like
/// a standard size but of another size (a `B5` of 182 by 257 mm, while `B5` names the ISO sheet)
/// is no standard sheet: the plot draws the printer's own size.
fn standard_paper(page: &cadcraft_doc::PageSetup) -> Option<&'static cadcraft_render::paper::PaperSize> {
    const SAME_MM: f64 = 0.5;
    let ps = cadcraft_render::paper::paper_size(&page.paper)?;
    let (w, h) = (page.width_mm.min(page.height_mm), page.width_mm.max(page.height_mm));
    ((w - ps.width_mm).abs() <= SAME_MM && (h - ps.height_mm).abs() <= SAME_MM).then_some(ps)
}

/// A page setup's plot style table, or `"None"`.
fn style_label(page: &cadcraft_doc::PageSetup) -> &str {
    if cadcraft_doc::no_plot_style_table(&page.plot_style_table) { "None" } else { page.plot_style_table.as_str() }
}

fn area_label(a: &str) -> &str {
    match a {
        "layout" => crate::tl!("Layout"),
        "extents" => crate::tl!("Extents"),
        "display" => crate::tl!("Display"),
        "limits" => crate::tl!("Limits"),
        "view" => crate::tl!("View"),
        "window" => crate::tl!("Window"),
        other => other,
    }
}

/// The page-setup rows (device, paper, orientation, plot area, fit, scale, center, lineweights,
/// transparency, plot style table) shared by the Page Setup Manager and the Plot dialog, inside a
/// two-column grid. Returns the setting the user changed as a `pagesetup` parameter (`device`,
/// `paper`, `landscape`, `paperUnits`, `plotArea`, `scaleToFit`, `scale`, `center`, `lineweights`,
/// `plotTransparency` or `plotStyleTable`). With `force`, picking the value already shown is a
/// change too: with several layouts picked, that is how the others are made to match the one shown.
fn page_rows(
    ui: &mut egui::Ui,
    salt: egui::Id,
    page: &cadcraft_doc::PageSetup,
    rows: &PageRows,
    choices: &PageChoices,
    placement: Option<(&mut bool, &mut [f64; 2], bool)>,
    force: bool,
) -> Option<(&'static str, Value)> {
    let mut change = None;
    let device = choices.devices.iter().find(|dv| dv.name.eq_ignore_ascii_case(&page.device));
    if rows.device {
        Text::new(crate::tl!("Printer/plotter")).show(ui);
        let mut devices = vec![Entry::new("None".to_owned(), crate::tl!("None")).description(crate::tl!("PDF on the paper chosen below"))];
        devices.extend(choices.devices.iter().map(|dev| {
            Entry::new(dev.name.clone(), dev.name.clone()).description(format!("{} ({})", dev.description, dev.output.as_str().to_uppercase()))
        }));
        let selected = device.map_or_else(|| device_label(page).to_owned(), |d| d.name.clone());
        let printer = crate::framework::select(crate::tl!("Printer/plotter"), Bind::given(selected.clone()), &devices)
            .id(salt.with("device"))
            .unlisted_label(selected.clone())
            .show(ui);
        if let Some(name) = printer.events.committed()
            && (force || !name.eq_ignore_ascii_case(&selected))
        {
            change = Some(("device", json!(name)));
        }
        ui.end_row();
    }
    Text::new(crate::tl!("Paper size")).show(ui);
    // Printers only accept the sizes they report. File output also accepts a custom sheet.
    let sizable = device.is_none_or(|dev| !dev.system);
    let custom = sizable && cadcraft_engine::cmd::plotters::custom_paper(device, page);
    let mut papers = Vec::new();
    if sizable {
        papers.push(Entry::new(None, crate::tl!("Custom size")).description(crate::tl!("A sheet of the width and height you type")));
    }
    match device {
        Some(dev) => papers.extend(dev.papers.iter().map(|p| Entry::new(Some(p.name.clone()), p.name.clone()))),
        None => papers.extend(cadcraft_render::PAPER_SIZES.iter().map(|p| Entry::new(Some(p.name.to_owned()), p.name))),
    }
    // Keep the list of large sheet names from widening both columns of Page Setup.
    let (rect, _) = ui.allocate_exact_size(vec2(200.0, ui.spacing().interact_size.y), egui::Sense::hover());
    let paper = crate::framework::select(crate::tl!("Paper size"), Bind::given((!custom).then(|| page.paper.clone())), &papers)
        .id(salt.with("paper"))
        .unlisted_label(page.paper.clone())
        .show_at(ui, rect);
    match paper.events.committed() {
        Some(Some(name)) if force || custom || name != &page.paper => change = Some(("paper", json!(name))),
        Some(None) if force || !custom => {
            change = Some(("size", json!({ "width":page.width_mm, "height":page.height_mm, "landscape":page.landscape })))
        }
        _ => {}
    }
    ui.end_row();
    let ids = size_ids(salt);
    // Text typed in other units, or for another device, does not come back.
    let typed_for = (rows.unit_mm.to_bits(), page.device.to_ascii_lowercase());
    let stale = ui.data_mut(|d| d.get_temp::<(u64, String)>(salt.with("size_for")).is_some_and(|f| f != typed_for));
    if !custom || stale {
        ui.data_mut(|d| ids.iter().for_each(|id| d.remove::<String>(*id)));
    }
    ui.data_mut(|d| d.insert_temp(salt.with("size_for"), typed_for));
    // A size typed and left by clicking another control wins this frame: the typing is not lost.
    let typed = if custom { size_rows(ui, page, rows.unit_mm, ids) } else { None };
    Text::new(crate::tl!("Orientation")).show(ui);
    let mut landscape = page.landscape;
    let mut orientation_clicked = false;
    RadioGroup::new(crate::tl!("Orientation"), Bind::bound(&mut landscape)).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            orientation_clicked |= Radio::new(false).label(crate::tl!("Portrait")).show(ui).clicked();
            orientation_clicked |= Radio::new(true).label(crate::tl!("Landscape")).show(ui).clicked();
        });
    });
    if landscape != page.landscape || (force && orientation_clicked) {
        change = Some(("landscape", json!(landscape)));
    }
    ui.end_row();
    if let Some(mm) = rows.paper_mm {
        Text::new(crate::tl!("Paper units")).show(ui);
        // Clicking the inherited value locks it against later changes to MEASUREMENT (#3249).
        let mut metric = mm;
        let mut clicked = false;
        RadioGroup::new(crate::tl!("Paper units"), Bind::bound(&mut metric)).tooltip(crate::tl!("What one paper-space unit is on this layout")).show(
            ui,
            |ui, _| {
                Row::new().show(ui, |ui, _| {
                    clicked |= Radio::new(false).label(crate::tl!("Inches")).show(ui).clicked();
                    clicked |= Radio::new(true).label(crate::tl!("Millimeters")).show(ui).clicked();
                });
            },
        );
        if clicked || metric != mm {
            change = Some(("paperUnits", json!(if metric { "mm" } else { "inches" })));
        }
        ui.end_row();
    }
    Text::new(crate::tl!("Plot area")).show(ui);
    let areas = rows.areas.iter().map(|a| Entry::new(a.to_string(), crate::i18n::t(area_label(a)).to_owned())).collect::<Vec<_>>();
    let area = crate::framework::select(crate::tl!("Plot area"), Bind::given(page.plot_area.clone()), &areas)
        .id(salt.with("area"))
        .enabled(areas.len() > 1)
        .unlisted_label(area_label(&page.plot_area).to_owned())
        .show(ui);
    if let Some(value) = area.events.committed()
        && (force || value != &page.plot_area)
    {
        change = Some(("plotArea", json!(value)));
    }
    ui.end_row();
    Text::new("").show(ui);
    let mut fit = page.scale_to_fit;
    if Checkbox::new(Bind::bound(&mut fit)).label(crate::tl!("Fit to paper")).show(ui).response.changed() {
        change = Some(("scaleToFit", json!(fit)));
    }
    ui.end_row();
    if let Some((center, offset_mm, supported)) = placement {
        Text::new(crate::tl!("Plot offset")).show(ui);
        ui.add_enabled_ui(supported, |ui| Checkbox::new(Bind::bound(center)).label(crate::tl!("Center the plot")).show(ui).response)
            .response
            .on_hover_text(if supported {
                crate::tl!("Center the plotted model bounds on the printable area")
            } else {
                crate::tl!("Model-space offset placement is not supported by SVG")
            });
        ui.end_row();
        for (i, label) in [(0, crate::tl!("X offset (mm)")), (1, crate::tl!("Y offset (mm)"))] {
            let field_label = Text::new(label.to_string()).show(ui);
            ui.add_enabled_ui(supported && !*center, |ui| {
                if let Some(v) = num_field(ui, ("plot_offset", i), offset_mm[i], Some(field_label.id)) {
                    offset_mm[i] = v;
                }
            })
            .response
            .on_hover_text(crate::tl!("Distance from the printable area's lower-left corner; values range from −100000 to 100000 mm"));
            ui.end_row();
        }
        if supported && !*center && offset_mm.iter().any(|v| !v.is_finite() || v.abs() > cadcraft_render::paper::MAX_PLOT_OFFSET_MM) {
            Text::new("").show(ui);
            Text::new(crate::tl!("Offsets must be within ±100000 mm")).tone(Tone::Warn).show(ui);
            ui.end_row();
        }
    }
    if let Some(v) = plot_scale::rows(ui, salt, (page.scale, rows.scale), &choices.scales, !page.scale_to_fit, force) {
        change = Some(("scale", json!(v)));
    }
    if let Some(note) = rows.svg_note {
        Text::new("").show(ui);
        let note = Text::new(note).shade(Shade::Muted).show(ui);
        // It comes and goes with a change made elsewhere, so it is announced.
        ui.ctx().accesskit_node_builder(note.id, |node| node.set_live(egui::accesskit::Live::Polite));
        ui.end_row();
    }
    if rows.center {
        Text::new("").show(ui);
        let mut center = page.center;
        if Checkbox::new(Bind::bound(&mut center)).label(crate::tl!("Center the plot")).show(ui).response.changed() {
            change = Some(("center", json!(center)));
        }
        ui.end_row();
    }
    Text::new("").show(ui);
    let mut lw = page.lineweights;
    if Checkbox::new(Bind::bound(&mut lw)).label(crate::tl!("Plot object lineweights")).show(ui).response.changed() {
        change = Some(("lineweights", json!(lw)));
    }
    ui.end_row();
    Text::new("").show(ui);
    let mut transparency = page.plot_transparency;
    if Checkbox::new(Bind::bound(&mut transparency))
        .label(crate::tl!("Plot transparency"))
        .tooltip(crate::tl!("Plot objects with their transparency (PLOTTRANSPARENCYOVERRIDE can override it)"))
        .show(ui)
        .response
        .changed()
    {
        change = Some(("plotTransparency", json!(transparency)));
    }
    ui.end_row();
    let label = Text::new(crate::tl!("Plot style table")).show(ui);
    Row::new().show(ui, |ui, _| {
        let mut tables = vec![Entry::new("None".to_owned(), crate::tl!("None"))];
        tables.extend(choices.styles.iter().map(|n| Entry::new(n.clone(), n.clone())));
        let current =
            choices.styles.iter().find(|n| n.eq_ignore_ascii_case(&page.plot_style_table)).cloned().unwrap_or_else(|| style_label(page).to_owned());
        let menu = crate::framework::select(crate::tl!("Plot style table"), Bind::given(current.clone()), &tables)
            .id(salt.with("styles"))
            .unlisted_label(current.clone())
            .list_actions(|ui, _| {
                let create = Button::new(crate::tl!("New..."))
                    .tooltip(crate::tl!("Create a plot style table and use it here"))
                    .sizing(Sizing::FillWidth)
                    .show(ui)
                    .clicked();
                if create {
                    change = Some((NEW_TABLE, Value::Null));
                }
                create
            })
            .show(ui);
        menu.response.labelled_by(label.id);
        if let Some(name) = menu.events.committed()
            && (force || !name.eq_ignore_ascii_case(&current))
        {
            change = Some(("plotStyleTable", json!(name)));
        }
        let edit = Button::new(crate::tl!("Edit..."))
            .enabled(style_label(page) != "None")
            .tooltip(crate::tl!("Edit this plot style table in the Plot Style Manager"))
            .show(ui);
        if edit.clicked() {
            change = Some((EDIT_TABLE, json!(page.plot_style_table)));
        }
    });
    ui.end_row();
    // The field can commit on pointer down, a pass before the radio button
    // activates. The whole click belongs to the sheet edit in that case.
    let size_press = salt.with("size_press");
    let (pressed, down) = ui.input(|i| (i.pointer.any_pressed(), i.pointer.any_down()));
    let finishing = ui.data_mut(|data| {
        let held = !pressed && data.get_temp::<bool>(size_press).unwrap_or(false);
        if down && (typed.is_some() || held) {
            data.insert_temp(size_press, true);
        } else {
            data.remove::<bool>(size_press);
        }
        held
    });
    typed.map(|v| ("size", v)).or(if finishing { None } else { change })
}

/// Apply a [`page_rows`] change to a page setup held by a dialog.
/// Device and paper changes follow PAGESETUP's rules (`plotters::page_device`): a device brings
/// its papers, orientation and printable areas. The dialog offers only listed devices, so it
/// never waits for the system printers.
fn apply_page_change(page: &mut cadcraft_doc::PageSetup, key: &str, v: &Value) {
    use cadcraft_engine::cmd::plotters::page_device_listed as page_device;
    match key {
        "device" => {
            let _ = page_device("plot", &json!({ "device": v }), page);
        }
        "paper" => {
            // A device's paper, else a standard size (no device).
            if !page_device("plot", &json!({ "paper": v }), page).unwrap_or(false)
                && let Some(ps) = v.as_str().and_then(cadcraft_render::paper_size)
            {
                page.paper = ps.name.into();
                page.width_mm = ps.width_mm;
                page.height_mm = ps.height_mm;
            }
        }
        "size" => {
            let mm = |k: &str| v.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && (1.0..=cadcraft_doc::MAX_PAPER_MM).contains(v));
            if let (Some(w), Some(h)) = (mm("width"), mm("height")) {
                cadcraft_engine::cmd::plotters::set_custom_size(page, w, h);
                if let Some(l) = v.get("landscape").and_then(Value::as_bool) {
                    turn(page, l);
                }
            }
        }
        "plotStyleTable" => page.plot_style_table = v.as_str().unwrap_or_default().chars().take(260).collect(),
        "plotArea" => page.plot_area = v.as_str().unwrap_or("extents").into(),
        "scale" => page.scale = v.as_f64().filter(|s| s.is_finite() && *s > 0.0).unwrap_or(page.scale),
        _ => {
            let b = v.as_bool().unwrap_or_default();
            match key {
                "landscape" => turn(page, b),
                "scaleToFit" => page.scale_to_fit = b,
                "center" => page.center = b,
                "lineweights" => page.lineweights = b,
                "plotTransparency" => page.plot_transparency = b,
                _ => {}
            }
        }
    }
}

/// Set a dialog's page to `landscape`, its margins turning with the sheet as PAGESETUP turns them.
fn turn(page: &mut cadcraft_doc::PageSetup, landscape: bool) {
    use cadcraft_engine::cmd::plotters::{landscape_margins, portrait_margins};
    if page.landscape != landscape {
        page.margins_mm = if landscape { landscape_margins(page.margins_mm) } else { portrait_margins(page.margins_mm) };
        page.landscape = landscape;
    }
}

// ---------- Plot ----------

/// Set while PLOTWINDOW picks the Plot dialog's window ("Window <").
const PICKING_WINDOW: &str = "plot_picking_window";
/// Set by Print... in a preview opened from the Plot dialog: plot as soon as the dialog is back.
pub(crate) const PLOT_NOW: &str = "plot_now";

/// The name in `ui.dialog` of the Plot dialog, or of Export to PDF, which is the same dialog for a
/// PDF file.
fn plot_dialog(export: bool) -> &'static str {
    if export { "exportpdf" } else { "plot" }
}

/// "Window <": PLOTWINDOW picks the window, then the dialog comes back ([`plot_window_resume`]).
/// A window an earlier PLOTWINDOW left is dropped, so a cancelled pick brings none back.
fn pick_plot_window(app: &mut CadApp, ctx: &egui::Context) {
    set_temp(ctx, PICKING_WINDOW, true);
    app.session.plot_window = None;
    app.session.plot_window_tab.clear();
    app.start("plotwindow");
}

/// Every frame: once PLOTWINDOW (started by the Plot dialog's "Window <") ends, bring the dialog
/// back with its settings, plotting the picked window (unchanged if the pick was cancelled).
pub fn plot_window_resume(app: &mut CadApp, ctx: &egui::Context) {
    if temp::<bool>(ctx, PICKING_WINDOW) != Some(true) || app.session.running.is_some() {
        return;
    }
    set_temp(ctx, PICKING_WINDOW, false);
    let state = temp::<PlotState>(ctx, "plot_state");
    app.ui.dialog = Some(plot_dialog(state.as_ref().is_some_and(|st| st.export)).into());
    if let (Some(([a, b], twist)), Some(mut st)) = (app.session.plot_window.take(), state) {
        // The corners belong to the tab they were picked on, which the pick recorded: another tab
        // may have been shown before a corner, and shown again by now (a script's `-LAYOUT S`).
        if app.session.plot_window_tab != st.target || app.session.space().tab_name() != st.target {
            app.session.echo(crate::tl!("The window was picked in another tab: the plot area is unchanged."));
            return;
        }
        if st.target == "Model" {
            (st.window, st.twist) = ([a.x, a.y, b.x, b.y], twist);
        } else {
            st.page.plot_window = corners(&cadcraft_engine::cmd::plotters::sheet_window(a, b, twist));
        }
        st.page.plot_area = "window".into();
        set_temp(ctx, "plot_state", st);
    }
}

/// Set a flag the Plot dialog reads (see [`PLOT_NOW`]).
pub(crate) fn set_flag(ctx: &egui::Context, id: &str, on: bool) {
    set_temp(ctx, id, on);
}

/// Plot areas for model space.
const MODEL_AREAS: &[&str] = &["extents", "display", "limits", "window"];
/// Plot areas for a layout: its sheet, all that is drawn on it, or a rectangle of it.
const LAYOUT_AREAS: &[&str] = &["layout", "extents", "window"];

/// A rectangle as a plot window's corners: [x1, y1, x2, y2].
fn corners(b: &cadcraft_geom::Bounds2) -> [f64; 4] {
    [b.min.x, b.min.y, b.max.x, b.max.y]
}

/// The Plot dialog's settings until OK.
#[derive(Clone, PartialEq)]
struct PlotState {
    generation: u32,
    /// Opened by Export to PDF: it asks for no printer and writes a PDF file.
    export: bool,
    /// The drawing it was opened on: another drawing opens the dialog afresh.
    uid: Option<u64>,
    /// "Model" or a layout name.
    target: String,
    /// The sheets OK plots, in tab order (`target` alone, until others are ticked). With several,
    /// they go into one PDF, each with its own page setup.
    sheets: Vec<String>,
    page: cadcraft_doc::PageSetup,
    /// Model's plot area "window" corners in drawing units: [x1, y1, x2, y2]. A layout's are in
    /// `page`, as its page setup stores them.
    window: [f64; 4],
    /// The twist (radians) of the view `window` was taken in: the plot keeps it (#3401).
    twist: f64,
    /// Copies a system printer prints.
    copies: u32,
    /// Model-space placement; stays outside PageSetup so layouts keep their existing behavior.
    center: bool,
    offset_mm: [f64; 2],
}

/// The page setup a plot of `target` starts from: the layout's, or Model's saved page setup
/// (Apply to Model, or a file's Model layout), else model-space defaults (fitted extents on A4 in
/// metric drawings, ANSI A otherwise).
fn plot_page(d: &cadcraft_doc::Drawing, target: &str) -> cadcraft_doc::PageSetup {
    if let Some(l) = d.layouts.iter().find(|l| l.name == target) {
        let mut page = l.page.clone();
        page.plot_area = "layout".into();
        return page;
    }
    cadcraft_render::paper::model_page(d)
}

/// A saved Model window (Apply to Model) that passes the engine's 1e-9 size test; `None` when
/// Model has no usable saved window and starts from the drawing extents.
fn saved_model_window(page: &cadcraft_doc::PageSetup) -> Option<[f64; 4]> {
    let [x1, y1, x2, y2] = page.plot_window;
    let usable = page.plot_area == "window" && [x1, y1, x2, y2].iter().all(|v| v.is_finite()) && (x1 - x2).abs() > 1e-9 && (y1 - y2).abs() > 1e-9;
    usable.then_some([x1, y1, x2, y2])
}

/// The drawing extents as the view turned by `view_twist` shows them, as a Model window: the
/// window corners (drawing coordinates, square to that view) and the view's twist. Plotting the
/// two with that twist shows the extents turned with the view (#3401).
fn view_extents_window(d: &cadcraft_doc::Drawing, view_twist: f64) -> ([f64; 4], f64) {
    let mut ext = d.extents(&cadcraft_doc::Space::Model);
    if ext.is_empty() {
        ext = cadcraft_geom::Bounds2::new(cadcraft_geom::Vec2::ZERO, cadcraft_geom::Vec2::new(12.0, 9.0));
    }
    let t = view_twist;
    let seen = cadcraft_geom::Bounds2::from_points(ext.corners().map(|p| p.rotate(t)));
    let (lo, hi) = (seen.min.rotate(-t), seen.max.rotate(-t));
    ([lo.x, lo.y, hi.x, hi.y], t)
}

/// The window corners, twist (radians) and centring a Model dialog starts from: a saved Model
/// window (Apply to Model) comes back with its corners when its size passes the engine's 1e-9
/// test, in drawing coordinates with no view twist of its own; otherwise the drawing extents as
/// the view turned by `view_twist` shows them, the window square to that view. Centring is the
/// saved one (centred by default).
fn model_placement(d: &cadcraft_doc::Drawing, page: &cadcraft_doc::PageSetup, view_twist: f64) -> ([f64; 4], f64, bool) {
    if let Some(window) = saved_model_window(page) {
        // A saved window is in drawing coordinates, with no view twist of its own.
        return (window, 0.0, page.center);
    }
    let (window, twist) = view_extents_window(d, view_twist);
    (window, twist, page.center)
}

/// Point the Plot dialog at `target`: its page setup, and for Model its window, twist and
/// centring, so choosing Model after a layout cannot keep the layout's defaults (nor an old
/// window twist over the world extents) and overwrite the saved values on Apply to Model.
fn set_plot_target(d: &cadcraft_doc::Drawing, st: &mut PlotState, target: &str, view_twist: f64, export: bool) {
    st.page = start_page(d, target, export);
    st.target = target.to_string();
    if target == "Model" {
        let (window, twist, center) = model_placement(d, &st.page, view_twist);
        st.window = window;
        st.twist = twist;
        st.center = center;
    }
}

/// [`plot_page`] over the area a plot of the layout alone covers: the window or the extents its page
/// setup stores, else its sheet, which is also the window to start from. For Export to PDF as
/// `exportpdf` alone plots it, on the sheet as it is: the layout's device, which the dialog does not
/// show, has no say in the papers, and Fit to paper does not count for a whole sheet.
/// An export writes a PDF file whatever device Model's saved page names too: no printer of it
/// prints and no file type of its own (PNG, say) names the file.
fn start_page(d: &cadcraft_doc::Drawing, target: &str, export: bool) -> cadcraft_doc::PageSetup {
    let mut page = plot_page(d, target);
    if export {
        page.device.clear();
    }
    if let Some(l) = d.layouts.iter().find(|l| l.name == target) {
        let saved = cadcraft_render::paper::saved_plot(&l.page);
        if export {
            page.scale_to_fit = saved.fit;
            // Nor does the scale stored beside a fit that does not count.
            if !saved.fit {
                page.scale = saved.scale.unwrap_or(1.0);
            }
        }
        let stored = l.page.plot_area.to_ascii_lowercase();
        // The last three plot the sheet too, but without its plot offset.
        if saved.window.is_some() || saved.extents || matches!(stored.as_str(), "display" | "limits" | "view") {
            page.plot_area = stored;
        }
        if saved.window.is_none() {
            let unit_mm = cadcraft_render::paper::page_unit_mm(d, &page);
            page.plot_window = corners(&cadcraft_render::Sheet::from_page(&page, unit_mm).bounds());
        }
    }
    page
}

/// Whether "Window <" can pick for `target` while `space` is the edit space: Model's window in
/// model space (its tab, or a viewport of a layout), a layout's on its own sheet.
fn can_pick_window(space: &cadcraft_doc::Space, target: &str) -> bool {
    if target == "Model" { *space == cadcraft_doc::Space::Model } else { space.layout() == Some(target) }
}

/// Tick or untick `name` among the sheets to plot. `targets` lists every sheet in tab order, which
/// is the order of the result. At least one sheet always stays.
fn toggle_sheet(sheets: &mut Vec<String>, targets: &[String], name: &str, on: bool) {
    let next: Vec<String> = targets.iter().filter(|t| if t.as_str() == name { on } else { sheets.contains(t) }).cloned().collect();
    if !next.is_empty() {
        *sheets = next;
    }
}

/// Drop the ticked sheets that no longer exist (`targets` lists those that do). With none left,
/// the target (or `fallback`, if that one is gone too) is the one. The target is always one of the
/// ticked sheets: it is the sheet whose settings the dialog edits and previews, and the one OK
/// plots when it is the only one. Returns whether the target changed.
fn sync_sheets(sheets: &mut Vec<String>, target: &mut String, targets: &[String], fallback: &str) -> bool {
    sheets.retain(|n| targets.contains(n));
    if sheets.is_empty() {
        sheets.push(if targets.contains(target) { target.clone() } else { fallback.to_string() });
    }
    if sheets.contains(target) {
        return false;
    }
    match sheets.first() {
        Some(first) => {
            *target = first.clone();
            true
        }
        None => false,
    }
}

/// The `plot` parameters for several sheets in one PDF: no device or page overrides, so each
/// sheet plots with its own page setup.
fn sheets_params(sheets: &[String]) -> Value {
    json!({ "layouts": sheets, "device": "None" })
}

/// The `plot` parameters of the preview's image: with several sheets ticked those the shown sheet
/// plots with, else the dialog's settings.
fn preview_params(st: &PlotState, dpi: f64) -> Value {
    if st.sheets.len() < 2 {
        return plot_params(st, Some(dpi));
    }
    let mut p = sheets_params(std::slice::from_ref(&st.target));
    if let Some(o) = p.as_object_mut() {
        o.insert("output".into(), json!("png"));
        o.insert("resolution".into(), json!(dpi));
    }
    p
}

/// A sheet's name in the interface language, as the tab bar shows it: only "Model" is translated.
fn shown(name: &str) -> String {
    if name == "Model" { crate::tl!("Model").to_string() } else { name.to_string() }
}

/// One line about a sheet's page setup for the summary shown with several sheets ticked.
fn sheet_summary(d: &cadcraft_doc::Drawing, name: &str) -> String {
    let page = plot_page(d, name);
    let orientation = if page.landscape { crate::tl!("Landscape") } else { crate::tl!("Portrait") };
    let style = if style_label(&page) == "None" { crate::tl!("None") } else { style_label(&page) };
    format!("{}: {} · {orientation} · {style}", shown(name), page.paper)
}

/// Whether `page` goes to a device that writes SVG.
fn on_svg(page: &cadcraft_doc::PageSetup, devices: &[cadcraft_doc::PlotterConfig]) -> bool {
    devices.iter().any(|d| d.name.eq_ignore_ascii_case(page.device.trim()) && d.output.as_str() == "svg")
}

/// Whether the Plot dialog can centre the plot of a layout: a whole sheet sits by its page setup's
/// plot offset, and SVG draws the sheet for the extents too.
fn can_center(page: &cadcraft_doc::PageSetup, devices: &[cadcraft_doc::PlotterConfig]) -> bool {
    places_area(page) && !(page.plot_area == "extents" && on_svg(page, devices))
}

/// What a dialog says when a layout plotted with the settings of `page` goes to an SVG device that
/// leaves out their area, fit or scale: SVG draws the whole sheet in place, except over a plot window.
fn svg_note(page: &cadcraft_doc::PageSetup, devices: &[cadcraft_doc::PlotterConfig]) -> Option<&'static str> {
    let saved = cadcraft_render::paper::saved_plot(page);
    if !on_svg(page, devices) || saved.window.is_some() {
        None
    } else if saved.extents {
        Some(crate::tl!("SVG draws the whole sheet at 1:1: Extents, Fit to paper and the scale do not apply"))
    } else if page.scale_to_fit || saved.scale.is_some() {
        Some(crate::tl!("SVG draws the sheet at 1:1: Fit to paper and the scale do not apply"))
    } else {
        None
    }
}

/// The `plot` parameters for the dialog's settings (without the output path). `preview_dpi`
/// asks for a PNG at that resolution instead of the device's output, on the same sheet.
fn plot_params(st: &PlotState, preview_dpi: Option<f64>) -> Value {
    plot_params_for(st, preview_dpi, cadcraft_engine::cmd::plotters::find_device(&st.page.device).as_ref())
}

/// [`plot_params`] for the page's device as `known` found it (`None`: not available here), so a
/// caller that also decides by the device (printer or file) decides by the same lookup.
fn plot_params_for(st: &PlotState, preview_dpi: Option<f64>, known: Option<&cadcraft_doc::PlotterConfig>) -> Value {
    let page = &st.page;
    let mut p = json!({
        "layout": st.target,
        "landscape": page.landscape,
        "fit": page.scale_to_fit,
        "lineweights": page.lineweights,
        "plotTransparency": page.plot_transparency,
    });
    if let Some(o) = p.as_object_mut() {
        // Only a device known here is handed on: another program's (`DWG To PDF.pc3`, read from
        // its drawing) plots on the page's own sheet, as a page without a device does.
        let device = known.is_some();
        let output = known.map_or("pdf", |d| d.output.as_str());
        match preview_dpi {
            // The page's own sheet, so a device's paper and printable area show as they plot.
            Some(dpi) => {
                o.insert("device".into(), json!("None"));
                o.insert("output".into(), json!("png"));
                o.insert("resolution".into(), json!(dpi));
                // A layout's SVG has no fit, centring or offset, except over a saved window.
                if output == "svg" && st.target != "Model" {
                    o.insert("previewOf".into(), json!("svg"));
                }
                // A standard paper of the page's own size keeps its name, so the sheet draws in
                // the paper's units (inches on ANSI and ARCH sheets); a sheet of the user's own
                // size, or a printer paper named like a standard size but of another size (a
                // `B5` of 182 by 257 mm), goes by its size, as OK plots it.
                if let Some(ps) = standard_paper(page) {
                    o.insert("paper".into(), json!(ps.name));
                } else {
                    o.insert("width".into(), json!(page.width_mm));
                    o.insert("height".into(), json!(page.height_mm));
                }
                o.insert("margins".into(), json!(page.margins_mm));
            }
            // A standard sheet goes by its paper name with the page's own margins: plot_options
            // keeps those margins over the device paper's and keeps the paper's units, so OK
            // and Preview plot the same sheet and scale. A sheet of the user's own size goes by
            // its size and margins: no paper has its name.
            None => {
                // A Model page whose saved plotter is not installed here (a file's `.pc3` name)
                // plots to PDF, as Model did before it kept a page setup.
                let named = if device {
                    page.device.as_str()
                } else if st.target == "Model" {
                    // A Model page whose saved plotter is not installed here (a file's `.pc3` name)
                    // plots to PDF, as Model did before it kept a page setup; a system printer
                    // still being listed is kept so the plot waits for it.
                    plot_device(page)
                } else {
                    "None"
                };
                o.insert("device".into(), json!(named));
                if cadcraft_engine::cmd::plotters::custom_paper(known, page) {
                    o.insert("width".into(), json!(page.width_mm));
                    o.insert("height".into(), json!(page.height_mm));
                } else {
                    o.insert("paper".into(), json!(page.paper));
                    // A layout keeps margins of its own on that paper, as the preview shows them.
                    if st.target != "Model" {
                        o.insert("margins".into(), json!(page.margins_mm));
                    }
                }
                o.insert("margins".into(), json!(page.margins_mm));
            }
        }
        // Model always says its table, "None" too: the plot otherwise uses the one Model remembers.
        if style_label(page) != "None" || st.target == "Model" {
            o.insert("plotStyleTable".into(), json!(style_label(page)));
        }
        if st.target == "Model" {
            o.insert("plotArea".into(), json!(page.plot_area));
            if output != "svg" {
                o.insert("center".into(), json!(st.center));
                if !st.center {
                    o.insert("offset".into(), json!(st.offset_mm));
                }
            }
            if !page.scale_to_fit {
                // The dialog's scale is in the paper's units. A sheet sent by its paper name keeps
                // them (the plot keeps a standard paper's name, ANSI and ARCH in inches); one
                // sent by its size (the preview of a sheet with no standard name, a device's own
                // paper) goes by its size, in millimetres.
                let by_name = o.contains_key("paper");
                let unit_mm = if by_name { 1.0 } else { cadcraft_render::paper::model_unit_mm(page) };
                o.insert("scale".into(), json!(page.scale * unit_mm));
            }
            if page.plot_area == "window" {
                let [x1, y1, x2, y2] = st.window;
                o.insert("window".into(), json!([[x1, y1], [x2, y2]]));
                o.insert("twist".into(), json!(st.twist.to_degrees()));
            }
        } else {
            layout_area_params(page, o);
        }
    }
    p
}

/// A scale a plot takes: files can store one of 0, which counts as 1:1.
fn valid_scale(page: &cadcraft_doc::PageSetup) -> f64 {
    Some(page.scale).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0)
}

/// Whether a layout is plotted over a part of its sheet, which can be centred on the paper.
fn places_area(page: &cadcraft_doc::PageSetup) -> bool {
    matches!(page.plot_area.as_str(), "extents" | "window")
}

/// The `plot` and `pagesetup` parameters both have for the area, scale and centring of a layout. An
/// area that only a file can store (display, limits, view) is not sent: the page setup has it.
fn layout_area_params(page: &cadcraft_doc::PageSetup, o: &mut serde_json::Map<String, Value>) {
    if LAYOUT_AREAS.contains(&page.plot_area.as_str()) {
        o.insert("plotArea".into(), json!(page.plot_area));
    }
    if page.plot_area == "window" {
        let [x1, y1, x2, y2] = page.plot_window;
        o.insert("window".into(), json!([[x1, y1], [x2, y2]]));
    }
    // A whole sheet sits by its plot offset alone.
    if places_area(page) {
        o.insert("center".into(), json!(page.center));
    }
    if !page.scale_to_fit {
        o.insert("scale".into(), json!(valid_scale(page)));
    }
}

/// The parameters of Export to PDF for the dialog's settings (without the output path), or of its
/// preview at `preview_dpi`. With nothing changed they make the PDF that `exportpdf` alone makes.
fn export_params(d: &cadcraft_doc::Drawing, st: &PlotState, preview_dpi: Option<f64>) -> Value {
    let mut p = plot_params(st, None);
    if let Some(o) = p.as_object_mut() {
        let own = start_page(d, &st.target, true);
        // A table named to the plot is also kept in the drawing, so only one picked here is named.
        let table = style_label(&st.page);
        if table == style_label(&own) {
            o.remove("plotStyleTable");
        } else {
            o.insert("plotStyleTable".into(), json!(table));
        }
        if st.target != "Model" {
            // The sheet is still the layout's own, whose size can differ from that of the standard
            // paper of its name.
            let sheet = |p: &cadcraft_doc::PageSetup| (p.paper.clone(), p.width_mm, p.height_mm);
            if sheet(&st.page) == sheet(&own) {
                o.remove("paper");
            }
            // An area of the page setup keeps its fit too, unless one of the two is changed here.
            if st.page.scale_to_fit == own.scale_to_fit && st.page.plot_area == own.plot_area {
                o.remove("fit");
            }
        }
        if let Some(dpi) = preview_dpi {
            o.insert("output".into(), json!("png"));
            o.insert("resolution".into(), json!(dpi));
        }
    }
    p
}

/// The `pagesetup` parameters of the Plot dialog's Apply to Layout: Model remembers only its
/// plot style table; a layout keeps the sheet, the area and the scale as the dialog plots them.
fn apply_params(d: &cadcraft_doc::Drawing, st: &PlotState) -> Value {
    let page = &st.page;
    if st.target == "Model" {
        return json!({ "layout": "Model", "plotStyleTable": style_label(page) });
    }
    let mut params = json!({
        "layout": st.target,
        "landscape": page.landscape,
        "scaleToFit": page.scale_to_fit,
        "lineweights": page.lineweights,
        "plotTransparency": page.plot_transparency,
        "plotStyleTable": style_label(page),
    });
    if let Some(o) = params.as_object_mut() {
        if custom_sheet(page) {
            // Its device and size: no paper has its name. A device unknown here (another
            // program's `DWG To PDF.pc3`) is left out, so the layout keeps it: `pagesetup` refuses it.
            let label = device_label(page);
            let known = label == "None" || cadcraft_engine::cmd::plotters::find_device(&page.device).is_some();
            if known {
                o.insert("device".into(), json!(label));
            }
            // On that device the layout's own sheet sends no size, which would rename its paper
            // ("ISO full bleed A3 ...") to `User (...)`.
            let own = plot_page(d, &st.target);
            let sheet = |p: &cadcraft_doc::PageSetup| (p.paper.clone(), p.width_mm, p.height_mm);
            if known || sheet(page) != sheet(&own) {
                o.insert("width".into(), json!(page.width_mm));
                o.insert("height".into(), json!(page.height_mm));
            }
        } else {
            o.insert("paper".into(), json!(page.paper));
            // The device picked here has this paper. One left as it was is not named: the layout keeps
            // it, also when it is unknown here.
            if !device_label(page).eq_ignore_ascii_case(device_label(&plot_page(d, &st.target))) {
                o.insert("device".into(), json!(device_label(page)));
            }
            // The window and the scale are in the units the dialog plots with, the layout's, which
            // `pagesetup` would otherwise take from the new paper.
            if page.paper != plot_page(d, &st.target).paper {
                let mm = cadcraft_render::paper::page_unit_mm(d, page) == 1.0;
                o.insert("paperUnits".into(), json!(if mm { "mm" } else { "inches" }));
            }
        }
        // The ones the dialog plots with, not those of the paper.
        o.insert("margins".into(), json!(page.margins_mm));
        layout_area_params(page, o);
        // The area the page setup stores stays as it is. A stored window without a size is none: the
        // dialog plots the sheet instead, so that is what is kept.
        let stored = d.layout(&st.target).map(|l| (l.page.plot_area.to_ascii_lowercase(), l.page.plot_window));
        if stored.is_some_and(|(area, window)| page.plot_area == area && (area != "window" || page.plot_window == window)) {
            o.remove("plotArea");
            o.remove("window");
        }
    }
    params
}

/// The `modelpagesetup` parameters of the Plot dialog's Apply to Model: the page the dialog shows
/// for Model, with its placement, plot area and window.
fn model_apply_params(st: &PlotState) -> Value {
    let page = &st.page;
    let mut params = json!({
        "landscape": page.landscape,
        "scaleToFit": page.scale_to_fit,
        "lineweights": page.lineweights,
        "plotTransparency": page.plot_transparency,
        "plotStyleTable": style_label(page),
        "center": st.center,
        "plotArea": page.plot_area,
        "displayPlotStyles": page.show_plot_styles,
    });
    if let Some(o) = params.as_object_mut() {
        o.insert("device".into(), json!(plot_device(page)));
        if custom_sheet(page) {
            // Its device, size and margins: no paper has its name.
            o.insert("width".into(), json!(page.width_mm));
            o.insert("height".into(), json!(page.height_mm));
        } else {
            o.insert("paper".into(), json!(page.paper));
        }
        o.insert("margins".into(), json!(page.margins_mm));
        if !page.scale_to_fit {
            o.insert("scale".into(), json!(page.scale));
        }
        if page.plot_area == "window" {
            let [x1, y1, x2, y2] = st.window;
            o.insert("window".into(), json!([[x1, y1], [x2, y2]]));
            // The twist of the view the window was picked in: the engine saves the window in
            // drawing coordinates (its bounds turned back by this twist), not the view's box.
            o.insert("twist".into(), json!(st.twist.to_degrees()));
        }
    }
    params
}

/// Whether the dialog's page is a sheet of the user's own size: no paper of its device (no
/// standard size without one), so a plot or a page setup gets its size, not its name.
fn custom_sheet(page: &cadcraft_doc::PageSetup) -> bool {
    let device = (device_label(page) != "None").then(|| cadcraft_engine::cmd::plotters::find_device(&page.device)).flatten();
    cadcraft_engine::cmd::plotters::custom_paper(device.as_ref(), page)
}

/// The drawing shown, which the dialogs' size fields keep their text apart by.
fn drawing_uid(app: &CadApp) -> Option<u64> {
    app.session.state().ok().map(|s| s.uid)
}

/// The id the Plot dialog's size fields hang off: a new dialog, another target or another drawing
/// starts without the text a size field held in the last one.
fn plot_salt(st: &PlotState) -> egui::Id {
    egui::Id::unique(("plot", st.uid, st.target.as_str(), st.generation))
}

/// The rows of the Plot dialog with the two corners of the plot window.
fn window_corners(ui: &mut egui::Ui, window: &mut [f64; 4]) {
    for (i, label) in [(0, crate::tl!("First corner")), (2, crate::tl!("Opposite corner"))] {
        Text::new(label.to_string()).show(ui);
        Row::new().show(ui, |ui, _| {
            for (j, axis) in ["X", "Y"].iter().enumerate() {
                Text::new((*axis).to_string()).show(ui);
                let k = i + j;
                let Some(slot) = window.get_mut(k) else { continue };
                let id = ui.make_persistent_id(("plot_window", k));
                // Its corner too: two fields have the same axis.
                let typed = named_expr_field(ui, id, &fmt_num(*slot), &format!("{label}: {axis}"), 150.0);
                if let Some(v) = typed.and_then(|t| t.parse::<f64>().ok()).filter(|v| v.is_finite()) {
                    *slot = v;
                }
            }
        });
        ui.end_row();
    }
}

/// The Plot dialog: what to plot, on which paper and at what scale; OK asks where to save the PDF
/// (where the host has a file dialog) and runs `plot` with those settings. For Export to PDF
/// (`export`) it offers no printer and runs `exportpdf`: no layout's page setup changes, and a plot
/// style table picked there is kept in the drawing as `plot` keeps it.
fn plot(app: &mut CadApp, ctx: &egui::Context, open: &mut bool, export: bool) -> Action {
    let t = Tokens::get();
    let uid = drawing_uid(app);
    let title = if export { crate::tl!("Export to PDF...").trim_end_matches(['.', '…']) } else { crate::tl!("Plot") };
    let Ok(d) = app.session.doc() else {
        no_drawing(ctx, title, open);
        return None;
    };
    let mut targets = vec!["Model".to_string()];
    let mut layouts: Vec<(u32, String)> = d.layouts.iter().map(|l| (l.tab_order, l.name.clone())).collect();
    layouts.sort_by_key(|l| l.0);
    targets.extend(layouts.into_iter().map(|l| l.1));
    let generation = app.plot_generation;
    // A state whose target layout was deleted is kept: `sync_sheets` drops only that sheet.
    let kept = temp::<PlotState>(ctx, "plot_state").filter(|s| s.generation == generation && s.uid == uid && s.export == export);
    // Print... from a preview belongs to the dialog it was opened from: a dialog opened afresh
    // drops one left over.
    if kept.is_none() {
        set_temp(ctx, PLOT_NOW, false);
    }
    let view_twist = cadcraft_engine::cmd::plotters::view_twist(&app.session);
    let mut st = kept.unwrap_or_else(|| {
        let target = app.session.layout_space().tab_name().to_string();
        let page = start_page(d, &target, export);
        // A saved Model window (Apply to Model) comes back with its corners and centring; without
        // one the extents as the view shows them (#3401), whatever the target starts on.
        let (window, twist, center) = if target == "Model" {
            model_placement(d, &page, view_twist)
        } else {
            let (window, twist) = view_extents_window(d, view_twist);
            (window, twist, true)
        };
        PlotState { generation, export, uid, page, sheets: vec![target.clone()], target, window, twist, center, offset_mm: [0.0, 0.0], copies: 1 }
    });
    let before = st.clone();
    // Layouts deleted since the dialog was last open drop out of the ticked sheets.
    let current = app.session.layout_space().tab_name().to_string();
    if sync_sheets(&mut st.sheets, &mut st.target, &targets, &current) {
        let target = st.target.clone();
        set_plot_target(d, &mut st, &target, view_twist, export);
    }
    let model = st.target == "Model";
    let choices = PageChoices::new(ctx, d);
    let salt = plot_salt(&st);
    let unit_mm = if model { 1.0 } else { cadcraft_render::paper::page_unit_mm(d, &st.page) };
    let offset_supported =
        choices.devices.iter().find(|dev| dev.name.eq_ignore_ascii_case(&st.page.device)).is_none_or(|dev| dev.output.as_str() != "svg");
    let left_out = (!export && !model).then(|| svg_note(&st.page, &choices.devices)).flatten();
    // Corners are picked in the space they are for, not in another tab or through a viewport.
    let on_sheet = can_pick_window(&app.session.space(), &st.target);
    // A system printer prints the plot; other devices write a file.
    let printer = choices.devices.iter().any(|dv| dv.system && dv.name.eq_ignore_ascii_case(&st.page.device));
    // While the system printers are still being listed, a device the page names may turn out a
    // printer (one not listed yet, or a user plotter a printer of the same name wins over): it
    // is neither printed nor saved to a file until that is known. A built-in device or a printer
    // already listed is known.
    let device = st.page.device.trim().to_string();
    let unresolved = !device.is_empty()
        && !device.eq_ignore_ascii_case("None")
        && !printer
        && !cadcraft_engine::cmd::plotters::is_builtin(&device)
        && cadcraft_engine::cmd::plotters::system_printers_pending();
    // Print... in a preview opened from here plots with these settings (once the device is known).
    let mut ok = temp::<bool>(ctx, PLOT_NOW) == Some(true);
    set_temp(ctx, PLOT_NOW, ok && unresolved);
    ok &= !unresolved;
    let (mut clicked, mut cancel, mut apply, mut pick, mut preview) = (false, false, false, false, false);
    let mut open_multiplot = false;
    let mut menu = None;
    // The body can scroll when the sheet list is open. Keep the actions in
    // the dialog footer, using the current selection and paper size.
    let single = std::cell::Cell::new(st.sheets.len() == 1);
    let dialog = Dialog::new(title).opened(Bind::bound(open)).footer(|ui, _| {
        let sized = !size_invalid(ctx, salt, unit_mm);
        Row::new().fill_width().show(ui, |ui, _| {
            let (label, hover) = if model {
                (crate::tl!("Apply to Model"), crate::tl!("Save these settings for Model space"))
            } else {
                (crate::tl!("Apply to Layout"), crate::tl!("Save these settings in the layout's page setup"))
            };
            // Several sheets have no single setup to save. Export to PDF may offer
            // different paper sizes than the layout's printer.
            if single.get() && !export {
                apply |= Button::new(label).enabled(sized).tooltip(hover).show(ui).clicked();
            }
            // Export to PDF saves this dialog's sheet: the batch dialog belongs to Plot only.
            open_multiplot |= !export
                && Button::new(crate::tl!("Multi-Plot"))
                    .enabled(sized)
                    .tooltip(crate::tl!("Open the batch plot dialog for multiple sheets"))
                    .show(ui)
                    .clicked();
            preview |=
                Button::new(crate::tl!("Preview")).enabled(sized).tooltip(crate::tl!("The sheet as these settings plot it")).show(ui).clicked();
        });
        let why = if unresolved { crate::tl!("Looking for the system printers") } else { crate::tl!("Type a paper size first") };
        clicked |= Button::new(crate::tl!("OK")).enabled(!unresolved && sized).tooltip(TooltipSpec::new("").disabled_text(why)).show(ui).clicked();
        cancel |= Button::new(crate::tl!("Cancel")).show(ui).clicked();
    });
    crate::dialogs::placed_tool(ctx, egui::Id::unique("Plot"), dialog, |ui| {
        Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("plot_target").show(ui, |ui, _| {
            Text::new(crate::tl!("Layout")).show(ui);
            let layouts = targets.iter().map(|n| Entry::new(n.clone(), shown(n))).collect::<Vec<_>>();
            let layout = crate::framework::select(crate::tl!("Layout"), Bind::given(st.target.clone()), &layouts).show(ui);
            if let Some(target) = layout.events.committed()
                && (*target != st.target || st.sheets.len() > 1)
            {
                set_plot_target(d, &mut st, target, view_twist, export);
                st.sheets = vec![st.target.clone()];
            }
        });
        // The sheet whose tick was just clicked, or reached with Tab: its summary line is shown.
        let mut at = None;
        // Several sheets in one PDF: tick them here. Each plots with its own page setup.
        let sheets_id = ui.scope_id().with("plot_several");
        let (mut expanded, previous_count) = ui.data(|d| d.get_temp(sheets_id)).unwrap_or((st.sheets.len() > 1, 1_usize));
        craft::ui::sections::Section::new(crate::tl!("Plot several sheets")).quiet_header().id(sheets_id).open(Bind::bound(&mut expanded)).show(
            ui,
            |ui, _| {
                Row::new().show(ui, |ui, _| {
                    if Button::new(crate::tl!("All layouts")).tooltip(crate::tl!("Every layout, in tab order (not the Model tab)")).show(ui).clicked()
                    {
                        st.sheets = targets.iter().filter(|n| *n != "Model").cloned().collect();
                        if let Some(first) = st.sheets.first().cloned() {
                            st.page = start_page(d, &first, export);
                            st.target = first;
                        }
                    }
                    if Button::new(crate::tl!("Only this one")).show(ui).response.clicked() {
                        st.sheets = vec![st.target.clone()];
                    }
                });
                egui::ScrollArea::vertical().id_salt("plot_sheets").max_height(120.0).auto_shrink([true, true]).show(ui, |ui| {
                    for n in &targets {
                        let mut on = st.sheets.contains(n);
                        let tick = Checkbox::new(Bind::bound(&mut on)).label(shown(n)).show(ui).response;
                        if tick.changed() || tick.gained_focus() {
                            at = Some(n);
                        }
                        if tick.gained_focus() {
                            tick.scroll_to_me(None);
                        }
                        if tick.changed() {
                            toggle_sheet(&mut st.sheets, &targets, n, on);
                            // The target stays one of the ticked sheets: the dialog edits and previews it.
                            if sync_sheets(&mut st.sheets, &mut st.target, &targets, &current) {
                                let target = st.target.clone();
                                set_plot_target(d, &mut st, &target, view_twist, export);
                            }
                        }
                    }
                });
            },
        );
        let count = st.sheets.len();
        ui.data_mut(|d| d.insert_temp(sheets_id, (expanded, count)));
        // The host measures the form from its last real pass. A new or changed
        // sheet summary needs another pass before the dialog clips its buttons.
        if count != previous_count {
            ctx.request_discard("Plot sheet selection changed");
        }
        let several = count > 1;
        crate::dialogs::rule(ui);
        if several {
            Text::new(crate::tf!(
                "{n} sheets in one PDF, each with its own page setup (change them in the Page Setup Manager):",
                n = st.sheets.len()
            ))
            .shade(Shade::Muted)
            .show(ui);
            egui::ScrollArea::vertical().id_salt("plot_summary").max_height(120.0).show(ui, |ui| {
                for n in &st.sheets {
                    let line = Text::new(sheet_summary(d, n)).show(ui);
                    if at == Some(n) {
                        line.scroll_to_me(None);
                    }
                }
            });
        }
        if !several {
            ui.horizontal_top(|ui| {
                egui::Grid::new("plot_grid").num_columns(2).min_col_width(88.0).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                    let rows = if model {
                        // Model has no page setup: its paper says whether the scale is in inches.
                        let scale = cadcraft_render::paper::model_unit_mm(&st.page);
                        PageRows { device: !export, areas: MODEL_AREAS, scale, center: false, paper_mm: None, unit_mm: 1.0, svg_note: None }
                    } else {
                        let center = can_center(&st.page, &choices.devices);
                        PageRows { device: !export, areas: LAYOUT_AREAS, scale: unit_mm, center, paper_mm: None, unit_mm, svg_note: left_out }
                    };
                    let placement = model.then_some((&mut st.center, &mut st.offset_mm, offset_supported));
                    if let Some((k, v)) = page_rows(ui, salt, &st.page, &rows, &choices, placement, false) {
                        if k == NEW_TABLE || k == EDIT_TABLE {
                            menu = Some((k, v));
                        } else {
                            apply_page_change(&mut st.page, k, &v);
                        }
                    }
                    if printer {
                        let label = Text::new(crate::tl!("Number of copies")).show(ui);
                        let copies = NumberField::named(crate::tl!("Number of copies"), Bind::given(f64::from(st.copies)))
                            .range(1.0..=999.0)
                            .whole_only(true)
                            .max_decimals(0)
                            .sizing(Sizing::Content)
                            .show(ui)
                            .edit;
                        copies.response.labelled_by(label.id);
                        if let Some(value) = copies.events.landed() {
                            st.copies = *value as u32;
                        }
                        ui.end_row();
                    }
                    if st.page.plot_area == "window" {
                        let window = if model { &mut st.window } else { &mut st.page.plot_window };
                        window_corners(ui, window);
                        Text::new("").show(ui);
                        let elsewhere = if model {
                            crate::tl!("Show the Model tab, or work inside a viewport, to pick the window there")
                        } else {
                            crate::tl!("Show this layout's sheet, outside its viewports, to pick the window there")
                        };
                        pick = Button::new(crate::tl!("Window <"))
                            .enabled(on_sheet)
                            .tooltip(TooltipSpec::new(crate::tl!("Pick the window's corners in the drawing")).disabled_text(elsewhere))
                            .show(ui)
                            .clicked();
                        ui.end_row();
                    }
                });
                sheet_sketch(ui, &st.page, &t);
            });
        }
        single.set(!several);
        if unresolved {
            let shown = Text::new(crate::tf!("Looking for the printer {device}...", device = device)).show(ui);
            // Focus stays where it was, so the wait is announced.
            ui.ctx().accesskit_node_builder(shown.id, |node| node.set_live(egui::accesskit::Live::Polite));
        }
    });
    // Size edits can be committed or discarded in the same pass as a click.
    // A bad size also drops a pending Print from the preview.
    let sized = !size_invalid(ctx, salt, unit_mm);
    if !sized {
        set_temp(ctx, PLOT_NOW, false);
    }
    // Print from the preview uses just the sheet it showed. A fresh click on
    // OK takes precedence and plots every ticked sheet.
    let from_preview = ok && !clicked;
    ok = sized && (ok || clicked);
    preview &= sized;
    let action = (apply && single.get() && sized)
        .then(|| if model { ("modelpagesetup", model_apply_params(&st)) } else { ("pagesetup", apply_params(d, &st)) });
    set_temp(ctx, "plot_state", st.clone());
    if open_multiplot {
        multiplot::open(app);
        *open = false;
        return action;
    }
    if st != before {
        // What the preview showed is gone: a waiting Print... plots nothing, but an OK click stays.
        set_temp(ctx, PLOT_NOW, false);
        ok &= !from_preview;
    }
    // The manager takes the dialog's place and brings it back, with these settings, when it closes.
    if let Some(change) = menu
        && plot_style_menu(app, ctx, &change, crate::plotstyles::Assign::PlotDialog, plot_dialog(export))
    {
        return action;
    }
    if cancel {
        *open = false;
    }
    if !*open {
        // Closed or cancelled: a Print... waiting for the printers is dropped with it, also one
        // whose printer turned up in this very frame.
        set_temp(ctx, PLOT_NOW, false);
        ok = false;
    }
    if pick {
        // The dialog comes back with these settings and the picked window (`plot_window_resume`).
        *open = false;
        pick_plot_window(app, ctx);
        return action;
    }
    if preview {
        if st.sheets.len() > 1
            && let Ok(d) = app.session.doc()
        {
            // Its own page setup sizes and labels the image, as it plots with several ticked.
            st.page = plot_page(d, &st.target);
        }
        // A sheet about 1600 pixels on its long side.
        let long_in = st.page.width_mm.max(st.page.height_mm).max(1.0) / 25.4;
        let mut info = format!("{} · {}", st.target, st.page.paper);
        if st.page.landscape {
            info.push_str(" · landscape");
        }
        if st.sheets.len() > 1 {
            info = if export {
                crate::tf!("{sheet} (exports only this sheet)", sheet = info)
            } else {
                crate::tf!("{sheet} (prints only this sheet)", sheet = info)
            };
        }
        let dpi = (1600.0 / long_in).clamp(50.0, 300.0);
        let params = match app.session.doc() {
            Ok(d) if export && st.sheets.len() < 2 => export_params(d, &st, Some(dpi)),
            _ => preview_params(&st, dpi),
        };
        // The preview shows it, but not why the area, the fit or the scale does nothing.
        if let Some(note) = left_out.filter(|_| params.get("previewOf").is_some() && app.session.doc().is_ok()) {
            info = format!("{info} · {note}");
        }
        crate::exchange::preview_plot(app, ctx, params, info, plot_dialog(export));
        return action;
    }
    if ok {
        plot_now(app, &st, export, from_preview);
    }
    action
}

/// Plot what the dialog holds: OK clicked there, or Print... in a preview it opened (`from_preview`
/// plots only the sheet that preview showed, also with several ticked). With several ticked,
/// each sheet plots with its own page setup.
fn plot_now(app: &mut CadApp, st: &PlotState, export: bool, from_preview: bool) {
    let several = st.sheets.len() > 1;
    let sheets = if from_preview { std::slice::from_ref(&st.target) } else { st.sheets.as_slice() };
    let cmd = plot_dialog(export);
    let what = if sheets.len() > 1 { crate::tf!("{n} sheets", n = sheets.len()) } else { st.target.clone() };
    // The device as it is now, not as the dialog's device list (kept a while) last saw it: a
    // printer listed since prints rather than asking for a file, and one gone since (a user
    // plotter of that name, say) asks for one. The file type follows that device too.
    // Several sheets always make a PDF file; Export to PDF names no device (Model's saved
    // device, a PNG or a printer, has no say in an export), so it does too.
    // The parameters follow that one lookup: a second could see a printer the first did not.
    let found = cadcraft_engine::cmd::plotters::find_device(&st.page.device);
    let mut params = match app.session.doc() {
        _ if several => sheets_params(sheets),
        Ok(d) if export => export_params(d, st, None),
        _ => plot_params_for(st, None, found.as_ref()),
    };
    let printer = !several && found.as_ref().is_some_and(|d| d.system);
    let ext = if several || export { "pdf" } else { found.as_ref().map_or("pdf", |d| d.output.as_str()) };
    // Also with one sheet left (a plot from the preview): a file name of an image format is
    // refused, as it is for the several sheets, rather than plotted as that image.
    if several && let Some(o) = params.as_object_mut() {
        o.insert("output".into(), json!("pdf"));
    }
    if printer {
        if let Some(o) = params.as_object_mut() {
            o.insert("copies".into(), json!(st.copies.max(1)));
        }
        run_plot(app, cmd, params, &what);
    } else if app.services.pick_save.is_some() {
        let title = app.session.state().map(|s| s.title.clone()).unwrap_or_default();
        let stem = std::path::Path::new(&title).file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.is_empty());
        let stem = stem.unwrap_or_else(|| "Drawing".into());
        let suggested =
            if export { format!("{stem}.{ext}") } else { format!("{stem}-{}.{ext}", if sheets.len() > 1 { "sheets" } else { st.target.as_str() }) };
        // Cancelling the file dialog keeps the Plot dialog open with its settings.
        let _ = app.pick_then(Pick::Save(suggested), move |app, path| {
            let mut params = params;
            if let Some(o) = params.as_object_mut() {
                o.insert("path".into(), json!(path));
            }
            run_plot(app, cmd, params, &what);
            Ok(Value::Null)
        });
    } else {
        run_plot(app, cmd, params, &what);
    }
}

/// Run `cmd` (`plot` or `exportpdf`, also the name of its dialog) with the Plot dialog's settings:
/// it closes, and opens again when the plot fails.
fn run_plot(app: &mut CadApp, cmd: &str, params: Value, target: &str) {
    if app.ui.dialog.as_deref() == Some(cmd) {
        app.ui.dialog = None;
    }
    match app.run(cmd, params) {
        Ok(r) => {
            // What the plot did, as the engine says alone: the device decides, there, between
            // printing and a file, so a job is reported only when the engine sent one.
            let printed = r.get("printer").and_then(Value::as_str);
            let msg = match (printed, r.get("path").and_then(Value::as_str)) {
                (Some(device), _) => {
                    crate::tf!("Sent {target} to {device} (job {job})", target = target, device = device, job = r["job"].as_str().unwrap_or("?"))
                }
                (None, Some(path)) => format!("Plotted {target} to {path}"),
                (None, None) => format!("Plotted {target} ({} bytes of PDF; there is no file dialog here)", r["bytes"]),
            };
            app.session.echo(msg);
        }
        // `run` already echoed the error; keep the dialog open to fix the settings.
        Err(_) => app.ui.dialog = Some(cmd.into()),
    }
}

/// The sheet in the chosen orientation with its printable area, and its size.
fn sheet_sketch(ui: &mut egui::Ui, page: &cadcraft_doc::PageSetup, t: &Tokens) {
    let (w, h) = if page.landscape { (page.height_mm, page.width_mm) } else { (page.width_mm, page.height_mm) };
    ui.vertical(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(120.0, 120.0), Sense::hover());
        let k = (110.0 / w.max(h).max(1.0)) as f32;
        let sheet = egui::Rect::from_center_size(rect.center(), vec2(w as f32 * k, h as f32 * k));
        ui.painter().rect_filled(sheet, 0.0, t.field);
        ui.painter().rect_stroke(sheet, 0.0, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
        let [l, b, r, top] = page.margins_mm.map(|m| m as f32 * k);
        let printable = egui::Rect::from_min_max(sheet.min + vec2(l, top), sheet.max - vec2(r, b));
        if printable.is_positive() {
            ui.painter().rect_stroke(printable, 0.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        }
        Text::new(format!("{w:.1} × {h:.1} mm")).shade(Shade::Muted).show(ui);
    });
}

// ---------- Constraint Settings ----------

/// Constraint Settings dialog editing the drawing's parametric settings; returns the `constraintsettings` action.
fn constraint_settings(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Action {
    let Ok(d) = app.session.doc() else {
        no_drawing(ctx, "Constraint Settings", open);
        return None;
    };
    let s = d.parametric.settings.clone();
    let types = cadcraft_doc::ParametricSettings::default().auto_types;
    let mut action = None;
    let set = |k: &str, v: Value| Some(("constraintsettings", json!({ k: v })));
    crate::dialogs::tool(ctx, egui::Id::unique("Constraint Settings"), Dialog::new("Constraint Settings").opened(Bind::bound(open)), |ui| {
        Text::new("Geometric").role(TypeRole::Heading).show(ui);
        let mut infer = s.infer;
        if Checkbox::new(Bind::bound(&mut infer)).label("Infer geometric constraints").show(ui).response.changed() {
            action = set("infer", json!(infer));
        }
        let mut bars = s.bars_visible;
        if Checkbox::new(Bind::bound(&mut bars)).label("Show constraint bars").show(ui).response.changed() {
            action = set("barsVisible", json!(bars));
        }
        Row::new().show(ui, |ui, _| {
            let label = Text::new("Constraint bar transparency (%)").show(ui);
            if let Some(v) = num_field(ui, "csettings_transp", f64::from(s.bar_transparency), Some(label.id)) {
                action = set("barTransparency", json!(v));
            }
        });
        crate::dialogs::rule(ui);
        Text::new("Dimensional").role(TypeRole::Heading).show(ui);
        let mut dims = s.dims_visible;
        if Checkbox::new(Bind::bound(&mut dims)).label("Show dynamic constraints").show(ui).response.changed() {
            action = set("dimsVisible", json!(dims));
        }
        crate::dialogs::rule(ui);
        Text::new("AutoConstrain").role(TypeRole::Heading).show(ui);
        Text::new("Constraint types AUTOCONSTRAIN applies").shade(Shade::Muted).show(ui);
        Grid::new(&[ColumnWidth::Content; 3]).fit(GridFit::Fixed).id_salt("csettings_types").show(ui, |ui, _| {
            for ty in &types {
                let mut on = s.auto_types.iter().any(|a| a.eq_ignore_ascii_case(ty));
                if Checkbox::new(Bind::bound(&mut on)).label(ty.as_str().to_string()).show(ui).response.changed() {
                    let list: Vec<&String> =
                        types.iter().filter(|x| if *x == ty { on } else { s.auto_types.iter().any(|a| a.eq_ignore_ascii_case(x)) }).collect();
                    action = set("autoTypes", json!(list));
                }
            }
        });
        Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("csettings_tol").show(ui, |ui, _| {
            let label = Text::new("Distance tolerance").show(ui);
            if let Some(v) = num_field(ui, "csettings_dist", s.distance_tolerance, Some(label.id)) {
                action = set("distanceTolerance", json!(v));
            }

            let label = Text::new("Angle tolerance (degrees)").show(ui);
            if let Some(v) = num_field(ui, "csettings_angle", s.angle_tolerance, Some(label.id)) {
                action = set("angleTolerance", json!(v));
            }
        });
    });
    action
}

#[cfg(test)]
mod plot_dialog_tests {
    use super::*;
    use cadcraft_engine::Session;

    fn state(target: &str) -> PlotState {
        let d = cadcraft_doc::Drawing::new_metric();
        PlotState {
            generation: 0,
            export: false,
            uid: None,
            page: plot_page(&d, target),
            sheets: vec![target.into()],
            target: target.into(),
            window: [0.0, 0.0, 10.0, 10.0],
            twist: 0.0,
            center: true,
            offset_mm: [0.0, 0.0],
            copies: 1,
        }
    }

    /// While system printers are being listed the device list is still kept, only for a
    /// shorter while: the dialogs ask every frame, and reading it reads the user's device files.
    #[test]
    fn the_device_list_is_kept_while_printers_are_listed() {
        let ctx = egui::Context::default();
        let reads = std::cell::Cell::new(0);
        let ask = |now: f64, pending: bool| {
            cached_devices(
                &ctx,
                now,
                || pending,
                || {
                    reads.set(reads.get() + 1);
                    Vec::new()
                },
            )
        };
        ask(0.0, true);
        ask(16.0, true);
        ask(DEVICES_PENDING_MS - 1.0, true);
        assert_eq!(reads.get(), 1, "one read for the frames of a listing under way");
        ask(DEVICES_PENDING_MS, true);
        assert_eq!(reads.get(), 2, "read again shortly, for the printers once listed");
        ask(DEVICES_PENDING_MS * 2.0, false);
        ask(DEVICES_PENDING_MS * 2.0 + DEVICES_MS - 1.0, false);
        assert_eq!(reads.get(), 3, "once listed, kept the full while");
        ask(DEVICES_PENDING_MS * 2.0 + DEVICES_MS, false);
        assert_eq!(reads.get(), 4);
    }

    #[test]
    fn a_device_brings_its_papers_and_the_plot_names_them() {
        let mut st = state("Model");
        apply_page_change(&mut st.page, "device", &json!("CADCraft PNG"));
        assert_eq!(st.page.device, "CADCraft PNG");
        let dev = cadcraft_engine::cmd::plotters::find_device("CADCraft PNG").unwrap();
        assert!(dev.papers.iter().any(|p| p.name == st.page.paper), "a paper of the device: {}", st.page.paper);
        assert!(st.page.margins_mm.iter().any(|m| *m > 0.0), "the paper's printable area");
        apply_page_change(&mut st.page, "plotStyleTable", &json!("monochrome.ctb"));
        let p = plot_params(&st, None);
        assert_eq!(p["device"].as_str(), Some("CADCraft PNG"));
        assert_eq!(p["paper"], json!(st.page.paper), "a standard sheet keeps its paper name and units: {p}");
        assert!(p.get("width").is_none() && p.get("height").is_none(), "the paper names its size: {p}");
        assert_eq!(p["margins"], json!(st.page.margins_mm));
        assert_eq!(p["plotStyleTable"], json!("monochrome.ctb"));
        // The preview plots the same sheet to PNG, whatever the device.
        let q = plot_params(&st, Some(150.0));
        assert_eq!((q["output"].as_str(), q["device"].as_str()), (Some("png"), Some("None")));
        assert_eq!(q["paper"], json!(st.page.paper));
        assert!(q.get("width").is_none());
        assert_eq!(q["margins"], json!(st.page.margins_mm));
        // Back to no device: the same paper name and margins, no size.
        apply_page_change(&mut st.page, "device", &json!("None"));
        apply_page_change(&mut st.page, "paper", &json!("A3"));
        let p = plot_params(&st, None);
        assert_eq!(p["device"].as_str(), Some("None"));
        assert_eq!(p["paper"], json!(cadcraft_render::paper_size("A3").unwrap().name));
        assert!(p.get("width").is_none() && p.get("height").is_none(), "{p}");
        assert_eq!(p["margins"], json!(st.page.margins_mm));
        apply_page_change(&mut st.page, "plotStyleTable", &json!("None"));
        // Model says "None", or the plot would use the table Model remembers; a layout's plot
        // without a table leaves it to the layout's page setup.
        assert_eq!(plot_params(&st, None)["plotStyleTable"], json!("None"));
        st.target = "Layout1".into();
        assert!(plot_params(&st, None).get("plotStyleTable").is_none());
        // Another program's device and paper names (read from its drawing) are not sent: the
        // page's own sheet is plotted.
        st.page.device = "DWG To PDF.pc3".into();
        st.page.paper = "ISO full bleed A3 (420.00 x 297.00 MM)".into();
        let p = plot_params(&st, None);
        assert_eq!((p["device"].as_str(), p.get("paper")), (Some("None"), None));
        assert_eq!(p["width"].as_f64(), Some(st.page.width_mm));
        // Even when that device's paper name is one known here, the page's saved sheet is
        // plotted (as the preview shows it), not the standard size of that name.
        st.page.paper = "A3".into();
        (st.page.width_mm, st.page.height_mm) = (400.0, 280.0);
        let p = plot_params(&st, None);
        assert_eq!((p["device"].as_str(), p.get("paper")), (Some("None"), None));
        assert_eq!((p["width"].as_f64(), p["height"].as_f64()), (Some(400.0), Some(280.0)));
        // The parameters follow the lookup they are given, not one of their own: OK decides
        // printer or file by that same lookup, so the two cannot disagree.
        let png = cadcraft_engine::cmd::plotters::find_device("CADCraft PNG").unwrap();
        assert_eq!(plot_params_for(&st, None, Some(&png))["device"].as_str(), Some("DWG To PDF.pc3"));
        st.page.device = "CADCraft PNG".into();
        assert_eq!(plot_params_for(&st, None, None)["device"].as_str(), Some("None"));
    }

    #[test]
    fn plot_transparency_checkbox_reaches_the_plot() {
        let mut st = state("Model");
        assert!(!st.page.plot_transparency, "off by default");
        assert_eq!(plot_params(&st, None)["plotTransparency"], json!(false));
        apply_page_change(&mut st.page, "plotTransparency", &json!(true));
        assert!(st.page.plot_transparency);
        assert_eq!(plot_params(&st, None)["plotTransparency"], json!(true));
        // The preview plots it the same way.
        assert_eq!(plot_params(&st, Some(150.0))["plotTransparency"], json!(true));
        // Into a layout's page setup and back out to its Plot dialog.
        let mut s = Session::new();
        s.execute("pagesetup", &json!({ "layout": "Layout1", "plotTransparency": true })).unwrap();
        let page = plot_page(s.doc().unwrap(), "Layout1");
        assert!(page.plot_transparency);
        apply_page_change(&mut st.page, "plotTransparency", &json!(false));
        assert_eq!(plot_params(&st, None)["plotTransparency"], json!(false));
    }

    #[test]
    fn plot_center_and_offsets_are_model_only_and_omitted_for_svg() {
        let mut st = state("Model");
        assert_eq!(plot_params(&st, None)["center"], json!(true));
        st.center = false;
        st.offset_mm = [12.5, -7.0];
        let params = plot_params(&st, None);
        assert_eq!(params["center"], json!(false));
        assert_eq!(params["offset"], json!([12.5, -7.0]));
        let preview = plot_params(&st, Some(150.0));
        assert_eq!(preview["output"], json!("png"));
        assert_eq!(preview["offset"], json!([12.5, -7.0]));

        let svg = cadcraft_engine::cmd::plotters::devices().into_iter().find(|dev| dev.output.as_str() == "svg").expect("built-in SVG device");
        apply_page_change(&mut st.page, "device", &json!(svg.name));
        let params = plot_params(&st, None);
        assert!(params.get("center").is_none() && params.get("offset").is_none(), "SVG does not receive unsupported placement options: {params}");
        let preview = plot_params(&st, Some(150.0));
        assert!(
            preview.get("center").is_none() && preview.get("offset").is_none(),
            "disabled SVG placement controls cannot affect preview output either"
        );
        assert!(preview.get("previewOf").is_none(), "only a layout's sheet has a place in the SVG");
        // A layout's preview is asked for as its SVG has the sheet (#5063), on an SVG device only.
        st.target = "Layout1".into();
        assert_eq!(plot_params(&st, Some(150.0))["previewOf"], json!("svg"));
        assert!(plot_params(&st, None).get("previewOf").is_none());
        apply_page_change(&mut st.page, "device", &json!("None"));
        assert!(plot_params(&st, Some(150.0)).get("previewOf").is_none());

        st.target = "Layout1".into();
        st.page = plot_page(&cadcraft_doc::Drawing::new_metric(), "Layout1");
        let params = plot_params(&st, None);
        assert!(params.get("center").is_none() && params.get("offset").is_none(), "layout plots retain their page setup mapping");
    }

    /// Apply to Model sends the whole model-space page setup, and the next Plot dialog starts
    /// from what it saved.
    #[test]
    fn apply_to_model_saves_the_whole_model_page_setup() {
        let mut st = state("Model");
        apply_page_change(&mut st.page, "paper", &json!("A3"));
        apply_page_change(&mut st.page, "landscape", &json!(true));
        apply_page_change(&mut st.page, "scaleToFit", &json!(false));
        apply_page_change(&mut st.page, "scale", &json!(0.5));
        apply_page_change(&mut st.page, "plotArea", &json!("window"));
        st.window = [1.0, 2.0, 300.0, 200.0];
        let p = model_apply_params(&st);
        assert_eq!(p["paper"], json!(cadcraft_render::paper_size("A3").unwrap().name));
        assert_eq!((p["landscape"].as_bool(), p["scaleToFit"].as_bool(), p["scale"].as_f64()), (Some(true), Some(false), Some(0.5)));
        assert_eq!(p["plotArea"], json!("window"));
        assert_eq!(p["window"], json!([[1.0, 2.0], [300.0, 200.0]]));
        assert_eq!(p["center"], json!(true));
        let mut s = Session::new();
        s.execute("modelpagesetup", &p).unwrap();
        let page = plot_page(s.doc().unwrap(), "Model");
        assert_eq!(page.paper, st.page.paper);
        assert_eq!((page.landscape, page.scale_to_fit, page.scale), (true, false, 0.5));
        assert_eq!((page.plot_area.as_str(), page.plot_window), ("window", [1.0, 2.0, 300.0, 200.0]));
    }

    #[test]
    fn window_pick_brings_the_dialog_back_with_the_picked_window() {
        let ctx = egui::Context::default();
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        set_temp(&ctx, "plot_state", state("Model"));
        pick_plot_window(&mut app, &ctx);
        plot_window_resume(&mut app, &ctx);
        assert_eq!(app.ui.dialog, None, "still picking");
        app.session.cmdline("2,3").unwrap();
        app.session.cmdline("12,9").unwrap();
        plot_window_resume(&mut app, &ctx);
        assert_eq!(app.ui.dialog.as_deref(), Some("plot"));
        let st = temp::<PlotState>(&ctx, "plot_state").unwrap();
        assert_eq!((st.page.plot_area.as_str(), st.window), ("window", [2.0, 3.0, 12.0, 9.0]));
        // A cancelled pick brings the dialog back unchanged, also after a PLOTWINDOW of its own.
        app.ui.dialog = None;
        app.session.execute("plotwindow", &json!({"p1": [50, 50], "p2": [60, 60]})).unwrap();
        pick_plot_window(&mut app, &ctx);
        app.session.input(cadcraft_engine::Input::Cancel).ok();
        plot_window_resume(&mut app, &ctx);
        assert_eq!(app.ui.dialog.as_deref(), Some("plot"));
        assert_eq!(temp::<PlotState>(&ctx, "plot_state").unwrap().window, [2.0, 3.0, 12.0, 9.0]);
    }

    /// Export to PDF with nothing changed in its dialog makes the PDF that EXPORTPDF makes without
    /// options (#3732): a layout keeps its saved window, scale and sheet, whatever its device.
    #[test]
    fn an_unchanged_export_is_the_page_as_set_up() {
        use cadcraft_doc::Space;
        let mut s = Session::new();
        // Red, so a plot without the monochrome table is another one.
        s.execute("layer.set", &json!({ "name": "0", "color": 1 })).unwrap();
        s.execute("line", &json!({ "points": [[0, 0], [130, 70]] })).unwrap();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[1, 1], [6, 4]] })).unwrap();
        s.execute("pagesetup", &json!({ "layout": "Layout1", "margins": [3, 5, 7, 11], "plotStyleTable": "monochrome.ctb" })).unwrap();
        let plain = s.doc().unwrap().clone();
        let page = plain.layout("Layout1").unwrap().page.clone();
        let window = cadcraft_doc::PageSetup { plot_area: "window".into(), plot_window: [0.5, 0.5, 5.0, 3.0], ..page.clone() };
        let pages = [
            cadcraft_doc::PageSetup { scale: 0.5, ..page.clone() },
            // Fit to paper means nothing for a whole sheet, so the dialog starts without it.
            cadcraft_doc::PageSetup { scale_to_fit: true, ..page.clone() },
            // Nor does the scale beside it count.
            cadcraft_doc::PageSetup { scale_to_fit: true, scale: 0.5, ..page.clone() },
            // A4 or ANSI A as a printer measures it.
            cadcraft_doc::PageSetup { width_mm: page.width_mm + 0.4, ..page.clone() },
            // A printer of another computer, with a paper of its own.
            cadcraft_doc::PageSetup { device: "Far printer".into(), paper: "Plan (700 x 500)".into(), width_mm: 500.0, height_mm: 700.0, ..page },
            cadcraft_doc::PageSetup { scale_to_fit: true, ..window.clone() },
            cadcraft_doc::PageSetup { scale: 2.0, landscape: true, ..window },
        ];
        let plot = |d: &cadcraft_doc::Drawing, space: &Space, opts: &Value| cadcraft_io::plotter::plot(d, space, opts).unwrap();
        let exported = |d: &cadcraft_doc::Drawing, target: &str, change: &dyn Fn(&mut PlotState)| {
            let mut st = PlotState { export: true, page: start_page(d, target, true), ..state(target) };
            change(&mut st);
            let space = if target == "Model" { Space::Model } else { Space::Paper(target.into()) };
            plot(d, &space, &export_params(d, &st, None))
        };
        for page in pages {
            let mut d = plain.clone();
            d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page = page.clone();
            let own = plot(&d, &Space::Paper("Layout1".into()), &json!({}));
            assert!(exported(&d, "Layout1", &|_| {}) == own, "{page:?}");
            // What is changed there counts, also the scale and no plot style table.
            assert!(exported(&d, "Layout1", &|st| st.page.scale_to_fit = !st.page.scale_to_fit) != own, "{page:?}");
            assert!(exported(&d, "Layout1", &|st| st.page.plot_style_table = String::new()) != own, "{page:?}");
        }
        assert!(exported(&plain, "Model", &|_| {}) == plot(&plain, &Space::Model, &json!({})));
        // 1:1 is an inch to a drawing unit on a sheet in inches (ANSI A), in the preview too.
        let (one, png) = (json!({ "fit": false, "scale": 1.0 }), json!({ "fit": false, "scale": 1.0, "output": "png", "resolution": 50.0 }));
        let to_scale = |st: &mut PlotState| (st.page.scale_to_fit, st.page.scale) = (false, 1.0);
        assert!(exported(&plain, "Model", &to_scale) == plot(&plain, &Space::Model, &one));
        let mut st = PlotState { export: true, page: start_page(&plain, "Model", true), ..state("Model") };
        to_scale(&mut st);
        assert!(plot(&plain, &Space::Model, &export_params(&plain, &st, Some(50.0))) == plot(&plain, &Space::Model, &png));
        // A sheet turned in the dialog has its margins turned too, as one turned in the page setup.
        // The margins place a window fitted to the paper.
        let layout1 = Space::Paper("Layout1".into());
        let fitted = |scale| {
            let mut d = plain.clone();
            let page = &mut d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
            (page.plot_area, page.plot_window, page.scale_to_fit, page.scale) = ("window".into(), [0.5, 0.5, 5.0, 3.0], true, scale);
            d
        };
        let (d, mut set_up) = (fitted(1.0), fitted(1.0));
        let page = &mut set_up.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        let turned = json!(!page.landscape);
        apply_page_change(page, "landscape", &turned);
        assert_ne!(page.margins_mm, d.layout("Layout1").unwrap().page.margins_mm);
        let turn = |st: &mut PlotState| apply_page_change(&mut st.page, "landscape", &turned);
        assert!(exported(&d, "Layout1", &turn) == plot(&set_up, &layout1, &json!({})));
        // A file can store no scale beside Fit to paper: unticked, that is 1:1.
        let unfit = |st: &mut PlotState| st.page.scale_to_fit = false;
        let mut st = PlotState { export: true, page: start_page(&fitted(0.0), "Layout1", true), ..state("Layout1") };
        unfit(&mut st);
        assert_eq!(export_params(&fitted(0.0), &st, None)["scale"], json!(1.0));
    }

    /// A sheet of the user's own size (a road strip) plots on the layout's device by its size and
    /// margins, and Apply to Layout's settings keep it in the page setup.
    #[test]
    fn a_custom_sheet_plots_and_is_kept_by_its_size() {
        let mut st = state("Layout1");
        apply_page_change(&mut st.page, "device", &json!("CADCraft PDF"));
        apply_page_change(&mut st.page, "landscape", &json!(false));
        let margins = [1.0, 2.0, 3.0, 4.0];
        st.page.margins_mm = margins;
        apply_page_change(&mut st.page, "size", &json!({ "width": 594.0, "height": 5000.0, "landscape": true }));
        let page = st.page.clone();
        assert_eq!((page.device.as_str(), page.width_mm, page.height_mm, page.landscape), ("CADCraft PDF", 594.0, 5000.0, true));
        assert!(page.paper.starts_with("User ("), "{}", page.paper);
        assert!(custom_sheet(&page));
        let p = plot_params(&st, None);
        assert_eq!(p["device"], json!("CADCraft PDF"));
        assert!(p.get("paper").is_none(), "no paper has the sheet's name: {p}");
        assert_eq!((p["width"].as_f64(), p["height"].as_f64()), (Some(594.0), Some(5000.0)));
        assert_eq!(p["margins"], json!(page.margins_mm));
        let mut s = Session::new();
        // Apply to Layout keeps it in the layout's page setup.
        let apply = apply_params(s.doc().unwrap(), &st);
        assert!(apply.get("paper").is_none(), "{apply}");
        assert_eq!(apply["device"], json!("CADCraft PDF"));
        s.execute("pagesetup", &apply).unwrap();
        let kept = plot_page(s.doc().unwrap(), "Layout1");
        assert_eq!((kept.width_mm, kept.height_mm, kept.landscape, kept.margins_mm), (594.0, 5000.0, true, page.margins_mm));
        assert!(custom_sheet(&kept));
        // The margins turned with the sheet when it went landscape, and turn back.
        assert_eq!(page.margins_mm, cadcraft_engine::cmd::plotters::landscape_margins(margins));
        apply_page_change(&mut st.page, "landscape", &json!(false));
        assert_eq!(st.page.margins_mm, margins);
        // A standard paper again: sent by name.
        apply_page_change(&mut st.page, "paper", &json!(cadcraft_engine::cmd::plotters::find_device("CADCraft PDF").unwrap().papers[0].name));
        assert!(!custom_sheet(&st.page));
        assert!(plot_params(&st, None).get("width").is_none());
    }

    /// #5351, #5064: over any area of a layout, what the dialog plots, what it previews and what the
    /// layout plots once the settings are applied to it are the same sheet.
    #[test]
    fn apply_to_layout_stores_what_the_dialog_plots() {
        use cadcraft_doc::Space;
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        for (a, b) in [([1, 1], [4, 3]), ([5, 1], [8, 5]), ([2, 6], [9, 7])] {
            s.execute("line", &json!({ "points": [a, b] })).unwrap();
        }
        s.execute("pagesetup", &json!({ "layout": "Layout1", "scaleToFit": false, "scale": 0.5, "plotOffset": [4, 9] })).unwrap();
        let plain = s.doc().unwrap().clone();
        let space = Space::Paper("Layout1".into());
        let stored = [("layout", [0.0; 4]), ("display", [0.0; 4]), ("limits", [0.0; 4]), ("extents", [0.0; 4]), ("window", [0.5, 0.5, 4.5, 3.5])];
        let window = [4.5, 0.5, 8.5, 5.5];
        for (area, at) in stored {
            for fit in [false, true] {
                let mut d = plain.clone();
                let page = &mut d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
                (page.plot_area, page.plot_window, page.scale_to_fit) = (area.into(), at, fit);
                let own = cadcraft_io::plotter::plot(&d, &space, &json!({})).unwrap();
                for picked in [None, Some("layout"), Some("extents"), Some("window")] {
                    let mut st = PlotState { page: start_page(&d, "Layout1", false), ..state("Layout1") };
                    if let Some(picked) = picked {
                        apply_page_change(&mut st.page, "plotArea", &json!(picked));
                        st.page.plot_window = window;
                    }
                    if !places_area(&st.page) && fit {
                        // Fit to paper on a whole sheet is for this plot alone: a page setup has no use for it.
                        continue;
                    }
                    let shown = format!("{area} stored, fit {fit}, {picked:?} picked");
                    s.state_mut().unwrap().doc = d.clone().into();
                    let plot = |p: &Value| {
                        let mut o = p.clone();
                        if let Some(area) = p.get("plotArea") {
                            o["layoutArea"] = if area == "window" { p["window"].clone() } else { area.clone() };
                        }
                        cadcraft_io::plotter::plot(&d, &space, &o).unwrap()
                    };
                    let (sent, preview) = (plot(&plot_params(&st, None)), plot(&plot_params(&st, Some(50.0))));
                    assert!(picked.is_some() || sent == own, "{shown}: opened, the dialog plots the page setup");
                    s.execute("pagesetup", &apply_params(&d, &st)).unwrap();
                    let kept = s.doc().unwrap();
                    assert!(cadcraft_io::plotter::plot(kept, &space, &json!({})).unwrap() == sent, "{shown}: applied");
                    let png = json!({ "output": "png", "resolution": 50.0 });
                    assert!(cadcraft_io::plotter::plot(kept, &space, &png).unwrap() == preview, "{shown}: preview");
                    if picked.is_none() {
                        assert_eq!(kept.layout("Layout1").unwrap().page.plot_area, area, "an area left alone stays");
                    }
                }
            }
        }
    }

    /// The dialog plots another paper in the layout's own units, and Apply to Layout keeps them: a
    /// window and a scale in inches would be millimetres once A4 is stored, 25.4 times smaller.
    #[test]
    fn apply_to_layout_keeps_the_units_of_the_window_on_another_paper() {
        use cadcraft_doc::Space;
        for (units, unit_mm, paper) in [("inches", 25.4, "A4"), ("mm", 1.0, "ANSI A")] {
            for explicit in [false, true] {
                let mut s = Session::new();
                s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
                s.doc_mut().unwrap().header.set_i64("MEASUREMENT", i64::from(units == "mm"));
                let own_paper = if units == "mm" { "A4" } else { "ANSI A" };
                s.execute("pagesetup", &json!({ "layout": "Layout1", "paper": own_paper, "paperUnits": units, "scaleToFit": false })).unwrap();
                if !explicit {
                    s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page.paper_mm = None;
                }
                s.execute("line", &json!({ "points": [[1, 1], [4, 3]] })).unwrap();
                let d = s.doc().unwrap().clone();
                let mut st = PlotState { page: start_page(&d, "Layout1", false), ..state("Layout1") };
                apply_page_change(&mut st.page, "paper", &json!(paper));
                apply_page_change(&mut st.page, "plotArea", &json!("window"));
                (st.page.plot_window, st.page.scale_to_fit, st.page.scale) = ([1.0, 1.0, 5.0, 3.0], false, 1.0);
                let plot = plot_params(&st, None);
                let mut o = plot.clone();
                o["layoutArea"] = plot["window"].clone();
                let space = Space::Paper("Layout1".into());
                let sent = cadcraft_io::plotter::plot(&d, &space, &o).unwrap();
                s.execute("pagesetup", &apply_params(&d, &st)).unwrap();
                let kept = s.doc().unwrap();
                let page = &kept.layout("Layout1").unwrap().page;
                assert_eq!(cadcraft_render::paper::page_unit_mm(kept, page), unit_mm, "{units}, explicit {explicit}");
                assert!(cadcraft_io::plotter::plot(kept, &space, &json!({})).unwrap() == sent, "{units}, explicit {explicit}");
            }
        }
    }

    /// A stored window without a size opens the dialog on the sheet. Apply to Layout keeps that, so
    /// the layout then plots at its plot offset, as the dialog does.
    #[test]
    fn apply_to_layout_replaces_a_stored_window_without_a_size() {
        use cadcraft_doc::Space;
        let mut s = Session::new();
        s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        s.execute("line", &json!({ "points": [[1, 1], [4, 3]] })).unwrap();
        s.execute("pagesetup", &json!({ "layout": "Layout1", "scaleToFit": false, "plotOffset": [4, 9] })).unwrap();
        {
            let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
            (page.plot_area, page.plot_window) = ("Window".into(), [2.0, 2.0, 2.0, 2.0]);
        }
        let d = s.doc().unwrap().clone();
        let st = PlotState { page: start_page(&d, "Layout1", false), ..state("Layout1") };
        assert_eq!(st.page.plot_area, "layout");
        let mut o = plot_params(&st, None);
        o["layoutArea"] = o["plotArea"].clone();
        let space = Space::Paper("Layout1".into());
        let sent = cadcraft_io::plotter::plot(&d, &space, &o).unwrap();
        s.execute("pagesetup", &apply_params(&d, &st)).unwrap();
        let kept = s.doc().unwrap();
        assert_eq!(kept.layout("Layout1").unwrap().page.plot_area, "layout");
        assert!(cadcraft_io::plotter::plot(kept, &space, &json!({})).unwrap() == sent);
    }

    /// Margins the layout has on a paper of its device, not that paper's own: the plot and Apply to
    /// Layout take the ones the preview shows. A device picked in the dialog is stored with them.
    #[test]
    fn a_layouts_own_margins_and_a_picked_device_are_sent_with_the_paper() {
        let own = [20.0, 21.0, 22.0, 23.0];
        let mut s = Session::new();
        let setup = json!({ "layout": "Layout1", "device": "CADCraft PDF", "paper": "A3", "landscape": true, "margins": own });
        s.execute("pagesetup", &setup).unwrap();
        let d = s.doc().unwrap().clone();
        let opened = PlotState { page: start_page(&d, "Layout1", false), ..state("Layout1") };
        assert!(!custom_sheet(&opened.page));
        let p = plot_params(&opened, None);
        assert!(p["paper"].is_string(), "{p}");
        assert_eq!((&p["margins"], &plot_params(&opened, Some(50.0))["margins"]), (&json!(own), &json!(own)));
        assert!(apply_params(&d, &opened).get("device").is_none(), "a device left alone is not named");
        for (picked, stored) in [(None, "CADCraft PDF"), (Some("CADCraft PNG"), "CADCraft PNG"), (Some("None"), "None")] {
            let mut st = opened.clone();
            if let Some(picked) = picked {
                apply_page_change(&mut st.page, "device", &json!(picked));
                assert!(!custom_sheet(&st.page), "{picked} has the paper {}", st.page.paper);
            }
            apply_page_change(&mut st.page, "plotArea", &json!("window"));
            (st.page.plot_window, st.page.scale_to_fit) = ([1.0, 1.0, 5.0, 3.0], true);
            s.state_mut().unwrap().doc = d.clone().into();
            s.execute("pagesetup", &apply_params(&d, &st)).unwrap();
            let kept = plot_page(s.doc().unwrap(), "Layout1");
            assert_eq!((device_label(&kept), kept.margins_mm), (stored, st.page.margins_mm), "{picked:?}");
            assert_eq!((kept.width_mm, kept.height_mm, kept.landscape), (st.page.width_mm, st.page.height_mm, st.page.landscape), "{picked:?}");
            assert!(picked.is_some() || kept.margins_mm == own);
        }
    }

    /// #5351: "Window <" picks a layout's window on its sheet, and Model keeps the one it had.
    #[test]
    fn a_window_picked_on_a_sheet_is_the_layouts() {
        let ctx = egui::Context::default();
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.session.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
        set_temp(&ctx, "plot_state", state("Layout1"));
        pick_plot_window(&mut app, &ctx);
        app.session.cmdline("7,5").unwrap();
        app.session.cmdline("2,1").unwrap();
        plot_window_resume(&mut app, &ctx);
        let st = temp::<PlotState>(&ctx, "plot_state").unwrap();
        assert_eq!((st.page.plot_area.as_str(), st.page.plot_window), ("window", [2.0, 1.0, 7.0, 5.0]));
        assert_eq!(st.window, state("Layout1").window);
        let p = plot_params(&st, None);
        assert_eq!((&p["plotArea"], &p["window"]), (&json!("window"), &json!([[2.0, 1.0], [7.0, 5.0]])));
        assert!(p.get("twist").is_none(), "a sheet plots unturned: {p}");
    }

    /// Corners picked after another tab is shown are not the target's, for a layout and for Model.
    #[test]
    fn a_window_picked_in_another_tab_is_not_kept() {
        let ctx = egui::Context::default();
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        for (target, other) in [("Layout1", "Layout2"), ("Layout1", "Model"), ("Model", "Layout1")] {
            app.session.execute("layout.set", &json!({ "name": target })).unwrap();
            set_temp(&ctx, "plot_state", state(target));
            app.ui.dialog = None;
            pick_plot_window(&mut app, &ctx);
            app.session.execute("layout.set", &json!({ "name": other })).unwrap();
            app.session.cmdline("7,5").unwrap();
            app.session.cmdline("2,1").unwrap();
            assert!(app.session.plot_window.is_some(), "{target}: the pick went on in {other}");
            plot_window_resume(&mut app, &ctx);
            assert_eq!(app.ui.dialog.as_deref(), Some("plot"));
            assert!(temp::<PlotState>(&ctx, "plot_state").unwrap() == state(target), "{target}, picked in {other}");
        }
    }

    /// "Window <" is on only where the pick can be kept: Model's in model space, a layout's on its sheet.
    #[test]
    fn window_pick_is_offered_only_where_its_corners_are_kept() {
        use cadcraft_doc::Space;
        let sheet = |n: &str| Space::Paper(n.into());
        assert!(can_pick_window(&Space::Model, "Model"));
        assert!(!can_pick_window(&sheet("Layout1"), "Model"));
        assert!(can_pick_window(&sheet("Layout1"), "Layout1"));
        assert!(!can_pick_window(&sheet("Layout2"), "Layout1"));
        assert!(!can_pick_window(&Space::Model, "Layout1"));
    }

    /// Corners picked on another sheet are not the target's even when the target is shown again by
    /// the time the dialog resumes (a script's `-LAYOUT S`), or when the tab changed between them.
    #[test]
    fn a_window_picked_on_another_sheet_is_not_kept_when_the_target_is_shown_again() {
        let ctx = egui::Context::default();
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        for (first, second) in [("Layout2", "Layout2"), ("Layout2", "Layout1"), ("Layout1", "Layout2")] {
            app.session.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
            set_temp(&ctx, "plot_state", state("Layout1"));
            app.ui.dialog = None;
            pick_plot_window(&mut app, &ctx);
            app.session.execute("layout.set", &json!({ "name": first })).unwrap();
            app.session.cmdline("7,5").unwrap();
            app.session.execute("layout.set", &json!({ "name": second })).unwrap();
            app.session.cmdline("2,1").unwrap();
            app.session.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
            // A tab switch between the corners may end the pick itself; only the first case goes on.
            assert!(first != second || app.session.plot_window.is_some(), "{first}, {second}: the pick went on");
            plot_window_resume(&mut app, &ctx);
            assert_eq!(app.ui.dialog.as_deref(), Some("plot"));
            assert!(temp::<PlotState>(&ctx, "plot_state").unwrap() == state("Layout1"), "{first}, {second}");
        }
    }

    /// Apply to Layout with another program's device (read from its drawing) on a sheet of the
    /// user's own size leaves the device out, so `pagesetup` keeps the layout's rather than
    /// refusing it as an unknown plotter (#3072), and the sheet is still applied.
    #[test]
    fn apply_to_layout_leaves_out_an_unknown_device() {
        let mut st = state("Layout1");
        st.page.device = "DWG To PDF.pc3".into();
        apply_page_change(&mut st.page, "size", &json!({ "width": 594.0, "height": 5000.0, "landscape": true }));
        assert!(custom_sheet(&st.page));
        let mut s = Session::new();
        let apply = apply_params(s.doc().unwrap(), &st);
        assert!(apply.get("device").is_none(), "{apply}");
        assert_eq!((apply["width"].as_f64(), apply["height"].as_f64()), (Some(594.0), Some(5000.0)));
        s.execute("pagesetup", &apply).unwrap();
        let kept = plot_page(s.doc().unwrap(), "Layout1");
        assert_eq!((kept.width_mm, kept.height_mm), (594.0, 5000.0));
        // No device at all is still said, so a layout's device can be cleared.
        st.page.device.clear();
        assert_eq!(apply_params(s.doc().unwrap(), &st)["device"], json!("None"));
    }

    /// Apply to Layout with another program's device and paper on the layout, changing only the
    /// lineweights, keeps both names: no size is sent, so the paper is not renamed `User (...)`.
    #[test]
    fn apply_to_layout_keeps_an_unknown_devices_paper_name() {
        let paper = "ISO full bleed A3 (420.00 x 297.00 MM)";
        let mut s = Session::new();
        {
            let page = &mut s.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
            (page.device, page.paper, page.width_mm, page.height_mm) = ("DWG To PDF.pc3".into(), paper.into(), 297.0, 420.0);
        }
        let mut st = state("Layout1");
        st.page = plot_page(s.doc().unwrap(), "Layout1");
        assert!(custom_sheet(&st.page));
        st.page.lineweights = !st.page.lineweights;
        let apply = apply_params(s.doc().unwrap(), &st);
        assert!(apply.get("device").is_none() && apply.get("width").is_none() && apply.get("height").is_none(), "{apply}");
        s.execute("pagesetup", &apply).unwrap();
        let kept = plot_page(s.doc().unwrap(), "Layout1");
        assert_eq!((kept.device.as_str(), kept.paper.as_str(), kept.lineweights), ("DWG To PDF.pc3", paper, st.page.lineweights));
        assert_eq!((kept.width_mm, kept.height_mm), (297.0, 420.0));
    }

    /// One frame of the Plot dialog, open.
    fn plot_frame(app: &mut CadApp, ctx: &egui::Context) {
        let mut open = true;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            plot(app, ui.ctx(), &mut open, false);
        });
        out.textures_delta.clear();
    }

    /// A Print... from the preview does not plot a size the dialog's own OK refuses.
    #[test]
    fn a_queued_print_waits_on_a_valid_size() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let strip = json!({ "layout": "Layout1", "device": "CADCraft PDF", "width": 594.0, "height": 5000.0 });
        app.run("pagesetup", strip).unwrap();
        plot_frame(&mut app, &ctx);
        let mut st = temp::<PlotState>(&ctx, "plot_state").unwrap();
        st.target = "Layout1".into();
        // The ticked sheets follow the target, or the dialog puts the target back on the one ticked.
        st.sheets = vec!["Layout1".into()];
        st.page = app.session.doc().unwrap().layout("Layout1").unwrap().page.clone();
        set_temp(&ctx, "plot_state", st.clone());
        let [width, _] = size_ids(plot_salt(&st));
        ctx.data_mut(|d| d.insert_temp(width, "0".to_string()));
        set_flag(&ctx, PLOT_NOW, true);
        let log = app.session.log.len();
        plot_frame(&mut app, &ctx);
        assert!(app.session.log[log..].is_empty(), "nothing plotted: {:?}", &app.session.log[log..]);
    }

    /// Print... in the preview plots the sheet it showed, not every ticked one (#4514): the file the
    /// dialog asks for is that sheet's.
    #[test]
    fn print_from_the_preview_plots_only_the_sheet_it_shows() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let asked = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let name = asked.clone();
        let pick = move |suggested: &str| {
            *name.borrow_mut() = suggested.to_string();
            None
        };
        let services = crate::Services { pick_save: Some(Box::new(pick)), ..Default::default() };
        let mut app = CadApp::new(Session::new(), services);
        plot_frame(&mut app, &ctx);
        let mut st = temp::<PlotState>(&ctx, "plot_state").unwrap();
        (st.sheets, st.target) = (vec!["Model".into(), "Layout1".into()], "Layout1".into());
        st.page = app.session.doc().unwrap().layout("Layout1").unwrap().page.clone();
        // The image takes the sheet's saved setup too, its scale and margins among it.
        let mut shown = preview_params(&st, 100.0);
        shown.as_object_mut().unwrap().retain(|k, _| k != "output" && k != "resolution");
        assert_eq!(shown, sheets_params(&["Layout1".into()]));
        set_temp(&ctx, "plot_state", st);
        set_flag(&ctx, PLOT_NOW, true);
        plot_frame(&mut app, &ctx);
        assert!(asked.borrow().contains("Layout1"), "{asked:?}");
        // A layout deleted since the preview showed it is not printed as another sheet.
        asked.borrow_mut().clear();
        let mut st = temp::<PlotState>(&ctx, "plot_state").unwrap();
        (st.sheets, st.target) = (vec!["Deleted".into()], "Deleted".into());
        set_temp(&ctx, "plot_state", st);
        set_flag(&ctx, PLOT_NOW, true);
        plot_frame(&mut app, &ctx);
        assert_eq!(asked.borrow().as_str(), "");
    }

    /// However many sheets are ticked, the dialog and its buttons stay inside the window (#4904).
    #[test]
    fn many_ticked_sheets_leave_the_plot_dialog_inside_the_window() {
        use egui::accesskit::Role;
        use egui_kittest::kittest::Queryable;

        let mut app = CadApp::new(Session::new(), crate::Services::default());
        for n in 3..=40 {
            app.run("layout.new", json!({ "name": format!("Layout{n}") })).unwrap();
        }
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0));
        let one = egui::Context::default();
        crate::framework::install_headless(&one);
        plot_frame(&mut app, &one);
        let mut st = temp::<PlotState>(&one, "plot_state").unwrap();
        st.sheets = (1..=40).map(|n| format!("Layout{n}")).collect();
        st.target = "Layout1".into();
        // Its first frame has them ticked, so it shows the list of sheets open.
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(move |ctx| {
                crate::framework::install_headless(ctx);
                set_temp(ctx, "plot_state", st);
            })
            .with_size(window.size())
            .build_ui_state(
                |ui, app| {
                    plot(app, ui.ctx(), &mut true, false);
                },
                app,
            );
        h.run_steps(4);
        let dialog = h.get_by_role_and_label(Role::Dialog, "Plot").rect();
        assert!(window.contains_rect(dialog), "{dialog:?} outside {window:?}");
        for action in ["All layouts", "Preview", "OK", "Cancel"] {
            let button = h.get_by_role_and_label(Role::Button, action).rect();
            assert!(button.height() >= 20.0 && dialog.contains_rect(button), "{action} clipped at {button:?} in {dialog:?}");
        }
    }

    /// The dialog left open on one drawing opens afresh on another, without that drawing's
    /// settings or its waiting Print....
    #[test]
    fn another_drawing_opens_the_plot_dialog_afresh() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        plot_frame(&mut app, &ctx);
        let first = temp::<PlotState>(&ctx, "plot_state").unwrap().uid;
        assert!(first.is_some());
        app.run("new", json!({})).unwrap();
        set_flag(&ctx, PLOT_NOW, true);
        let log = app.session.log.len();
        plot_frame(&mut app, &ctx);
        let st = temp::<PlotState>(&ctx, "plot_state").unwrap();
        assert_ne!(st.uid, first);
        assert_eq!(st.uid, drawing_uid(&app));
        assert!(app.session.log[log..].is_empty(), "nothing plotted: {:?}", &app.session.log[log..]);
    }

    /// A custom Model sheet without a device plots its size with its margins.
    #[test]
    fn a_custom_model_sheet_sends_its_margins() {
        let mut st = state("Model");
        apply_page_change(&mut st.page, "size", &json!({ "width": 300.0, "height": 2000.0, "landscape": false }));
        st.page.margins_mm = [1.0, 2.0, 3.0, 4.0];
        let p = plot_params(&st, None);
        assert_eq!((p["device"].as_str(), p["width"].as_f64(), p["height"].as_f64()), (Some("None"), Some(300.0), Some(2000.0)));
        assert_eq!(p["margins"], json!([1.0, 2.0, 3.0, 4.0]));
        // Typed sizes outside 1 to 5080 mm change nothing.
        for bad in [json!({ "width": 0.5, "height": 100.0 }), json!({ "width": 100.0, "height": 5081.0 }), json!({ "width": "a", "height": 100.0 })] {
            apply_page_change(&mut st.page, "size", &bad);
            assert_eq!((st.page.width_mm, st.page.height_mm), (300.0, 2000.0), "{bad}");
        }
    }

    /// A standard Model sheet with a plotter device keeps its saved margins: OK sends the paper
    /// name with those margins, and plot_options keeps them over the device paper's, so the saved
    /// plot matches the preview. The name also keeps an inch paper's units and the chosen printer
    /// paper.
    #[test]
    fn a_standard_model_sheet_keeps_its_saved_margins() {
        let mut st = state("Model");
        apply_page_change(&mut st.page, "device", &json!("CADCraft PNG"));
        apply_page_change(&mut st.page, "paper", &json!("A4"));
        st.page.margins_mm = [12.0, 13.0, 14.0, 15.0];
        let ok = plot_params(&st, None);
        let preview = plot_params(&st, Some(150.0));
        assert_eq!(ok["device"].as_str(), Some("CADCraft PNG"));
        assert_eq!(ok["paper"], json!(cadcraft_render::paper_size("A4").unwrap().name));
        assert!(ok.get("width").is_none(), "{ok}");
        assert_eq!(ok["margins"], json!([12.0, 13.0, 14.0, 15.0]));
        assert_eq!(preview["paper"], ok["paper"], "OK and Preview use the same paper");
        assert_eq!(preview["margins"], ok["margins"], "OK and Preview use the same margins");
    }

    /// A saved Model window smaller than the engine's 1e-9 size test falls back to the extents;
    /// choosing Model after a layout restores the saved window and centring.
    #[test]
    fn choosing_model_restores_the_saved_window_and_centring() {
        let mut d = cadcraft_doc::Drawing::new_metric();
        d.add(
            &cadcraft_doc::Space::Model,
            cadcraft_doc::Common::default(),
            cadcraft_doc::EntityKind::Line(cadcraft_doc::Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(100.0, 50.0, 0.0) }),
        )
        .unwrap();
        d.model_page = Some(cadcraft_doc::PageSetup {
            plot_area: "window".into(),
            plot_window: [10.0, 20.0, 60.0, 40.0],
            center: false,
            ..cadcraft_doc::PageSetup::default()
        });
        let mut st = state("Layout1");
        assert_ne!(st.target, "Model");
        assert!(st.center, "a layout starts centred");
        set_plot_target(&d, &mut st, "Model", 0.0, false);
        assert_eq!(st.target, "Model");
        assert_eq!(st.window, [10.0, 20.0, 60.0, 40.0]);
        assert_eq!(st.twist, 0.0, "a saved window has no view twist");
        assert!(!st.center, "the saved centring is loaded, not the layout's true");
        // A window the engine would reject (corners 1e-10 apart) falls back to the extents.
        d.model_page.as_mut().unwrap().plot_window = [10.0, 20.0, 10.0 + 1e-10, 40.0];
        set_plot_target(&d, &mut st, "Model", 0.0, false);
        assert_eq!(st.window, [0.0, 0.0, 100.0, 50.0]);
        assert_eq!(st.twist, 0.0);
        // Opening the dialog on Model also restores them from the start.
        let page = plot_page(&d, "Model");
        let (window, twist, center) = model_placement(&d, &page, 0.0);
        assert_eq!(window, [0.0, 0.0, 100.0, 50.0]);
        assert_eq!(twist, 0.0);
        assert!(!center);
    }

    /// Choosing Model with no saved window sets the extents as the view shows them, with that
    /// view's twist: an old window twist is replaced, never left over the world extents.
    #[test]
    fn choosing_model_without_a_saved_window_replaces_an_old_twist() {
        let mut d = cadcraft_doc::Drawing::new_metric();
        d.add(
            &cadcraft_doc::Space::Model,
            cadcraft_doc::Common::default(),
            cadcraft_doc::EntityKind::Line(cadcraft_doc::Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(100.0, 50.0, 0.0) }),
        )
        .unwrap();
        let mut st = state("Layout1");
        st.twist = 30f64.to_radians();
        set_plot_target(&d, &mut st, "Model", 0.0, false);
        assert_eq!(st.window, [0.0, 0.0, 100.0, 50.0], "the world extents in an unturned view");
        assert_eq!(st.twist, 0.0, "no old twist stays over the world extents");
        // In a turned view the extents are the window square to that view, with its twist.
        let t = 45f64.to_radians();
        st.twist = 30f64.to_radians();
        set_plot_target(&d, &mut st, "Model", t, false);
        assert!((st.twist - t).abs() < 1e-12, "the view's twist replaces the old one: {}", st.twist);
        let seen = cadcraft_geom::Bounds2::from_points(
            [(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0)].map(|(x, y)| cadcraft_geom::Vec2::new(x, y).rotate(t)),
        );
        let [x1, y1, x2, y2] = st.window;
        let turned = cadcraft_geom::Bounds2::new(cadcraft_geom::Vec2::new(x1, y1).rotate(t), cadcraft_geom::Vec2::new(x2, y2).rotate(t));
        assert!(
            turned.min.dist(seen.min) < 1e-9 && turned.max.dist(seen.max) < 1e-9,
            "the window turns back to the view's extents: {turned:?} vs {seen:?}"
        );
    }

    /// Apply to Model of a window picked in a view turned 45 degrees saves the world box of the
    /// turned rectangle (all four corners), not the pick's two corners: a 100 x 50 pick keeps its
    /// area instead of becoming a 106 x 35 box, and a square pick is not refused for no height.
    #[test]
    fn apply_to_model_saves_the_world_box_of_a_window_picked_in_a_turned_view() {
        let ctx = egui::Context::default();
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.session.execute("view.set", &json!({"center": [0, 0], "height": 100, "twist": 45})).unwrap();
        let quarter = 45f64.to_radians();
        for (name, (w, h), want) in [("100 x 50", (100.0, 50.0), 106.066), ("square", (100.0, 100.0), 141.421)] {
            set_temp(&ctx, "plot_state", state("Model"));
            pick_plot_window(&mut app, &ctx);
            let corner = cadcraft_geom::Vec2::new(w, h).rotate(-quarter);
            app.session.cmdline("0,0").unwrap();
            app.session.cmdline(&format!("{},{}", corner.x, corner.y)).unwrap();
            plot_window_resume(&mut app, &ctx);
            let st = temp::<PlotState>(&ctx, "plot_state").unwrap();
            assert_eq!(st.page.plot_area, "window", "{name}");
            assert!((st.twist - quarter).abs() < 1e-12, "{name}: the pick keeps the view's twist");
            let p = model_apply_params(&st);
            assert!((p["twist"].as_f64().unwrap() - 45.0).abs() < 1e-9, "{name}: the twist is sent with the corners: {p}");
            app.session.execute("modelpagesetup", &p).unwrap_or_else(|e| panic!("{name}: Apply to Model refused: {e}"));
            let page = plot_page(app.session.doc().unwrap(), "Model");
            let [x1, y1, x2, y2] = page.plot_window;
            assert!(
                (x2 - x1 - want).abs() < 0.01 && (y2 - y1 - want).abs() < 0.01,
                "{name}: the saved window is the turned rectangle's world box: {x1},{y1} .. {x2},{y2}"
            );
        }
    }

    /// A file's Model page may name a plotter this machine does not have (an AutoCAD `.pc3`):
    /// OK and Apply to Model plot to PDF as Model did before it kept a page setup, instead of
    /// failing with "unknown plotter".
    #[test]
    fn a_model_page_naming_an_uninstalled_plotter_plots_to_pdf() {
        let mut st = state("Model");
        st.page.device = "DWG To PDF.pc3".into();
        let ok = plot_params(&st, None);
        assert_eq!(ok["device"].as_str(), Some("None"), "{ok}");
        assert!(ok.get("output").is_none_or(|o| o == "pdf"), "no PNG device names the output: {ok}");
        let apply = model_apply_params(&st);
        assert_eq!(apply["device"].as_str(), Some("None"), "{apply}");
        cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
            read: |_, _| Err("no reader in tests".into()),
            write: |_, _| Err("no writer in tests".into()),
            plot: Some(|_, _, _| Ok(b"%PDF-1.4".to_vec())),
        });
        let mut s = Session::new();
        s.doc_mut().unwrap().model_page = Some(st.page.clone());
        s.execute("modelpagesetup", &apply).unwrap();
        assert_eq!(plot_page(s.doc().unwrap(), "Model").device, "None");
        let r = s.execute("plot", &ok).expect("the Model plot names no unknown plotter");
        assert_eq!(r["format"], "pdf");
        // A layout names its device only when the lookup knows it (the one-lookup rule): another
        // program's `.pc3` name is not sent, so the plot uses the page's own sheet as before.
        st.target = "Layout1".into();
        st.page = plot_page(&cadcraft_doc::Drawing::new_metric(), "Layout1");
        st.page.device = "DWG To PDF.pc3".into();
        assert_eq!(plot_params(&st, None)["device"].as_str(), Some("None"));
        st.page.device = "CADCraft PNG".into();
        assert_eq!(plot_params(&st, None)["device"].as_str(), Some("CADCraft PNG"));
    }

    /// A printer paper named like a standard size but of another size (a `B5` of 182 by 257 mm,
    /// where `B5` names the ISO 176 by 250 sheet) previews at the printer's own size, as OK plots
    /// it, instead of showing the standard sheet.
    #[test]
    fn a_printer_paper_of_a_standard_name_previews_its_own_size() {
        let mut st = state("Model");
        st.page.paper = "B5".into();
        st.page.width_mm = 182.0;
        st.page.height_mm = 257.0;
        st.page.margins_mm = [12.0; 4];
        let preview = plot_params(&st, Some(150.0));
        assert!(preview.get("paper").is_none(), "the printer's B5 is not the ISO B5 sheet: {preview}");
        assert_eq!((preview["width"].as_f64(), preview["height"].as_f64()), (Some(182.0), Some(257.0)));
        assert_eq!(preview["margins"], json!([12.0, 12.0, 12.0, 12.0]));
        let d = cadcraft_doc::Drawing::new_metric();
        let sheet_of = |p: &Value| {
            let o = cadcraft_io::pdf::PdfOptions::from_json(p);
            cadcraft_io::pdf::page_for(&d, &cadcraft_doc::Space::Model, &o).unwrap()
        };
        let pv = sheet_of(&preview);
        let ok = sheet_of(&plot_params(&st, None));
        assert_eq!((pv.width_mm, pv.height_mm), (182.0, 257.0));
        assert_eq!((ok.width_mm, ok.height_mm), (pv.width_mm, pv.height_mm), "Preview and OK plot the same sheet");
        // Under the standard sheet's real name it previews by its name, with the paper's units.
        st.page.paper = "B5 (JIS)".into();
        let preview = plot_params(&st, Some(150.0));
        assert_eq!(preview["paper"], json!(cadcraft_render::paper_size("JIS B5").unwrap().name));
        assert!(preview.get("width").is_none(), "{preview}");
    }

    #[test]
    /// #3401: a window picked in a turned view keeps that view's twist. Turning the view after the
    /// pick changes neither the window nor the twist the preview and the plot are sent.
    fn a_picked_window_keeps_the_twist_it_was_picked_in() {
        let ctx = egui::Context::default();
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.session.execute("view.set", &json!({"center": [0, 0], "height": 100, "twist": 30})).unwrap();
        set_temp(&ctx, "plot_state", state("Model"));
        pick_plot_window(&mut app, &ctx);
        app.session.cmdline("2,3").unwrap();
        app.session.cmdline("12,9").unwrap();
        let ([a, b], _) = app.session.plot_window.expect("the picked window");
        // The view turns before the dialog comes back: nothing may read it late.
        app.session.execute("view.set", &json!({"center": [0, 0], "height": 100, "twist": 0})).unwrap();
        plot_window_resume(&mut app, &ctx);
        let st = temp::<PlotState>(&ctx, "plot_state").unwrap();
        for p in [plot_params(&st, None), plot_params(&st, Some(150.0))] {
            assert!((p["twist"].as_f64().unwrap() - 30.0).abs() < 1e-9, "{p}");
            assert_eq!(p["window"], json!([[a.x, a.y], [b.x, b.y]]));
        }
    }

    /// `1/4" = 1'-0"` on an inch sheet is a quarter of an inch per foot, whatever the plot goes to.
    #[test]
    fn an_inch_scale_is_the_same_on_paper_in_the_preview_and_on_a_device() {
        let d = cadcraft_doc::Drawing::new_imperial();
        let mut st = state("Model");
        for (k, v) in [("paper", json!("ANSI A")), ("scaleToFit", json!(false)), ("scale", json!(0.25 / 12.0))] {
            apply_page_change(&mut st.page, k, &v);
        }
        let mm_per_foot = |p: &Value| {
            let o = cadcraft_io::pdf::PdfOptions::from_json(p);
            let page = cadcraft_io::pdf::page_for(&d, &cadcraft_doc::Space::Model, &o).unwrap();
            o.scale.unwrap() * cadcraft_render::paper::page_unit_mm(&d, &page) * 12.0
        };
        let preview = plot_params(&st, Some(150.0));
        for p in [&plot_params(&st, None), &preview] {
            assert!((mm_per_foot(p) - 6.35).abs() < 1e-9, "{p}");
        }
        st.page.device = "CADCraft PDF".into();
        assert_eq!(plot_params(&st, None)["scale"], preview["scale"], "a device's paper goes by its size too");
    }

    #[test]
    fn num_rule_validates_ranges_and_precision() {
        assert_eq!(NumRule::NonNegative.validate(0.0), Ok(0.0));
        assert_eq!(NumRule::NonNegative.validate(1.5), Ok(1.5));
        assert!(NumRule::NonNegative.validate(-0.01).is_err());

        assert_eq!(NumRule::Positive.validate(0.1), Ok(0.1));
        assert!(NumRule::Positive.validate(0.0).is_err());
        assert!(NumRule::Positive.validate(-1.0).is_err());
    }
}

#[cfg(test)]
mod plot_sheets_tests {
    use super::*;

    /// Model and three layouts, in tab order.
    fn targets() -> Vec<String> {
        ["Model", "Layout1", "Layout2", "Sheet 3"].map(String::from).to_vec()
    }

    /// Sheets of deleted layouts drop out; one left becomes the target.
    #[test]
    fn deleted_sheets_drop_out_and_a_single_sheet_left_is_the_target() {
        let t = targets();
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Nothing deleted, but the target was unticked: the first ticked sheet becomes the target,
        // so the dialog edits and previews a sheet that is in the PDF.
        let (mut sheets, mut target) = (names(&["Layout1", "Layout2"]), "Sheet 3".to_string());
        assert!(sync_sheets(&mut sheets, &mut target, &t, "Layout1"));
        assert_eq!((sheets.as_slice(), target.as_str()), (names(&["Layout1", "Layout2"]).as_slice(), "Layout1"));
        // The target itself was deleted: the surviving ticked sheets stay, one of them is the target.
        let (mut sheets, mut target) = (names(&["Gone", "Layout1", "Layout2"]), "Gone".to_string());
        assert!(sync_sheets(&mut sheets, &mut target, &t, "Sheet 3"));
        assert_eq!((sheets.as_slice(), target.as_str()), (names(&["Layout1", "Layout2"]).as_slice(), "Layout1"));
        // Everything ticked was deleted, the target too: the fallback (the current tab) is the sheet.
        let (mut sheets, mut target) = (names(&["Gone"]), "Gone".to_string());
        assert!(sync_sheets(&mut sheets, &mut target, &t, "Sheet 3"));
        assert_eq!((sheets, target.as_str()), (names(&["Sheet 3"]), "Sheet 3"));
        // One of three ticked layouts is deleted while the target was not among them: two are left.
        let (mut sheets, mut target) = (names(&["Layout1", "Gone", "Layout2"]), "Sheet 3".to_string());
        assert!(sync_sheets(&mut sheets, &mut target, &t, "Layout1"), "an unticked target moves to a ticked sheet");
        assert_eq!((sheets.as_slice(), target.as_str()), (names(&["Layout1", "Layout2"]).as_slice(), "Layout1"));
        // One left: it becomes the target, so the dialog's single sheet is what OK plots.
        let (mut sheets, mut target) = (names(&["Gone", "Layout2"]), "Layout1".to_string());
        assert!(sync_sheets(&mut sheets, &mut target, &t, "Layout1"));
        assert_eq!((sheets, target.as_str()), (names(&["Layout2"]), "Layout2"));
        // None left: the target alone.
        let (mut sheets, mut target) = (names(&["Gone", "Also gone"]), "Layout1".to_string());
        assert!(!sync_sheets(&mut sheets, &mut target, &t, "Layout1"));
        assert_eq!((sheets, target.as_str()), (names(&["Layout1"]), "Layout1"));
    }
    /// Ticking keeps tab order and leaves at least one sheet.
    #[test]
    fn ticking_sheets_keeps_tab_order_and_at_least_one() {
        let t = targets();
        let mut sheets = vec!["Layout2".to_string()];
        toggle_sheet(&mut sheets, &t, "Model", true);
        toggle_sheet(&mut sheets, &t, "Sheet 3", true);
        assert_eq!(sheets, ["Model", "Layout2", "Sheet 3"], "tab order, not the order they were ticked");
        toggle_sheet(&mut sheets, &t, "Layout2", false);
        assert_eq!(sheets, ["Model", "Sheet 3"]);
        toggle_sheet(&mut sheets, &t, "Model", false);
        toggle_sheet(&mut sheets, &t, "Sheet 3", false);
        assert_eq!(sheets, ["Sheet 3"], "the last sheet can't be unticked");
        toggle_sheet(&mut sheets, &t, "Nope", true);
        assert_eq!(sheets, ["Sheet 3"], "an unknown name changes nothing");
    }

    /// Several sheets plot with no page overrides, so each uses its own page setup.
    #[test]
    fn several_sheets_plot_with_their_own_page_setups_into_one_pdf() {
        let p = sheets_params(&["Layout1".to_string(), "Layout2".to_string()]);
        assert_eq!(p, json!({ "layouts": ["Layout1", "Layout2"], "device": "None" }));
        // No page overrides: each sheet keeps its paper, orientation, style table and lineweights.
        for k in ["paper", "width", "height", "landscape", "plotStyleTable", "lineweights", "plotTransparency", "fit"] {
            assert!(p.get(k).is_none(), "{k} would apply to every sheet");
        }
    }

    /// What the dialog sends for several sheets is accepted by `plot` and makes one PDF with a page
    /// for each, so the dialog and the engine agree on the parameters.
    #[test]
    fn the_engine_plots_what_the_dialog_sends_for_several_sheets() {
        // Any plotter will do: the point is that `plot` takes the parameters, not what it draws.
        cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
            read: |_, _| Err("no reader in tests".into()),
            write: |_, _| Err("no writer in tests".into()),
            plot: Some(|_, _, _| Ok(b"%PDF-1.4".to_vec())),
        });
        let mut app = crate::CadApp::new(cadcraft_engine::Session::default(), crate::Services::default());
        for n in ["SheetA", "SheetB"] {
            app.run("layout.new", json!({ "name": n })).unwrap();
        }
        let names: Vec<String> = app.session.doc().unwrap().layouts.iter().map(|l| l.name.clone()).collect();
        assert!(names.len() >= 2, "the test needs two layouts: {names:?}");
        let r = app.session.execute("plot", &sheets_params(&names[..2])).expect("plot with the dialog's parameters");
        assert_eq!(r["pages"], 2, "{r}");
    }

    /// The summary names each sheet's paper and style table.
    #[test]
    fn the_summary_names_each_sheets_paper_and_style() {
        let mut app = crate::CadApp::new(cadcraft_engine::Session::default(), crate::Services::default());
        app.run("pagesetup", json!({ "layout": "Layout1", "paper": "A3", "plotStyleTable": "monochrome.ctb" })).unwrap();
        let d = app.session.doc().unwrap();
        let line = sheet_summary(d, "Layout1");
        assert!(line.starts_with("Layout1: ") && line.contains("A3") && line.ends_with("monochrome.ctb"), "{line}");
        assert!(sheet_summary(d, "Model").starts_with("Model: "));
        // In another language, the Model tab, the orientation and "None" read as on the rest of the dialog.
        crate::i18n::with_language("pt-BR", || {
            let line = sheet_summary(d, "Model");
            assert!(line.starts_with("Modelo: ") && line.ends_with(" · Nenhum"), "{line}");
            assert!(line.contains(" · Paisagem · ") || line.contains(" · Retrato · "), "{line}");
        });
    }
}

#[cfg(test)]
mod page_setup_selection_tests {
    use super::*;

    const ORDER: [&str; 5] = ["Layout1", "Layout2", "Sheet 3", "Sheet 4", "Sheet 5"];

    /// Modifier keys for a click.
    fn mods(shift: bool, command: bool) -> egui::Modifiers {
        egui::Modifiers { shift, command, ..Default::default() }
    }

    /// Ctrl alone counts like Cmd, as some key events set only `ctrl`.
    #[test]
    fn ctrl_alone_counts_like_command() {
        // Synthetic and some platforms' key events set `ctrl` without `command`.
        let ctrl = egui::Modifiers { ctrl: true, ..Default::default() };
        let (mut picked, mut sel) = (vec!["Layout1".to_string()], "Layout1".to_string());
        let mut anchor = sel.clone();
        click_layout(&mut picked, &mut sel, &mut anchor, &ORDER, "Sheet 3", ctrl);
        assert_eq!(picked, ["Layout1", "Sheet 3"]);
    }

    /// A click on layout `name` with modifiers `m`.
    fn click(picked: &mut Vec<String>, sel: &mut String, anchor: &mut String, name: &str, m: egui::Modifiers) {
        click_layout(picked, sel, anchor, &ORDER, name, m);
    }

    /// Plain, Ctrl and Shift clicks pick one, toggle, and take a range.
    #[test]
    fn click_picks_one_ctrl_toggles_shift_takes_a_range() {
        let (mut picked, mut sel) = (vec!["Layout1".to_string()], "Layout1".to_string());
        let mut anchor = sel.clone();
        click(&mut picked, &mut sel, &mut anchor, "Sheet 3", mods(false, false));
        assert_eq!((picked.as_slice(), sel.as_str()), (&["Sheet 3".to_string()][..], "Sheet 3"));
        // Ctrl adds and shows the one just added.
        click(&mut picked, &mut sel, &mut anchor, "Layout1", mods(false, true));
        click(&mut picked, &mut sel, &mut anchor, "Sheet 5", mods(false, true));
        assert_eq!(picked, ["Sheet 3", "Layout1", "Sheet 5"]);
        assert_eq!(sel, "Sheet 5");
        // Ctrl on a picked layout removes it; the shown one moves to another picked.
        click(&mut picked, &mut sel, &mut anchor, "Sheet 5", mods(false, true));
        assert_eq!((picked.as_slice(), sel.as_str()), (&["Sheet 3".to_string(), "Layout1".to_string()][..], "Layout1"));
        // The last picked layout can't be removed.
        click(&mut picked, &mut sel, &mut anchor, "Layout1", mods(false, true));
        click(&mut picked, &mut sel, &mut anchor, "Sheet 3", mods(false, true));
        assert_eq!(picked, ["Sheet 3"], "{picked:?}");
        // Shift takes the range from the shown layout, in tab order, whichever way it goes.
        click(&mut picked, &mut sel, &mut anchor, "Sheet 5", mods(true, false));
        assert_eq!(picked, ["Sheet 3", "Sheet 4", "Sheet 5"]);
        click(&mut picked, &mut sel, &mut anchor, "Layout2", mods(true, false));
        assert_eq!(picked, ["Layout2", "Sheet 3"], "from the layout last clicked without Shift (Sheet 3) back to Layout2");
        // The layout clicked last is the one shown, and the next range still starts at Sheet 3.
        assert_eq!(sel, "Layout2");
        click(&mut picked, &mut sel, &mut anchor, "Sheet 4", mods(true, false));
        assert_eq!((picked.as_slice(), sel.as_str()), (&["Sheet 3".to_string(), "Sheet 4".to_string()][..], "Sheet 4"));
    }

    /// A change for several picked layouts is one `pagesetup` with `layouts`.
    #[test]
    fn a_change_goes_to_all_picked_layouts_in_one_command() {
        let one = pagesetup_change(&["Layout1".to_string()], "Layout1", "paper", json!("A3"));
        assert_eq!(one, json!({ "layout": "Layout1", "paper": "A3" }));
        let many = pagesetup_change(&["Layout1".to_string(), "Sheet 3".to_string()], "Sheet 3", "plotStyleTable", json!("monochrome.ctb"));
        assert_eq!(many, json!({ "layouts": ["Layout1", "Sheet 3"], "plotStyleTable": "monochrome.ctb" }));
        // And the engine takes exactly that.
        let mut app = crate::CadApp::new(cadcraft_engine::Session::default(), crate::Services::default());
        app.run("layout.new", json!({ "name": "Sheet 3" })).unwrap();
        app.run("pagesetup", many).unwrap();
        let d = app.session.doc().unwrap();
        assert_eq!(d.layout("Layout1").map(|l| l.page.plot_style_table.as_str()), Some("monochrome.ctb"));
        assert_eq!(d.layout("Sheet 3").map(|l| l.page.plot_style_table.as_str()), Some("monochrome.ctb"));
        assert_ne!(d.layout("Layout2").map(|l| l.page.plot_style_table.as_str()), Some("monochrome.ctb"), "an unpicked layout is untouched");
    }
}
