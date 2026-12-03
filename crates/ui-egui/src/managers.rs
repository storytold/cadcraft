//! Style and settings dialogs opened from the menus: Linetype Manager, Point Style, Text Style,
//! Dimension Style, Table Style, Multileader Style, Page Setup Manager, Plot, Constraint Settings and Named
//! Viewports.
//!
//! Typed or chosen from a menu (no parameters) these commands open their dialog; JSON calls run
//! the command. The dialogs read the drawing and change it only through the same commands
//! (`app.run`), so every change is undoable and scriptable.

use std::sync::atomic::{AtomicU32, Ordering};

use egui::{Align2, Color32, FontId, RichText, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};

use crate::parametric::expr_field;
use crate::theme::Tokens;
use crate::{CadApp, Pick};

/// The Block Attribute Manager (BATTMAN).
mod battman;
/// The Dimension Style Manager (DIMSTYLE).
mod dimstyle;
/// Named Viewports (View > Viewports > Named Viewports...).
mod named_vports;

/// Open the dialog for a typed or menu-invoked command. `None` if `id` has no dialog here or the
/// call carries parameters.
pub fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !params.is_null() {
        return None;
    }
    let dialog = match id {
        "battman" => "battman",
        "linetype" | "lt" | "ltype" => "linetype",
        "ddptype" | "ptype" => "ptype",
        "style" | "st" => "textstyle",
        "dimstyle" | "dimstyle.dimension" | "d" | "dst" | "ddim" => "dimstyle",
        "tablestyle" | "ts" => "tablestyle",
        "mleaderstyle" | "mls" => "mleaderstyle",
        "pagesetup" => "pagesetup",
        "constraintsettings" | "csettings" => "csettings",
        "vports.named" => "namedvports",
        "plot" | "print" => {
            PLOT_GEN.fetch_add(1, Ordering::Relaxed);
            "plot"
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
        "textstyle" => text_style(app, ctx, open),
        "dimstyle" => dimstyle::dialog(app, ctx, open),
        "tablestyle" => table_style(app, ctx, open),
        "mleaderstyle" => mleader_style(app, ctx, open),
        "pagesetup" => page_setup(app, ctx, open),
        "csettings" => constraint_settings(app, ctx, open),
        "namedvports" => named_vports::dialog(app, ctx, open),
        "plot" => plot(app, ctx, open),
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
    egui::Window::new(title).open(open).collapsible(false).resizable(false).show(ctx, |ui| {
        ui.label("Open a drawing first.");
    });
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
    egui::Window::new("Linetype Manager").open(open).default_size(vec2(520.0, 360.0)).resizable(true).show(ctx, |ui| {
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("ltmgr_load").selected_text("Load...").width(110.0).show_ui(ui, |ui| {
                if library.is_empty() {
                    ui.label("Every library linetype is loaded.");
                } else if ui.selectable_label(false, "All").clicked() {
                    action = Some(("linetype", json!({ "load": "*" })));
                }
                for n in &library {
                    if ui.selectable_label(false, n).clicked() {
                        action = Some(("linetype", json!({ "load": n })));
                    }
                }
                // The user's own .lin file (where the host has a file picker).
                if app.services.pick_open.is_some() {
                    ui.separator();
                    if ui.selectable_label(false, "From File...").clicked() {
                        pick_lin = true;
                    }
                }
            });
            let is_current = sel.eq_ignore_ascii_case(&current);
            if ui.add_enabled(!is_current, egui::Button::new("Current")).on_hover_text("Draw new objects with the selected linetype").clicked() {
                action = Some(("linetype", json!({ "current": sel })));
            }
        });
        ui.label(RichText::new(format!("Current linetype: {current}")).color(t.text_dim));
        ui.separator();
        egui::ScrollArea::vertical().max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("ltmgr_grid").striped(true).num_columns(3).spacing(vec2(16.0, 4.0)).show(ui, |ui| {
                for h in ["Linetype", "Appearance", "Description"] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for (name, desc, pattern) in &rows {
                    let mut label = RichText::new(name);
                    if name.eq_ignore_ascii_case(&current) {
                        label = label.strong();
                    }
                    let r = ui.selectable_label(sel.eq_ignore_ascii_case(name), label);
                    if r.clicked() {
                        sel = name.clone();
                    }
                    if r.double_clicked() {
                        action = Some(("linetype", json!({ "current": name })));
                    }
                    let (rect, _) = ui.allocate_exact_size(vec2(120.0, 14.0), Sense::hover());
                    if !matches!(name.as_str(), "ByLayer" | "ByBlock") {
                        draw_pattern(ui.painter(), rect, pattern, Stroke::new(1.5, t.text));
                    }
                    ui.label(RichText::new(desc).color(t.text_dim));
                    ui.end_row();
                }
            });
        });
        ui.separator();
        ui.horizontal(|ui| {
            let label = ui.label("Global scale factor");
            if let Some(v) = num_field(ui, "ltmgr_scale", ltscale, Some(label.id)).filter(|v| *v > 0.0) {
                action = Some(("ltscale", json!({ "scale": v })));
            }
        });
    });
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
    egui::Window::new("Point Style").open(open).collapsible(false).resizable(false).show(ctx, |ui| {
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
        ui.horizontal(|ui| {
            let label = ui.label("Point Size");
            if let Some(v) = num_field(ui, "ptype_size", size, Some(label.id)).filter(|v| *v > 0.0) {
                action = set(mode, v, rel);
            }
            ui.label(if rel { "%" } else { "units" });
        });
        if ui.radio(rel, "Set Size Relative to Screen").clicked() && !rel {
            action = set(mode, size, true);
        }
        if ui.radio(!rel, "Set Size in Absolute Units").clicked() && rel {
            action = set(mode, size, false);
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

fn text_style(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Action {
    let Ok(d) = app.session.doc() else {
        no_drawing(ctx, "Text Style", open);
        return None;
    };
    let mut styles: Vec<Style> = d
        .text_styles
        .iter()
        .map(|s| Style {
            name: s.name.clone(),
            fields: vec![
                Field::Num("height", "Height (0 = ask)", s.height, NumRule::NonNegative),
                Field::Num("widthFactor", "Width factor", s.width_factor, NumRule::Positive),
                Field::Bool("backwards", "Backwards", s.backwards),
                Field::Bool("upsideDown", "Upside down", s.upside_down),
            ],
        })
        .collect();
    if styles.is_empty() {
        let s = cadcraft_doc::TextStyle::default();
        styles.push(Style { name: s.name, fields: Vec::new() });
    }
    let current = d.header.str("TEXTSTYLE", "Standard");
    style_manager(ctx, open, "Text Style", "style", &current, &styles)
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
    let t = Tokens::get();
    let sel_key = format!("{cmd}_sel");
    let new_key = format!("{cmd}_new");
    let err_key = format!("{cmd}_err");
    let mut sel = temp::<String>(ctx, &sel_key).filter(|s| styles.iter().any(|x| x.name == *s)).unwrap_or_else(|| current.to_string());
    let mut new_name = temp::<String>(ctx, &new_key).unwrap_or_default();
    let mut err_msg = temp::<Option<String>>(ctx, &err_key).flatten().or_else(|| temp::<String>(ctx, &err_key));
    let mut action = None;
    egui::Window::new(title).open(open).default_size(vec2(540.0, 320.0)).resizable(true).show(ctx, |ui| {
        ui.label(RichText::new(format!("Current style: {current}")).color(t.text_dim));
        ui.separator();
        ui.columns(2, |cols| {
            let [left, right] = cols else { return };
            left.label(RichText::new("Styles").strong());
            egui::ScrollArea::vertical().id_salt((cmd, "list")).max_height(200.0).auto_shrink([false, true]).show(left, |ui| {
                for s in styles {
                    let mut label = RichText::new(&s.name);
                    if s.name.eq_ignore_ascii_case(current) {
                        label = label.strong();
                    }
                    if ui.selectable_label(s.name == sel, label).clicked() {
                        sel = s.name.clone();
                        err_msg = None;
                    }
                }
            });
            if left.add_enabled(!sel.eq_ignore_ascii_case(current), egui::Button::new("Set Current")).clicked() {
                action = Some((cmd, json!({ "name": sel })));
                err_msg = None;
            }
            left.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut new_name).hint_text("New style name").desired_width(120.0)).on_hover_text("New style name");
                let name = new_name.trim().to_string();
                let ok = !name.is_empty() && !styles.iter().any(|s| s.name.eq_ignore_ascii_case(&name));
                if ui.add_enabled(ok, egui::Button::new("New")).clicked() {
                    action = Some((cmd, json!({ "name": name, "current": false })));
                    sel = name;
                    new_name.clear();
                    err_msg = None;
                }
            });
            right.label(RichText::new(format!("Properties of {sel}")).strong());
            if let Some(err) = &err_msg {
                right.colored_label(t.warn, err);
            }
            let Some(style) = styles.iter().find(|s| s.name == sel) else { return };
            egui::ScrollArea::vertical().id_salt((cmd, "props_scroll")).max_height(200.0).auto_shrink([false, true]).show(right, |right| {
                egui::Grid::new((cmd, "props")).num_columns(2).spacing(vec2(10.0, 6.0)).show(right, |ui| {
                    for f in &style.fields {
                        let change = match f {
                            Field::Num(key, label, v, rule) => {
                                let field_label = ui.label(*label);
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
                                ui.label("");
                                let mut b = *v;
                                ui.checkbox(&mut b, *label).changed().then(|| {
                                    err_msg = None;
                                    (*key, json!(b))
                                })
                            }
                            Field::Choice(key, label, v, choices) => {
                                ui.label(*label);
                                let mut picked = None;
                                egui::ComboBox::from_id_salt((cmd, *key)).selected_text(v.as_str()).show_ui(ui, |ui| {
                                    for c in choices.iter() {
                                        if ui.selectable_label(c == v, c).clicked() && c != v {
                                            picked = Some(c.clone());
                                        }
                                    }
                                });
                                picked.map(|c| {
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
    });
    set_temp(ctx, &sel_key, sel);
    set_temp(ctx, &new_key, new_name);
    set_temp(ctx, &err_key, err_msg);
    action
}

// ---------- Page Setup Manager ----------

/// Page Setup Manager over layouts sorted by tab order; returns the selected setup command.
fn page_setup(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Action {
    let t = Tokens::get();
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
    let mut action = None;
    let choices = PageChoices::new(ctx, d);
    egui::Window::new("Page Setup Manager").open(open).default_size(vec2(560.0, 300.0)).resizable(true).show(ctx, |ui| {
        if layouts.is_empty() {
            ui.label("This drawing has no layouts.");
            return;
        }
        ui.columns(2, |cols| {
            let [left, right] = cols else { return };
            left.label(RichText::new("Layouts").strong());
            egui::ScrollArea::vertical().id_salt("pagesetup_list").max_height(200.0).auto_shrink([false, true]).show(left, |ui| {
                for (_, name, _) in &layouts {
                    if ui.selectable_label(*name == sel, name).clicked() {
                        sel = name.clone();
                    }
                }
            });
            let Some((_, name, page)) = layouts.iter().find(|l| l.1 == sel) else { return };
            right.label(RichText::new(format!("Page setup of {name}")).strong());
            // Layout plotting always prints the whole sheet, so only that area is offered.
            let paper_mm = cadcraft_render::paper::page_unit_mm(d, page) == 1.0;
            let rows = PageRows {
                device: true,
                device_properties: false,
                paper: true,
                copies: false,
                orientation: true,
                areas: &["layout"],
                fit: true,
                scale: true,
                center: true,
                lineweights: true,
                plot_transparency: true,
                plot_style_table: true,
                plot_style_edit: false,
                paper_mm: Some(paper_mm),
                labels: PageRowLabels::PageSetup,
            };
            egui::Grid::new("pagesetup_grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(right, |ui| {
                if let Some((k, v)) = page_rows(ui, egui::Id::unique(("pagesetup", name)), page, &rows, &choices, None) {
                    action = Some(("pagesetup", json!({ "layout": name, k: v })));
                }
            });
            let (w, h) = if page.landscape { (page.height_mm, page.width_mm) } else { (page.width_mm, page.height_mm) };
            right.label(RichText::new(format!("{w:.1} × {h:.1} mm")).color(t.text_dim));
        });
    });
    set_temp(ctx, "pagesetup_sel", sel);
    action
}

/// Which page-setup rows a dialog shows.
struct PageRows {
    device: bool,
    device_properties: bool,
    paper: bool,
    copies: bool,
    orientation: bool,
    /// Plot area choices (`plotArea` values).
    areas: &'static [&'static str],
    fit: bool,
    scale: bool,
    center: bool,
    lineweights: bool,
    plot_transparency: bool,
    plot_style_table: bool,
    plot_style_edit: bool,
    /// Effective paper units for a layout's page setup; `None` hides this row.
    paper_mm: Option<bool>,
    labels: PageRowLabels,
}

#[derive(Clone, Copy)]
enum PageRowLabels {
    PageSetup,
    PlotDialog,
}

/// The devices and plot style tables the page-setup rows offer.
struct PageChoices {
    devices: std::sync::Arc<Vec<cadcraft_doc::PlotterConfig>>,
    styles: Vec<String>,
}

impl PageChoices {
    fn new(ctx: &egui::Context, d: &cadcraft_doc::Drawing) -> Self {
        PageChoices { devices: device_choices(ctx), styles: cadcraft_doc::plot_style_table_names(d) }
    }
}

/// The plotter devices (built-in, then the user's files), read again at most every 2 s: the
/// dialogs ask every frame and user devices are files.
fn device_choices(ctx: &egui::Context) -> std::sync::Arc<Vec<cadcraft_doc::PlotterConfig>> {
    type Cached = (f64, std::sync::Arc<Vec<cadcraft_doc::PlotterConfig>>);
    let now = crate::now_ms();
    if let Some((at, list)) = temp::<Cached>(ctx, "plot_devices")
        && now - at < 2000.0
    {
        return list;
    }
    let list = std::sync::Arc::new(cadcraft_engine::cmd::plotters::devices());
    set_temp::<Cached>(ctx, "plot_devices", (now, list.clone()));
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

/// Whether the selected standard paper still describes the dimensions stored on this page.
fn page_paper_is_standard(page: &cadcraft_doc::PageSetup) -> bool {
    let Some(paper) = cadcraft_render::paper_size(&page.paper) else { return false };
    (paper.width_mm - page.width_mm).abs() <= 0.01 && (paper.height_mm - page.height_mm).abs() <= 0.01
}

fn area_label(a: &str) -> &str {
    match a {
        "layout" => "Layout",
        "extents" => "Extents",
        "display" => "Display",
        "limits" => "Limits",
        "window" => "Window",
        other => other,
    }
}

/// A plot scale typed as a number (paper units per drawing unit) or a ratio such as `1:50`.
fn parse_ratio(t: &str) -> Option<f64> {
    let v = match t.trim().split_once([':', '/']) {
        Some((a, b)) => a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?,
        None => t.trim().trim_end_matches(['x', 'X']).parse().ok()?,
    };
    (v.is_finite() && v > 0.0).then_some(v)
}

/// The selected page-setup rows shared by the Page Setup Manager and the Plot dialog. Returns the
/// setting the user changed as a `pagesetup` parameter.
fn page_rows(
    ui: &mut egui::Ui,
    salt: egui::Id,
    page: &cadcraft_doc::PageSetup,
    rows: &PageRows,
    choices: &PageChoices,
    placement: Option<(&mut bool, &mut [f64; 2], bool)>,
) -> Option<(&'static str, Value)> {
    let mut change = None;
    if rows.device {
        let label = ui.label(match rows.labels {
            PageRowLabels::PageSetup => "Printer/plotter",
            PageRowLabels::PlotDialog => "Name",
        });
        ui.horizontal(|ui| {
            let combo = egui::ComboBox::from_id_salt(salt.with("device")).selected_text(device_label(page)).width(190.0).show_ui(ui, |ui| {
                if ui.selectable_label(device_label(page) == "None", "None").on_hover_text("PDF on the paper chosen below").clicked()
                    && device_label(page) != "None"
                {
                    change = Some(("device", json!("None")));
                }
                for dev in choices.devices.iter() {
                    let on = dev.name.eq_ignore_ascii_case(&page.device);
                    if ui
                        .selectable_label(on, &dev.name)
                        .on_hover_text(format!("{} ({})", dev.description, dev.output.as_str().to_uppercase()))
                        .clicked()
                        && !on
                    {
                        change = Some(("device", json!(dev.name)));
                    }
                }
            });
            combo.response.labelled_by(label.id);
            if rows.device_properties {
                ui.add_enabled(false, egui::Button::new("Properties…")).on_hover_text("Device properties are not configurable yet.");
            }
        });
        ui.end_row();
    }
    // The device's papers, else the standard sizes.
    if rows.paper {
        let device = choices.devices.iter().find(|dv| dv.name.eq_ignore_ascii_case(&page.device));
        let label = ui.label("Paper size");
        ui.horizontal(|ui| {
            let combo =
                egui::ComboBox::from_id_salt(salt.with("paper")).selected_text(page.paper.as_str()).width(190.0).show_ui(ui, |ui| match device {
                    Some(dev) => {
                        for p in &dev.papers {
                            if ui.selectable_label(p.name == page.paper, &p.name).clicked() && p.name != page.paper {
                                change = Some(("paper", json!(p.name)));
                            }
                        }
                    }
                    None => {
                        for p in cadcraft_render::PAPER_SIZES {
                            if ui.selectable_label(p.name == page.paper, p.name).clicked() && p.name != page.paper {
                                change = Some(("paper", json!(p.name)));
                            }
                        }
                    }
                });
            combo.response.labelled_by(label.id);
            if rows.copies {
                let copies_label = ui.label("Copies");
                let mut copies = 1_u8;
                ui.add_enabled(false, egui::DragValue::new(&mut copies).range(1..=1))
                    .labelled_by(copies_label.id)
                    .on_hover_text("File plotters produce one drawing per output file.");
            }
        });
        ui.end_row();
    }
    if rows.orientation {
        ui.label(match rows.labels {
            PageRowLabels::PageSetup => "Orientation",
            PageRowLabels::PlotDialog => "",
        });
        let mut orientation = |ui: &mut egui::Ui| {
            if ui.radio(!page.landscape, "Portrait").clicked() && page.landscape {
                change = Some(("landscape", json!(false)));
            }
            if ui.radio(page.landscape, "Landscape").clicked() && !page.landscape {
                change = Some(("landscape", json!(true)));
            }
        };
        if matches!(rows.labels, PageRowLabels::PlotDialog) {
            ui.vertical(&mut orientation);
        } else {
            ui.horizontal(&mut orientation);
        }
        ui.end_row();
    }
    if let Some(mm) = rows.paper_mm {
        ui.label(crate::tl!("Paper units"));
        ui.horizontal(|ui| {
            // Record the choice even when the selected value is inherited from MEASUREMENT.
            if ui.radio(!mm, crate::tl!("Inches")).clicked() {
                change = Some(("paperUnits", json!("inches")));
            }
            if ui.radio(mm, crate::tl!("Millimeters")).clicked() {
                change = Some(("paperUnits", json!("mm")));
            }
        })
        .response
        .on_hover_text(crate::tl!("What one paper-space unit is on this layout"));
        ui.end_row();
    }
    if !rows.areas.is_empty() {
        let label = ui.label(match rows.labels {
            PageRowLabels::PageSetup => "Plot area",
            PageRowLabels::PlotDialog => "What to plot",
        });
        ui.add_enabled_ui(rows.areas.len() > 1, |ui| {
            egui::ComboBox::from_id_salt(salt.with("area"))
                .selected_text(area_label(&page.plot_area))
                .show_ui(ui, |ui| {
                    for a in rows.areas {
                        if ui.selectable_label(page.plot_area == *a, area_label(a)).clicked() && page.plot_area != *a {
                            change = Some(("plotArea", json!(a)));
                        }
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.end_row();
    }
    if rows.fit {
        ui.label("");
        let mut fit = page.scale_to_fit;
        if ui.checkbox(&mut fit, "Fit to paper").changed() {
            change = Some(("scaleToFit", json!(fit)));
        }
        ui.end_row();
    }
    if let Some((center, offset_mm, supported)) = placement {
        ui.label("");
        ui.add_enabled_ui(supported, |ui| ui.checkbox(center, "Center the plot")).response.on_hover_text(if supported {
            "Center the plotted model bounds on the printable area"
        } else {
            "Model-space offset placement is not supported by SVG"
        });
        ui.end_row();
        for (i, label) in [(0, "X offset (mm)"), (1, "Y offset (mm)")] {
            let field_label = ui.label(label);
            ui.add_enabled_ui(supported && !*center, |ui| {
                if let Some(v) = num_field(ui, ("plot_offset", i), offset_mm[i], Some(field_label.id)) {
                    offset_mm[i] = v;
                }
            })
            .response
            .on_hover_text("Distance from the printable area's lower-left corner; values range from −100000 to 100000 mm");
            ui.end_row();
        }
        if supported && !*center && offset_mm.iter().any(|v| !v.is_finite() || v.abs() > cadcraft_render::paper::MAX_PLOT_OFFSET_MM) {
            ui.label("");
            ui.colored_label(Tokens::get().warn, "Offsets must be within ±100000 mm");
            ui.end_row();
        }
    }
    if rows.scale {
        let label = ui.label("Scale");
        ui.add_enabled_ui(!page.scale_to_fit, |ui| {
            if let Some(v) = expr_field(ui, salt.with("scale"), &fmt_num(page.scale), Some(label.id)).and_then(|t| parse_ratio(&t)) {
                change = Some(("scale", json!(v)));
            }
        })
        .response
        .on_hover_text("Paper units per drawing unit, or a ratio such as 1:50");
        ui.end_row();
    }
    if rows.center {
        ui.label("");
        let mut center = page.center;
        if ui.checkbox(&mut center, "Center the plot").changed() {
            change = Some(("center", json!(center)));
        }
        ui.end_row();
    }
    if rows.lineweights {
        ui.label("");
        let mut lw = page.lineweights;
        if ui.checkbox(&mut lw, "Plot object lineweights").changed() {
            change = Some(("lineweights", json!(lw)));
        }
        ui.end_row();
    }
    if rows.plot_transparency {
        ui.label("");
        let mut transparency = page.plot_transparency;
        if ui
            .checkbox(&mut transparency, "Plot transparency")
            .on_hover_text("Plot objects with their transparency (PLOTTRANSPARENCYOVERRIDE can override it)")
            .changed()
        {
            change = Some(("plotTransparency", json!(transparency)));
        }
        ui.end_row();
    }
    if rows.plot_style_table {
        let label = ui.label(match rows.labels {
            PageRowLabels::PageSetup => "Plot style table",
            PageRowLabels::PlotDialog => "Table",
        });
        ui.horizontal(|ui| {
            let combo = egui::ComboBox::from_id_salt(salt.with("styles")).selected_text(style_label(page)).width(190.0).show_ui(ui, |ui| {
                if ui.selectable_label(style_label(page) == "None", "None").clicked() && style_label(page) != "None" {
                    change = Some(("plotStyleTable", json!("None")));
                }
                for name in &choices.styles {
                    let on = name.eq_ignore_ascii_case(&page.plot_style_table);
                    if ui.selectable_label(on, name).clicked() && !on {
                        change = Some(("plotStyleTable", json!(name)));
                    }
                }
            });
            combo.response.labelled_by(label.id);
            if rows.plot_style_edit {
                ui.add_enabled(false, egui::Button::new("Edit…")).on_hover_text("Plot style editing is not available yet.");
            }
        });
        ui.end_row();
    }
    change
}

/// Apply a [`page_rows`] change to a page setup held by a dialog.
/// Device and paper changes follow PAGESETUP's rules (`plotters::page_device`): a device brings
/// its papers, orientation and printable areas.
fn apply_page_change(page: &mut cadcraft_doc::PageSetup, key: &str, v: &Value) {
    use cadcraft_engine::cmd::plotters::page_device;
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
        "plotStyleTable" => page.plot_style_table = v.as_str().unwrap_or_default().chars().take(260).collect(),
        "plotArea" => page.plot_area = v.as_str().unwrap_or("extents").into(),
        "scale" => page.scale = v.as_f64().filter(|s| s.is_finite() && *s > 0.0).unwrap_or(page.scale),
        _ => {
            let b = v.as_bool().unwrap_or_default();
            match key {
                "landscape" => page.landscape = b,
                "scaleToFit" => page.scale_to_fit = b,
                "center" => page.center = b,
                "lineweights" => page.lineweights = b,
                "plotTransparency" => page.plot_transparency = b,
                _ => {}
            }
        }
    }
}

// ---------- Plot ----------

/// Bumped each time PLOT opens its dialog, so it starts again from the page setup.
static PLOT_GEN: AtomicU32 = AtomicU32::new(0);

/// Set while PLOTWINDOW picks the Plot dialog's window ("Window <").
const PICKING_WINDOW: &str = "plot_picking_window";
/// Set by Print... in a preview opened from the Plot dialog: plot as soon as the dialog is back.
pub(crate) const PLOT_NOW: &str = "plot_now";

/// Every frame: once PLOTWINDOW (started by the Plot dialog's "Window <") ends, bring the dialog
/// back with its settings, plotting the picked window (unchanged if the pick was cancelled).
pub fn plot_window_resume(app: &mut CadApp, ctx: &egui::Context) {
    if temp::<bool>(ctx, PICKING_WINDOW) != Some(true) || app.session.running.is_some() {
        return;
    }
    set_temp(ctx, PICKING_WINDOW, false);
    if let (Some(w), Some(mut st)) = (app.session.plot_window.take(), temp::<PlotState>(ctx, "plot_state")) {
        st.window = [w.min.x, w.min.y, w.max.x, w.max.y];
        st.page.plot_area = "window".into();
        set_temp(ctx, "plot_state", st);
    }
    app.ui.dialog = Some("plot".into());
}

/// Set a flag the Plot dialog reads (see [`PLOT_NOW`]).
pub(crate) fn set_flag(ctx: &egui::Context, id: &str, on: bool) {
    set_temp(ctx, id, on);
}

/// Plot areas for model space (a layout always plots its sheet).
const MODEL_AREAS: &[&str] = &["extents", "display", "limits", "window"];

/// The Plot dialog's settings until OK.
#[derive(Clone)]
struct PlotState {
    generation: u32,
    /// "Model" or a layout name.
    target: String,
    page: cadcraft_doc::PageSetup,
    /// Plot area "window" corners in drawing units: [x1, y1, x2, y2].
    window: [f64; 4],
    /// Model-space placement; stays outside PageSetup so layouts keep their existing behavior.
    center: bool,
    offset_mm: [f64; 2],
}

/// Why the dialog's settings cannot plot yet: a Window plot area whose corners enclose no area
/// (never picked, or typed on one line), which would otherwise leave a blank sheet.
fn plot_blocker(st: &PlotState) -> Option<&'static str> {
    if st.target != "Model" || st.page.plot_area != "window" {
        return None;
    }
    let [x1, y1, x2, y2] = st.window;
    let defined = st.window.iter().all(|v| v.is_finite()) && (x2 - x1).abs() > 1e-9 && (y2 - y1).abs() > 1e-9;
    (!defined).then_some("Window not defined: pick corners or choose another plot area")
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

/// The `plot` parameters for the dialog's settings (without the output path). `preview_dpi`
/// asks for a PNG at that resolution instead of the device's output, on the same sheet.
fn plot_params(st: &PlotState, preview_dpi: Option<f64>) -> Value {
    let page = &st.page;
    let mut p = json!({
        "layout": st.target,
        "landscape": page.landscape,
        "fit": page.scale_to_fit,
        "lineweights": page.lineweights,
        "plotTransparency": page.plot_transparency,
    });
    if let Some(o) = p.as_object_mut() {
        let device = device_label(page) != "None";
        let output = cadcraft_engine::cmd::plotters::find_device(&page.device).map_or("pdf", |d| d.output.as_str());
        match preview_dpi {
            // The page's own sheet, so a device's paper and printable area show as they plot.
            Some(dpi) => {
                o.insert("device".into(), json!("None"));
                o.insert("output".into(), json!("png"));
                o.insert("resolution".into(), json!(dpi));
                o.insert("width".into(), json!(page.width_mm));
                o.insert("height".into(), json!(page.height_mm));
                o.insert("margins".into(), json!(page.margins_mm));
            }
            None if device => {
                o.insert("device".into(), json!(page.device));
                o.insert("paper".into(), json!(page.paper));
            }
            None if page_paper_is_standard(page) => {
                o.insert("device".into(), json!("None"));
                o.insert("paper".into(), json!(page.paper));
            }
            None => {
                o.insert("device".into(), json!("None"));
                o.insert("width".into(), json!(page.width_mm));
                o.insert("height".into(), json!(page.height_mm));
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
                o.insert("scale".into(), json!(page.scale));
            }
            if page.plot_area == "window" {
                let [x1, y1, x2, y2] = st.window;
                o.insert("window".into(), json!([[x1, y1], [x2, y2]]));
            }
        }
    }
    p
}

/// The page setup values exposed by Plot for the selected layout.
fn apply_to_layout_params(st: &PlotState) -> Value {
    let page = &st.page;
    // Model remembers only its plot style table.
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
    let Some(object) = params.as_object_mut() else { return params };
    if device_label(page) != "None" {
        object.insert("device".into(), json!(page.device));
        object.insert("paper".into(), json!(page.paper));
    } else if page_paper_is_standard(page) {
        object.insert("device".into(), json!("None"));
        object.insert("paper".into(), json!(page.paper));
    } else {
        object.insert("device".into(), json!("None"));
        object.insert("width".into(), json!(page.width_mm));
        object.insert("height".into(), json!(page.height_mm));
    }
    params
}

fn plot_section(ui: &mut egui::Ui, heading: &str, content: impl FnOnce(&mut egui::Ui)) {
    plot_section_filled(ui, heading, 0.0, content);
}

/// A plot section whose frame is at least `min_height` tall, so sections side by side share a bottom edge.
fn plot_section_filled(ui: &mut egui::Ui, heading: &str, min_height: f32, content: impl FnOnce(&mut egui::Ui)) {
    let frame = egui::Frame::group(ui.style());
    let padding = frame.inner_margin.sum().y;
    frame.show(ui, |ui| {
        ui.take_available_width();
        ui.set_min_height((min_height - padding).max(0.0));
        ui.label(RichText::new(heading).strong());
        ui.add_space(4.0);
        content(ui);
    });
}

fn plot_device_controls(ui: &mut egui::Ui, st: &mut PlotState, choices: &PageChoices) {
    ui.vertical(|ui| {
        egui::Grid::new("plot_device_grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
            if let Some((k, v)) = page_rows(
                ui,
                egui::Id::unique(("plot", st.target.as_str())),
                &st.page,
                &PageRows {
                    device: true,
                    device_properties: true,
                    paper: true,
                    copies: true,
                    orientation: false,
                    areas: &[],
                    fit: false,
                    scale: false,
                    center: false,
                    lineweights: false,
                    plot_transparency: false,
                    plot_style_table: false,
                    plot_style_edit: false,
                    paper_mm: None,
                    labels: PageRowLabels::PlotDialog,
                },
                choices,
                None,
            ) {
                apply_page_change(&mut st.page, k, &v);
            }
        });
        let device = choices.devices.iter().find(|dv| dv.name.eq_ignore_ascii_case(&st.page.device));
        egui::Grid::new("plot_device_details").num_columns(2).spacing(vec2(10.0, 4.0)).show(ui, |ui| {
            ui.label("Plotter");
            ui.label(device.map_or("CADCraft PDF", |dv| dv.name.as_str()));
            ui.end_row();
            ui.label("Where");
            ui.label("File");
            ui.end_row();
            ui.label("Description");
            ui.label(device.map_or("PDF output to selected paper", |dv| dv.description.as_str()));
            ui.end_row();
        });
        ui.horizontal(|ui| {
            let mut to_file = true;
            ui.add_enabled(false, egui::Checkbox::new(&mut to_file, "Plot to file"))
                .on_hover_text("CADCraft writes each plot to a file selected after OK.");
            if device.is_none_or(|dv| dv.output.as_str() == "pdf") {
                ui.add_enabled(false, egui::Button::new("PDF Options…")).on_hover_text("PDF-specific output options are not available yet.");
            }
        });
    });
}

/// The Plot dialog: what to plot, on which paper and at what scale; OK asks where to save the PDF
/// (where the host has a file dialog) and runs `plot` with those settings.
fn plot(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) -> Action {
    let t = Tokens::get();
    let Ok(d) = app.session.doc() else {
        no_drawing(ctx, "Plot", open);
        return None;
    };
    let mut targets = vec!["Model".to_string()];
    let mut layouts: Vec<(u32, String)> = d.layouts.iter().map(|l| (l.tab_order, l.name.clone())).collect();
    layouts.sort_by_key(|l| l.0);
    targets.extend(layouts.into_iter().map(|l| l.1));
    let generation = PLOT_GEN.load(Ordering::Relaxed);
    let mut st = temp::<PlotState>(ctx, "plot_state").filter(|s| s.generation == generation && targets.contains(&s.target)).unwrap_or_else(|| {
        let target = app.session.layout_space().tab_name().to_string();
        let mut ext = d.extents(&cadcraft_doc::Space::Model);
        if ext.is_empty() {
            ext = cadcraft_geom::Bounds2::new(cadcraft_geom::Vec2::ZERO, cadcraft_geom::Vec2::new(12.0, 9.0));
        }
        PlotState {
            generation,
            page: plot_page(d, &target),
            target,
            window: [ext.min.x, ext.min.y, ext.max.x, ext.max.y],
            center: true,
            offset_mm: [0.0, 0.0],
        }
    });
    let model = st.target == "Model";
    let choices = PageChoices::new(ctx, d);
    let offset_supported =
        choices.devices.iter().find(|dev| dev.name.eq_ignore_ascii_case(&st.page.device)).is_none_or(|dev| dev.output.as_str() != "svg");
    // Print... in a preview opened from here plots with these settings.
    let mut ok = temp::<bool>(ctx, PLOT_NOW) == Some(true);
    set_temp(ctx, PLOT_NOW, false);
    let (mut cancel, mut action, mut pick, mut preview) = (false, None, false, false);
    let viewport = ctx.content_rect();
    let default_size = vec2(900.0, 660.0).min(viewport.size());
    let min_size = vec2(760.0, 560.0).min(default_size);
    egui::Window::new(format!("Plot - {}", st.target))
        .open(open)
        .collapsible(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(viewport.center())
        .default_size(default_size)
        .min_size(min_size)
        .max_size(viewport.size())
        .constrain_to(viewport)
        .resizable(true)
        .show(ctx, |ui| {
            let content_height = ui.available_height().min((viewport.height() - 128.0).max(220.0));
            egui::ScrollArea::vertical().id_salt("plot_content").auto_shrink([false, true]).max_height(content_height).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let available = ui.available_size_before_wrap();
                    let spacing = ui.spacing().item_spacing.x;
                    let left_width = (available.x - spacing) * 0.62;
                    let right_width = available.x - spacing - left_width;
                    ui.allocate_ui_with_layout(vec2(left_width, available.y), egui::Layout::top_down(egui::Align::Min), |left| {
                        left.set_width(left_width);
                        plot_section(left, "Page setup", |ui| {
                            egui::Grid::new("plot_layout_grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                                let label = ui.label("Layout");
                                ui.horizontal(|ui| {
                                    let combo = egui::ComboBox::from_id_salt("plot_layout").selected_text(st.target.as_str()).width(190.0).show_ui(
                                        ui,
                                        |ui| {
                                            for n in &targets {
                                                if ui.selectable_label(*n == st.target, n).clicked() && *n != st.target {
                                                    st.page = plot_page(d, n);
                                                    st.target = n.clone();
                                                }
                                            }
                                        },
                                    );
                                    combo.response.labelled_by(label.id);
                                    ui.add_enabled(false, egui::Button::new("Add…")).on_hover_text("Named page setups are not available yet.");
                                });
                                ui.end_row();
                            });
                        });

                        plot_section(left, "Printer/plotter", |ui| {
                            // The sketch stays below the selectors until the left column can fit both side by side.
                            if ui.available_width() < 520.0 {
                                plot_device_controls(ui, &mut st, &choices);
                                ui.add_space(8.0);
                                sheet_sketch(ui, &st.page, &t);
                            } else {
                                ui.horizontal_top(|ui| {
                                    plot_device_controls(ui, &mut st, &choices);
                                    ui.add_space(8.0);
                                    sheet_sketch(ui, &st.page, &t);
                                });
                            }
                        });

                        plot_section(left, "Plot area", |ui| {
                            egui::Grid::new("plot_area_grid").num_columns(2).min_col_width(90.0).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                                if let Some((k, v)) = page_rows(
                                    ui,
                                    egui::Id::unique(("plot", st.target.as_str())),
                                    &st.page,
                                    &PageRows {
                                        device: false,
                                        device_properties: false,
                                        paper: false,
                                        copies: false,
                                        orientation: false,
                                        areas: if model { MODEL_AREAS } else { &["layout"] },
                                        fit: false,
                                        scale: false,
                                        center: false,
                                        lineweights: false,
                                        plot_transparency: false,
                                        plot_style_table: false,
                                        plot_style_edit: false,
                                        paper_mm: None,
                                        labels: PageRowLabels::PlotDialog,
                                    },
                                    &choices,
                                    None,
                                ) {
                                    apply_page_change(&mut st.page, k, &v);
                                }
                            });
                            // The corners only apply to Window. Reserve their space and expose an
                            // instruction while another area is selected.
                            let window_rows = model && st.page.plot_area == "window";
                            if window_rows {
                                egui::Grid::new("plot_corner_grid").num_columns(2).min_col_width(90.0).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                                    for (i, label) in [(0, "First corner"), (2, "Opposite corner")] {
                                        ui.label(label);
                                        ui.horizontal(|ui| {
                                            for (j, axis) in ["X", "Y"].iter().enumerate() {
                                                let axis_label = ui.label(*axis);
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
                                    ui.label("");
                                    pick = ui.button("Window <").on_hover_text("Pick the window's corners in the drawing").clicked();
                                    ui.end_row();
                                });
                            } else {
                                let note =
                                    if model { crate::tl!("Choose Window to set the corners") } else { crate::tl!("Layouts plot the whole sheet") };
                                ui.allocate_ui_with_layout(vec2(ui.available_width(), 90.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                                    ui.add_space(30.0);
                                    ui.label(note);
                                    ui.add_space(30.0);
                                });
                            }
                            if let Some(warning) = plot_blocker(&st) {
                                ui.label(RichText::new(warning).color(t.warn));
                            }
                        });

                        // The right column is laid out after this row, so the row reads its height from the previous pass.
                        // Both columns share this origin, which moves with the scroll position.
                        let left_origin = left.min_rect().top();
                        let row_top = left.cursor().top();
                        let row_h = temp::<f32>(ctx, "plot_right_height").map_or(0.0, |right_height| (left_origin + right_height - row_top).max(0.0));
                        left.columns(if model { 2 } else { 1 }, |cols| {
                            let scale_col = cols.len() - 1;
                            if model {
                                plot_section_filled(&mut cols[0], "Plot offset", row_h, |ui| {
                                    ui.label(RichText::new("Origin: printable area").color(t.text_dim));
                                    egui::Grid::new("plot_offset_grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                                        if let Some((k, v)) = page_rows(
                                            ui,
                                            egui::Id::unique(("plot", st.target.as_str())),
                                            &st.page,
                                            &PageRows {
                                                device: false,
                                                device_properties: false,
                                                paper: false,
                                                copies: false,
                                                orientation: false,
                                                areas: &[],
                                                fit: false,
                                                scale: false,
                                                center: false,
                                                lineweights: false,
                                                plot_transparency: false,
                                                plot_style_table: false,
                                                plot_style_edit: false,
                                                paper_mm: None,
                                                labels: PageRowLabels::PlotDialog,
                                            },
                                            &choices,
                                            Some((&mut st.center, &mut st.offset_mm, offset_supported)),
                                        ) {
                                            apply_page_change(&mut st.page, k, &v);
                                        }
                                    });
                                });
                            }

                            plot_section_filled(&mut cols[scale_col], "Plot scale", row_h, |ui| {
                                egui::Grid::new("plot_scale_grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                                    if let Some((k, v)) = page_rows(
                                        ui,
                                        egui::Id::unique(("plot", st.target.as_str())),
                                        &st.page,
                                        &PageRows {
                                            device: false,
                                            device_properties: false,
                                            paper: false,
                                            copies: false,
                                            orientation: false,
                                            areas: &[],
                                            fit: true,
                                            scale: model,
                                            center: false,
                                            lineweights: false,
                                            plot_transparency: false,
                                            plot_style_table: false,
                                            plot_style_edit: false,
                                            paper_mm: None,
                                            labels: PageRowLabels::PlotDialog,
                                        },
                                        &choices,
                                        None,
                                    ) {
                                        apply_page_change(&mut st.page, k, &v);
                                    }
                                    ui.label("");
                                    let mut scale_lineweights = false;
                                    ui.add_enabled(false, egui::Checkbox::new(&mut scale_lineweights, "Scale lineweights"))
                                        .on_hover_text("Scaling lineweights independently is not available yet.");
                                    ui.end_row();
                                });
                            });
                        });
                    });

                    ui.allocate_ui_with_layout(vec2(right_width, available.y), egui::Layout::top_down(egui::Align::Min), |right| {
                        right.set_width(right_width);
                        plot_section(right, "Plot style table", |ui| {
                            egui::Grid::new("plot_style_grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                                if let Some((k, v)) = page_rows(
                                    ui,
                                    egui::Id::unique(("plot", st.target.as_str())),
                                    &st.page,
                                    &PageRows {
                                        device: false,
                                        device_properties: false,
                                        paper: false,
                                        copies: false,
                                        orientation: false,
                                        areas: &[],
                                        fit: false,
                                        scale: false,
                                        center: false,
                                        lineweights: false,
                                        plot_transparency: false,
                                        plot_style_table: true,
                                        plot_style_edit: true,
                                        paper_mm: None,
                                        labels: PageRowLabels::PlotDialog,
                                    },
                                    &choices,
                                    None,
                                ) {
                                    apply_page_change(&mut st.page, k, &v);
                                }
                            });
                        });

                        plot_section(right, "Shaded viewport options", |ui| {
                            ui.label(RichText::new("Not available for the current 2D plot path.").color(t.text_dim));
                            egui::Grid::new("plot_shade_grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                                let label = ui.label("Shade plot");
                                ui.add_enabled_ui(false, |ui| {
                                    egui::ComboBox::from_id_salt("plot_shade")
                                        .selected_text("As displayed")
                                        .show_ui(ui, |_| {})
                                        .response
                                        .labelled_by(label.id);
                                });
                                ui.end_row();
                                let label = ui.label("Quality");
                                ui.add_enabled_ui(false, |ui| {
                                    egui::ComboBox::from_id_salt("plot_quality")
                                        .selected_text("Normal")
                                        .show_ui(ui, |_| {})
                                        .response
                                        .labelled_by(label.id);
                                });
                                ui.end_row();
                                let label = ui.label("DPI");
                                let mut dpi = 100_u32;
                                ui.add_enabled(false, egui::DragValue::new(&mut dpi)).labelled_by(label.id);
                                ui.end_row();
                            });
                        });

                        plot_section(right, "Plot options", |ui| {
                            egui::Grid::new("plot_options_grid").num_columns(2).spacing(vec2(10.0, 4.0)).show(ui, |ui| {
                                ui.label("");
                                let mut background = false;
                                ui.add_enabled(false, egui::Checkbox::new(&mut background, "Plot in background"))
                                    .on_hover_text("Background plotting is not available yet.");
                                ui.end_row();
                                if let Some((k, v)) = page_rows(
                                    ui,
                                    egui::Id::unique(("plot", st.target.as_str())),
                                    &st.page,
                                    &PageRows {
                                        device: false,
                                        device_properties: false,
                                        paper: false,
                                        copies: false,
                                        orientation: false,
                                        areas: &[],
                                        fit: false,
                                        scale: false,
                                        center: false,
                                        lineweights: true,
                                        plot_transparency: true,
                                        plot_style_table: false,
                                        plot_style_edit: false,
                                        paper_mm: None,
                                        labels: PageRowLabels::PlotDialog,
                                    },
                                    &choices,
                                    None,
                                ) {
                                    apply_page_change(&mut st.page, k, &v);
                                }
                                let mut with_styles = style_label(&st.page) != "None";
                                ui.label("");
                                ui.add_enabled(false, egui::Checkbox::new(&mut with_styles, "Plot with plot styles"))
                                    .on_hover_text("Choose a plot style table above to control this setting.");
                                ui.end_row();
                                for (id, label, tip) in [
                                    ("plot_paperspace_last", "Plot paperspace last", "Plot ordering is not configurable yet."),
                                    ("hide_paperspace_objects", "Hide paperspace objects", "Paperspace visibility is not configurable yet."),
                                    ("plot_stamp", "Plot stamp on", "Plot stamps are not available yet."),
                                ] {
                                    let mut checked = false;
                                    ui.label("");
                                    ui.push_id(id, |ui| {
                                        ui.add_enabled(false, egui::Checkbox::new(&mut checked, label)).on_hover_text(tip);
                                    });
                                    ui.end_row();
                                }
                                let mut save_layout = false;
                                ui.label("");
                                ui.add_enabled(false, egui::Checkbox::new(&mut save_layout, "Save changes to layout"))
                                    .on_hover_text("Use Apply to Layout to save settings explicitly.");
                                ui.end_row();
                            });
                        });

                        plot_section(right, "Drawing orientation", |ui| {
                            egui::Grid::new("plot_orientation_grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
                                if let Some((k, v)) = page_rows(
                                    ui,
                                    egui::Id::unique(("plot", st.target.as_str())),
                                    &st.page,
                                    &PageRows {
                                        device: false,
                                        device_properties: false,
                                        paper: false,
                                        copies: false,
                                        orientation: true,
                                        areas: &[],
                                        fit: false,
                                        scale: false,
                                        center: false,
                                        lineweights: false,
                                        plot_transparency: false,
                                        plot_style_table: false,
                                        plot_style_edit: false,
                                        paper_mm: None,
                                        labels: PageRowLabels::PlotDialog,
                                    },
                                    &choices,
                                    None,
                                ) {
                                    apply_page_change(&mut st.page, k, &v);
                                }
                                ui.label("");
                                let mut upside_down = false;
                                ui.add_enabled(false, egui::Checkbox::new(&mut upside_down, "Plot upside-down"))
                                    .on_hover_text("Upside-down plotting is not available yet.");
                                ui.end_row();
                            });
                        });
                        // Store a relative height, not an absolute bottom from a previous scroll offset.
                        let right_height = (right.min_rect().bottom() - right.min_rect().top()).max(0.0);
                        if temp::<f32>(ctx, "plot_right_height") != Some(right_height) {
                            set_temp(ctx, "plot_right_height", right_height);
                            ctx.request_repaint();
                        }
                    });
                });
            });
            ui.separator();
            let blocker = plot_blocker(&st);
            ui.horizontal(|ui| {
                preview = ui
                    .add_enabled(blocker.is_none(), egui::Button::new("Preview"))
                    .on_hover_text("The sheet as these settings plot it")
                    .on_disabled_hover_text(blocker.unwrap_or_default())
                    .clicked();
                let apply_hint = if model { "Remember this plot style table for Model" } else { "Save these settings in the layout's page setup" };
                if ui.button("Apply to Layout").on_hover_text(apply_hint).clicked() {
                    action = Some(("pagesetup", apply_to_layout_params(&st)));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled(false, egui::Button::new("More options")).on_hover_text("Additional plot options are not available yet.");
                    ui.add_enabled(false, egui::Button::new("Help")).on_hover_text("Help for Plot is not available yet.");
                    cancel = ui.button("Cancel").clicked();
                    ok |= ui.add_enabled(blocker.is_none(), egui::Button::new("OK")).on_disabled_hover_text(blocker.unwrap_or_default()).clicked();
                });
            });
        });
    // The output file type follows the device.
    let ext = choices.devices.iter().find(|dv| dv.name.eq_ignore_ascii_case(&st.page.device)).map_or("pdf", |dv| dv.output.as_str());
    set_temp(ctx, "plot_state", st.clone());
    if cancel {
        *open = false;
    }
    if pick {
        // The dialog comes back with these settings and the picked window (`plot_window_resume`).
        set_temp(ctx, PICKING_WINDOW, true);
        *open = false;
        app.start("plotwindow");
        return action;
    }
    if preview {
        // A sheet about 1600 pixels on its long side.
        let long_in = st.page.width_mm.max(st.page.height_mm).max(1.0) / 25.4;
        let mut info = format!("{} · {}", st.target, st.page.paper);
        if st.page.landscape {
            info.push_str(" · landscape");
        }
        crate::exchange::preview_plot(app, ctx, plot_params(&st, Some((1600.0 / long_in).clamp(50.0, 300.0))), info);
        return action;
    }
    if ok && plot_blocker(&st).is_none() {
        let params = plot_params(&st, None);
        let target = st.target.clone();
        if app.services.pick_save.is_some() {
            let title = app.session.state().map(|s| s.title.clone()).unwrap_or_default();
            let stem = std::path::Path::new(&title).file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.is_empty());
            let suggested = format!("{}-{}.{ext}", stem.unwrap_or_else(|| "Drawing".into()), st.target);
            // Cancelling the file dialog keeps the Plot dialog open with its settings.
            let _ = app.pick_then(Pick::Save(suggested), move |app, path| {
                let mut params = params;
                if let Some(o) = params.as_object_mut() {
                    o.insert("path".into(), json!(path));
                }
                run_plot(app, params, &target);
                Ok(Value::Null)
            });
        } else {
            run_plot(app, params, &target);
        }
    }
    action
}

