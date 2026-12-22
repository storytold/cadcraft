//! The Layer Properties Manager (LAYER): filter tree, layer table with inline editing, colour /
//! linetype / lineweight pickers, layer states and, inside a layout viewport, the VP Freeze and
//! VP Color columns. Every change runs an engine command (`layer.*`, `layerstate.*`, `vplayer`,
//! `linetype`).

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::{Handle, Layer, Lineweight};
use egui::{Color32, Rect, RichText, Sense, Stroke, pos2, vec2};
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
    selection: Vec<String>,
    visible: Vec<String>,
    filters: Vec<(String, String)>,
    active_filter: Option<usize>,
    filter_open: bool,
    filter_name: String,
    filter_pattern: String,
    drawing_uid: Option<u64>,
    revision: Option<u64>,
    allow_transfer: bool,
    pending_delete: Vec<String>,
    destination: String,
    /// (layer, buffer) while renaming.
    renaming: Option<(String, String)>,
    /// (layer, buffer) while editing the description.
    describing: Option<(String, String)>,
    sort_desc: bool,
    state_name: String,
    state_sel: Option<String>,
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
    egui::Popup::from_toggle_button_response(&resp).id(id).width(300.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        out = color_palette(ui, id, current, by);
        if out.is_some() {
            ui.close();
        }
    });
    out
}

