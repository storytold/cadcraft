//! The Layer Properties Manager (LAYER): filter tree, layer table with inline editing, colour /
//! linetype / lineweight pickers, layer states and, inside a layout viewport, the VP Freeze and
//! VP Color columns. Every change runs an engine command (`layer.*`, `layerstate.*`, `vplayer`,
//! `linetype`).

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::{Handle, Layer, Lineweight};
use craft::behavior::overlay::MinWidth;
use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, Props as _, Show, ShowContainer as _, Sizing, Trigger};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Divider, Shade, Text};
use craft::ui::menu::MenuItem;
use craft::ui::popover::Popover;
use craft::ui::runtime::focus::FocusRequest;
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, TextField};
use egui::{Color32, Rect, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};

use crate::CadApp;
use crate::icons::{self, Icon};
use crate::theme::Tokens;

/// Dialog-local UI state (kept in egui memory between frames).
#[derive(Clone, Debug, Default)]
struct LpmState {
    /// 0 = All, 1 = All Used Layers.
    filter: u8,
    search: String,
    selected: Option<String>,
    /// (layer, buffer, opening) while renaming.
    renaming: Option<(String, String, bool)>,
    /// (layer, buffer, opening) while editing the description.
    describing: Option<(String, String, bool)>,
    sort_desc: bool,
    state_name: String,
    state_sel: Option<String>,
}

impl LpmState {
    fn clear_missing_selection(&mut self, drawing: Option<&cadcraft_doc::Drawing>) {
        if self.selected.as_deref().is_some_and(|name| drawing.and_then(|d| d.layer(name)).is_none()) {
            self.selected = None;
        }
    }
}

fn rgb32(r: Rgb) -> Color32 {
    Color32::from_rgb(r.0, r.1, r.2)
}

/// A colour swatch.
pub fn swatch(p: &egui::Painter, r: Rect, c: Color) {
    swatch_rgb(p, r, c.resolve(Color::WHITE, Color::WHITE));
}

fn swatch_rgb(p: &egui::Painter, r: Rect, c: Rgb) {
    p.rect_filled(r, 1.0, rgb32(c));
    p.rect_stroke(r, 1.0, Stroke::new(1.0, Color32::from_gray(25)), egui::StrokeKind::Inside);
}

/// A colour button (swatch + name) that opens the Select Color popup: the AutoCAD Color Index
/// palette and a true-colour editor. Returns the picked colour. `by` adds ByLayer/ByBlock.
pub fn color_button(ui: &mut egui::Ui, id: egui::Id, current: Color, by: bool, width: f32) -> Option<Color> {
    let label = current.name();
    color_button_resolved(ui, id, current, current.resolve(Color::WHITE, Color::WHITE), &label, by, width)
}

/// A colour button whose swatch has already been resolved through its layer/block context.
/// `current` remains the value selected in the palette and `label` remains its logical name
/// (for example, a blue swatch can still be labelled `ByLayer`).
pub fn color_button_resolved(ui: &mut egui::Ui, id: egui::Id, current: Color, resolved: Rgb, label: &str, by: bool, width: f32) -> Option<Color> {
    let t = Tokens::get();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 2.0, t.control_hover.gamma_multiply(0.5));
    }
    swatch_rgb(p, Rect::from_min_size(pos2(rect.left() + 3.0, rect.center().y - 6.0), vec2(12.0, 12.0)), resolved);
    p.text(pos2(rect.left() + 20.0, rect.center().y), egui::Align2::LEFT_CENTER, crate::i18n::t(label), crate::theme::body(), t.text);
    let mut out = None;
    let popover = Popover::new(crate::tl!("Select Color"), Bind::kept())
        .id(id.with("popover"))
        .overlay(|o| o.opened_by(&resp, Trigger::Click).min_width(MinWidth::Points(300.0)))
        .show(ui, |ui, cx| {
            out = color_palette(ui, id, current, by);
            if out.is_some() {
                cx.request_close();
            }
        });
    crate::framework::return_drawing_focus_after_pointer_popover(ui, &resp, popover.output.closed);
    out
}

/// The palette body (index colours + true colour).
pub fn color_palette(ui: &mut egui::Ui, id: egui::Id, current: Color, by: bool) -> Option<Color> {
    let tab_id = id.with("tab");
    let mut tab = ui.data_mut(|d| d.get_temp::<u8>(tab_id)).unwrap_or(if matches!(current, Color::True(_)) { 1 } else { 0 });
    let mut out = None;
    tab = crate::dialogs::page_tabs(ui, crate::tl!("Color"), usize::from(tab), [crate::tl!("Index Color"), crate::tl!("True Color")]) as u8;
    ui.data_mut(|d| d.insert_temp(tab_id, tab));
    crate::dialogs::rule(ui);
    let cell = |ui: &mut egui::Ui, color: Color, out: &mut Option<Color>| {
        let size = 11.0;
        let (r, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
        let c = color.resolve(Color::WHITE, Color::WHITE);
        ui.painter().rect_filled(r.shrink(0.5), 0.0, Color32::from_rgb(c.0, c.1, c.2));
        let sel = current == color;
        if sel || resp.hovered() {
            ui.painter().rect_stroke(r, 0.0, Stroke::new(if sel { 2.0 } else { 1.0 }, Color32::WHITE), egui::StrokeKind::Inside);
        }
        let label =
            if let Color::Index(i) = color { crate::tf!("Index color: {index}", index = format!("{i:03}")) } else { crate::tl!("Black").to_owned() };
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, resp.enabled(), sel, &label));
        if resp.on_hover_text(label).clicked() {
            *out = Some(color);
        }
    };
    if tab == 0 {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        // The 240 graded colours: 24 hues × 10 shades.
        for shade in [0u8, 2, 4, 6, 8, 1, 3, 5, 7, 9] {
            ui.horizontal(|ui| {
                for hue in 0..24u8 {
                    cell(ui, Color::Index(10 + hue * 10 + shade), &mut out);
                }
            });
        }
        // Keep this final row on a fixed grid. An incomplete row must not stretch its cells.
        ui.horizontal(|ui| {
            for i in 1..=9u8 {
                cell(ui, Color::Index(i), &mut out);
            }
            cell(ui, Color::True(Rgb(0, 0, 0)), &mut out);
            for i in 250..=255 {
                cell(ui, Color::Index(i), &mut out);
            }
        });
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        ui.add_space(6.0);
        if by {
            ui.horizontal(|ui| {
                if Button::new(crate::tl!("ByLayer")).show(ui).clicked() {
                    out = Some(Color::ByLayer);
                }
                if Button::new(crate::tl!("ByBlock")).show(ui).clicked() {
                    out = Some(Color::ByBlock);
                }
            });
        }
        Text::new(crate::tf!("Current: {color}", color = crate::i18n::t(&current.name()))).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
    } else {
        let rid = id.with("rgb");
        let start = current.resolve(Color::Index(7), Color::Index(7));
        let mut color = ui.data(|d| d.get_temp::<Color32>(rid)).unwrap_or_else(|| rgb32(start));
        spectrum(ui, &mut color);
        if Button::new(crate::tl!("Apply true color")).show(ui).clicked() {
            out = Some(Color::True(Rgb(color.r(), color.g(), color.b())));
            ui.data_mut(|d| d.remove::<Color32>(rid));
        } else {
            ui.data_mut(|d| d.insert_temp(rid, color));
        }
    }
    out
}

