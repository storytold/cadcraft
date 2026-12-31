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
use craft::ui::display::{Shade, Spinner, Text};
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, TextField};
use egui::{Align2, Color32, FontId, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};

use crate::parametric::expr_field;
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
    // Another drawing shown starts the selection again: its layouts are not the ones picked.
    if temp::<Option<u64>>(ctx, "pagesetup_origin") != Some(uid) {
        ctx.data_mut(|d| {
            d.remove::<String>(egui::Id::unique("pagesetup_sel"));
            d.remove::<Vec<String>>(egui::Id::unique("pagesetup_picked"));
        });
        set_temp(ctx, "pagesetup_origin", uid);
    }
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
                // Layout plotting always prints the whole sheet, so only that area is offered.
                let unit_mm = cadcraft_render::paper::page_unit_mm(d, page);
                let rows = PageRows {
                    device: true,
                    paper: true,
                    orientation: true,
                    areas: &["layout"],
                    fit: true,
                    scale: Some(unit_mm),
                    center: true,
                    lineweights: true,
                    plot_transparency: true,
                    plot_style_table: true,
                    paper_mm: Some(unit_mm == 1.0),
                    labels: PageRowLabels::PageSetup,
                    unit_mm,
                    svg_at_one: svg_plots_at_one(d, name, page, &choices.devices),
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
    paper: bool,
    orientation: bool,
    /// Plot area choices (`plotArea` values).
    areas: &'static [&'static str],
    fit: bool,
    /// Millimetres per paper unit of the scale, or `None` to hide its rows (a layout in the Plot
    /// dialog plots at its page setup's scale).
    scale: Option<f64>,
    center: bool,
    lineweights: bool,
    plot_transparency: bool,
    plot_style_table: bool,
    /// Effective paper units (`Some(true)` = millimetres, `Some(false)` = inches) for the layout's
    /// page setup, or `None` to hide the row (the Plot dialog).
    paper_mm: Option<bool>,
    labels: PageRowLabels,
    /// Millimetres per unit of a custom sheet's width and height fields: the layout's paper units,
    /// millimetres on Model (a custom Model sheet is a millimetre sheet).
    unit_mm: f64,
    /// Say that the fit and the scale do nothing ([`svg_plots_at_one`]).
    svg_at_one: bool,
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

#[derive(Clone, Copy)]
enum PageRowLabels {
    PageSetup,
    PlotDialog,
}

/// The devices, plot style tables and scales the page-setup rows offer.
struct PageChoices {
    devices: std::sync::Arc<Vec<cadcraft_doc::PlotterConfig>>,
    styles: Vec<String>,
    scales: Vec<cadcraft_doc::AnnoScale>,
}