/// The palette body (index colours + true colour).
pub fn color_palette(ui: &mut egui::Ui, id: egui::Id, current: Color, by: bool) -> Option<Color> {
    let t = Tokens::get();
    let tab_id = id.with("tab");
    let mut tab = ui.data_mut(|d| d.get_temp::<u8>(tab_id)).unwrap_or(if matches!(current, Color::True(_)) { 1 } else { 0 });
    let mut out = None;
    ui.horizontal(|ui| {
        for (i, l) in ["Index Color", "True Color"].iter().enumerate() {
            if ui.selectable_label(tab == i as u8, crate::i18n::t(l)).clicked() {
                tab = i as u8;
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(tab_id, tab));
    ui.separator();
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
                if ui.button(crate::tl!("ByLayer")).clicked() {
                    out = Some(Color::ByLayer);
                }
                if ui.button(crate::tl!("ByBlock")).clicked() {
                    out = Some(Color::ByBlock);
                }
            });
        }
        ui.label(RichText::new(crate::tf!("Current: {color}", color = crate::i18n::t(&current.name()))).small().color(t.text_dim));
    } else {
        let rid = id.with("rgb");
        let start = current.resolve(Color::Index(7), Color::Index(7));
        let mut c = ui.data_mut(|d| d.get_temp::<[u8; 3]>(rid)).unwrap_or([start.0, start.1, start.2]);
        let mut c32 = Color32::from_rgb(c[0], c[1], c[2]);
        egui::color_picker::color_picker_color32(ui, &mut c32, egui::color_picker::Alpha::Opaque);
        c = [c32.r(), c32.g(), c32.b()];
        ui.horizontal(|ui| {
            for (i, l) in ["R", "G", "B"].iter().enumerate() {
                ui.label(*l);
                if let Some(v) = c.get_mut(i) {
                    ui.add(egui::DragValue::new(v).range(0..=255));
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(rid, c));
        if ui.button(crate::tl!("Apply true color")).clicked() {
            out = Some(Color::True(cadcraft_color::Rgb(c[0], c[1], c[2])));
            ui.data_mut(|d| d.remove::<[u8; 3]>(rid));
        }
    }
    out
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

/// The Layer Properties Manager window.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    egui::Window::new(crate::tl!("Layer Properties Manager"))
        .id(egui::Id::unique("lpm_window"))
        .open(open)
        .default_size(vec2(1180.0, 440.0))
        .min_size(vec2(300.0, 240.0))
        .show(ctx, |ui| section(app, ui));
}

pub fn section(app: &mut CadApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let t = Tokens::get();
    let sid = egui::Id::unique("lpm_state");
    let mut st: LpmState = ctx.data_mut(|d| d.get_temp(sid)).unwrap_or_default();
    st.filters.clone_from(&app.ui.layer_filters);
    let mut actions: Vec<(&str, Value)> = Vec::new();
    let Ok(dst) = app.session.state() else {
        return;
    };
    if st.drawing_uid != Some(dst.uid) {
        st = LpmState { drawing_uid: Some(dst.uid), filters: st.filters, ..Default::default() };
    }
    sync_layer_revision(&mut st, dst.revision);
    let d = &dst.doc;
    st.allow_transfer = d.refedit.is_none();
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
    st.selection.retain(|n| d.layer(n).is_some());
    if st.selected.as_ref().is_none_or(|n| !st.selection.contains(n)) {
        st.selected = st.selection.last().cloned();
    }
    let shown: Vec<Layer> = layers
        .into_iter()
        .filter(|l| st.filter == 0 || used.contains(&l.name.to_ascii_lowercase()))
        .filter(|l| q.is_empty() || crate_wild(&q, &l.name.to_lowercase()))
        .filter(|l| {
            st.active_filter.and_then(|i| st.filters.get(i)).is_none_or(|(_, pattern)| crate_wild(&pattern.to_lowercase(), &l.name.to_lowercase()))
        })
        .collect();
    st.visible = shown.iter().map(|l| l.name.clone()).collect();
    // ----- tool row -----
    ui.horizontal_wrapped(|ui| {
        if icons::button(ui, Icon::Plus, 24.0, "New Layer", false).clicked() {
            let mut n = 1;
            while d.layer(&format!("Layer{n}")).is_some() {
                n += 1;
            }
            let name = format!("Layer{n}");
            actions.push(("layer.new", json!({ "name": name })));
            st.renaming = Some((name.clone(), name.clone()));
            st.selection = vec![name.clone()];
            st.selected = Some(name);
        }
        if ui
            .add_enabled_ui(st.selected.is_some() && st.allow_transfer, |ui| icons::button(ui, Icon::Close, 24.0, "Delete Layer", false))
            .inner
            .clicked()
            && let Some(s) = &st.selected
        {
            st.pending_delete = if st.selection.is_empty() { vec![s.clone()] } else { st.selection.clone() };
            st.destination.clear();
        }
        if ui.add_enabled_ui(st.selected.is_some(), |ui| icons::button(ui, Icon::MakeCurrent, 24.0, "Set Current", false)).inner.clicked()
            && let Some(s) = &st.selected
        {
            actions.push(("layer.current", json!({ "name": s })));
        }
        ui.separator();
        // Layer states.
        ui.label(crate::tl!("Layer State"));
        let label = st.state_sel.clone().unwrap_or_else(|| crate::tl!("Unsaved Layer State").into());
        egui::ComboBox::from_id_salt("lpm_states").selected_text(label).width(170.0).show_ui(ui, |ui| {
            for s in &states {
                if ui.selectable_label(st.state_sel.as_deref() == Some(s), s).clicked() {
                    st.state_sel = Some(s.clone());
                }
            }
            if states.is_empty() {
                ui.label(RichText::new(crate::tl!("No saved layer states")).color(t.text_dim));
            }
        });
        let has = st.state_sel.is_some();
        if ui.add_enabled(has, egui::Button::new(crate::tl!("Restore"))).clicked()
            && let Some(s) = &st.state_sel
        {
            actions.push(("layerstate.restore", json!({ "name": s })));
        }
        if ui.add_enabled(has, egui::Button::new(crate::tl!("Delete"))).clicked()
            && let Some(s) = st.state_sel.take()
        {
            actions.push(("layerstate.delete", json!({ "name": s })));
        }
        ui.add(egui::TextEdit::singleline(&mut st.state_name).hint_text(crate::tl!("New state name")).desired_width(120.0))
            .on_hover_text(crate::tl!("New state name"));
        if ui.add_enabled(!st.state_name.trim().is_empty(), egui::Button::new(crate::tl!("Save State"))).clicked() {
            let n = st.state_name.trim().to_string();
            actions.push(("layerstate.save", json!({ "name": n })));
            st.state_sel = Some(n);
            st.state_name.clear();
        }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut st.search).hint_text(crate::tl!("Search for layer")).desired_width(160.0))
                .on_hover_text(crate::tl!("Search for layer"));
            icons::paint(ui.painter(), Rect::from_center_size(ui.cursor().right_center() - vec2(8.0, 0.0), vec2(14.0, 14.0)), Icon::Search, false);
            ui.add_space(18.0);
        });
    });
    ui.separator();
    // A fixed-height table: the window keeps its size instead of growing to the screen.
    let avail = (ui.available_height() - 42.0).max(80.0);
    ui.horizontal_top(|ui| {
        // Cap the row: the vertical separator below takes all the height it is offered, and a
        // resizable window offers its whole previous height, so the window grew every frame (#29).
        ui.set_max_height(avail);
        // ----- filter tree -----
        ui.allocate_ui_with_layout(vec2(150.0, avail), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_min_width(150.0);
            ui.label(RichText::new(crate::tl!("Filters")).small().color(t.text_dim));
            for (i, l) in ["All", "All Used Layers"].iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_space(if i == 0 { 0.0 } else { 14.0 });
                    if ui.selectable_label(st.filter == i as u8, crate::i18n::t(l)).clicked() {
                        st.filter = i as u8;
                        st.active_filter = None;
                    }
                });
            }
            egui::ScrollArea::vertical().max_height((avail - 130.0).max(30.0)).show(ui, |ui| {
                for (i, (name, _)) in st.filters.iter().enumerate() {
                    if ui.selectable_label(st.active_filter == Some(i), name).clicked() {
                        st.active_filter = Some(i);
                        st.filter = 0;
                    }
                }
            });
            if ui.button(crate::tl!("New filter")).clicked() {
                st.filter_open = true;
            }
            if let Some(i) = st.active_filter
                && ui.button(crate::tl!("Delete filter")).clicked()
            {
                st.filters.remove(i);
                st.active_filter = None;
            }
            ui.add_space(8.0);
            if let Some((h, _)) = &vp {
                ui.label(RichText::new(crate::tf!("Viewport {id}", id = h.hex())).small().color(t.text_dim));
            }
        });
        ui.separator();
        // ----- the table -----
        ui.vertical(|ui| {
            egui::ScrollArea::both().id_salt("lpm_table").auto_shrink([false, false]).max_height(avail).show(ui, |ui| {
                let mut cols: Vec<&str> = vec!["Status", "Name", "On", "Freeze", "Lock", "Plot", "Color", "Linetype", "Lineweight", "Transparency"];
                if vp.is_some() {
                    cols.extend(["VP Freeze", "VP Color"]);
                }
                cols.extend(["New VP Freeze", "Description"]);
                egui::Grid::new("lpm_grid").striped(true).num_columns(cols.len()).spacing(vec2(10.0, 3.0)).min_row_height(22.0).show(ui, |ui| {
                    for h in &cols {
                        if *h == "Name" {
                            let arrow = if st.sort_desc { " ▼" } else { " ▲" };
                            if ui
                                .add(egui::Label::new(RichText::new(format!("{}{arrow}", crate::tl!("Name"))).strong()).sense(Sense::click()))
                                .clicked()
                            {
                                st.sort_desc = !st.sort_desc;
                            }
                        } else {
                            ui.label(RichText::new(crate::i18n::t(h)).strong());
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
                });
            });
        });
    });
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(crate::tf!(
                "Layers displayed: {shown} of {total}.   Current layer: {layer}",
                shown = shown.len(),
                total = total,
                layer = cur
            ))
            .small()
            .color(t.text_dim),
        );
    });
    filter_editor(&ctx, &mut st);
    if !st.pending_delete.is_empty() {
        egui::Window::new(crate::tl!("Delete Layer")).id(egui::Id::unique("lpm_delete")).collapsible(false).show(&ctx, |ui| {
            ui.label(st.pending_delete.join(", "));
            ui.label(crate::tl!("Transfer all objects to another layer before deletion"));
            egui::ComboBox::from_id_salt("lpm_destination").selected_text(&st.destination).show_ui(ui, |ui| {
                for l in d.layers.iter().filter(|l| !l.name.contains('|') && !st.pending_delete.iter().any(|n| n.eq_ignore_ascii_case(&l.name))) {
                    ui.selectable_value(&mut st.destination, l.name.clone(), &l.name);
                }
            });
            if ui.add_enabled(st.allow_transfer && !st.destination.is_empty(), egui::Button::new(crate::tl!("Transfer and delete"))).clicked() {
                actions.push(("laymrg", json!({"from": st.pending_delete, "to": st.destination})));
            }
            if ui.button(crate::tl!("Cancel")).clicked() {
                st.pending_delete.clear();
            }
        });
    }
    app.ui.layer_filters.clone_from(&st.filters);
    for (c, p) in actions {
        run_layer_action(app, &mut st, c, p);
    }
    ctx.data_mut(|dd| dd.insert_temp(sid, st));
}