/// CAD true colours have no alpha. The compact picker supplies the channel
/// fields and the hex editor as well as the hue and saturation controls.
///
/// Every caller shows it in a popover. A text field asks to be scrolled into view as it is typed in, and that request
/// would go to the scroll area the popover was opened from: the list behind it scrolls and, once the button that
/// opened the popover is out of view, the popover closes. A scroll area that scrolls neither way keeps the request here.
fn spectrum(ui: &mut egui::Ui, color: &mut Color32) -> bool {
    use craft::color_ui::ui::{ColorPicker, PickedColor};
    let mut picked = PickedColor::rgb((*color).into());
    egui::ScrollArea::neither().show(ui, |ui| {
        let _ = ColorPicker::new(crate::tl!("Color"), Bind::bound(&mut picked)).alpha(false).eyedropper(false).hex_unfocused(true).show(ui);
    });
    let next = Color32::from(picked.color);
    let changed = next != *color;
    *color = next;
    changed
}

/// An editable true-colour swatch for preferences and formatted text.
pub(crate) fn true_color(ui: &mut egui::Ui, color: Color32, label: Option<egui::Id>) -> Option<Color32> {
    let name = crate::tl!("Color");
    let well = craft::ui::choice::Swatch::new(name, craft::theme::Srgba::from(color)).show(ui);
    if let Some(label) = label {
        well.response.clone().labelled_by(label);
    }
    let mut next = color;
    let mut changed = false;
    craft::ui::popover::Popover::new(name, Bind::kept())
        .id(well.response.id.with("rgb"))
        .overlay(|overlay| overlay.opened_by(&well.response, craft::ui::contract::Trigger::Click))
        .show(ui, |ui, _| {
            changed = spectrum(ui, &mut next);
        });
    changed.then_some(next)
}

/// A small horizontal bar showing a lineweight.
fn lw_sample(p: &egui::Painter, r: Rect, lw: Lineweight, c: Color32) {
    let w = match lw {
        Lineweight::Mm100(v) => (f32::from(v) / 100.0 * 3.0).clamp(1.0, 7.0),
        _ => 1.0,
    };
    p.line_segment([pos2(r.left(), r.center().y), pos2(r.right(), r.center().y)], Stroke::new(w, c));
}

/// A linetype preview drawn from its own dash pattern.
fn lt_sample(p: &egui::Painter, r: Rect, lt: Option<&cadcraft_doc::Linetype>, c: Color32) {
    let y = r.center().y;
    let Some(lt) = lt.filter(|l| !l.pattern.is_empty() && l.pattern.iter().any(|e| e.length.abs() > 1e-9)) else {
        p.line_segment([pos2(r.left(), y), pos2(r.right(), y)], Stroke::new(1.0, c));
        return;
    };
    let total: f64 = lt.pattern.iter().map(|e| e.length.abs()).sum::<f64>().max(1e-9);
    let k = f64::from(r.width()) / 2.0 / total;
    let mut x = f64::from(r.left());
    let mut guard = 0;
    while x < f64::from(r.right()) && guard < 200 {
        for e in &lt.pattern {
            let l = e.length.abs() * k;
            let x1 = (x + l).min(f64::from(r.right()));
            if e.length > 0.0 {
                p.line_segment([pos2(x as f32, y), pos2(x1 as f32, y)], Stroke::new(1.0, c));
            } else if e.length == 0.0 {
                p.circle_filled(pos2(x as f32, y), 0.8, c);
            }
            x = x1.max(x + 1.0);
            guard += 1;
        }
    }
}

/// Status column: a green check for the current layer, a sheet for the others.
fn status_icon(p: &egui::Painter, r: Rect, current: bool, used: bool) {
    if current {
        let g = Color32::from_rgb(0x4c, 0xc2, 0x5a);
        p.line_segment([pos2(r.left() + 3.0, r.center().y), pos2(r.left() + 7.0, r.bottom() - 4.0)], Stroke::new(2.0, g));
        p.line_segment([pos2(r.left() + 7.0, r.bottom() - 4.0), pos2(r.right() - 3.0, r.top() + 3.0)], Stroke::new(2.0, g));
    } else {
        let t = Tokens::get();
        let c = if used { t.icon } else { t.text_faint };
        let pts = vec![
            pos2(r.left() + 2.0, r.center().y + 1.0),
            pos2(r.center().x, r.top() + 4.0),
            pos2(r.right() - 2.0, r.center().y - 1.0),
            pos2(r.center().x, r.bottom() - 3.0),
        ];
        p.add(egui::Shape::closed_line(pts, Stroke::new(1.2, c)));
    }
}

/// The key layer lists sort by: the name, ignoring case (the Layer Properties Manager and the
/// Layers palette list layers in the same order, #2858).
pub(crate) fn natural_lower(s: &str) -> String {
    s.to_lowercase()
}

/// Whether the delete alert belongs to the open manager and its active drawing.
pub(crate) fn delete_alert_open(app: &CadApp) -> bool {
    app.ui.dialog.as_deref() == Some("layers")
        && app.layer_delete_refusal.as_ref().is_some_and(|(uid, _)| app.session.state().is_ok_and(|st| st.uid == *uid))
}

/// Drop a refusal when its manager or drawing is no longer active. Commands can switch away and
/// back between frames, so check after dispatch as well as when drawing the dialogs.
pub(crate) fn clear_inactive_delete_alert(app: &mut CadApp) {
    if !delete_alert_open(app) {
        app.layer_delete_refusal = None;
    }
}