impl PageChoices {
    /// The devices and plot style tables the page setup controls offer now.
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

/// A page setup's plot style table, or `"None"`.
fn style_label(page: &cadcraft_doc::PageSetup) -> &str {
    if cadcraft_doc::no_plot_style_table(&page.plot_style_table) { "None" } else { page.plot_style_table.as_str() }
}

/// The translated name of a plot area (`layout`, `extents`, …).
fn area_label(a: &str) -> &str {
    match a {
        "layout" => crate::tl!("Layout"),
        "extents" => crate::tl!("Extents"),
        "display" => crate::tl!("Display"),
        "limits" => crate::tl!("Limits"),
        "window" => crate::tl!("Window"),
        other => other,
    }
}

/// A tab as the Plot dialog shows it: "Model" in the interface language, a layout by its name.
fn tab_label(name: &str) -> &str {
    if name == "Model" { crate::tl!("Model") } else { name }
}

/// A device or plot style table name as shown: "None" in the interface language.
fn shown_label(name: &str) -> &str {
    if name == "None" { crate::tl!("None") } else { name }
}

/// A device as the device lists show it: the operating system's default printer says so.
fn device_name(dev: &cadcraft_doc::PlotterConfig) -> String {
    if dev.system_default { crate::tf!("{name} (default)", name = dev.name) } else { dev.name.clone() }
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
        change = device_row(ui, salt, page, rows, choices, force);
    }
    let mut typed = None;
    if rows.paper {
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
        typed = if custom { size_rows(ui, page, rows.unit_mm, ids) } else { None };
    }
    if rows.orientation {
        change = orientation_row(ui, page, rows, force).or(change);
    }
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
    if !rows.areas.is_empty() {
        let caption = match rows.labels {
            PageRowLabels::PageSetup => crate::tl!("Plot area"),
            PageRowLabels::PlotDialog => crate::tl!("What to plot"),
        };
        let label = Text::new(caption).show(ui);
        let areas = rows.areas.iter().map(|a| Entry::new(a.to_string(), area_label(a).to_owned())).collect::<Vec<_>>();
        let area = crate::framework::select(caption, Bind::given(page.plot_area.clone()), &areas)
            .id(salt.with("area"))
            .enabled(areas.len() > 1)
            .unlisted_label(area_label(&page.plot_area).to_owned())
            .show(ui);
        area.response.labelled_by(label.id);
        if let Some(value) = area.events.committed()
            && (force || value != &page.plot_area)
        {
            change = Some(("plotArea", json!(value)));
        }
        ui.end_row();
    }
    if rows.fit {
        Text::new("").show(ui);
        let mut fit = page.scale_to_fit;
        if Checkbox::new(Bind::bound(&mut fit)).label(crate::tl!("Fit to paper")).show(ui).response.changed() {
            change = Some(("scaleToFit", json!(fit)));
        }
        ui.end_row();
    }
    if let Some((center, offset_mm, supported)) = placement {
        Text::new("").show(ui);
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
    if let Some(unit_mm) = rows.scale
        && let Some(v) = plot_scale::rows(ui, salt, (page.scale, unit_mm), &choices.scales, !page.scale_to_fit, force)
    {
        change = Some(("scale", json!(v)));
    }
    if rows.svg_at_one {
        Text::new("").show(ui);
        let note = Text::new(svg_at_one_note()).shade(Shade::Muted).show(ui);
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
    change = option_rows(ui, salt, page, rows, choices, force).or(change);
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

/// The device row of [`page_rows`].
fn device_row(
    ui: &mut egui::Ui,
    salt: egui::Id,
    page: &cadcraft_doc::PageSetup,
    rows: &PageRows,
    choices: &PageChoices,
    force: bool,
) -> Option<(&'static str, Value)> {
    let mut change = None;
    let device = choices.devices.iter().find(|dv| dv.name.eq_ignore_ascii_case(&page.device));
    let caption = match rows.labels {
        PageRowLabels::PageSetup => crate::tl!("Printer/plotter"),
        PageRowLabels::PlotDialog => crate::tl!("Name"),
    };
    let label = Text::new(caption).show(ui);
    let mut devices = vec![Entry::new("None".to_owned(), crate::tl!("None")).description(crate::tl!("PDF on the paper chosen below"))];
    devices.extend(choices.devices.iter().map(|dev| {
        Entry::new(dev.name.clone(), device_name(dev)).description(format!("{} ({})", dev.description, dev.output.as_str().to_uppercase()))
    }));
    let selected = device.map_or_else(|| device_label(page).to_owned(), |d| d.name.clone());
    let printer = crate::framework::select(caption, Bind::given(selected.clone()), &devices)
        .id(salt.with("device"))
        .unlisted_label(shown_label(&selected).to_owned())
        .show(ui);
    printer.response.labelled_by(label.id);
    if let Some(name) = printer.events.committed()
        && (force || !name.eq_ignore_ascii_case(&selected))
    {
        change = Some(("device", json!(name)));
    }
    ui.end_row();
    change
}

/// The orientation row of [`page_rows`]. The Plot dialog's sections already say what these rows are,
/// and are narrower, so there it has no label.
fn orientation_row(ui: &mut egui::Ui, page: &cadcraft_doc::PageSetup, rows: &PageRows, force: bool) -> Option<(&'static str, Value)> {
    let bare = matches!(rows.labels, PageRowLabels::PlotDialog);
    let mut change = None;
    if !bare {
        Text::new(crate::tl!("Orientation")).show(ui);
    }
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
    change
}

/// The last of [`page_rows`]: lineweights, transparency and the plot style table.
fn option_rows(
    ui: &mut egui::Ui,
    salt: egui::Id,
    page: &cadcraft_doc::PageSetup,
    rows: &PageRows,
    choices: &PageChoices,
    force: bool,
) -> Option<(&'static str, Value)> {
    let bare = matches!(rows.labels, PageRowLabels::PlotDialog);
    let mut change = None;
    if rows.lineweights {
        if !bare {
            Text::new("").show(ui);
        }
        let mut lw = page.lineweights;
        if Checkbox::new(Bind::bound(&mut lw)).label(crate::tl!("Plot object lineweights")).show(ui).response.changed() {
            change = Some(("lineweights", json!(lw)));
        }
        ui.end_row();
    }
    if rows.plot_transparency {
        if !bare {
            Text::new("").show(ui);
        }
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
    }
    if rows.plot_style_table {
        let label = Text::new(crate::tl!("Plot style table")).show(ui);
        if bare {
            ui.end_row();
        }
        Row::new().show(ui, |ui, _| {
            let mut tables = vec![Entry::new("None".to_owned(), crate::tl!("None"))];
            tables.extend(choices.styles.iter().map(|n| Entry::new(n.clone(), n.clone())));
            let current = choices
                .styles
                .iter()
                .find(|n| n.eq_ignore_ascii_case(&page.plot_style_table))
                .cloned()
                .unwrap_or_else(|| style_label(page).to_owned());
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
    }
    change
}

/// Apply a [`page_rows`] change to a page setup held by a dialog.
/// Device and paper changes follow PAGESETUP's rules (`plotters::page_device`): a device brings
/// its papers, orientation and printable areas. The dialog offers only listed devices, so it
/// never waits for the system printers.
fn apply_page_change(page: &mut cadcraft_doc::PageSetup, key: &str, v: &Value) {
    use cadcraft_engine::cmd::plotters::page_device_listed as page_device;
    match key {
        "device" => {
            let had_device = device_label(page) != "None";
            let _ = page_device("plot", &json!({ "device": v }), page);
            // No device: the previous device's printable area no longer applies, so the page
            // takes the no-device margins and, for a standard paper, its size.
            if had_device && device_label(page) == "None" {
                page.margins_mm = cadcraft_doc::PageSetup::default().margins_mm;
                if let Some(ps) = cadcraft_render::paper_size(&page.paper) {
                    page.paper = ps.name.into();
                    page.width_mm = ps.width_mm;
                    page.height_mm = ps.height_mm;
                }
            }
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
        (st.window, st.twist) = ([a.x, a.y, b.x, b.y], twist);
        st.page.plot_area = "window".into();
        set_temp(ctx, "plot_state", st);
    }
}

/// Set a flag the Plot dialog reads (see [`PLOT_NOW`]).
pub(crate) fn set_flag(ctx: &egui::Context, id: &str, on: bool) {
    set_temp(ctx, id, on);
}

/// Plot areas for model space (a layout always plots its sheet).
const MODEL_AREAS: &[&str] = &["extents", "display", "limits", "window"];

/// The drawing the Plot dialog plots: the drawing shown (its session uid) and, while the Block
/// Editor is open on it, the block being edited (the editor's drawing is the one shown then).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlotDrawing {
    uid: u64,
    block: Option<String>,
}

/// The drawing shown, as the Plot dialog and its preview know it.
pub(crate) fn plot_drawing(app: &CadApp) -> PlotDrawing {
    app.session.state().map(|s| PlotDrawing { uid: s.uid, block: s.block_editor().map(str::to_string) }).unwrap_or_default()
}

/// The Plot dialog's settings until OK.
#[derive(Clone, PartialEq)]
struct PlotState {
    generation: u32,
    /// Opened by Export to PDF: it asks for no printer and writes a PDF file.
    export: bool,
    /// The drawing these settings are for: another drawing shown, or the Block Editor entered
    /// or left, starts over.
    drawing: PlotDrawing,
    /// "Model" or a layout name.
    target: String,
    /// The sheets OK plots, in tab order (`target` alone, until others are ticked). With several,
    /// they go into one PDF, each with its own page setup.
    sheets: Vec<String>,
    page: cadcraft_doc::PageSetup,
    /// The paper was chosen here, so a printer chosen after it does not bring its own default.
    paper_chosen: bool,
    /// Plot area "window" corners in drawing units: [x1, y1, x2, y2].
    window: [f64; 4],
    /// The twist (radians) of the view `window` was taken in: the plot keeps it (#3401).
    twist: f64,
    /// Copies a system printer prints.
    copies: u32,
    /// With a system printer: write the plot's PDF to a file too ("Plot to file").
    to_file: bool,
    /// Plot with the plot style table (off: as if there were none, the table kept).
    with_styles: bool,
    /// Plot a stamp (drawing, sheet, date, device, paper, scale) at the sheet's corner.
    stamp: bool,
    /// OK also saves these settings in the layout's page setup.
    save_to_layout: bool,
    /// Model-space placement; stays outside PageSetup so layouts keep their existing behavior.
    center: bool,
    offset_mm: [f64; 2],
}

impl PlotState {
    /// The dialog's settings for `target` on `page`: one sheet, centred, one copy, plot styles on.
    fn new(generation: u32, target: String, page: cadcraft_doc::PageSetup, window: [f64; 4]) -> PlotState {
        PlotState {
            generation,
            export: false,
            drawing: PlotDrawing::default(),
            sheets: vec![target.clone()],
            target,
            page,
            paper_chosen: false,
            window,
            twist: 0.0,
            copies: 1,
            to_file: false,
            with_styles: true,
            stamp: false,
            save_to_layout: false,
            center: true,
            offset_mm: [0.0, 0.0],
        }
    }

    /// Apply a [`page_rows`] change. Model has no sheet of its own, only the one the dialog starts
    /// with, so a printer chosen for it brings its default paper (`devices` are the listed ones)
    /// unless a paper was chosen here. A layout keeps its sheet when the printer has it.
    fn change(&mut self, key: &str, v: &Value, devices: &[cadcraft_doc::PlotterConfig]) {
        apply_page_change(&mut self.page, key, v);
        match key {
            "paper" | "size" => self.paper_chosen = true,
            "device" if self.target == "Model" && !self.paper_chosen => {
                let printer = devices.iter().find(|dv| dv.system && dv.name.eq_ignore_ascii_case(&self.page.device));
                if let Some(paper) = printer.and_then(|dv| dv.paper(&dv.default_paper)) {
                    apply_page_change(&mut self.page, "paper", &json!(paper.name));
                }
            }
            _ => {}
        }
    }
}

/// The plot stamp the dialog asks for: the drawing, the sheet, the date and time (UTC), the
/// device, the paper and the scale. `page` names the device and paper (the preview plots the same
/// sheet to an image); without one, the engine and the plotter fill them in for each sheet, and
/// always the drawing, the sheet and the scale.
fn stamp_template(page: Option<&cadcraft_doc::PageSetup>) -> String {
    let secs = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // A name is copied into the template with its braces doubled, so it is never filled as a field.
    let (device, paper) = match page {
        Some(p) => ((if device_label(p) == "None" { "CADCraft PDF" } else { p.device.as_str() }).replace('{', "{{"), p.paper.replace('{', "{{")),
        None => ("{device}".to_string(), "{paper}".to_string()),
    };
    format!("{{drawing}}, {{layout}}, {} UTC, {device}, {paper}, {{scale}}", crate::autosave::utc(secs))
}

/// The page setup a plot of `target` starts from: the layout's, or model-space defaults (fitted
/// extents on A4 in metric drawings, ANSI A otherwise).
fn plot_page(d: &cadcraft_doc::Drawing, target: &str) -> cadcraft_doc::PageSetup {
    if let Some(l) = d.layouts.iter().find(|l| l.name == target) {
        let mut page = l.page.clone();
        page.plot_area = "layout".into();
        return page;
    }
    // Model remembers only its plot style table.
    let plot_style_table = d.model_page.as_ref().map(|m| m.plot_style_table.clone()).unwrap_or_default();
    let mut page = cadcraft_doc::PageSetup { plot_area: "extents".into(), scale_to_fit: true, plot_style_table, ..Default::default() };
    if cadcraft_render::paper::metric_length_unit(d)
        && let Some(a4) = cadcraft_render::paper_size("A4")
    {
        page.paper = a4.name.into();
        page.width_mm = a4.width_mm;
        page.height_mm = a4.height_mm;
    }
    page
}

/// [`plot_page`], and for Export to PDF as `exportpdf` alone plots it, on the sheet as it is: the
/// layout's device, which the dialog does not show, has no say in the papers. The area is the saved
/// window or extents, if any, and Fit to paper counts only for those, not for a whole sheet.
fn start_page(d: &cadcraft_doc::Drawing, target: &str, export: bool) -> cadcraft_doc::PageSetup {
    let mut page = plot_page(d, target);
    if export && let Some(l) = d.layouts.iter().find(|l| l.name == target) {
        let saved = cadcraft_render::paper::saved_plot(&l.page);
        page.device.clear();
        page.scale_to_fit = saved.fit;
        if saved.window.is_some() || l.page.plot_area.eq_ignore_ascii_case("extents") {
            page.plot_area = l.page.plot_area.to_ascii_lowercase();
        }
    }
    page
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

/// The sheet's own paper when `device` lists papers but not that one, so the plot is on
/// `current` instead; `None` when the device has it, lists none, or the paper was chosen. A
/// standard size counts as one paper under each of its names ("A4", "ISO A4 (210.00 x 297.00 MM)").
fn paper_missing<'a>(device: Option<&cadcraft_doc::PlotterConfig>, own: &'a str, current: &str) -> Option<&'a str> {
    let same = |a: &str, b: &str| {
        let standard = |n: &str| cadcraft_render::paper_size(n).map(|p| p.name);
        a.eq_ignore_ascii_case(b) || standard(a).is_some_and(|n| standard(b) == Some(n))
    };
    let dev = device.filter(|dv| !dv.papers.is_empty())?;
    let has = |name: &str| dev.papers.iter().any(|p| same(&p.name, name));
    (!own.is_empty() && !same(own, current) && !has(own) && has(current)).then_some(own)
}

/// The `plot` parameters of the preview's image at `dpi`: with several sheets ticked those the
/// shown sheet plots with (and the stamp, on the PDF they go to), else the dialog's settings.
fn preview_params(st: &PlotState, dpi: f64) -> Value {
    if st.sheets.len() < 2 {
        return plot_params(st, Some(dpi));
    }
    let mut p = sheets_params(&[preview_target(st).to_string()]);
    if let Some(o) = p.as_object_mut() {
        o.insert("output".into(), json!("png"));
        o.insert("resolution".into(), json!(dpi));
        if st.stamp {
            o.insert("stamp".into(), json!(stamp_template(None).replace("{device}", "CADCraft PDF")));
        }
    }
    p
}

/// One line about a sheet's page setup for the summary shown with several sheets ticked.
fn sheet_summary(d: &cadcraft_doc::Drawing, name: &str) -> String {
    let page = plot_page(d, name);
    let orientation = if page.landscape { crate::tl!("Landscape") } else { crate::tl!("Portrait") };
    format!("{}: {} · {orientation} · {}", tab_label(name), page.paper, shown_label(style_label(&page)))
}

/// Preview only a sheet that OK will plot.
fn preview_target(st: &PlotState) -> &str {
    if st.sheets.len() > 1 && !st.sheets.contains(&st.target) { st.sheets.first().map(String::as_str).unwrap_or(&st.target) } else { &st.target }
}

/// Whether `layout`, plotted with the settings of `page`, goes to an SVG device that leaves out
/// their fit or scale: SVG draws the whole sheet in place, except over a saved plot window.
fn svg_plots_at_one(d: &cadcraft_doc::Drawing, layout: &str, page: &cadcraft_doc::PageSetup, devices: &[cadcraft_doc::PlotterConfig]) -> bool {
    use cadcraft_render::paper::saved_plot;
    let svg = devices.iter().any(|d| d.name.eq_ignore_ascii_case(page.device.trim()) && d.output.as_str() == "svg");
    let window = |page: &cadcraft_doc::PageSetup| saved_plot(page).window.is_some();
    // The Plot dialog's `page` has the plot area of the whole sheet: it plots over the layout's own
    // window only with the fit on.
    let windowed = window(page) || (page.scale_to_fit && d.layout(layout).is_some_and(|l| window(&l.page)));
    svg && !windowed && (page.scale_to_fit || saved_plot(page).scale.is_some())
}

/// What a dialog says when [`svg_plots_at_one`].
fn svg_at_one_note() -> &'static str {
    crate::tl!("SVG draws the sheet at 1:1: Fit to paper and the scale do not apply")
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
                o.insert("width".into(), json!(page.width_mm));
                o.insert("height".into(), json!(page.height_mm));
                o.insert("margins".into(), json!(page.margins_mm));
            }
            // A sheet of the user's own size goes by its size and margins: no paper has its name.
            None => {
                o.insert("device".into(), json!(if device { page.device.as_str() } else { "None" }));
                if cadcraft_engine::cmd::plotters::custom_paper(known, page) {
                    o.insert("width".into(), json!(page.width_mm));
                    o.insert("height".into(), json!(page.height_mm));
                    o.insert("margins".into(), json!(page.margins_mm));
                } else {
                    o.insert("paper".into(), json!(page.paper));
                }
            }
        }
        // Always sent, "None" included: left out, the layout's own table would apply to a plot
        // the dialog shows without one, and Model would plot with the one it remembers.
        o.insert("plotStyleTable".into(), json!(style_label(page)));
        // "Plot with plot styles" off plots without the table, and Model keeps the one it remembers.
        if !st.with_styles {
            o.insert("plotWithStyles".into(), json!(false));
        }
        // SVG plots draw no stamp, so neither does their preview.
        if st.stamp && output != "svg" {
            o.insert("stamp".into(), json!(stamp_template(Some(page))));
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
                // The dialog's scale is in the paper's units. Only a paper plotted by its name keeps
                // them: a device's and the preview's go by their size, in millimetres.
                let by_name = !device && o.contains_key("paper");
                let unit_mm = if by_name { 1.0 } else { cadcraft_render::paper::model_unit_mm(page) };
                o.insert("scale".into(), json!(page.scale * unit_mm));
            }
            if page.plot_area == "window" {
                let [x1, y1, x2, y2] = st.window;
                o.insert("window".into(), json!([[x1, y1], [x2, y2]]));
                o.insert("twist".into(), json!(st.twist.to_degrees()));
            }
        }
    }
    p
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
            // The margins as the dialog shows them: they turn with the sheet.
            o.insert("margins".into(), json!(st.page.margins_mm));
            // The layout's saved plot window and scale apply, unless Fit to paper is changed here.
            if st.page.scale_to_fit == own.scale_to_fit {
                o.remove("fit");
            } else if !st.page.scale_to_fit {
                // Files can store a scale of 0 beside Fit to paper.
                let scale = Some(st.page.scale).filter(|s| s.is_finite() && *s > 0.0);
                o.insert("scale".into(), json!(scale.unwrap_or(1.0)));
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
/// plot style table; a layout keeps the sheet as the dialog plots it.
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
        "margins": page.margins_mm,
    });
    if let Some(o) = params.as_object_mut() {
        // The device chosen here, then its paper. One this computer doesn't have (the printer of
        // whoever drew it, another program's `DWG To PDF.pc3`) is left out, so the layout keeps
        // it: `pagesetup` refuses its name. A sheet of the user's own size goes by its size (with
        // the margins above): no paper has its name.
        let device = device_label(page);
        let known = device == "None" || cadcraft_engine::cmd::plotters::find_device(device).is_some();
        if known {
            o.insert("device".into(), json!(device));
        }
        if custom_sheet(page) {
            // On a device unknown here the layout's own sheet sends no size, which would rename its
            // paper ("ISO full bleed A3 ...") to `User (...)`.
            let own = plot_page(d, &st.target);
            let sheet = |p: &cadcraft_doc::PageSetup| (p.paper.clone(), p.width_mm, p.height_mm);
            if known || sheet(page) != sheet(&own) {
                o.insert("width".into(), json!(page.width_mm));
                o.insert("height".into(), json!(page.height_mm));
            }
        } else {
            o.insert("paper".into(), json!(page.paper));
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
    egui::Id::unique(("plot", st.drawing.uid, st.target.as_str(), st.generation))
}

/// A titled, framed section of the Plot dialog.
fn plot_section(ui: &mut egui::Ui, heading: &str, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.take_available_width();
        Text::new(heading.to_owned()).role(TypeRole::BodyStrong).show(ui);
        ui.add_space(4.0);
        content(ui);
    });
}