/// Table records have names but no persistent identity: a command outside this panel can
/// replace a layer under its old name. Do not apply a stale selection or pending transfer.
fn sync_layer_revision(st: &mut LpmState, revision: u64) {
    if st.revision.is_some_and(|r| r != revision) {
        st.selection.clear();
        st.selected = None;
        st.renaming = None;
        st.describing = None;
        st.pending_delete.clear();
        st.destination.clear();
    }
    st.revision = Some(revision);
}

fn run_layer_action(app: &mut CadApp, st: &mut LpmState, cmd: &str, params: Value) {
    // An earlier action in this same pass can have invalidated a queued confirmation.
    if cmd == "laymrg" && st.pending_delete.is_empty() {
        return;
    }
    let renamed = if cmd == "layer.set" {
        params
            .get("name")
            .and_then(Value::as_str)
            .zip(params.get("newName").and_then(Value::as_str))
            .map(|(old, new)| (old.to_owned(), new.to_owned()))
    } else {
        None
    };
    let before = app.session.state().ok().map(|s| s.revision);
    let success = app.run(cmd, params).is_ok();
    let after = app.session.state().ok().map(|s| s.revision);
    if success {
        if cmd == "laymrg" || before != after {
            // A successful transfer closes the confirmation; other changes invalidate it.
            // Keep the user's staged choices after a refusal so they can retry or cancel.
            st.pending_delete.clear();
            st.destination.clear();
        }
        if let Some((old, name)) = renamed {
            for selected in &mut st.selection {
                if selected.eq_ignore_ascii_case(&old) {
                    selected.clone_from(&name);
                }
            }
            if st.selected.as_ref().is_some_and(|n| n.eq_ignore_ascii_case(&old)) {
                st.selected = Some(name);
            }
        }
    }
    // Commands initiated by this panel preserve its selection until an external revision.
    st.revision = after;
}