/// The Layer Properties Manager window.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let sid = egui::Id::unique("lpm_state");
    let mut st: LpmState = ctx.data_mut(|d| d.get_temp(sid)).unwrap_or_default();
    let mut actions: Vec<(&str, Value)> = Vec::new();
    let dst = app.session.try_state();
    st.clear_missing_selection(dst.map(|dst| dst.doc.as_ref()));
    let Some(dst) = dst else {
        *open = false;
        ctx.data_mut(|dd| dd.insert_temp(sid, st));
        return;
    };
    let uid = dst.uid;
    let d = &dst.doc;
    let cur = d.header.str("CLAYER", "0");
    let used = used_layers(d);
    let vp: Option<(Handle, cadcraft_doc::Viewport)> = dst.active_viewport();
    let linetypes: cadcraft_doc::NamedList<cadcraft_doc::Linetype> = d.linetypes.clone();
    let library: Vec<String> = cadcraft_doc::library::standard_linetypes().into_iter().map(|l| l.name).filter(|n| d.linetype(n).is_none()).collect();
    let states: Vec<String> = d.layer_states.iter().map(|s| s.name.clone()).collect();
    let mut layers: Vec<Layer> = d.layers.to_vec();
    layers.sort_by_key(|l| natural_lower(&l.name));
    if st.sort_desc {
        layers.reverse();
    }
    let total = layers.len();
    let q = st.search.to_lowercase();
    let shown: Vec<Layer> = layers
        .into_iter()
        .filter(|l| st.filter == 0 || used.contains(&l.name.to_ascii_lowercase()))
        .filter(|l| q.is_empty() || matches_filter(&q, &l.name.to_lowercase()))
        .collect();
    let title = match &vp {
        Some(_) => "Layer Properties Manager — current viewport",
        None => "Layer Properties Manager",
    };
    crate::dialogs::tool(
        ctx,
        egui::Id::unique("lpm_window"),
        Dialog::new(crate::i18n::t(title).to_string()).opened(Bind::bound(open)).resizable(true).overlay(|layer| layer.size(vec2(1180.0, 440.0))),
        |ui| {
            ui.set_min_width(640.0_f32.min(ui.available_width()));
            // ----- tool row -----
            ui.horizontal(|ui| {
                if icons::button(ui, Icon::Plus, 24.0, "New Layer", false).clicked() {
                    let mut n = 1;
                    while d.layer(&format!("Layer{n}")).is_some() {
                        n += 1;
                    }
                    let name = format!("Layer{n}");
                    actions.push(("layer.new", json!({ "name": name })));
                    st.renaming = Some((name.clone(), name.clone(), true));
                    st.selected = Some(name);
                }
                if icons::button(ui, Icon::Close, 24.0, "Delete Layer", false).clicked()
                    && let Some(s) = &st.selected
                {
                    actions.push(("layer.delete", json!({ "name": s })));
                }
                if icons::button(ui, Icon::MakeCurrent, 24.0, "Set Current", false).clicked()
                    && let Some(s) = &st.selected
                {
                    actions.push(("layer.current", json!({ "name": s })));
                }
                Divider::vertical().show(ui);
                // Layer states.
                Text::new(crate::tl!("Layer State")).show(ui);
                let label = st.state_sel.clone().unwrap_or_else(|| crate::tl!("Unsaved Layer State").into());
                let mut saved_states = states.iter().map(|name| Entry::new(Some(name.clone()), name.clone())).collect::<Vec<_>>();
                if saved_states.is_empty() {
                    saved_states.push(Entry::heading(crate::tl!("No saved layer states")));
                }
                crate::framework::select(crate::tl!("Layer State"), Bind::bound(&mut st.state_sel), &saved_states).unlisted_label(label).show(ui);
                let has = st.state_sel.is_some();
                if Button::new(crate::tl!("Restore")).enabled(has).show(ui).clicked()
                    && let Some(s) = &st.state_sel
                {
                    actions.push(("layerstate.restore", json!({ "name": s })));
                }
                if Button::new(crate::tl!("Delete")).enabled(has).show(ui).clicked()
                    && let Some(s) = st.state_sel.take()
                {
                    actions.push(("layerstate.delete", json!({ "name": s })));
                }
                TextField::new(crate::tl!("New state name"), Bind::bound(&mut st.state_name))
                    .limit(None)
                    .placeholder(crate::tl!("New state name"))
                    .width_chars(13)
                    .show(ui)
                    .response
                    .on_hover_text(crate::tl!("New state name"));
                if Button::new(crate::tl!("Save State")).enabled(!st.state_name.trim().is_empty()).show(ui).clicked() {
                    let n = st.state_name.trim().to_string();
                    actions.push(("layerstate.save", json!({ "name": n })));
                    st.state_sel = Some(n);
                    st.state_name.clear();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    TextField::new(crate::tl!("Search for layer"), Bind::bound(&mut st.search))
                        .limit(None)
                        .placeholder(crate::tl!("Search for layer"))
                        .width_chars(18)
                        .keeps_on_escape()
                        .show(ui)
                        .response
                        .on_hover_text(crate::tl!("Search for layer"));
                    icons::paint(
                        ui.painter(),
                        Rect::from_center_size(ui.cursor().right_center() - vec2(8.0, 0.0), vec2(14.0, 14.0)),
                        Icon::Search,
                        false,
                    );
                    ui.add_space(18.0);
                });
            });
            crate::dialogs::rule(ui);
            // The overlay can scroll the entire form. Reserve the summary row
            // before sizing the table so it stays visible below the scrollbar.
            let footer = ui.text_style_height(&egui::TextStyle::Small) + 4.0 * ui.spacing().item_spacing.y;
            let avail = (ui.clip_rect().bottom() - ui.cursor().top() - footer).clamp(90.0, 330.0);
            ui.horizontal_top(|ui| {
                // Cap the row: the vertical separator below takes all the height it is offered, and a
                // resizable window offers its whole previous height, so the window grew every frame (#29).
                ui.set_max_height(avail);
                // ----- filter tree -----
                ui.allocate_ui_with_layout(vec2(150.0, avail), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_min_width(150.0);
                    Text::new(crate::tl!("Filters")).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                    for (i, l) in ["All", "All Used Layers"].iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add_space(if i == 0 { 0.0 } else { 14.0 });
                            if crate::dialogs::choice(ui, crate::i18n::t(l), st.filter == i as u8, false).clicks > 0 {
                                st.filter = i as u8;
                            }
                        });
                    }
                    ui.add_space(8.0);
                    if let Some((h, _)) = &vp {
                        Text::new(crate::tf!("Viewport {id}", id = h.hex())).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                    }
                });
                Divider::vertical().show(ui);
                // ----- the table -----
                ui.vertical(|ui| {
                    egui::ScrollArea::both().id_salt("lpm_table").auto_shrink([false, false]).max_height(avail).show(ui, |ui| {
                        let mut cols: Vec<&str> =
                            vec!["Status", "Name", "On", "Freeze", "Lock", "Plot", "Color", "Linetype", "Lineweight", "Transparency"];
                        if vp.is_some() {
                            cols.extend(["VP Freeze", "VP Color"]);
                        }
                        cols.extend(["New VP Freeze", "Description"]);
                        egui::Grid::new("lpm_grid").striped(true).num_columns(cols.len()).spacing(vec2(7.0, 3.0)).min_row_height(22.0).show(
                            ui,
                            |ui| {
                                for h in &cols {
                                    if *h == "Name" {
                                        let arrow = if st.sort_desc { " ▼" } else { " ▲" };
                                        let clicked = craft::ui::runtime::env::with_env(
                                            ui,
                                            |o| {
                                                o.values.set(craft::ui::buttons::ControlPlace::CallToAction);
                                            },
                                            |ui| {
                                                crate::dialogs::grid_cell(
                                                    ui,
                                                    Button::new(format!("{}{arrow}", crate::tl!("Name")))
                                                        .id_salt("lpm_sort_name")
                                                        .variant(craft::theme::Variant::GHOST)
                                                        .size(craft::theme::ControlSize::Sm)
                                                        .sizing(Sizing::Content),
                                                )
                                                .clicked()
                                            },
                                        );
                                        if clicked {
                                            st.sort_desc = !st.sort_desc;
                                        }
                                    } else {
                                        crate::dialogs::grid_cell(ui, crate::dialogs::grid_label(crate::i18n::t(h)).role(TypeRole::BodyStrong));
                                    }
                                }
                                ui.end_row();
                                for l in &shown {
                                    row(
                                        ui,
                                        LayerRow {
                                            layer: l,
                                            current: &cur,
                                            used: &used,
                                            viewport: vp.as_ref(),
                                            linetypes: &linetypes,
                                            library: &library,
                                            state: &mut st,
                                            actions: &mut actions,
                                        },
                                    );
                                    ui.end_row();
                                }
                            },
                        );
                    });
                });
            });
            crate::dialogs::rule(ui);
            ui.horizontal(|ui| {
                Text::new(crate::tf!(
                    "Layers displayed: {shown} of {total}.   Current layer: {layer}",
                    shown = shown.len(),
                    total = total,
                    layer = cur
                ))
                .role(TypeRole::Caption)
                .shade(Shade::Muted)
                .show(ui);
            });
        },
    );
    if *open
        && delete_alert_open(app)
        && let Some((_, text)) = &app.layer_delete_refusal
        && not_deleted_alert(ctx, text, app.shows_modal() || app.framework_dialogs.shows_modal())
    {
        app.layer_delete_refusal = None;
        ctx.request_repaint();
    }
    let refused = run_actions(app, actions);
    st.clear_missing_selection(app.session.try_doc());
    if !*open {
        app.layer_delete_refusal = None;
    } else if let Some(message) = refused {
        app.layer_delete_refusal = Some((uid, message));
        ctx.request_repaint();
    }
    ctx.data_mut(|dd| dd.insert_temp(sid, st));
}