/// No page-setup rows; a section turns on the ones it shows.
const NO_ROWS: PageRows = PageRows {
    device: false,
    paper: false,
    orientation: false,
    areas: &[],
    fit: false,
    scale: None,
    center: false,
    lineweights: false,
    plot_transparency: false,
    plot_style_table: false,
    paper_mm: None,
    labels: PageRowLabels::PlotDialog,
    unit_mm: 1.0,
    svg_at_one: false,
};

/// Where a plot on `device` goes, as the Plot dialog says it.
fn device_where(device: Option<&cadcraft_doc::PlotterConfig>) -> String {
    match device {
        Some(dv) if dv.system => crate::tl!("System printer").to_string(),
        Some(dv) => crate::tf!("File ({kind})", kind = dv.output.as_str().to_uppercase()),
        None => crate::tf!("File ({kind})", kind = "PDF"),
    }
}

/// The Plot dialog: what to plot (a layout, model space, or several sheets), on which device and
/// paper, at what scale and with which options. OK prints on a system printer (and, with "Plot to
/// file", writes the PDF too) or asks where to save the file (where the host has a file dialog),
/// then runs `plot` with those settings.
/// The Plot dialog's kept settings, if they are still the ones to show: from this opening of the
/// dialog (`generation`) and for this drawing. Settings kept for another drawing (shown since,
/// with layouts of the same names) are not this drawing's: the dialog starts again from its page
/// setup.
fn kept_plot_state(kept: Option<PlotState>, generation: u32, drawing: &PlotDrawing) -> Option<PlotState> {
    kept.filter(|s| s.generation == generation && s.drawing == *drawing)
}