/// Plot with the Plot dialog's settings: it closes, and opens again when the plot fails.
fn run_plot(app: &mut CadApp, params: Value, target: &str) {
    if app.ui.dialog.as_deref() == Some("plot") {
        app.ui.dialog = None;
    }
    match app.run("plot", params) {
        Ok(r) => {
            let msg = match r.get("path").and_then(Value::as_str) {
                Some(path) => format!("Plotted {target} to {path}"),
                None => format!("Plotted {target} ({} bytes of PDF; there is no file dialog here)", r["bytes"]),
            };
            app.session.echo(msg);
        }
        // `run` already echoed the error; keep the dialog open to fix the settings.
        Err(_) => app.ui.dialog = Some("plot".into()),
    }
}

/// The sheet in the chosen orientation with its printable area, and its size.
fn sheet_sketch_accessibility_description(page: &cadcraft_doc::PageSetup) -> String {
    let (w, h) = if page.landscape { (page.height_mm, page.width_mm) } else { (page.width_mm, page.height_mm) };
    let [left, bottom, right, top] = page.margins_mm;
    let printable_width = w - left - right;
    let printable_height = h - bottom - top;
    let printable = if printable_width > 0.0 && printable_height > 0.0 {
        format!(
            "{printable_width:.1} × {printable_height:.1} mm; {} {left:.1} mm, {} {bottom:.1} mm, {} {right:.1} mm, {} {top:.1} mm",
            crate::tl!("left"),
            crate::tl!("bottom"),
            crate::tl!("right"),
            crate::tl!("top"),
        )
    } else {
        crate::tl!("No printable area").to_string()
    };
    format!("{}: {}; {w:.1} × {h:.1} mm. {}: {printable}", crate::tl!("Paper preview"), page.paper, crate::tl!("Printable area"),)
}