/// Run the dialog's actions in order. Each one's error is echoed to the command line
/// ([`CadApp::run`]); a refused Delete Layer's error is also returned, for the alert.
fn run_actions(app: &mut CadApp, actions: Vec<(&str, Value)>) -> Option<String> {
    let mut refused = None;
    for (c, p) in actions {
        if let Err(e) = app.run(c, p)
            && c == "layer.delete"
        {
            refused = Some(e);
        }
    }
    refused
}

/// Show the refusal and return whether the user dismissed it. `covered` accounts for a prompt
/// (the app's own or a framework dialog) drawn later in this pass, before egui knows it is the
/// top modal.
fn not_deleted_alert(ctx: &egui::Context, text: &str, covered: bool) -> bool {
    let mut close = false;
    let modal = crate::modal::instant(ctx, egui::Id::unique("lpm_not_deleted")).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(egui::RichText::new(crate::tl!("Layer Not Deleted")).strong());
        ui.add_space(4.0);
        ui.label(text);
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            close = ui.add(egui::Button::new(crate::tl!("OK")).min_size(vec2(84.0, 22.0))).clicked();
        });
    });
    !covered
        && modal.is_top_modal
        && (crate::framework::take_escape(ctx) || ctx.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape)) || close)
}

/// One Layer Properties Manager row.
struct LayerRow<'a> {
    layer: &'a Layer,
    current: &'a str,
    used: &'a std::collections::HashSet<String>,
    viewport: Option<&'a (Handle, cadcraft_doc::Viewport)>,
    linetypes: &'a cadcraft_doc::NamedList<cadcraft_doc::Linetype>,
    library: &'a [String],
    state: &'a mut LpmState,
    actions: &'a mut Vec<(&'static str, Value)>,
}

pub(crate) fn state_button(ui: &mut egui::Ui, icon: Icon, size: f32, tip: &str, selected: bool) -> egui::Response {
    icons::button_bare(ui, icon, size, tip, selected).on_hover_text(format!(
        "{}\n{}",
        crate::i18n::t(tip),
        crate::tl!("Shift-click: invert this state on all other layers")
    ))
}

pub(crate) fn state_action(shift: bool, name: &str, property: &str, value: bool) -> (&'static str, Value) {
    if shift { ("layer.invertothers", json!({"name":name,"property":property})) } else { ("layer.set", json!({"name":name,property:value})) }
}