fn filter_editor(ctx: &egui::Context, st: &mut LpmState) {
    if !st.filter_open {
        return;
    }
    let mut open = true;
    let mut finished = false;
    egui::Window::new(crate::tl!("New filter")).id(egui::Id::unique("lpm_filter_editor")).open(&mut open).collapsible(false).resizable(false).show(
        ctx,
        |ui| {
            let label = ui.label(crate::tl!("Filter Name"));
            ui.text_edit_singleline(&mut st.filter_name).labelled_by(label.id);
            let label = ui.label(crate::tl!("Filter Pattern"));
            ui.add(egui::TextEdit::singleline(&mut st.filter_pattern).hint_text("A*")).labelled_by(label.id);
            ui.horizontal(|ui| {
                let valid = !st.filter_name.trim().is_empty() && !st.filter_pattern.trim().is_empty();
                if ui.add_enabled(valid, egui::Button::new(crate::tl!("Save"))).clicked() {
                    st.filters.push((st.filter_name.trim().to_string(), st.filter_pattern.trim().to_string()));
                    st.active_filter = Some(st.filters.len() - 1);
                    st.filter = 0;
                    finished = true;
                }
                if ui.button(crate::tl!("Cancel")).clicked() {
                    finished = true;
                }
            });
        },
    );
    if !open || finished {
        st.filter_open = false;
        st.filter_name.clear();
        st.filter_pattern.clear();
    }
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

fn row(ui: &mut egui::Ui, args: LayerRow<'_>) {
    let LayerRow { layer: l, current: cur, used, viewport: vp, linetypes, library, state: st, actions } = args;
    let t = Tokens::get();
    let name = layer_identity(ui, l, cur, used, st, actions);
    let start = actions.len();
    // On / Freeze / Lock / Plot.
    if icons::button(ui, if l.on { Icon::Bulb } else { Icon::BulbOff }, 20.0, "On/Off", false).clicked() {
        actions.push(("layer.set", json!({ "name": name, "on": !l.on })));
    }
    if icons::button(ui, if l.frozen { Icon::Snowflake } else { Icon::Sun }, 20.0, "Freeze/Thaw in all viewports", false).clicked() {
        actions.push(("layer.set", json!({ "name": name, "frozen": !l.frozen })));
    }
    if icons::button(ui, if l.locked { Icon::Lock } else { Icon::Unlock }, 20.0, "Lock/Unlock", false).clicked() {
        actions.push(("layer.set", json!({ "name": name, "locked": !l.locked })));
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
    egui::Popup::from_toggle_button_response(&lt_resp)
        .id(egui::Id::unique(("lpm_lt", &name)))
        .width(240.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.label(RichText::new(crate::tl!("Loaded linetypes")).small().color(t.text_dim));
            for lt in linetypes.iter().filter(|x| !["bylayer", "byblock"].contains(&x.name.to_ascii_lowercase().as_str())) {
                let (r, resp) = ui.allocate_exact_size(vec2(230.0, 20.0), Sense::click());
                if resp.hovered() || lt.name.eq_ignore_ascii_case(&l.linetype) {
                    ui.painter().rect_filled(r, 2.0, t.accent.gamma_multiply(if resp.hovered() { 0.6 } else { 0.3 }));
                }
                lt_sample(ui.painter(), Rect::from_min_size(pos2(r.left() + 4.0, r.top()), vec2(50.0, r.height())), Some(lt), t.text);
                ui.painter().text(pos2(r.left() + 62.0, r.center().y), egui::Align2::LEFT_CENTER, &lt.name, crate::theme::body(), t.text);
                if resp.on_hover_text(&lt.description).clicked() {
                    actions.push(("layer.set", json!({ "name": name, "linetype": lt.name })));
                    ui.close();
                }
            }
            if !library.is_empty() {
                ui.separator();
                ui.menu_button("Load...", |ui| {
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for n in library {
                            if ui.button(n).clicked() {
                                actions.push(("linetype", json!({ "load": n })));
                                actions.push(("layer.set", json!({ "name": name, "linetype": n })));
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    if ui.button(crate::tl!("Load all")).clicked() {
                        actions.push(("linetype", json!({ "load": "*" })));
                        ui.close();
                    }
                });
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
    let tid = egui::Id::unique(("lpm_tr", &name));
    let mut tr = ui.data_mut(|d| d.get_temp::<u8>(tid)).unwrap_or(l.transparency);
    let r = ui.add(egui::DragValue::new(&mut tr).range(0..=90).speed(0.5));
    if r.dragged() || r.has_focus() {
        ui.data_mut(|d| d.insert_temp(tid, tr));
    }
    if (r.drag_stopped() || r.lost_focus()) && tr != l.transparency {
        actions.push(("layer.set", json!({ "name": name, "transparency": tr })));
        ui.data_mut(|d| d.remove::<u8>(tid));
    } else if !r.dragged() && !r.has_focus() {
        ui.data_mut(|d| d.remove::<u8>(tid));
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
            if vc.is_some() && ui.small_button("×").on_hover_text(crate::tl!("Remove the viewport override")).clicked() {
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
        Some((n, mut buf)) if n.eq_ignore_ascii_case(&name) => {
            let r = ui
                .add(egui::TextEdit::singleline(&mut buf).desired_width(200.0).id(egui::Id::unique(("lpm_desc", &name))))
                .accessible_name(crate::tl!("Description"));
            if !r.has_focus() && !r.lost_focus() {
                r.request_focus();
            }
            if r.lost_focus() {
                if !ui.input(|i| i.key_pressed(egui::Key::Escape)) && buf != l.description {
                    actions.push(("layer.set", json!({ "name": name, "description": buf })));
                }
                st.describing = None;
            } else {
                st.describing = Some((n, buf));
            }
        }
        _ => {
            let text = if l.description.is_empty() { RichText::new("—").color(t.text_faint) } else { RichText::new(&l.description) };
            let r = ui.add_sized([200.0, 20.0], egui::Label::new(text).sense(Sense::click()).truncate());
            if r.on_hover_text(crate::tl!("Double-click to edit the description")).double_clicked() {
                st.describing = Some((name.clone(), l.description.clone()));
            }
        }
    }
    batch_row_actions(st, &name, &mut actions[start..]);
}

fn batch_row_actions(st: &LpmState, name: &str, actions: &mut [(&'static str, Value)]) {
    if st.selection.len() > 1 && st.selection.iter().any(|selected| selected == name) {
        for (cmd, p) in actions {
            if *cmd == "layer.set" {
                if let Some(props) = p.as_object_mut() {
                    props.remove("name");
                }
                *p = json!({"names": st.selection, "properties": p});
                *cmd = "layer.setmany";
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
    let selected = st.selection.contains(&name);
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
        Some((n, mut buf)) if n.eq_ignore_ascii_case(&name) => {
            let r = ui
                .add(egui::TextEdit::singleline(&mut buf).desired_width(150.0).id(egui::Id::unique(("lpm_rename", &name))))
                .accessible_name(crate::tl!("Name"));
            if !r.has_focus() && !r.lost_focus() {
                r.request_focus();
            }
            if r.lost_focus() {
                let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                if !cancel && buf.trim() != name && !buf.trim().is_empty() {
                    actions.push(("layer.set", json!({ "name": name, "newName": buf.trim() })));
                }
                st.renaming = None;
            } else {
                st.renaming = Some((n, buf));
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
                let modifiers = ui.input(|i| i.modifiers);
                if modifiers.shift {
                    if let Some((a, b)) =
                        st.selected.as_ref().and_then(|n| st.visible.iter().position(|v| v == n)).zip(st.visible.iter().position(|v| v == &name))
                    {
                        st.selection = st.visible[a.min(b)..=a.max(b)].to_vec();
                    } else {
                        st.selection = vec![name.clone()];
                    }
                } else if modifiers.command || modifiers.ctrl {
                    if selected {
                        st.selection.retain(|n| n != &name);
                    } else {
                        st.selection.push(name.clone());
                    }
                } else {
                    st.selection = vec![name.clone()];
                }
                st.selected = if st.selection.contains(&name) { Some(name.clone()) } else { st.selection.last().cloned() };
            }
            if r.double_clicked() && name != "0" && !name.eq_ignore_ascii_case("Defpoints") {
                st.renaming = Some((name.clone(), name.clone()));
            }
            r.context_menu(|ui| {
                if ui.button(crate::tl!("Set Current")).clicked() {
                    actions.push(("layer.current", json!({ "name": name })));
                    ui.close();
                }
                if ui.button(crate::tl!("Rename Layer")).clicked() {
                    st.renaming = Some((name.clone(), name.clone()));
                    ui.close();
                }
                if ui.add_enabled(st.allow_transfer, egui::Button::new(crate::tl!("Delete Layer"))).clicked() {
                    st.pending_delete = if selected { st.selection.clone() } else { vec![name.clone()] };
                    st.destination.clear();
                    ui.close();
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
        let insert = match &e.kind {
            cadcraft_doc::EntityKind::Insert(i) => Some(i),
            cadcraft_doc::EntityKind::MLeader(m) => m.block.as_ref(),
            _ => None,
        };
        if let Some(i) = insert {
            set.extend(i.attribs.iter().filter_map(|a| a.props.layer.as_ref()).map(|l| l.to_ascii_lowercase()));
        }
        // Layers proxy graphics draw on are in use too (as in the engine's PURGE scan).
        if let cadcraft_doc::EntityKind::Unknown(u) = &e.kind {
            set.extend(u.graphics.iter().map(|g| g.common.layer.to_ascii_lowercase()));
        }
    }
    set
}

/// Layer search: plain text matches anywhere; `*` / `?` are wildcards.
fn crate_wild(q: &str, name: &str) -> bool {
    if !q.contains('*') && !q.contains('?') {
        return name.contains(q);
    }
    wild(q.as_bytes(), name.as_bytes())
}

fn wild(p: &[u8], t: &[u8]) -> bool {
    let (mut pi, mut ti, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while ti < t.len() {
        match p.get(pi) {
            Some(b'*') => {
                star = Some(pi);
                pi += 1;
                mark = ti;
            }
            Some(&c) if c == b'?' || Some(&c) == t.get(ti) => {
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
    p.iter().skip(pi).all(|c| *c == b'*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_filters_survive_preferences_roundtrip() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.ui.layer_filters = vec![("Walls".into(), "W*".into())];
        let mut restored = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        restored.load_prefs(&app.prefs_json());
        assert_eq!(restored.ui.layer_filters, app.ui.layer_filters);
    }

    #[test]
    fn rename_selection_changes_only_on_success() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.run("layer.new", json!({"name": "RenameSource"})).unwrap();
        app.run("layer.new", json!({"name": "RenameTarget"})).unwrap();
        let mut st = LpmState { selected: Some("RenameSource".into()), selection: vec!["RenameSource".into()], ..Default::default() };
        run_layer_action(&mut app, &mut st, "layer.set", json!({"name": "RenameSource", "newName": "RenameTarget"}));
        assert_eq!(st.selected.as_deref(), Some("RenameSource"));
        assert_eq!(st.selection, vec!["RenameSource".to_string()]);
        run_layer_action(&mut app, &mut st, "layer.set", json!({"name": "RenameSource", "newName": "Renamed"}));
        assert_eq!(st.selected.as_deref(), Some("Renamed"));
        assert_eq!(st.selection, vec!["Renamed".to_string()]);
        assert!(app.session.doc().unwrap().layer("Renamed").is_some());
    }

    #[test]
    fn completing_rename_keeps_the_newly_clicked_layer_selected() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        for name in ["RenameSource", "Clicked"] {
            app.run("layer.new", json!({"name":name})).unwrap();
        }
        let mut st = LpmState { selected: Some("Clicked".into()), selection: vec!["Clicked".into()], ..Default::default() };
        run_layer_action(&mut app, &mut st, "layer.set", json!({"name":"RenameSource","newName":"Renamed"}));
        assert_eq!(st.selected.as_deref(), Some("Clicked"));
        assert_eq!(st.selection, vec!["Clicked".to_string()]);
        assert!(app.session.doc().unwrap().layer("Renamed").is_some());
    }

    #[test]
    fn external_layer_replacement_invalidates_selection_and_transfer() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.run("layer.new", json!({"name":"Source"})).unwrap();
        let mut st = LpmState {
            selected: Some("Source".into()),
            selection: vec!["Source".into()],
            pending_delete: vec!["Source".into()],
            destination: "0".into(),
            revision: Some(app.session.state().unwrap().revision),
            ..Default::default()
        };
        // The original source is renamed, then a different layer reuses its name.
        app.run("layer.set", json!({"name":"Source","newName":"Original"})).unwrap();
        app.run("layer.new", json!({"name":"Source"})).unwrap();
        sync_layer_revision(&mut st, app.session.state().unwrap().revision);
        assert!(st.pending_delete.is_empty() && st.selection.is_empty() && st.selected.is_none());
        // Even a queued click from that pass cannot run the now-invalid transfer.
        run_layer_action(&mut app, &mut st, "laymrg", json!({"from":["Source"],"to":"0"}));
        assert!(app.session.doc().unwrap().layer("Source").is_some());
        assert!(app.session.doc().unwrap().layer("Original").is_some());
    }

    #[test]
    fn a_refused_transfer_keeps_the_staged_request_until_success() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.run("layer.new", json!({"name":"Source"})).unwrap();
        let mut st = LpmState { pending_delete: vec!["Source".into()], destination: "Missing".into(), ..Default::default() };
        run_layer_action(&mut app, &mut st, "laymrg", json!({"from":["Source"],"to":"Missing"}));
        assert_eq!(st.pending_delete, vec!["Source".to_string()]);
        assert_eq!(st.destination, "Missing");
        st.destination = "0".into();
        run_layer_action(&mut app, &mut st, "laymrg", json!({"from":["Source"],"to":"0"}));
        assert!(st.pending_delete.is_empty());
        assert!(app.session.doc().unwrap().layer("Source").is_none());
    }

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
        assert!(crate_wild("wal", "walls"));
        assert!(crate_wild("w*s", "walls"));
        assert!(crate_wild("?alls", "walls"));
        assert!(!crate_wild("x*", "walls"));
    }

    /// Issue #29: just opening the dialog must not grow its window frame after frame.
    #[test]
    fn dialog_keeps_its_height() {
        let mut session = cadcraft_engine::Session::new();
        session.open_drawing(cadcraft_engine::sample::default_sample(), "Bracket", None);
        let mut app = CadApp::new(session, crate::Services::default());
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0));
        let mut heights = Vec::new();
        for _ in 0..30 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let mut open = true;
                dialog(&mut app, ui.ctx(), &mut open);
            });
            out.textures_delta.clear();
            let id = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("lpm_window"));
            heights.push(ctx.memory(|m| m.area_rect(id.id)).map_or(0.0, |r| r.height()));
        }
        let (first, last) = (heights[5], heights[29]);
        assert!(first > 0.0 && first < 700.0 && (last - first).abs() < 0.5, "window height drifted: {heights:?}");
    }
}