fn sheet_sketch(ui: &mut egui::Ui, page: &cadcraft_doc::PageSetup, t: &Tokens) {
    const PAPER: Color32 = Color32::from_rgb(250, 250, 247);
    let (w, h) = if page.landscape { (page.height_mm, page.width_mm) } else { (page.width_mm, page.height_mm) };
    ui.vertical(|ui| {
        // The dimension lines and their labels take the space the sheet leaves on its bottom and right.
        let (rect, response) = ui.allocate_exact_size(vec2(140.0, 124.0), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, false, sheet_sketch_accessibility_description(page)));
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
    let t = Tokens::get();
    let Ok(d) = app.session.doc() else {
        no_drawing(ctx, "Constraint Settings", open);
        return None;
    };
    let s = d.parametric.settings.clone();
    let types = cadcraft_doc::ParametricSettings::default().auto_types;
    let mut action = None;
    let set = |k: &str, v: Value| Some(("constraintsettings", json!({ k: v })));
    egui::Window::new("Constraint Settings").open(open).collapsible(false).resizable(false).show(ctx, |ui| {
        ui.heading("Geometric");
        let mut infer = s.infer;
        if ui.checkbox(&mut infer, "Infer geometric constraints").changed() {
            action = set("infer", json!(infer));
        }
        let mut bars = s.bars_visible;
        if ui.checkbox(&mut bars, "Show constraint bars").changed() {
            action = set("barsVisible", json!(bars));
        }
        ui.horizontal(|ui| {
            let label = ui.label("Constraint bar transparency (%)");
            if let Some(v) = num_field(ui, "csettings_transp", f64::from(s.bar_transparency), Some(label.id)) {
                action = set("barTransparency", json!(v));
            }
        });
        ui.separator();
        ui.heading("Dimensional");
        let mut dims = s.dims_visible;
        if ui.checkbox(&mut dims, "Show dynamic constraints").changed() {
            action = set("dimsVisible", json!(dims));
        }
        ui.separator();
        ui.heading("AutoConstrain");
        ui.label(RichText::new("Constraint types AUTOCONSTRAIN applies").color(t.text_dim));
        egui::Grid::new("csettings_types").num_columns(3).show(ui, |ui| {
            for (i, ty) in types.iter().enumerate() {
                let mut on = s.auto_types.iter().any(|a| a.eq_ignore_ascii_case(ty));
                if ui.checkbox(&mut on, ty.as_str()).changed() {
                    let list: Vec<&String> =
                        types.iter().filter(|x| if *x == ty { on } else { s.auto_types.iter().any(|a| a.eq_ignore_ascii_case(x)) }).collect();
                    action = set("autoTypes", json!(list));
                }
                if i % 3 == 2 {
                    ui.end_row();
                }
            }
        });
        egui::Grid::new("csettings_tol").num_columns(2).show(ui, |ui| {
            let label = ui.label("Distance tolerance");
            if let Some(v) = num_field(ui, "csettings_dist", s.distance_tolerance, Some(label.id)) {
                action = set("distanceTolerance", json!(v));
            }
            ui.end_row();
            let label = ui.label("Angle tolerance (degrees)");
            if let Some(v) = num_field(ui, "csettings_angle", s.angle_tolerance, Some(label.id)) {
                action = set("angleTolerance", json!(v));
            }
            ui.end_row();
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
            page: plot_page(&d, target),
            target: target.into(),
            window: [0.0, 0.0, 10.0, 10.0],
            center: true,
            offset_mm: [0.0, 0.0],
        }
    }

    #[test]
    fn an_undefined_window_blocks_the_plot_with_a_warning() {
        let mut st = state("Model");
        assert_eq!(plot_blocker(&st), None, "extents plot without a window");
        st.page.plot_area = "window".into();
        assert_eq!(plot_blocker(&st), None, "a window with area plots");
        for w in [[0.0; 4], [1.0, 2.0, 1.0, 8.0], [1.0, 2.0, 7.0, 2.0], [0.0, 0.0, f64::NAN, 5.0], [0.0, 0.0, f64::INFINITY, 5.0]] {
            st.window = w;
            assert!(plot_blocker(&st).is_some_and(|m| m.contains("Window not defined")), "{w:?} encloses no area");
        }
        // Corners given in either order still enclose an area.
        st.window = [10.0, 10.0, 0.0, 0.0];
        assert_eq!(plot_blocker(&st), None);
        // A layout plots its sheet, whatever corners are left over.
        let mut layout = state("Layout1");
        layout.window = [0.0; 4];
        assert_eq!(plot_blocker(&layout), None);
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
        apply_page_change(&mut st.page, "plotStyleTable", &json!("None"));
        // Model says "None", or the plot would use the table Model remembers; a layout's plot
        // without a table leaves it to the layout's page setup.
        assert_eq!(plot_params(&st, None)["plotStyleTable"], json!("None"));
        st.target = "Layout1".into();
        assert!(plot_params(&st, None).get("plotStyleTable").is_none());
    }

    #[test]
    fn apply_to_layout_saves_selected_device_and_plot_style() {
        let mut st = state("Layout1");
        apply_page_change(&mut st.page, "device", &json!("CADCraft PNG"));
        apply_page_change(&mut st.page, "plotStyleTable", &json!("monochrome.ctb"));

        let params = apply_to_layout_params(&st);
        assert_eq!(params["layout"], json!("Layout1"));
        assert_eq!(params["device"], json!("CADCraft PNG"));
        assert_eq!(params["paper"], json!(st.page.paper));
        assert_eq!(params["plotStyleTable"], json!("monochrome.ctb"));
        assert_eq!(params["margins"], json!(st.page.margins_mm));

        // Back to no device: the device's printable area is not saved with the layout.
        st.page.margins_mm = [1.0, 2.0, 3.0, 4.0];
        apply_page_change(&mut st.page, "device", &json!("None"));
        let params = apply_to_layout_params(&st);
        assert_eq!(params["device"], json!("None"));
        assert_eq!(params["margins"], json!(cadcraft_doc::PageSetup::default().margins_mm));
        let mut s = Session::new();
        s.execute("pagesetup", &params).unwrap();
        assert_eq!(plot_page(s.doc().unwrap(), "Layout1").margins_mm, cadcraft_doc::PageSetup::default().margins_mm);
    }

    #[test]
    fn apply_to_layout_keeps_custom_dimensions_when_the_name_is_a_standard_paper() {
        let mut st = state("Layout1");
        st.page.paper = cadcraft_doc::PageSetup::default().paper;
        st.page.width_mm = 333.3;
        st.page.height_mm = 444.4;

        let plot = plot_params(&st, None);
        assert_eq!(plot["width"], json!(333.3));
        assert_eq!(plot["height"], json!(444.4));
        assert!(plot.get("paper").is_none());

        let params = apply_to_layout_params(&st);
        assert_eq!(params["device"], json!("None"));
        assert_eq!(params["width"], json!(333.3));
        assert_eq!(params["height"], json!(444.4));
        assert!(params.get("paper").is_none());

        let mut session = Session::new();
        session.execute("pagesetup", &params).unwrap();
        let saved = &session.doc().unwrap().layout("Layout1").unwrap().page;
        assert_eq!((saved.width_mm, saved.height_mm), (333.3, 444.4));
        assert_eq!(saved.paper, "User (333.30 x 444.40 MM)");
    }

    #[test]
    fn sheet_sketch_accessibility_description_tracks_size_orientation_and_margins() {
        let mut page = cadcraft_doc::PageSetup {
            paper: "Custom sheet".into(),
            width_mm: 300.0,
            height_mm: 400.0,
            margins_mm: [10.0, 20.0, 30.0, 40.0],
            landscape: false,
            ..Default::default()
        };
        let portrait = sheet_sketch_accessibility_description(&page);
        assert!(portrait.contains("Custom sheet; 300.0 × 400.0 mm"));
        assert!(portrait.contains("260.0 × 340.0 mm"));

        page.landscape = true;
        let landscape = sheet_sketch_accessibility_description(&page);
        assert!(landscape.contains("Custom sheet; 400.0 × 300.0 mm"));
        assert!(landscape.contains("360.0 × 240.0 mm"));
        assert_ne!(portrait, landscape, "the accessible description follows orientation");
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

        st.target = "Layout1".into();
        st.page = plot_page(&cadcraft_doc::Drawing::new_metric(), "Layout1");
        let params = plot_params(&st, None);
        assert!(params.get("center").is_none() && params.get("offset").is_none(), "layout plots retain their page setup mapping");
    }

    #[test]
    fn window_pick_brings_the_dialog_back_with_the_picked_window() {
        let ctx = egui::Context::default();
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        set_temp(&ctx, "plot_state", state("Model"));
        set_temp(&ctx, PICKING_WINDOW, true);
        app.start("plotwindow");
        plot_window_resume(&mut app, &ctx);
        assert_eq!(app.ui.dialog, None, "still picking");
        app.session.cmdline("2,3").unwrap();
        app.session.cmdline("12,9").unwrap();
        plot_window_resume(&mut app, &ctx);
        assert_eq!(app.ui.dialog.as_deref(), Some("plot"));
        let st = temp::<PlotState>(&ctx, "plot_state").unwrap();
        assert_eq!((st.page.plot_area.as_str(), st.window), ("window", [2.0, 3.0, 12.0, 9.0]));
        // A cancelled pick brings the dialog back unchanged.
        app.ui.dialog = None;
        set_temp(&ctx, PICKING_WINDOW, true);
        app.start("plotwindow");
        app.session.input(cadcraft_engine::Input::Cancel).ok();
        plot_window_resume(&mut app, &ctx);
        assert_eq!(app.ui.dialog.as_deref(), Some("plot"));
        assert_eq!(temp::<PlotState>(&ctx, "plot_state").unwrap().window, [2.0, 3.0, 12.0, 9.0]);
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