fn row(ui: &mut egui::Ui, args: LayerRow<'_>) {
    let LayerRow { layer: l, current: cur, used, viewport: vp, linetypes, library, state: st, actions } = args;
    let t = Tokens::get();
    let name = layer_identity(ui, l, cur, used, st, actions);
    // On / Freeze / Lock / Plot.
    if state_button(ui, if l.on { Icon::Bulb } else { Icon::BulbOff }, 20.0, "On/Off", false).clicked() {
        actions.push(state_action(ui.input(|i| i.modifiers.shift), &name, "on", !l.on));
    }
    if state_button(ui, if l.frozen { Icon::Snowflake } else { Icon::Sun }, 20.0, "Freeze/Thaw in all viewports", false).clicked() {
        actions.push(state_action(ui.input(|i| i.modifiers.shift), &name, "frozen", !l.frozen));
    }
    if state_button(ui, if l.locked { Icon::Lock } else { Icon::Unlock }, 20.0, "Lock/Unlock", false).clicked() {
        actions.push(state_action(ui.input(|i| i.modifiers.shift), &name, "locked", !l.locked));
    }
    let pr = icons::button(ui, Icon::Plot, 20.0, if l.plot { "Plot (click: do not plot)" } else { "Do not plot (click: plot)" }, false);
    if !l.plot {
        let r = pr.rect.shrink(3.0);
        ui.painter().line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.6, Color32::from_rgb(0xe0, 0x50, 0x50)));
    }
    if pr.clicked() {
        actions.push(("layer.set", json!({ "name": name, "plot": !l.plot })));
    }
    // Color.
    if let Some(c) = color_button(ui, egui::Id::unique(("lpm_color", &name)), l.color, false, 96.0) {
        actions.push(("layer.set", json!({ "name": name, "color": c.name() })));
    }
    // Linetype.
    let lt_resp = ui
        .allocate_ui(vec2(130.0, 20.0), |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(130.0, 20.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 2.0, t.control_hover.gamma_multiply(0.5));
            }
            lt_sample(
                ui.painter(),
                Rect::from_min_size(pos2(r.left() + 3.0, r.top()), vec2(30.0, r.height())),
                linetypes.by_name(&l.linetype),
                t.text,
            );
            ui.painter().text(pos2(r.left() + 38.0, r.center().y), egui::Align2::LEFT_CENTER, &l.linetype, crate::theme::body(), t.text);
            resp
        })
        .inner;
    Popover::new(crate::tl!("Linetype"), Bind::kept())
        .id(egui::Id::unique(("lpm_lt", &name)))
        .overlay(|o| o.opened_by(&lt_resp, Trigger::Click).min_width(MinWidth::Points(240.0)))
        .show(ui, |ui, cx| {
            Text::new(crate::tl!("Loaded linetypes")).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            for lt in linetypes.iter().filter(|x| !["bylayer", "byblock"].contains(&x.name.to_ascii_lowercase().as_str())) {
                let (r, resp) = ui.allocate_exact_size(vec2(230.0, 20.0), Sense::click());
                if resp.hovered() || lt.name.eq_ignore_ascii_case(&l.linetype) {
                    ui.painter().rect_filled(r, 2.0, t.accent.gamma_multiply(if resp.hovered() { 0.6 } else { 0.3 }));
                }
                lt_sample(ui.painter(), Rect::from_min_size(pos2(r.left() + 4.0, r.top()), vec2(50.0, r.height())), Some(lt), t.text);
                ui.painter().text(pos2(r.left() + 62.0, r.center().y), egui::Align2::LEFT_CENTER, &lt.name, crate::theme::body(), t.text);
                if resp.on_hover_text(&lt.description).clicked() {
                    actions.push(("layer.set", json!({ "name": name, "linetype": lt.name })));
                    cx.request_close();
                }
            }
            if !library.is_empty() {
                crate::dialogs::rule(ui);
                let load = Button::new(crate::tl!("Load...")).show(ui).response;
                craft::ui::menu::Menu::new(crate::tl!("Load...")).id_salt(("linetype_load", &name)).opened_by(&load, Trigger::Click).show(
                    ui,
                    |ui, _| {
                        for n in library {
                            if MenuItem::new(n.to_string()).show(ui).ran {
                                actions.push(("linetype", json!({ "load": n })));
                                actions.push(("layer.set", json!({ "name": name, "linetype": n })));
                                cx.request_close();
                            }
                        }
                        Divider::horizontal().show(ui);
                        if MenuItem::new(crate::tl!("Load all")).show(ui).ran {
                            actions.push(("linetype", json!({ "load": "*" })));
                            cx.request_close();
                        }
                    },
                );
            }
        });
    // Lineweight.
    let lw_resp = ui
        .allocate_ui(vec2(100.0, 20.0), |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(100.0, 20.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 2.0, t.control_hover.gamma_multiply(0.5));
            }
            lw_sample(ui.painter(), Rect::from_min_size(pos2(r.left() + 3.0, r.top()), vec2(22.0, r.height())), l.lineweight, t.text);
            ui.painter().text(
                pos2(r.left() + 30.0, r.center().y),
                egui::Align2::LEFT_CENTER,
                crate::i18n::t(&l.lineweight.name()),
                crate::theme::body(),
                t.text,
            );
            resp
        })
        .inner;
    egui::Popup::from_toggle_button_response(&lw_resp)
        .id(egui::Id::unique(("lpm_lw", &name)))
        .width(170.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                let opts = std::iter::once(Lineweight::Default).chain(Lineweight::STANDARD.iter().map(|v| Lineweight::Mm100(*v)));
                for lw in opts {
                    let (r, resp) = ui.allocate_exact_size(vec2(160.0, 20.0), Sense::click());
                    if resp.hovered() || lw == l.lineweight {
                        ui.painter().rect_filled(r, 2.0, t.accent.gamma_multiply(if resp.hovered() { 0.6 } else { 0.3 }));
                    }
                    lw_sample(ui.painter(), Rect::from_min_size(pos2(r.left() + 4.0, r.top()), vec2(40.0, r.height())), lw, t.text);
                    ui.painter().text(
                        pos2(r.left() + 52.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        crate::i18n::t(&lw.name()),
                        crate::theme::body(),
                        t.text,
                    );
                    if resp.clicked() {
                        let v = match lw {
                            Lineweight::Mm100(v) => json!(f64::from(v) / 100.0),
                            _ => json!("Default"),
                        };
                        actions.push(("layer.set", json!({ "name": name, "lineweight": v })));
                        ui.close();
                    }
                }
            });
        });
    // Transparency (commits when the drag or edit ends).
    let transparency =
        NumberField::named(crate::tl!("Transparency"), Bind::given(f64::from(l.transparency)).policy(craft::behavior::EditPolicy::OnCommit))
            .id_salt(("lpm_tr", &name))
            .whole_only(true)
            .range(0.0..=90.0)
            .max_decimals(0)
            .scrub_step(0.5)
            .sizing(Sizing::Content)
            .show(ui);
    if let Some(&value) = transparency.edit.events.committed()
        && value as u8 != l.transparency
    {
        actions.push(("layer.set", json!({ "name": name, "transparency": value as u8 })));
    }
    // VP Freeze / VP Color (inside a layout viewport).
    if let Some((h, v)) = vp {
        let vf = v.frozen_layers.iter().any(|f| f.eq_ignore_ascii_case(&name));
        if icons::button(ui, if vf { Icon::Snowflake } else { Icon::Sun }, 20.0, "Freeze/Thaw in the current viewport", false).clicked() {
            let key = if vf { "thaw" } else { "freeze" };
            actions.push(("vplayer", json!({ "handle": h.hex(), key: [name] })));
        }
        let vc = v.layer_colors.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name)).map(|(_, c)| *c);
        ui.horizontal(|ui| {
            if let Some(c) = color_button(ui, egui::Id::unique(("lpm_vpcolor", &name)), vc.unwrap_or(l.color), false, 96.0) {
                actions.push(("vplayer", json!({ "handle": h.hex(), "colors": { name.clone(): c.name() } })));
            }
            if vc.is_some()
                && Button::new("×")
                    .size(craft::theme::ControlSize::Sm)
                    .show(ui)
                    .response
                    .on_hover_text(crate::tl!("Remove the viewport override"))
                    .clicked()
            {
                actions.push(("vplayer", json!({ "handle": h.hex(), "colors": { name.clone(): Value::Null } })));
            }
        });
    }
    // New VP Freeze.
    let nvf = icons::button(ui, if l.vp_freeze_new { Icon::Snowflake } else { Icon::Sun }, 20.0, "Freeze in new viewports", false);
    {
        // A small "new" mark distinguishes it from the Freeze column.
        let r = nvf.rect;
        ui.painter().rect_filled(Rect::from_min_size(r.right_bottom() - vec2(7.0, 7.0), vec2(6.0, 6.0)), 1.0, t.icon_accent);
    }
    if nvf.clicked() {
        actions.push(("layer.set", json!({ "name": name, "newVpFreeze": !l.vp_freeze_new })));
    }
    // Description (double-click to edit).
    match st.describing.clone() {
        Some((n, mut buf, opening)) if n.eq_ignore_ascii_case(&name) => {
            let id = egui::Id::unique(("lpm_desc", &name));
            let mut field = TextField::new(crate::tl!("Description"), Bind::bound(&mut buf)).id(id).width_chars(22).limit(None).submits();
            if opening {
                field = field.request_focus(FocusRequest::Take);
            }
            let r = field.show(ui);
            let escaped = r.escaped || crate::framework::field_escaped(ui.ctx(), id);
            if escaped || r.submitted || r.text_lost_focus {
                if !escaped && buf != l.description {
                    actions.push(("layer.set", json!({ "name": name, "description": buf })));
                }
                st.describing = None;
            } else {
                st.describing = Some((n, buf, false));
            }
        }
        _ => {
            let text = if l.description.is_empty() { "—" } else { &l.description };
            let hint = crate::tl!("Double-click to edit the description");
            let tip = if l.description.is_empty() { hint.to_owned() } else { format!("{}\n{hint}", l.description) };
            let (rect, _) = ui.allocate_exact_size(egui::vec2(200.0, 20.0), Sense::hover());
            let r = Button::new(crate::tl!("Description"))
                .id_salt(("lpm_desc_cell", &name))
                .variant(craft::theme::Variant::GHOST)
                .align(craft::ui::primitives::HAlign::Start)
                .ink(if l.description.is_empty() { craft::ui::style::TextInk::Dimmed } else { craft::ui::style::TextInk::Normal })
                .painted(text.to_owned())
                .tooltip(tip)
                .show_at(ui, rect);
            ui.ctx().accesskit_node_builder(r.response.id, |node| {
                node.set_value(l.description.clone());
            });
            if crate::dialogs::activated_for_edit(&r) {
                st.describing = Some((name.clone(), l.description.clone(), true));
                ui.ctx().request_repaint();
            }
        }
    }
}