/// The Plot dialog: what to plot, on which paper and at what scale; OK asks where to save the PDF
/// (where the host has a file dialog) and runs `plot` with those settings. For Export to PDF
/// (`export`) it offers no printer and runs `exportpdf`: no layout's page setup changes, and a plot
/// style table picked there is kept in the drawing as `plot` keeps it.
fn plot(app: &mut CadApp, ctx: &egui::Context, open: &mut bool, export: bool) -> Action {
    let t = Tokens::get();
    let drawing = plot_drawing(app);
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
    let active = app.session.layout_space().tab_name().to_string();
    let kept = kept_plot_state(temp::<PlotState>(ctx, "plot_state"), generation, &drawing).filter(|s| s.export == export);
    // Print... in a preview opened from here plots the settings it showed: only while they are
    // still the dialog's (the same opening, the same drawing), never a drawing's own page setup.
    if kept.is_none() {
        set_temp(ctx, PLOT_NOW, false);
    }
    let mut st = kept.unwrap_or_else(|| {
        let target = active.clone();
        let mut ext = d.extents(&cadcraft_doc::Space::Model);
        if ext.is_empty() {
            ext = cadcraft_geom::Bounds2::new(cadcraft_geom::Vec2::ZERO, cadcraft_geom::Vec2::new(12.0, 9.0));
        }
        // The extents as the model view shows them: in a turned view the window is square to the screen (#3401).
        let t = cadcraft_engine::cmd::plotters::view_twist(&app.session);
        let seen = cadcraft_geom::Bounds2::from_points(ext.corners().map(|p| p.rotate(t)));
        let (lo, hi) = (seen.min.rotate(-t), seen.max.rotate(-t));
        let page = start_page(d, &target, export);
        PlotState { export, drawing: drawing.clone(), twist: t, ..PlotState::new(generation, target, page, [lo.x, lo.y, hi.x, hi.y]) }
    });
    let before = st.clone();
    // Layouts deleted since the dialog was last open drop out of the ticked sheets.
    if sync_sheets(&mut st.sheets, &mut st.target, &targets, &active) {
        st.page = start_page(d, &st.target, export);
    }
    let model = st.target == "Model";
    let choices = PageChoices::new(ctx, d);
    let device = choices.devices.iter().find(|dv| dv.name.eq_ignore_ascii_case(&st.page.device)).cloned();
    let offset_supported = device.as_ref().is_none_or(|dev| dev.output.as_str() != "svg");
    let svg_at_one = !export && svg_plots_at_one(d, &st.target, &st.page, &choices.devices);
    // A system printer prints the plot; other devices write a file.
    let printer = device.as_ref().is_some_and(|dv| dv.system);
    let searching = cadcraft_engine::cmd::plotters::system_printers_pending();
    // While the system printers are still being listed, a device the page names may turn out a
    // printer (one not listed yet, or a user plotter a printer of the same name wins over): it
    // is neither printed nor saved to a file until that is known. A built-in device or a printer
    // already listed is known.
    let named = st.page.device.trim();
    let unresolved =
        searching && !named.is_empty() && !named.eq_ignore_ascii_case("None") && !printer && !cadcraft_engine::cmd::plotters::is_builtin(named);
    // Print... in a preview opened from here plots with these settings (once the device is known).
    let mut ok = temp::<bool>(ctx, PLOT_NOW) == Some(true);
    set_temp(ctx, PLOT_NOW, ok && unresolved);
    ok &= !unresolved;
    let (mut clicked, mut cancel, mut apply, mut pick, mut preview, mut refresh) = (false, false, false, false, false, false);
    let mut menu = None;
    // A new dialog, another sheet or another drawing starts without the text a size field held.
    let id = plot_salt(&st);
    let unit_mm = if model { 1.0 } else { cadcraft_render::paper::page_unit_mm(d, &st.page) };
    let title = if export { title.to_string() } else { crate::tf!("Plot - {layout}", layout = tab_label(&st.target)) };
    // The body can scroll when the sheet list is open. Keep the actions in
    // the dialog footer, using the current selection and paper size.
    let single = std::cell::Cell::new(st.sheets.len() == 1);
    // Two columns, or one under the other in a window too narrow for both.
    const LEFT: f32 = 700.0;
    const RIGHT: f32 = 300.0;
    let room = ctx.content_rect().width() - 48.0;
    let wide = room >= LEFT + RIGHT + 8.0;
    let left_width = room.clamp(420.0, LEFT);
    let right_width = if wide { RIGHT } else { left_width };
    let columns = if wide { egui::Layout::left_to_right(egui::Align::Min) } else { egui::Layout::top_down(egui::Align::Min) };
    let dialog = Dialog::new(title).opened(Bind::bound(open)).footer(|ui, _| {
        let sized = !size_invalid(ctx, id, unit_mm);
        Row::new().fill_width().show(ui, |ui, _| {
            preview |=
                Button::new(crate::tl!("Preview")).enabled(sized).tooltip(crate::tl!("The sheet as these settings plot it")).show(ui).clicked();
            // Model has no page setup of its own: it remembers only its plot style table. Several
            // sheets have no single setup to save, and Export to PDF keeps none: the papers it
            // offers may not be the ones the layout's printer has.
            if single.get() && !export {
                let hover = if model {
                    crate::tl!("Remember this plot style table for Model")
                } else {
                    crate::tl!("Save these settings in the layout's page setup")
                };
                apply |= Button::new(crate::tl!("Apply to Layout")).enabled(sized).tooltip(hover).show(ui).clicked();
            }
        });
        let why = if unresolved { crate::tl!("Looking for the system printers") } else { crate::tl!("Type a paper size first") };
        clicked |= Button::new(crate::tl!("OK")).enabled(!unresolved && sized).tooltip(TooltipSpec::new("").disabled_text(why)).show(ui).clicked();
        cancel |= Button::new(crate::tl!("Cancel")).show(ui).clicked();
    });
    crate::dialogs::placed_tool(ctx, egui::Id::unique("Plot"), dialog, |ui| {
        ui.with_layout(columns, |ui| {
            ui.allocate_ui_with_layout(vec2(left_width, 0.0), egui::Layout::top_down(egui::Align::Min), |left| {
                left.set_width(left_width);
                // The sheet whose tick was just clicked, or reached with Tab: its summary line is shown.
                let mut at = None;
                plot_section(left, crate::tl!("Page setup"), |ui| {
                    Grid::new(&[ColumnWidth::Content; 2]).fit(GridFit::Fixed).id_salt("plot_target").show(ui, |ui, _| {
                        Text::new(crate::tl!("Layout")).show(ui);
                        let layouts = targets.iter().map(|n| Entry::new(n.clone(), tab_label(n).to_owned())).collect::<Vec<_>>();
                        let layout = crate::framework::select(crate::tl!("Layout"), Bind::given(st.target.clone()), &layouts).show(ui);
                        if let Some(target) = layout.events.committed()
                            && (*target != st.target || st.sheets.len() > 1)
                        {
                            st.target.clone_from(target);
                            st.page = start_page(d, &st.target, export);
                            st.sheets = vec![st.target.clone()];
                        }
                    });
                    // Several sheets in one PDF: tick them here. Each plots with its own page setup.
                    let sheets_id = ui.scope_id().with("plot_several");
                    let (mut expanded, previous_count) = ui.data(|d| d.get_temp(sheets_id)).unwrap_or((st.sheets.len() > 1, 1_usize));
                    craft::ui::sections::Section::new(crate::tl!("Plot several sheets"))
                        .quiet_header()
                        .id(sheets_id)
                        .open(Bind::bound(&mut expanded))
                        .show(ui, |ui, _| {
                            Row::new().show(ui, |ui, _| {
                                if Button::new(crate::tl!("All layouts"))
                                    .tooltip(crate::tl!("Every layout, in tab order (not the Model tab)"))
                                    .show(ui)
                                    .clicked()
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
                                    let tick = Checkbox::new(Bind::bound(&mut on)).label(tab_label(n).to_owned()).show(ui).response;
                                    if tick.changed() || tick.gained_focus() {
                                        at = Some(n);
                                    }
                                    if tick.gained_focus() {
                                        tick.scroll_to_me(None);
                                    }
                                    if tick.changed() {
                                        toggle_sheet(&mut st.sheets, &targets, n, on);
                                        // The target stays one of the ticked sheets: the dialog edits and previews it.
                                        if sync_sheets(&mut st.sheets, &mut st.target, &targets, &active) {
                                            st.page = start_page(d, &st.target, export);
                                        }
                                    }
                                }
                            });
                        });
                    let count = st.sheets.len();
                    ui.data_mut(|d| d.insert_temp(sheets_id, (expanded, count)));
                    // The host measures the form from its last real pass. A new or changed
                    // sheet summary needs another pass before the dialog clips its buttons.
                    if count != previous_count {
                        ctx.request_discard("Plot sheet selection changed");
                    }
                });
                if st.sheets.len() > 1 {
                    plot_section(left, crate::tl!("Sheets"), |ui| {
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
                    });
                    return;
                }
                plot_section(left, if export { crate::tl!("Sheet") } else { crate::tl!("Printer/plotter") }, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            egui::Grid::new("plot_device_grid").num_columns(2).min_col_width(88.0).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                                let rows = PageRows { device: !export, paper: true, unit_mm, ..NO_ROWS };
                                if let Some((k, v)) = page_rows(ui, id, &st.page, &rows, &choices, None, false) {
                                    st.change(k, &v, &choices.devices);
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
                                // Export to PDF writes a PDF file: there is no device to describe.
                                if !export {
                                    Text::new(crate::tl!("Where")).show(ui);
                                    Text::new(device_where(device.as_ref())).show(ui);
                                    ui.end_row();
                                    Text::new(crate::tl!("Description")).show(ui);
                                    let about = device.as_ref().map_or(crate::tl!("PDF on the paper chosen below"), |dv| dv.description.as_str());
                                    Text::new(about.to_owned()).show(ui);
                                    ui.end_row();
                                }
                            });
                        });
                        ui.add_space(8.0);
                        sheet_sketch(ui, &st.page, &t);
                    });
                    // A device without the sheet's own paper puts it on another one: say so, as
                    // the plot would otherwise lose part of the sheet without a word. Model has no
                    // sheet of its own.
                    if !model && let Some(own) = paper_missing(device.as_ref(), &plot_page(d, &st.target).paper, &st.page.paper) {
                        Text::new(crate::tf!(
                            "This device has no {own}: the sheet is on {paper}. Tick Fit to paper or choose another paper.",
                            own = own,
                            paper = st.page.paper.as_str()
                        ))
                        .shade(Shade::Muted)
                        .show(ui);
                    }
                    if export {
                        return;
                    }
                    ui.horizontal(|ui| {
                        if printer {
                            Checkbox::new(Bind::bound(&mut st.to_file))
                                .label(crate::tl!("Plot to file"))
                                .tooltip(crate::tl!("Save the plot as a PDF file you choose after OK, instead of printing it"))
                                .show(ui);
                        } else {
                            Checkbox::new(Bind::given(true))
                                .label(crate::tl!("Plot to file"))
                                .enabled(false)
                                .tooltip(TooltipSpec::new("").disabled_text(crate::tl!("This device writes a file: OK asks where")))
                                .show(ui);
                        }
                        if searching {
                            Spinner::new().show(ui);
                            let shown = Text::new(crate::tl!("Looking for printers…")).shade(Shade::Muted).show(ui);
                            // Focus stays where it was, so the wait is announced.
                            ui.ctx().accesskit_node_builder(shown.id, |node| node.set_live(egui::accesskit::Live::Polite));
                        } else {
                            refresh = Button::new(crate::tl!("Refresh printers"))
                                .tooltip(crate::tl!("Ask the system for its printers again (a printer just added or switched on)"))
                                .show(ui)
                                .clicked();
                        }
                    });
                });
                plot_section(left, crate::tl!("Plot area"), |ui| {
                    egui::Grid::new("plot_area_grid").num_columns(2).min_col_width(112.0).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                        let labels = if export { PageRowLabels::PageSetup } else { PageRowLabels::PlotDialog };
                        let rows = PageRows { areas: if model { MODEL_AREAS } else { &["layout"] }, labels, ..NO_ROWS };
                        if let Some((k, v)) = page_rows(ui, id, &st.page, &rows, &choices, None, false) {
                            st.change(k, &v, &choices.devices);
                        }
                        if !(model && st.page.plot_area == "window") {
                            return;
                        }
                        for (i, label) in [(0, crate::tl!("First corner")), (2, crate::tl!("Opposite corner"))] {
                            Text::new(label.to_string()).show(ui);
                            Row::new().show(ui, |ui, _| {
                                for (j, axis) in ["X", "Y"].iter().enumerate() {
                                    let axis_label = Text::new((*axis).to_string()).show(ui);
                                    let k = i + j;
                                    if let Some(slot) = st.window.get_mut(k)
                                        && let Some(v) = num_field(ui, ("plot_window", k), *slot, Some(axis_label.id))
                                    {
                                        *slot = v;
                                    }
                                }
                            });
                            ui.end_row();
                        }
                        Text::new("").show(ui);
                        pick = Button::new(crate::tl!("Window <")).tooltip(crate::tl!("Pick the window's corners in the drawing")).show(ui).clicked();
                        ui.end_row();
                    });
                    if !(model && st.page.plot_area == "window") {
                        let note = if model { crate::tl!("Choose Window to set the corners") } else { crate::tl!("Layouts plot the whole sheet") };
                        Text::new(note).shade(Shade::Muted).show(ui);
                    }
                });
                // Side by side while both fit.
                let beside = model && left_width >= LEFT;
                let row = if beside { egui::Layout::left_to_right(egui::Align::Min) } else { egui::Layout::top_down(egui::Align::Min) };
                left.with_layout(row, |ui| {
                    let offset_width = if beside { 296.0 } else { left_width };
                    if model {
                        ui.allocate_ui_with_layout(vec2(offset_width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.set_width(offset_width);
                            plot_section(ui, crate::tl!("Plot offset"), |ui| {
                                Text::new(crate::tl!("Origin: printable area")).shade(Shade::Muted).show(ui);
                                egui::Grid::new("plot_offset_grid").num_columns(2).min_col_width(126.0).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
                                    let placement = Some((&mut st.center, &mut st.offset_mm, offset_supported));
                                    if let Some((k, v)) = page_rows(ui, id, &st.page, &NO_ROWS, &choices, placement, false) {
                                        st.change(k, &v, &choices.devices);
                                    }
                                });
                            });
                        });
                    }
                    ui.vertical(|ui| {
                        plot_section(ui, crate::tl!("Plot scale"), |ui| {
                            egui::Grid::new("plot_scale_grid").num_columns(2).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
                                let rows = PageRows {
                                    fit: true,
                                    // Model has no page setup: its paper says whether the scale is in inches.
                                    scale: model.then(|| cadcraft_render::paper::model_unit_mm(&st.page)),
                                    svg_at_one,
                                    ..NO_ROWS
                                };
                                if let Some((k, v)) = page_rows(ui, id, &st.page, &rows, &choices, None, false) {
                                    st.change(k, &v, &choices.devices);
                                }
                            });
                        });
                    });
                });
            });
            ui.allocate_ui_with_layout(vec2(right_width, 0.0), egui::Layout::top_down(egui::Align::Min), |right| {
                right.set_width(right_width);
                let several = st.sheets.len() > 1;
                plot_section(right, crate::tl!("Plot options"), |ui| {
                    if !several {
                        let rows = PageRows { plot_style_table: true, lineweights: true, plot_transparency: true, ..NO_ROWS };
                        if let Some((k, v)) = page_rows(ui, id, &st.page, &rows, &choices, None, false) {
                            if k == NEW_TABLE || k == EDIT_TABLE {
                                menu = Some((k, v));
                            } else {
                                st.change(k, &v, &choices.devices);
                            }
                        }
                        Checkbox::new(Bind::bound(&mut st.with_styles))
                            .label(crate::tl!("Plot with plot styles"))
                            .enabled(style_label(&st.page) != "None")
                            .tooltip(crate::tl!("Off: plot the objects' own colours and lineweights, keeping the table chosen above"))
                            .show(ui);
                    }
                    // Several sheets make a PDF; one sheet's SVG has no stamp.
                    Checkbox::new(Bind::bound(&mut st.stamp))
                        .label(crate::tl!("Plot stamp on"))
                        .enabled(several || offset_supported)
                        .tooltip(
                            TooltipSpec::new(crate::tl!(
                                "A line at the sheet's lower-left corner: drawing, layout, date and time (UTC), device, paper and scale"
                            ))
                            .disabled_text(crate::tl!("SVG plots have no plot stamp; choose a PDF or PNG device")),
                        )
                        .show(ui);
                    if !several && !model && !export {
                        Checkbox::new(Bind::bound(&mut st.save_to_layout))
                            .label(crate::tl!("Save changes to layout"))
                            .tooltip(crate::tl!("OK also saves these settings in the layout's page setup"))
                            .show(ui);
                    }
                });
                if !several {
                    plot_section(right, crate::tl!("Drawing orientation"), |ui| {
                        let rows = PageRows { orientation: true, ..NO_ROWS };
                        if let Some((k, v)) = page_rows(ui, id, &st.page, &rows, &choices, None, false) {
                            st.change(k, &v, &choices.devices);
                        }
                    });
                }
            });
        });
        single.set(st.sheets.len() == 1);
    });
    // Size edits can be committed or discarded in the same pass as a click.
    // A bad size also drops a pending Print from the preview.
    let sized = !size_invalid(ctx, id, unit_mm);
    if !sized {
        set_temp(ctx, PLOT_NOW, false);
    }
    // Print from the preview uses just the sheet it showed. A fresh click on
    // OK takes precedence and plots every ticked sheet.
    let from_preview = ok && !clicked;
    ok = sized && (ok || clicked);
    preview &= sized;
    let action = (apply && single.get() && sized).then(|| ("pagesetup", apply_params(d, &st)));
    set_temp(ctx, "plot_state", st.clone());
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
    if refresh {
        // Errors are echoed by `run`; the device list is read again on the next frame.
        let _ = app.run("plottermanager", json!({ "action": "refresh" }));
        ctx.data_mut(|m| m.remove::<(f64, std::sync::Arc<Vec<cadcraft_doc::PlotterConfig>>)>(egui::Id::unique("plot_devices")));
        ctx.request_repaint();
        return action;
    }
    if pick {
        // The dialog comes back with these settings and the picked window (`plot_window_resume`).
        *open = false;
        pick_plot_window(app, ctx);
        return action;
    }
    if preview {
        let request = preview_request(app, &st);
        crate::exchange::preview_plot(app, ctx, request);
        return action;
    }
    if ok {
        // With several ticked, each sheet plots with its own page setup, also the one of a preview.
        let several = st.sheets.len() > 1;
        let sheets = if from_preview { std::slice::from_ref(&st.target) } else { st.sheets.as_slice() };
        let cmd = plot_dialog(export);
        let what = if sheets.len() > 1 { crate::tf!("{n} sheets", n = sheets.len()) } else { st.target.clone() };
        // The device as it is now, not as the dialog's device list (kept a while) last saw it: a
        // printer listed since prints rather than asking for a file, and one gone since (a user
        // plotter of that name, say) asks for one. The file type follows that device too; a
        // printer's file ("Plot to file") is its PDF, and several sheets always make a PDF file.
        // The parameters follow that one lookup: a second could see a printer the first did not.
        let found = cadcraft_engine::cmd::plotters::find_device(&st.page.device);
        let mut params = match app.session.doc() {
            _ if several => sheets_params(sheets),
            Ok(d) if export => export_params(d, &st, None),
            _ => plot_params_for(&st, None, found.as_ref()),
        };
        if several
            && st.stamp
            && let Some(o) = params.as_object_mut()
        {
            o.insert("stamp".into(), json!(stamp_template(None)));
        }
        let printer = !several && found.as_ref().is_some_and(|d| d.system);
        let ext = if several { "pdf" } else { found.as_ref().filter(|d| !d.system).map_or("pdf", |d| d.output.as_str()) };
        // Also with one sheet left (a plot from the preview): a file name of an image format is
        // refused, as it is for the several sheets, rather than plotted as that image.
        if several && let Some(o) = params.as_object_mut() {
            o.insert("output".into(), json!("pdf"));
        }
        // "Plot to file" on a printer writes its PDF instead of printing, as a plot with a `path`
        // does: no job is sent.
        let printing = printer && !st.to_file;
        if printing && let Some(o) = params.as_object_mut() {
            o.insert("copies".into(), json!(st.copies.max(1)));
        }
        let job = PlotRun {
            what,
            printer: printing.then(|| st.page.device.clone()),
            // "Save changes to layout": the settings go into the page setup first (an undoable
            // step of its own); a refusal is echoed and the plot still runs with them.
            layout_setup: app.session.doc().ok().filter(|_| st.save_to_layout && !model && !several).map(|d| apply_params(d, &st)),
        };
        // A file to write: a file device's plot, or a printer's PDF with "Plot to file".
        if !printing && app.services.pick_save.is_some() {
            let title = app.session.state().map(|s| s.title.clone()).unwrap_or_default();
            let stem = std::path::Path::new(&title).file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.is_empty());
            let stem = stem.unwrap_or_else(|| "Drawing".into());
            let suggested = if export {
                format!("{stem}.{ext}")
            } else {
                format!("{stem}-{}.{ext}", if sheets.len() > 1 { "sheets" } else { st.target.as_str() })
            };
            // Cancelling the file dialog keeps the Plot dialog open with its settings.
            let _ = app.pick_then(Pick::Save(suggested), move |app, path| {
                let mut params = params;
                if let Some(o) = params.as_object_mut() {
                    o.insert("path".into(), json!(path));
                }
                run_plot(app, cmd, params, job);
                Ok(Value::Null)
            });
        } else if printer && !printing {
            // Without a file dialog a printer's plot has nowhere to go but the printer.
            app.session.echo(crate::tl!("There is no file dialog here: untick Plot to file to print."));
        } else {
            run_plot(app, cmd, params, job);
        }
    }
    action
}