fn layer_identity(
    ui: &mut egui::Ui,
    l: &Layer,
    cur: &str,
    used: &std::collections::HashSet<String>,
    st: &mut LpmState,
    actions: &mut Vec<(&'static str, Value)>,
) -> String {
    let t = Tokens::get();
    let name = l.name.clone();
    let current = name.eq_ignore_ascii_case(cur);
    let is_used = used.contains(&name.to_ascii_lowercase());
    let selected = st.selected.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&name));
    // Status.
    let (sr, sresp) = ui.allocate_exact_size(vec2(22.0, 20.0), Sense::click());
    if selected {
        ui.painter().rect_filled(sr, 2.0, t.accent.gamma_multiply(0.35));
    }
    status_icon(ui.painter(), sr.shrink(2.0), current, is_used);
    let tip = if current {
        "Current layer"
    } else if is_used {
        "Layer contains objects (double-click to make current)"
    } else {
        "Layer is empty (double-click to make current)"
    };
    if sresp.on_hover_text(crate::i18n::t(tip)).double_clicked() {
        actions.push(("layer.current", json!({ "name": name })));
    }
    // Name (double-click or F2-style rename).
    match st.renaming.clone() {
        Some((n, mut buf, opening)) if n.eq_ignore_ascii_case(&name) => {
            let id = egui::Id::unique(("lpm_rename", &name));
            let mut field = TextField::new(crate::tl!("Name"), Bind::bound(&mut buf)).id(id).width_chars(17).limit(None).submits();
            if opening {
                field = field.request_focus(FocusRequest::Take);
            }
            let r = field.show(ui);
            let escaped = r.escaped || crate::framework::field_escaped(ui.ctx(), id);
            if escaped || r.submitted || r.text_lost_focus {
                if !escaped && buf.trim() != name && !buf.trim().is_empty() {
                    actions.push(("layer.set", json!({ "name": name, "newName": buf.trim() })));
                    st.selected = Some(buf.trim().to_string());
                }
                st.renaming = None;
            } else {
                st.renaming = Some((n, buf, false));
            }
        }
        _ => {
            let (nr, r) = ui.allocate_exact_size(vec2(150.0, 20.0), Sense::click());
            if selected {
                ui.painter().rect_filled(nr, 2.0, t.accent.gamma_multiply(0.45));
            } else if r.hovered() {
                ui.painter().rect_filled(nr, 2.0, t.control_hover.gamma_multiply(0.5));
            }
            ui.painter().text(pos2(nr.left() + 4.0, nr.center().y), egui::Align2::LEFT_CENTER, &name, crate::theme::body(), t.text);
            if r.clicked() {
                st.selected = Some(name.clone());
            }
            if r.double_clicked() && name != "0" && !name.eq_ignore_ascii_case("Defpoints") {
                st.renaming = Some((name.clone(), name.clone(), true));
            }
            crate::framework::context_menu(ui, crate::tl!("Layer"), &r, ("lpm_row_menu", &name), |ui| {
                if MenuItem::new(crate::tl!("Set Current")).show(ui).ran {
                    actions.push(("layer.current", json!({ "name": name })));
                }
                if MenuItem::new(crate::tl!("Rename Layer")).show(ui).ran {
                    st.renaming = Some((name.clone(), name.clone(), true));
                }
                if MenuItem::new(crate::tl!("Delete Layer")).show(ui).ran {
                    actions.push(("layer.delete", json!({ "name": name })));
                }
            });
        }
    }
    name
}

fn used_layers(d: &cadcraft_doc::Drawing) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    let ents = d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).chain(d.blocks.values().flat_map(|b| b.entities.iter()));
    for e in ents.take(5_000_000) {
        if !set.contains(&e.common.layer.to_ascii_lowercase()) {
            set.insert(e.common.layer.to_ascii_lowercase());
        }
        // Layers proxy graphics draw on are in use too (as in the engine's PURGE scan).
        if let cadcraft_doc::EntityKind::Unknown(u) = &e.kind {
            set.extend(u.graphics.iter().map(|g| g.common.layer.to_ascii_lowercase()));
        }
    }
    set
}

/// Layer search: plain text matches anywhere; `*` / `?` are wildcards.
/// Whether a lower-case layer name holds the lower-case text `q`, or is what the pattern `q` (with
/// `*` or `?`) stands for: what the layer lists' search fields keep.
pub(crate) fn matches_filter(q: &str, name: &str) -> bool {
    if !q.contains('*') && !q.contains('?') {
        return name.contains(q);
    }
    wild(&q.chars().collect::<Vec<_>>(), &name.chars().collect::<Vec<_>>())
}