/// What the Plot dialog's OK plots besides its parameters: what the message calls it, the system
/// printer it goes to, and the page setup to save in the layout first.
struct PlotRun {
    what: String,
    printer: Option<String>,
    layout_setup: Option<Value>,
}

/// Run `cmd` (`plot` or `exportpdf`, also the name of its dialog) with the Plot dialog's settings:
/// it closes, and opens again when the plot fails.
fn run_plot(app: &mut CadApp, cmd: &str, params: Value, job: PlotRun) {
    if app.ui.dialog.as_deref() == Some(cmd) {
        app.ui.dialog = None;
    }
    if let Some(setup) = job.layout_setup {
        let _ = app.run("pagesetup", setup);
    }
    let what = job.what;
    match app.run(cmd, params) {
        Ok(r) => {
            let job_id = r.get("job").and_then(Value::as_str).unwrap_or("?");
            let msg = match (r.get("path").and_then(Value::as_str), job.printer.as_deref()) {
                (_, Some(printer)) => crate::tf!("Sent {what} to {printer} (job {job})", what = what, printer = printer, job = job_id),
                (Some(path), None) => crate::tf!("Plotted {what} to {path}", what = what, path = path),
                (None, None) => crate::tf!("Plotted {what} ({bytes} bytes; there is no file dialog here)", what = what, bytes = r["bytes"]),
            };
            app.session.echo(msg);
        }
        // `run` already echoed the error; keep the dialog open to fix the settings.
        Err(_) => app.ui.dialog = Some(cmd.into()),
    }
}

/// The resolution (dpi) that draws a sheet about 1600 pixels on its long side: the preview's
/// starting image of the whole sheet.
fn preview_dpi(page: &cadcraft_doc::PageSetup) -> f64 {
    let long_in = page.width_mm.max(page.height_mm).max(1.0) / 25.4;
    (1600.0 / long_in).clamp(50.0, 300.0)
}

/// The caption of a preview of these settings: the sheet and its paper.
fn plot_caption(st: &PlotState) -> String {
    let mut info = format!("{} · {}", st.target, st.page.paper);
    if st.page.landscape {
        info.push_str(" · ");
        info.push_str(crate::tl!("landscape"));
    }
    info
}

/// A Plot Preview to show: the `plot` parameters of a PNG of the sheet, a caption, the sheet's
/// width and height in mm as plotted (the orientation applied; the parameters may leave the
/// size to the layout's page setup), and the drawing it is of.
#[derive(Clone)]
pub(crate) struct PreviewRequest {
    pub params: Value,
    pub info: String,
    pub sheet_mm: egui::Vec2,
    pub drawing: PlotDrawing,
    /// The dialog that asked for it (`plot` or `exportpdf`), which it goes back to.
    pub dialog: &'static str,
}

/// A page's sheet in mm as it plots: long side across when landscape.
fn sheet_mm(page: &cadcraft_doc::PageSetup) -> egui::Vec2 {
    let mm = |v: f64| if v.is_finite() && v > 0.0 { v as f32 } else { 210.0 };
    let (a, b) = (mm(page.width_mm), mm(page.height_mm));
    let (long, short) = (a.max(b), a.min(b));
    if page.landscape { vec2(long, short) } else { vec2(short, long) }
}

/// The preview of the Plot dialog's settings: with several sheets, the one shown (or the first)
/// as its own page setup plots it, the sheet's size from that page setup.
fn preview_request(app: &CadApp, st: &PlotState) -> PreviewRequest {
    let dialog = plot_dialog(st.export);
    let mut shown = st.clone();
    let several = st.sheets.len() > 1;
    if several {
        shown.target = preview_target(st).to_string();
        if let Ok(doc) = app.session.doc() {
            shown.page = plot_page(doc, &shown.target);
        }
    }
    let mut info = plot_caption(&shown);
    if several {
        info = if st.export {
            crate::tf!("{sheet} (exports only this sheet)", sheet = info)
        } else {
            crate::tf!("{sheet} (prints only this sheet)", sheet = info)
        };
    }
    let dpi = preview_dpi(&shown.page);
    let params = match app.session.doc() {
        Ok(d) if st.export && !several => export_params(d, &shown, Some(dpi)),
        _ => preview_params(&shown, dpi),
    };
    // The preview shows it, but not why the fit or the scale does nothing.
    let device = cadcraft_engine::cmd::plotters::find_device(&shown.page.device);
    if params.get("previewOf").is_some() && app.session.doc().is_ok_and(|d| svg_plots_at_one(d, &shown.target, &shown.page, device.as_slice())) {
        info = format!("{info} · {}", svg_at_one_note());
    }
    PreviewRequest { params, info, sheet_mm: sheet_mm(&shown.page), drawing: st.drawing.clone(), dialog }
}

/// The Plot Preview of the tab being shown: a PNG of its sheet as its page setup plots it (the
/// Plot dialog's starting settings, so the two previews agree).
pub(crate) fn current_preview(app: &CadApp) -> Result<PreviewRequest, String> {
    let d = app.session.doc().map_err(|e| e.to_string())?;
    let target = app.session.layout_space().tab_name().to_string();
    let page = plot_page(d, &target);
    let st = PlotState::new(0, target, page, [0.0; 4]);
    Ok(PreviewRequest {
        params: plot_params(&st, Some(preview_dpi(&st.page))),
        info: plot_caption(&st),
        sheet_mm: sheet_mm(&st.page),
        drawing: plot_drawing(app),
        dialog: plot_dialog(false),
    })
}