fn wild(p: &[char], t: &[char]) -> bool {
    let (mut pi, mut ti, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while ti < t.len() {
        match p.get(pi) {
            Some('*') => {
                star = Some(pi);
                pi += 1;
                mark = ti;
            }
            Some(&c) if c == '?' || Some(&c) == t.get(ti) => {
                pi += 1;
                ti += 1;
            }
            _ => match star {
                Some(s) => {
                    pi = s + 1;
                    mark += 1;
                    ti = mark;
                }
                None => return false,
            },
        }
    }
    p.iter().skip(pi).all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_is_the_tenth_cell_on_the_same_grid() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(420., 420.)).build_ui_state(
            |ui, value: &mut Color| {
                if let Some(pick) = color_palette(ui, egui::Id::unique("palette-test"), *value, false) {
                    *value = pick;
                }
            },
            Color::Index(7),
        );
        let first = h.get_by_label("Index color: 001").rect();
        let second = h.get_by_label("Index color: 002").rect();
        let black = h.get_by_label("Black").rect();
        assert_eq!(first.size(), h.get_by_label("Index color: 010").rect().size());
        assert_eq!(black.size(), first.size());
        assert_eq!(black.top(), first.top());
        assert_eq!(black.left() - first.left(), 9.0 * (second.left() - first.left()));
        h.get_by_label("Black").click();
        h.run();
        assert_eq!(*h.state(), Color::True(Rgb(0, 0, 0)));
    }

    #[test]
    fn layer_search() {
        assert!(matches_filter("wal", "walls"));
        assert!(matches_filter("w*s", "walls"));
        assert!(matches_filter("?alls", "walls"));
        assert!(matches_filter("a-?", "a-墙") && !matches_filter("a-??", "a-墙"), "a character, not a byte");
        assert!(!matches_filter("x*", "walls"));
    }

    /// Issue #29: just opening the dialog must not grow its window frame after frame.
    #[test]
    fn dialog_keeps_its_height() {
        let mut session = cadcraft_engine::Session::new();
        session.open_drawing(cadcraft_engine::sample::default_sample(), "Bracket", None);
        let mut app = CadApp::new(session, crate::Services::default());
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0));
        let mut heights = Vec::new();
        for _ in 0..30 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let mut open = true;
                dialog(&mut app, ui.ctx(), &mut open);
            });
            out.textures_delta.clear();
            let id = egui::Id::unique("lpm_window");
            heights.push(craft::ui::runtime::overlay::entry(&ctx, id).map_or(0.0, |entry| entry.rect.height()));
        }
        let (first, last) = (heights[5], heights[29]);
        assert!(first > 0.0 && first < 700.0 && (last - first).abs() < 0.5, "window height drifted: {heights:?}");
    }

    #[test]
    fn deleting_the_selected_layer_clears_the_selection() {
        use egui_kittest::kittest::Queryable;
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.run("layer.new", json!({ "name": "Empty" })).unwrap();
        app.run("ui.dialog.layers", json!({})).unwrap();
        let sid = egui::Id::unique("lpm_state");
        let mut h = egui_kittest::Harness::builder()
            .with_size(vec2(1400.0, 900.0))
            .with_context_setup(move |ctx| {
                crate::framework::install_headless(ctx);
                crate::theme::install_fonts(ctx, "en");
                ctx.data_mut(|d| d.insert_temp(sid, LpmState { selected: Some("Empty".into()), ..LpmState::default() }));
            })
            .with_accessibility_check(false)
            .build_ui_state(|ui, app: &mut CadApp| crate::dialogs::show(app, ui.ctx()), app);
        h.run_steps(2);
        h.get_by_label("Delete Layer").click();
        h.run_steps(3);
        assert!(h.state().session.doc().unwrap().layer("Empty").is_none());
        assert!(h.ctx.data(|d| d.get_temp::<LpmState>(sid).unwrap().selected.is_none()));
    }

    /// Ask to quit, let the Save Changes prompt settle for `settled_frames` frames, then press Escape
    /// until it cancels. The prompt is a craft dialog, which ignores a key pressed on the frame it
    /// first appears, so a first Escape with no settled frames leaves it and the alert open.
    fn escape_save_changes(h: &mut egui_kittest::Harness<'_, CadApp>, settled_frames: usize, alert: &str) {
        use egui_kittest::kittest::Queryable;
        assert!(h.state_mut().request_quit());
        h.run_steps(settled_frames);
        assert!(h.state().close_prompt().is_some());
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        if settled_frames == 0 {
            assert!(h.state().close_prompt().is_some(), "the first Escape leaves Save Changes open");
            assert!(h.query_by_label(alert).is_some(), "the first Escape leaves the alert open");
            h.key_press(egui::Key::Escape);
            h.run_steps(3);
        }
        assert!(h.state().close_prompt().is_none(), "Escape cancels Save Changes");
        assert!(h.query_by_label(alert).is_some(), "the alert under it stays");
    }

    /// #2860: a refused Delete Layer explains why, takes its own dismissal keys, and belongs
    /// to the open manager for that drawing.
    #[test]
    fn a_refused_delete_says_why_in_an_alert() {
        use egui_kittest::kittest::Queryable;
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.run("layer.new", json!({ "name": "Walls", "current": true })).unwrap();
        app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
        app.run("layer.current", json!({ "name": "0" })).unwrap();
        app.run("ui.dialog.layers", json!({})).unwrap();
        // The app's fonts: egui's defaults have no ▲ for the sort arrow. The accessibility check is
        // off because some of the dialog's controls (a combo box, the rows' spin boxes) have no
        // accessible names yet, which this test is not about.
        let builder = egui_kittest::Harness::builder()
            .with_size(vec2(1400.0, 900.0))
            .with_context_setup(|ctx| {
                crate::framework::install_headless(ctx);
                crate::theme::install_fonts(ctx, "en");
            })
            .with_accessibility_check(false);
        let mut h = builder.build_ui_state(
            |ui, app: &mut CadApp| {
                crate::menus::shortcuts(app, ui.ctx());
                crate::cmdline::keyboard(app, ui.ctx());
                crate::dialogs::show(app, ui.ctx());
                crate::closing::prompt(app, ui);
            },
            app,
        );
        let sid = egui::Id::unique("lpm_state");
        let selected = LpmState { selected: Some("Walls".into()), ..LpmState::default() };
        h.ctx.data_mut(|d| d.insert_temp(sid, selected.clone()));
        h.run_steps(2);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Delete Layer").click();
        h.run_steps(3);
        let alert = "Layer \"Walls\" was not deleted: it has objects on it or is named by xdata.";
        assert!(h.query_by_label(alert).is_some(), "the alert says why");
        assert!(h.state().session.state().unwrap().doc.layer("Walls").is_some());
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(h.query_by_label(alert).is_none(), "OK closes the alert");
        // With the drawing focused, these keys would otherwise clear or submit its command line.
        for key in [egui::Key::Escape, egui::Key::Enter] {
            h.get_by_role_and_label(egui::accesskit::Role::Button, "Delete Layer").click();
            h.run_steps(3);
            assert!(h.query_by_label(alert).is_some());
            h.state_mut().cmd.buffer = "LINE".into();
            h.ctx.memory_mut(|m| m.request_focus(crate::framework::drawing_id()));
            h.key_press(key);
            h.run_steps(3);
            assert!(h.query_by_label(alert).is_none(), "{key:?} closes the alert");
            assert_eq!(h.state().cmd.buffer, "LINE", "{key:?} stays with the alert");
            assert!(!h.state().session.prompting());
        }
        // Save Changes opened above the alert takes the Escape alone.
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Delete Layer").click();
        h.run_steps(3);
        for settled_frames in [0, 3] {
            escape_save_changes(&mut h, settled_frames, alert);
        }

        h.ctx.memory_mut(|m| m.request_focus(crate::framework::drawing_id()));
        h.key_press(egui::Key::F1);
        h.run_steps(3);
        assert_eq!(h.state().ui.dialog.as_deref(), Some("commands"));
        h.state_mut().run("ui.dialog.layers", json!({})).unwrap();
        h.run_steps(3);
        assert!(h.query_by_label(alert).is_none(), "reopening the manager starts without an alert");
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Delete Layer").click();
        h.run_steps(3);
        assert!(h.query_by_label(alert).is_some());
        h.state_mut().run("ui.dialog.close", json!({})).unwrap();
        h.state_mut().run("ui.dialog.layers", json!({})).unwrap();
        h.run_steps(3);
        assert!(h.query_by_label(alert).is_none(), "close and reopen between frames clears the alert");
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Delete Layer").click();
        h.run_steps(3);
        assert!(h.query_by_label(alert).is_some());
        h.state_mut().session.new_drawing(false);
        h.run_steps(3);
        assert!(h.query_by_label(alert).is_none(), "the alert belongs to the previous drawing");
        h.state_mut().run("document.switch", json!({ "index": 0 })).unwrap();
        h.run_steps(3);
        assert!(h.query_by_label(alert).is_none(), "returning to the drawing starts without an alert");
        assert!(h.ctx.data(|d| d.get_temp::<LpmState>(sid).unwrap().selected.is_none()));
        h.ctx.data_mut(|d| d.insert_temp(sid, selected));
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Delete Layer").click();
        h.run_steps(3);
        assert!(h.query_by_label(alert).is_some());
        h.state_mut().run("document.switch", json!({ "index": 1 })).unwrap();
        h.state_mut().run("document.switch", json!({ "index": 0 })).unwrap();
        h.run_steps(3);
        assert!(h.query_by_label(alert).is_none(), "switching away and back between frames clears the alert");
        // `ui.set` closing and reopening the manager before a frame is drawn.
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Delete Layer").click();
        h.run_steps(3);
        assert!(h.query_by_label(alert).is_some());
        for dialog in [json!(null), json!("layers")] {
            let patch = json!({ "dialog": dialog });
            h.state_mut().set_ui_state(patch.as_object().unwrap()).unwrap();
        }
        h.run_steps(3);
        assert_eq!(h.state().ui.dialog.as_deref(), Some("layers"));
        assert!(h.query_by_label(alert).is_none(), "ui.set close and reopen clears the alert");
    }

    #[test]
    fn description_cell_is_named_button_without_toggle_and_shows_full_text_in_tooltip() {
        use egui::accesskit::Role;
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable};

        let long_desc = "Exterior load-bearing masonry walls with continuous thermal insulation and vapour barrier";
        let mut session = cadcraft_engine::Session::new();
        session.execute("layer.new", &json!({ "name": "Walls" })).unwrap();
        session.execute("layer.set", &json!({ "name": "Walls", "description": long_desc })).unwrap();
        let app = CadApp::new(session, crate::Services::default());

        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                crate::framework::install_headless(ctx);
                crate::theme::install_fonts(ctx, "en");
            })
            .with_size(vec2(1600.0, 900.0))
            .with_step_dt(0.1)
            .build_ui_state(
                |ui, app: &mut CadApp| {
                    let mut open = true;
                    dialog(app, ui.ctx(), &mut open);
                },
                app,
            );
        h.run_steps(4);

        let layer_count = h.state().session.doc().unwrap().layers.len();
        let cells: Vec<_> = h.get_all_by_role_and_label(Role::Button, "Description").collect();
        assert_eq!(cells.len(), layer_count, "each layer row exposes a Description button");
        assert!(h.query_by_role_and_label(Role::Button, "—").is_none(), "empty description is not named by its placeholder dash");

        let mut saw_empty = false;
        let mut saw_long = false;
        let mut empty_center = None;
        let mut long_center = None;
        for cell in cells {
            let node = cell.accesskit_node();
            assert_eq!(node.role(), Role::Button);
            assert_eq!(node.label().as_deref(), Some("Description"));
            assert_eq!(node.toggled(), None, "description cell must not announce a toggle state");
            match node.value().as_deref() {
                Some("") => {
                    saw_empty = true;
                    empty_center = Some(cell.rect().center());
                }
                Some(v) if v == long_desc => {
                    saw_long = true;
                    long_center = Some(cell.rect().center());
                }
                other => panic!("unexpected description value: {other:?}"),
            }
        }
        assert!(saw_empty, "blank description reports an empty accessible value");
        assert!(saw_long, "populated description reports its full text as accessible value");

        let hint = "Double-click to edit the description";
        h.event(egui::Event::PointerMoved(long_center.unwrap()));
        h.run_steps(10);
        let tip_label = h
            .query_all_by_role(Role::Tooltip)
            .find_map(|n| {
                let label = n.accesskit_node().label()?.to_string();
                label.contains(long_desc).then_some(label)
            })
            .expect("hovering a long description shows a tooltip with the full description");
        assert!(tip_label.contains(hint), "tooltip includes the edit hint: {tip_label:?}");
        assert!(tip_label.find(long_desc) < tip_label.find(hint), "full description precedes the edit hint: {tip_label:?}");

        h.event(egui::Event::PointerMoved(empty_center.unwrap()));
        h.run_steps(10);
        assert!(h.query_by_role_and_label(Role::Tooltip, hint).is_some(), "hovering an empty description shows only the edit hint");
    }

    #[test]
    fn description_cell_opens_editor_on_enter_space_accesskit_and_double_click_not_single_click() {
        use egui::accesskit::{Action, ActionRequest, Role};
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable};

        let mut session = cadcraft_engine::Session::new();
        session.execute("layer.new", &json!({ "name": "Walls" })).unwrap();
        session.execute("layer.set", &json!({ "name": "Walls", "description": "Initial" })).unwrap();
        let mut app = CadApp::new(session, crate::Services::default());
        app.ui.in_window_menu = false;
        app.ui.start_tab = false;
        app.ui.dialog = Some("layers".into());

        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                crate::framework::install_headless(ctx);
                crate::theme::install_fonts(ctx, "en");
            })
            .with_size(vec2(1600.0, 900.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, app: &mut CadApp| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        h.run_steps(5);

        let desc_pos = |h: &Harness<'_, CadApp>| {
            h.get_all_by_role_and_label(Role::Button, "Description")
                .find(|n| n.accesskit_node().value().as_deref() == Some("Initial"))
                .expect("Walls description cell")
                .rect()
                .center()
        };

        // 1. Single mouse click must NOT open the editor.
        let pos = desc_pos(&h);
        h.event(egui::Event::PointerMoved(pos));
        h.run_steps(2);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(1);
        }
        h.run_steps(3);
        assert!(h.query_by_role_and_label(Role::TextInput, "Description").is_none(), "single pointer click must not open Description editor");

        // 2. Keyboard Enter on focused Description button opens the editor.
        h.get_all_by_role_and_label(Role::Button, "Description").find(|n| n.accesskit_node().value().as_deref() == Some("Initial")).unwrap().focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::TextInput, "Description").is_focused(), "Enter opens and focuses Description editor");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.query_by_role_and_label(Role::TextInput, "Description").is_none());

        // 3. Keyboard Space on focused Description button also opens the editor.
        h.get_all_by_role_and_label(Role::Button, "Description").find(|n| n.accesskit_node().value().as_deref() == Some("Initial")).unwrap().focus();
        h.run_steps(2);
        h.key_press(egui::Key::Space);
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::TextInput, "Description").is_focused(), "Space opens and focuses Description editor");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.query_by_role_and_label(Role::TextInput, "Description").is_none());

        // 4. Screen-reader AccessKit Action::Click opens the editor.
        let (target_node, target_tree) = h
            .get_all_by_role_and_label(Role::Button, "Description")
            .find(|n| n.accesskit_node().value().as_deref() == Some("Initial"))
            .unwrap()
            .accesskit_node()
            .locate();
        h.event(egui::Event::AccessKitActionRequest(ActionRequest { action: Action::Click, target_node, target_tree, data: None }));
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::TextInput, "Description").is_focused(), "AccessKit Click opens and focuses Description editor");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.query_by_role_and_label(Role::TextInput, "Description").is_none());

        // 5. Mouse double-click still opens the editor and Enter commits the change.
        let pos = desc_pos(&h);
        h.event(egui::Event::PointerMoved(pos));
        h.run_steps(2);
        for _ in 0..2 {
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
                h.run_steps(1);
            }
        }
        h.run_steps(3);
        assert!(h.get_by_role_and_label(Role::TextInput, "Description").is_focused(), "mouse double-click opens and focuses Description editor");
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text("Updated".into()));
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().session.doc().unwrap().layer("Walls").unwrap().description, "Updated");
    }

    #[test]
    fn name_column_header_is_non_toggle_button_and_reverses_sort_order() {
        use egui::accesskit::Role;
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable};

        let mut session = cadcraft_engine::Session::new();
        session.execute("layer.new", &json!({ "name": "Alpha" })).unwrap();
        session.execute("layer.set", &json!({ "name": "Alpha", "description": "alpha-row" })).unwrap();
        session.execute("layer.new", &json!({ "name": "Zebra" })).unwrap();
        session.execute("layer.set", &json!({ "name": "Zebra", "description": "zebra-row" })).unwrap();
        let app = CadApp::new(session, crate::Services::default());

        let mut h = Harness::builder()
            .with_context_setup(|ctx| {
                crate::framework::install_headless(ctx);
                crate::theme::install_fonts(ctx, "en");
            })
            .with_size(vec2(1600.0, 900.0))
            .build_ui_state(
                |ui, app: &mut CadApp| {
                    let mut open = true;
                    dialog(app, ui.ctx(), &mut open);
                },
                app,
            );
        h.run_steps(4);

        let row_top = |h: &Harness<'_, CadApp>, desc: &str| {
            h.get_all_by_role_and_label(Role::Button, "Description")
                .find(|n| n.accesskit_node().value().as_deref() == Some(desc))
                .expect(desc)
                .rect()
                .top()
        };

        let header = h.get_by_role_and_label(Role::Button, "Name ▲");
        assert_eq!(header.accesskit_node().toggled(), None, "Name column header must not announce a toggle state");
        assert!(row_top(&h, "alpha-row") < row_top(&h, "zebra-row"), "ascending sort puts Alpha above Zebra");

        header.click();
        h.run_steps(3);

        let header = h.get_by_role_and_label(Role::Button, "Name ▼");
        assert_eq!(header.accesskit_node().toggled(), None, "reversed Name column header must still not announce a toggle state");
        assert!(row_top(&h, "zebra-row") < row_top(&h, "alpha-row"), "clicking Name header reverses sort order");

        // Keyboard Enter on the focused header also reverses sort order and keeps focus.
        header.focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        let restored = h.get_by_role_and_label(Role::Button, "Name ▲");
        assert!(restored.is_focused(), "toggling sort order keeps keyboard focus on the Name header");
        assert_eq!(restored.accesskit_node().toggled(), None);
        assert!(row_top(&h, "alpha-row") < row_top(&h, "zebra-row"), "activating Name header again restores ascending order");
    }
}