/// The sheet in the chosen orientation: a paper with its printable area, its width and height
/// dimensioned on the bottom and right edges.
fn sheet_sketch(ui: &mut egui::Ui, page: &cadcraft_doc::PageSetup, t: &Tokens) {
    const PAPER: Color32 = Color32::from_rgb(250, 250, 247);
    let (w, h) = if page.landscape { (page.height_mm, page.width_mm) } else { (page.width_mm, page.height_mm) };
    ui.vertical(|ui| {
        // The dimension lines and their labels take the space the sheet leaves on its bottom and right.
        let (rect, response) = ui.allocate_exact_size(vec2(140.0, 124.0), Sense::hover());
        // Screen readers get what the sketch shows: the sheet and its printable margins.
        let mm = |v: f64| format!("{v:.1}");
        let [ml, mb, mr, mt] = page.margins_mm.map(mm);
        let described = crate::tf!(
            "Sheet {w} × {h} mm, unprintable margins left {l}, bottom {b}, right {r}, top {t} mm",
            w = mm(w),
            h = mm(h),
            l = ml,
            b = mb,
            r = mr,
            t = mt
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, false, described.clone()));
        let area = egui::Rect::from_min_size(rect.min, rect.size() - vec2(30.0, 30.0));
        let k = (area.width() / w.max(1.0) as f32).min(area.height() / h.max(1.0) as f32);
        let sheet = egui::Rect::from_center_size(area.center(), vec2(w as f32 * k, h as f32 * k));
        let painter = ui.painter();
        painter.rect_filled(sheet.translate(vec2(2.0, 2.0)), 0.0, Color32::from_black_alpha(70));
        // The folded top-right corner is what makes it read as paper.
        let fold = sheet.width().min(sheet.height()) * 0.18;
        let (right, top) = (sheet.max.x, sheet.min.y);
        painter.add(egui::Shape::convex_polygon(
            vec![sheet.min, pos2(right - fold, top), pos2(right, top + fold), sheet.max, pos2(sheet.min.x, sheet.max.y)],
            PAPER,
            Stroke::new(1.0, t.border),
        ));
        painter.add(egui::Shape::convex_polygon(
            vec![pos2(right - fold, top), pos2(right - fold, top + fold), pos2(right, top + fold)],
            Color32::from_gray(222),
            Stroke::new(1.0, t.border),
        ));
        let [l, b, r, top_margin] = page.margins_mm.map(|m| m as f32 * k);
        let printable = egui::Rect::from_min_max(sheet.min + vec2(l, top_margin), sheet.max - vec2(r, b));
        if printable.is_positive() {
            painter.rect_stroke(printable, 0.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        }
        // Width along the bottom edge; height along the right edge, reading upwards.
        let dim = Stroke::new(1.0, t.text_dim);
        let font = FontId::proportional(11.0);
        let y = sheet.max.y + 10.0;
        painter.line_segment([pos2(sheet.min.x, y), pos2(sheet.max.x, y)], dim);
        for x in [sheet.min.x, sheet.max.x] {
            painter.line_segment([pos2(x, sheet.max.y + 2.0), pos2(x, y + 3.0)], dim);
        }
        dim_arrow(painter, pos2(sheet.min.x, y), vec2(1.0, 0.0), t.text_dim);
        dim_arrow(painter, pos2(sheet.max.x, y), vec2(-1.0, 0.0), t.text_dim);
        painter.text(pos2(sheet.center().x, y + 2.0), Align2::CENTER_TOP, format!("{w:.1} mm"), font.clone(), t.text_dim);
        let x = sheet.max.x + 10.0;
        painter.line_segment([pos2(x, sheet.min.y), pos2(x, sheet.max.y)], dim);
        for y in [sheet.min.y, sheet.max.y] {
            painter.line_segment([pos2(sheet.max.x + 2.0, y), pos2(x + 3.0, y)], dim);
        }
        dim_arrow(painter, pos2(x, sheet.min.y), vec2(0.0, 1.0), t.text_dim);
        dim_arrow(painter, pos2(x, sheet.max.y), vec2(0.0, -1.0), t.text_dim);
        // Rotated a quarter turn counter-clockwise about its top-left corner, so its centre lands beside the line.
        let galley = painter.layout_no_wrap(format!("{h:.1} mm"), font, t.text_dim);
        let (gw, gh) = (galley.size().x, galley.size().y);
        let mut label = egui::epaint::TextShape::new(pos2(x + 9.0 - gh / 2.0, sheet.center().y + gw / 2.0), galley, t.text_dim);
        label.angle = -std::f32::consts::FRAC_PI_2;
        painter.add(label);
    });
}

/// A filled arrowhead with its tip at `tip`, opening along `into` (the way from the tip into the dimension line).
fn dim_arrow(painter: &egui::Painter, tip: egui::Pos2, into: egui::Vec2, color: Color32) {
    let base = tip + into * 6.0;
    let side = vec2(-into.y, into.x) * 2.5;
    painter.add(egui::Shape::convex_polygon(vec![tip, base + side, base - side], color, Stroke::NONE));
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

    /// The Plot dialog's state for `target` in a new metric drawing.
    fn state(target: &str) -> PlotState {
        let d = cadcraft_doc::Drawing::new_metric();
        PlotState::new(0, target.into(), plot_page(&d, target), [0.0, 0.0, 10.0, 10.0])
    }

    #[test]
    fn no_device_output_and_preview_use_the_same_margins() {
        let mut st = state("Layout1");
        for paper in ["A4", "Custom paper"] {
            st.page.paper = paper.into();
            st.page.device = "None".into();
            st.page.margins_mm = [1.0, 2.0, 3.0, 4.0];
            assert_eq!(plot_params(&st, None)["margins"], plot_params(&st, Some(150.0))["margins"]);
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
    fn several_sheets_preview_only_a_selected_sheet_with_its_saved_setup() {
        let mut st = state("Model");
        st.sheets = vec!["Layout1".into(), "Layout2".into()];
        let params = preview_params(&st, 150.0);
        assert_eq!(params["layouts"], json!(["Layout1"]));
        assert!(params.get("width").is_none() && params.get("margins").is_none(), "inherit that sheet's setup as the final multi-sheet plot does");
        st.target = "Layout2".into();
        assert_eq!(preview_params(&st, 150.0)["layouts"], json!(["Layout2"]));
        assert!(params.get("stamp").is_none());
        st.stamp = true;
        let stamp = preview_params(&st, 150.0)["stamp"].as_str().unwrap().to_string();
        assert!(stamp.contains("CADCraft PDF") && stamp.contains("{paper}"), "the stamp OK sends, on the PDF: {stamp}");
    }

    /// Choosing a device gives the page one of its papers and printable areas, and the plot parameters name them.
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
        assert_eq!((p["device"].as_str(), p["paper"].as_str()), (Some("CADCraft PNG"), Some(st.page.paper.as_str())));
        assert_eq!(p["plotStyleTable"], json!("monochrome.ctb"));
        // The preview plots the same sheet to PNG, whatever the device.
        let q = plot_params(&st, Some(150.0));
        assert_eq!((q["output"].as_str(), q["device"].as_str()), (Some("png"), Some("None")));
        assert_eq!(q["width"].as_f64(), Some(st.page.width_mm));
        assert_eq!(q["margins"], json!(st.page.margins_mm));
        // Back to no device: a standard paper, no device sent.
        apply_page_change(&mut st.page, "device", &json!("None"));
        apply_page_change(&mut st.page, "paper", &json!("A3"));
        let p = plot_params(&st, None);
        let a3 = cadcraft_render::paper_size("A3").unwrap().name;
        assert_eq!((p["device"].as_str(), p["paper"].as_str()), (Some("None"), Some(a3)));
        // "None" is sent as such: left out, a layout's own table would plot and preview in a dialog
        // that shows none.
        apply_page_change(&mut st.page, "plotStyleTable", &json!("None"));
        assert_eq!(plot_params(&st, None)["plotStyleTable"], json!("None"));
        st.target = "Layout1".into();
        assert_eq!(plot_params(&st, None)["plotStyleTable"], json!("None"), "on a layout too");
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

    /// "Plot with plot styles" off plots without the table (kept in the dialog and by Model); "Plot stamp
    /// on" sends a stamp naming the drawing, sheet, date, device, paper and scale.
    #[test]
    fn plot_styles_switch_and_stamp_reach_the_plot() {
        let mut st = state("Model");
        apply_page_change(&mut st.page, "plotStyleTable", &json!("monochrome.ctb"));
        st.with_styles = false;
        assert_eq!(plot_params(&st, None)["plotWithStyles"], json!(false));
        assert_eq!(plot_params(&st, Some(150.0))["plotWithStyles"], json!(false), "the preview agrees");
        assert_eq!(st.page.plot_style_table, "monochrome.ctb", "the table is kept");
        st.with_styles = true;
        assert!(plot_params(&st, None).get("plotWithStyles").is_none());
        assert_eq!(plot_params(&st, None)["plotStyleTable"], json!("monochrome.ctb"));
        assert!(plot_params(&st, None).get("stamp").is_none());
        st.stamp = true;
        let stamp = plot_params(&st, None)["stamp"].as_str().unwrap().to_string();
        let paper = st.page.paper.clone();
        assert!(stamp.starts_with("{drawing}, {layout}, ") && stamp.ends_with(&format!(" UTC, CADCraft PDF, {paper}, {{scale}}")), "{stamp}");
        assert!(plot_params(&st, Some(150.0)).get("stamp").is_some(), "the preview shows the stamp too");
    }

    /// #2171 review (macOS): a device without the layout's paper is said to put the sheet on
    /// another; not when it has the paper, lists none, or the other paper was chosen.
    #[test]
    fn a_device_without_the_sheets_paper_is_named() {
        let paper = |name: &str| cadcraft_doc::DevicePaper { name: name.into(), ..Default::default() };
        let printer =
            cadcraft_doc::PlotterConfig { name: "Office".into(), system: true, papers: vec![paper("A4"), paper("Letter")], ..Default::default() };
        assert_eq!(paper_missing(Some(&printer), "A3", "A4"), Some("A3"));
        assert_eq!(paper_missing(Some(&printer), "a4", "A4"), None, "the same paper");
        let with_a3 = cadcraft_doc::PlotterConfig { papers: vec![paper("A3"), paper("A4")], ..printer.clone() };
        assert_eq!(paper_missing(Some(&with_a3), "A3", "A4"), None, "A4 was chosen over the sheet's A3");
        assert_eq!(paper_missing(None, "A3", "A4"), None, "no device lists no papers");
        // A printer names its papers its own way: they are the same sheets.
        let long = "ISO A4 (210.00 x 297.00 MM)";
        assert_eq!(paper_missing(Some(&printer), long, "Letter"), None, "the printer's A4 is that paper");
        assert_eq!(paper_missing(Some(&printer), "A3", long), Some("A3"));
    }

    /// Where a plot goes: a system printer prints, a file device writes its kind of file.
    #[test]
    fn printers_are_listed_and_described() {
        let mut dev = cadcraft_doc::PlotterConfig { name: "Office".into(), system: true, ..Default::default() };
        assert_eq!(device_where(Some(&dev)), "System printer");
        assert_eq!(device_name(&dev), "Office");
        dev.system_default = true;
        assert_ne!(device_name(&dev), "Office", "the default printer is marked");
        let png = cadcraft_engine::cmd::plotters::find_device("CADCraft PNG").unwrap();
        assert_eq!(device_where(Some(&png)), "File (PNG)");
        assert_eq!(device_where(None), "File (PDF)");
    }

    /// Review of #2171: a layout set up for a printer this computer doesn't have keeps that name;
    /// `pagesetup` would refuse it with everything else sent.
    #[test]
    fn apply_to_layout_leaves_a_device_not_found_here() {
        let mut session = Session::new();
        session.doc_mut().unwrap().layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page.device = "Far printer".into();
        let mut st = state("Layout1");
        st.page = plot_page(session.doc().unwrap(), "Layout1");
        st.page.lineweights = !st.page.lineweights;
        let apply = apply_params(session.doc().unwrap(), &st);
        session.execute("pagesetup", &apply).unwrap();
        let page = &session.doc().unwrap().layout("Layout1").unwrap().page;
        assert_eq!((page.device.as_str(), page.lineweights), ("Far printer", st.page.lineweights));
    }

    /// Apply to Layout sends the chosen device, plot style table and paper to the layout's page setup.
    #[test]
    fn apply_to_layout_saves_selected_device_and_plot_style() {
        let mut st = state("Layout1");
        apply_page_change(&mut st.page, "device", &json!("CADCraft PNG"));
        apply_page_change(&mut st.page, "plotStyleTable", &json!("monochrome.ctb"));

        let mut s = Session::new();
        let params = apply_params(s.doc().unwrap(), &st);
        assert_eq!(params["layout"], json!("Layout1"));
        assert_eq!(params["device"], json!("CADCraft PNG"));
        assert_eq!(params["paper"], json!(st.page.paper));
        assert_eq!(params["plotStyleTable"], json!("monochrome.ctb"));
        assert_eq!(params["margins"], json!(st.page.margins_mm));

        // Back to no device: the device's printable area is not saved with the layout.
        st.page.margins_mm = [1.0, 2.0, 3.0, 4.0];
        apply_page_change(&mut st.page, "device", &json!("None"));
        let params = apply_params(s.doc().unwrap(), &st);
        assert_eq!(params["device"], json!("None"));
        assert_eq!(params["margins"], json!(cadcraft_doc::PageSetup::default().margins_mm));
        s.execute("pagesetup", &params).unwrap();
        assert_eq!(plot_page(s.doc().unwrap(), "Layout1").margins_mm, cadcraft_doc::PageSetup::default().margins_mm);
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

    /// Settings kept for one drawing are not used for another drawing shown since, though both
    /// have layouts of the same names (#2171 review).
    #[test]
    fn the_plot_dialog_starts_over_for_another_drawing() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let first = plot_drawing(&app);
        let kept = PlotState { drawing: first.clone(), copies: 7, ..state("Layout1") };
        assert_eq!(kept_plot_state(Some(kept.clone()), 0, &first).map(|s| s.copies), Some(7), "kept for the same drawing");
        app.run("new", json!({})).unwrap();
        let second = plot_drawing(&app);
        assert_ne!(first, second);
        assert!(kept_plot_state(Some(kept), 0, &second).is_none(), "another drawing starts from its own page setup");
    }

    /// Entering the Block Editor shows another drawing (the block's) under the same drawing
    /// uid: settings kept before are not the editor's, nor the editor's the drawing's once it
    /// closes (#2171 review).
    #[test]
    fn the_plot_dialog_starts_over_in_and_out_of_the_block_editor() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let line = app.run("line", json!({ "points": [[10, 10], [12, 10]] })).unwrap()["handles"][0].clone();
        app.run("block", json!({ "name": "Door", "base": [10, 10], "handles": [line] })).unwrap();
        let outside = plot_drawing(&app);
        let kept = PlotState { drawing: outside.clone(), copies: 7, ..state("Model") };
        app.run("bedit", json!({ "name": "Door" })).unwrap();
        let editing = plot_drawing(&app);
        assert!(kept_plot_state(Some(kept.clone()), 0, &editing).is_none(), "the editor's drawing starts from its own setup");
        let in_editor = PlotState { drawing: editing, copies: 3, ..state("Model") };
        app.run("bclose", json!({ "save": false })).unwrap();
        assert_eq!(plot_drawing(&app), outside, "the drawing is shown again");
        assert!(kept_plot_state(Some(in_editor), 0, &outside).is_none(), "nor are the editor's settings the drawing's");
        assert_eq!(kept_plot_state(Some(kept), 0, &outside).map(|s| s.copies), Some(7));
    }

    /// The preview of several sheets leaves the size to the layout's page setup, and still
    /// knows the sheet's width as plotted, for drawing parts of it in detail (#2171 review).
    #[test]
    fn a_preview_of_several_sheets_knows_the_layouts_sheet_size() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.run("pagesetup", json!({ "layout": "Layout1", "paper": "A3", "landscape": true })).unwrap();
        let mut st = state("Layout1");
        st.sheets = vec!["Layout1".into(), "Model".into()];
        let request = preview_request(&app, &st);
        assert!(request.params.get("width").is_none(), "the layout's own setup plots: {}", request.params);
        assert!(request.sheet_mm.x > request.sheet_mm.y && request.sheet_mm.x > 400.0, "{:?}", request.sheet_mm);
    }

    /// Print... in a preview opened for one drawing plots the Plot dialog's settings while they
    /// are still for the drawing shown, and plots nothing once another drawing is shown (#2171
    /// review).
    #[test]
    fn print_from_a_preview_plots_only_the_dialogs_own_settings() {
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let a = asked.clone();
        let services = crate::Services {
            pick_save: Some(Box::new(move |name: &str| {
                a.borrow_mut().push(name.to_string());
                None
            })),
            ..crate::Services::default()
        };
        let mut app = CadApp::new(Session::new(), services);
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let frame = |app: &mut CadApp| {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 900.0))), ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                let mut open = true;
                plot(app, &ui.ctx().clone(), &mut open, false);
            });
            out.textures_delta.clear();
        };
        frame(&mut app);
        set_temp(&ctx, PLOT_NOW, true);
        frame(&mut app);
        assert_eq!(asked.borrow().len(), 1, "the dialog's settings plot: {:?}", asked.borrow());
        app.run("new", json!({})).unwrap();
        set_temp(&ctx, PLOT_NOW, true);
        frame(&mut app);
        assert_eq!(asked.borrow().len(), 1, "another drawing's page setup is not plotted: {:?}", asked.borrow());
    }

    /// An SVG plot draws no stamp: the dialog sends none for it, nor for its preview; PDF and PNG
    /// keep it (#2171 review).
    #[test]
    fn an_svg_plot_sends_no_stamp() {
        let mut st = state("Model");
        st.stamp = true;
        apply_page_change(&mut st.page, "device", &json!("CADCraft SVG"));
        assert!(plot_params(&st, None).get("stamp").is_none());
        assert!(plot_params(&st, Some(150.0)).get("stamp").is_none(), "nor the preview");
        apply_page_change(&mut st.page, "device", &json!("CADCraft PNG"));
        assert!(plot_params(&st, None).get("stamp").is_some());
    }

    /// After picking a plot window on screen, the Plot dialog comes back with that window.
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
        let dialog = h.get_by_role_and_label(Role::Dialog, "Plot - Layout1").rect();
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
        let first = temp::<PlotState>(&ctx, "plot_state").unwrap().drawing.uid;
        app.run("new", json!({})).unwrap();
        set_flag(&ctx, PLOT_NOW, true);
        let log = app.session.log.len();
        plot_frame(&mut app, &ctx);
        let st = temp::<PlotState>(&ctx, "plot_state").unwrap();
        assert_ne!(st.drawing.uid, first);
        assert_eq!(Some(st.drawing.uid), drawing_uid(&app));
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
