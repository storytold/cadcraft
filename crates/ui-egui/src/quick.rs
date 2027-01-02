//! Quick Select (QSELECT dialog → the engine `qselect` command) and the Quick Properties
//! palette shown near the cursor while objects are selected and QPMODE is on.

use cadcraft_doc::{EntityKind, Handle};
use craft::ui::buttons::Button;
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Entry, Props as _, Show, ShowContainer};
use craft::ui::dialog::Dialog;
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::Stack;
use craft::ui::text::TextField;
use egui::{Pos2, vec2};
use serde_json::{Value, json};

use crate::CadApp;
use crate::theme::Tokens;

// ---------------- QSELECT ----------------

#[derive(Clone, Debug)]
struct QsState {
    apply_selection: bool,
    ty: String,
    property: String,
    operator: String,
    value: String,
    exclude: bool,
    append: bool,
    /// (doc key, applyTo, type) → info reply.
    info_key: Option<(usize, bool, String)>,
    info: Value,
}

impl Default for QsState {
    fn default() -> Self {
        QsState {
            apply_selection: false,
            ty: "Multiple".into(),
            property: "color".into(),
            operator: "=".into(),
            value: String::new(),
            exclude: false,
            append: false,
            info_key: None,
            info: Value::Null,
        }
    }
}

const OPERATORS: &[(&str, &str)] =
    &[("=", "= Equals"), ("!=", "<> Not Equal"), (">", "> Greater than"), ("<", "< Less than"), ("*", "* Wildcard Match")];

/// Friendly label for a property key (`centerX` → `Center X`).
fn pretty(k: &str) -> String {
    let mut out = String::new();
    for (i, c) in k.chars().enumerate() {
        if i == 0 {
            out.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            out.push(' ');
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

/// Quick Select window; caches `qselect.info` per drawing, apply-to choice and object type, then runs the selection with the chosen criteria.
pub fn qselect_dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let t = Tokens::get();
    let sid = egui::Id::unique("qselect_state");
    let mut st: QsState = ctx.data_mut(|d| d.get_temp(sid)).unwrap_or_default();
    let key = app.session.state().map(|s| std::sync::Arc::as_ptr(&s.doc) as usize).unwrap_or(0);
    let want = (key, st.apply_selection, st.ty.clone());
    if st.info_key.as_ref() != Some(&want) {
        let ty = if st.ty == "Multiple" { Value::Null } else { json!(st.ty) };
        st.info = app
            .session
            .execute("qselect.info", &json!({ "applyTo": if st.apply_selection { "selection" } else { "drawing" }, "type": ty }))
            .unwrap_or(Value::Null);
        st.info_key = Some(want);
    }
    let has_sel = !app.session.selection().is_empty();
    let mut run: Option<Value> = None;
    let mut close = false;
    let dialog = Dialog::new(crate::tl!("Quick Select")).least_width(craft::ui::contract::LeastWidth::Points(366)).opened(Bind::bound(open));
    crate::dialogs::tool(ctx, egui::Id::unique("Quick Select"), dialog, |ui| {
        ui.set_min_width(380.0_f32.min(ui.available_width()));
        egui::Grid::new("qs_grid").num_columns(2).min_col_width(94.0).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
            Text::new(crate::tl!("Apply to:")).show(ui);
            let scopes = [Entry::new(false, crate::tl!("Entire drawing")), Entry::new(true, crate::tl!("Current selection")).enabled(has_sel)];
            let pick = crate::framework::select(crate::tl!("Apply to:"), Bind::given(st.apply_selection), &scopes).show(ui);
            if let Some(&apply) = pick.events.committed()
                && apply != st.apply_selection
            {
                st.apply_selection = apply;
            }
            ui.end_row();
            Text::new(crate::tl!("Object type:")).show(ui);
            let types: Vec<(String, u64)> = st
                .info
                .get("types")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| Some((v.get("type")?.as_str()?.to_string(), v.get("count").and_then(Value::as_u64).unwrap_or(0))))
                        .collect()
                })
                .unwrap_or_default();
            let mut choices = vec![Entry::new("Multiple".to_string(), crate::tl!("Multiple"))];
            choices.extend(types.iter().map(|(n, c)| Entry::new(n.clone(), format!("{} ({c})", crate::i18n::t(n)))));
            let shown = crate::i18n::t(&st.ty).to_string();
            let pick = crate::framework::select(crate::tl!("Object type:"), Bind::given(st.ty.clone()), &choices).unlisted_label(shown).show(ui);
            if let Some(ty) = pick.events.committed()
                && *ty != st.ty
            {
                st.ty.clone_from(ty);
            }
            ui.end_row();
            Text::new(crate::tl!("Properties:")).show(ui);
            let props: Vec<String> = st
                .info
                .get("properties")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            egui::Frame::NONE.fill(t.chrome_dark).corner_radius(3).inner_margin(4).show(ui, |ui| {
                // Reserve the property list even while its grid and scroll area are being measured.
                const LIST_HEIGHT: f32 = 150.0;
                ui.set_min_height(LIST_HEIGHT);
                egui::ScrollArea::vertical().max_height(LIST_HEIGHT).min_scrolled_height(LIST_HEIGHT).show(ui, |ui| {
                    ui.set_width(212.0);
                    Stack::new().show(ui, |ui, _| {
                        for p in &props {
                            if crate::dialogs::choice(ui, crate::i18n::t(&pretty(p)), st.property == *p, false).clicks > 0 {
                                st.property = p.clone();
                            }
                        }
                    });
                });
            });
            ui.end_row();
            Text::new(crate::tl!("Operator:")).show(ui);
            let operators = OPERATORS.iter().map(|(op, label)| Entry::new(op.to_string(), crate::i18n::t(label).to_string())).collect::<Vec<_>>();
            crate::framework::select(crate::tl!("Operator:"), Bind::bound(&mut st.operator), &operators).show(ui);
            ui.end_row();
            let value_label = Text::new(crate::tl!("Value:")).show(ui);
            let choices: Vec<String> = match st.property.as_str() {
                "color" => {
                    ["ByLayer", "ByBlock", "Red", "Yellow", "Green", "Cyan", "Blue", "Magenta", "White"].iter().map(ToString::to_string).collect()
                }
                "layer" => app
                    .session
                    .doc()
                    .map(|d| {
                        let mut names: Vec<String> = d.layers.iter().map(|l| l.name.clone()).collect();
                        names.sort_by_key(|name| crate::layers::natural_lower(name));
                        names
                    })
                    .unwrap_or_default(),
                "linetype" => app.session.doc().map(|d| d.linetypes.iter().map(|l| l.name.clone()).collect()).unwrap_or_default(),
                "type" => types.iter().map(|(n, _)| n.clone()).collect(),
                _ => Vec::new(),
            };
            if choices.is_empty() {
                TextField::new(crate::tl!("Value:"), Bind::bound(&mut st.value))
                    .limit(None)
                    .width_chars(25)
                    .show(ui)
                    .response
                    .labelled_by(value_label.id);
            } else {
                // Drawing names are literal. Display translated keywords while retaining the
                // command value, and still allow a value outside the list to be typed.
                let keywords = matches!(st.property.as_str(), "color" | "type");
                let options = choices
                    .into_iter()
                    .map(|value| {
                        let label = if keywords { crate::i18n::t(&value).to_owned() } else { value.clone() };
                        Entry::new(value, label)
                    })
                    .collect::<Vec<_>>();
                craft::ui::pickers::ComboBox::new(crate::tl!("Value:"), Bind::bound(&mut st.value), &options)
                    .edit_target(&st.property)
                    .show(ui)
                    .edit
                    .response
                    .labelled_by(value_label.id);
            }
            ui.end_row();
        });
        crate::dialogs::rule(ui);
        Text::new(crate::tl!("How to apply:")).show(ui);
        RadioGroup::new(crate::tl!("How to apply:"), Bind::bound(&mut st.exclude)).show(ui, |ui, _| {
            Radio::new(false).label(crate::tl!("Include in new selection set")).show(ui);
            Radio::new(true).label(crate::tl!("Exclude from new selection set")).show(ui);
        });
        Checkbox::new(Bind::bound(&mut st.append)).label(crate::tl!("Append to current selection set")).show(ui);
        crate::dialogs::rule(ui);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if Button::new(crate::tl!("  OK  ")).show(ui).clicked() {
                    let mode = if st.exclude {
                        "exclude"
                    } else if st.append {
                        "append"
                    } else {
                        "new"
                    };
                    let mut p = json!({
                        "applyTo": if st.apply_selection { "selection" } else { "drawing" },
                        "mode": mode,
                    });
                    if let Some(o) = p.as_object_mut() {
                        if st.ty != "Multiple" {
                            o.insert("type".into(), json!(st.ty));
                        }
                        if !st.property.is_empty() && (!st.value.trim().is_empty() || st.operator == "*") {
                            o.insert("property".into(), json!(st.property));
                            o.insert("operator".into(), json!(st.operator));
                            // As typed: the engine reads a number from it for numeric properties,
                            // and a name made of digits (layer "0") stays that name.
                            o.insert("value".into(), json!(st.value.trim()));
                        }
                    }
                    run = Some(p);
                    close = true;
                }
                if Button::new(crate::tl!("Cancel")).show(ui).clicked() {
                    close = true;
                }
            });
        });
    });
    ctx.data_mut(|d| d.insert_temp(sid, st));
    if let Some(p) = run {
        let _ = app.run("qselect", p);
    }
    if close {
        *open = false;
    }
}

// ---------------- Quick Properties ----------------

#[derive(Clone, Debug, Default)]
struct QpState {
    sel: Vec<Handle>,
    at: Option<Pos2>,
    /// The control of the window that had the keyboard when it was last drawn, and the drawing then.
    focused: Option<(egui::Id, DrawingNow)>,
}

/// A drawing at one moment: its id, the block the Block Editor has open in it, its revision.
type DrawingNow = (u64, Option<String>, u64);

fn drawing_now(app: &CadApp) -> Option<DrawingNow> {
    app.session.state().ok().map(|s| (s.uid, s.block_edit.as_ref().map(|be| be.name.clone()), s.revision))
}

/// Quick Properties numeric row: an expression or distance field labelled by `label`; commits only a finite value under `key` into `set`.
fn num_row(ui: &mut egui::Ui, label: &str, id: egui::Id, v: f64, set: &mut Option<(String, Value)>, key: &str) {
    let label = Text::new(crate::i18n::t(label).to_string()).shade(Shade::Muted).show(ui);
    let s = format!("{v:.4}");
    if let Some(n) = crate::parametric::quick_expr_field(ui, id, &s, Some(label.id))
        && let Some(f) = cadcraft_engine::units::parse_distance(&n).or_else(|| n.parse::<f64>().ok()).filter(|f| f.is_finite())
    {
        *set = Some((key.to_string(), json!(f)));
    }
    ui.end_row();
}

fn ro_row(ui: &mut egui::Ui, label: &str, v: String) {
    Text::new(crate::i18n::t(label).to_string()).shade(Shade::Muted).show(ui);
    Text::new(v.to_string()).show(ui);
    ui.end_row();
}

/// The Quick Properties palette, near where the selection was made.
pub fn quick_properties(app: &mut CadApp, ctx: &egui::Context) {
    let sid = egui::Id::unique("qp_state");
    let mut sel = app.session.selection();
    let mut active = app.session.settings.qpmode
        && !sel.is_empty()
        && app.session.running.is_none()
        && !app.ui.start_tab
        && app.ui.dialog.as_deref() != Some("qselect");
    let mut st: QpState = ctx.data_mut(|d| d.get_temp(sid)).unwrap_or_default();
    // A field consumes Escape before the command line can clear this selection.
    if active
        && st.sel == sel
        && st.focused.is_some()
        && !craft::ui::runtime::keys::escape_places(ctx).is_empty()
        && !crate::framework::overlay_open(app, ctx)
    {
        app.session.cancel();
        ctx.data_mut(|d| d.remove::<QpState>(sid));
        return;
    }
    // A field applies its text in the frame it loses the keyboard, but the click that takes the
    // keyboard away can also pick another object, or start a command, before the window is drawn. The
    // window then stays on the objects the text was typed for one more frame, or its field would be
    // gone, and the text with it (#4998). Not after Esc, which drops the text, nor when the drawing
    // changed as well: after an undo the text would edit the drawing again and empty Redo.
    if let Some((field, then)) = st.focused.take()
        && (!active || st.sel != sel)
        && Some(then) == drawing_now(app)
        && !crate::framework::edit_escape_pressed(ctx)
    {
        ctx.memory_mut(|m| m.surrender_focus(field));
        ctx.request_repaint();
        sel = st.sel.clone();
        active = true;
    }
    if !active {
        if !st.sel.is_empty() {
            ctx.data_mut(|d| d.insert_temp(sid, QpState::default()));
        }
        return;
    }
    if st.sel != sel || st.at.is_none() {
        let hp = ctx.input(|i| i.pointer.hover_pos());
        let r = app.canvas.rect.unwrap_or(egui::Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)));
        let p = hp.filter(|p| r.contains(*p)).unwrap_or(r.center()) + vec2(28.0, 28.0);
        // Keep it on the canvas.
        let p = Pos2::new(p.x.min(r.right() - 270.0).max(r.left()), p.y.min(r.bottom() - 200.0).max(r.top()));
        st.sel = sel.clone();
        st.at = Some(p);
    }
    let Some(at) = st.at else { return };
    let Ok(doc_state) = app.session.state() else { return };
    let d = &doc_state.doc;
    let lists = crate::palettes::drawing_choice_lists(ctx, doc_state.uid, doc_state.revision, d);
    let ents: Vec<_> = sel.iter().filter_map(|h| d.entity(*h)).collect();
    let Some(first) = ents.first() else { return };
    let ty = first.kind.type_name();
    let same_type = ents.iter().all(|e| e.kind.type_name() == ty);
    let title = if ents.len() == 1 {
        ty.to_string()
    } else if same_type {
        format!("{} ({})", crate::i18n::t(ty), ents.len())
    } else {
        format!("{} ({})", crate::tl!("All"), ents.len())
    };
    let same = |f: &dyn Fn(&cadcraft_doc::Entity) -> String| -> String {
        let v0 = ents.first().map(|e| f(e)).unwrap_or_default();
        if ents.iter().all(|e| f(e) == v0) { v0 } else { "*VARIES*".into() }
    };
    let color = ents.first().map(|e| e.common.color).filter(|c| ents.iter().all(|e| e.common.color == *c));
    let layer = same(&|e| e.common.layer.clone());
    let linetype = same(&|e| e.common.linetype.clone());
    let kind = if ents.len() == 1 { Some(first.kind.clone()) } else { None };
    let ids: Vec<String> = sel.iter().map(|h| h.hex()).collect();
    // Handles repeat across drawings: the drawing (and the block the Block Editor has open in it)
    // keeps a field's unconfirmed text in its own.
    let drawing = Some((doc_state.uid, doc_state.block_edit.as_ref().map(|be| be.name.clone())));
    let mut set: Option<(String, Value)> = None;
    // Rotations show as the drawing measures directions (ANGBASE, ANGDIR).
    let angles = app.session.angle_settings();
    let mut close = false;
    let window = crate::dialogs::placed_tool(
        ctx,
        egui::Id::unique(("quick_properties", &drawing, &st.sel)),
        Dialog::new(title.to_string())
            .least_width(craft::ui::contract::LeastWidth::Points(240))
            .opened(Bind::given(true))
            .closable(false)
            .first_place(at, egui::Align2::LEFT_TOP),
        |ui| {
            ui.set_min_width(250.0_f32.min(ui.available_width()));
            egui::Grid::new("qp_grid").num_columns(2).spacing(vec2(10.0, 4.0)).min_col_width(80.0).show(ui, |ui| {
                Text::new(crate::tl!("Color")).shade(Shade::Muted).show(ui);
                let cur = color.unwrap_or(cadcraft_color::Color::ByLayer);
                if let Some(c) = crate::layers::color_button(ui, egui::Id::unique(("qp_color", &drawing, &ids)), cur, true, 150.0) {
                    set = Some(("color".into(), json!(c.name())));
                }
                ui.end_row();
                Text::new(crate::tl!("Layer")).shade(Shade::Muted).show(ui);
                let (rect, _) = ui.allocate_exact_size(vec2(150.0, ui.spacing().interact_size.y), egui::Sense::hover());
                let pick = crate::framework::show_palette_select(ui, "qp_layer", |ui, epoch| {
                    crate::framework::select(crate::tl!("Layer"), Bind::given(layer.clone()), &lists.layers)
                        .id_salt(("qp_layer", epoch))
                        .unlisted_label(layer.clone())
                        .show_at(ui, rect)
                });
                if let Some(picked) = pick.events.committed()
                    && picked != &layer
                {
                    set = Some(("layer".into(), json!(picked)));
                }
                ui.end_row();
                Text::new(crate::tl!("Linetype")).shade(Shade::Muted).show(ui);
                let (rect, _) = ui.allocate_exact_size(vec2(150.0, ui.spacing().interact_size.y), egui::Sense::hover());
                let pick = crate::framework::show_palette_select(ui, "qp_linetype", |ui, epoch| {
                    crate::framework::select(crate::tl!("Linetype"), Bind::given(linetype.clone()), &lists.linetypes)
                        .id_salt(("qp_linetype", epoch))
                        .unlisted_label(linetype.clone())
                        .show_at(ui, rect)
                });
                if let Some(picked) = pick.events.committed()
                    && picked != &linetype
                {
                    set = Some(("linetype".into(), json!(picked)));
                }
                ui.end_row();
                let id = |k: &str| egui::Id::unique(("qp", &drawing, k, &ids));
                match &kind {
                    Some(EntityKind::Line(l)) => {
                        let dl = l.b.xy() - l.a.xy();
                        num_row(ui, "Length", id("len"), (l.b - l.a).len(), &mut set, "length");
                        num_row(ui, "Angle", id("ang"), dl.angle().to_degrees(), &mut set, "angle");
                    }
                    Some(EntityKind::Circle(c)) => {
                        num_row(ui, "Center X", id("cx"), c.center.x, &mut set, "cx");
                        num_row(ui, "Center Y", id("cy"), c.center.y, &mut set, "cy");
                        num_row(ui, "Radius", id("r"), c.radius, &mut set, "radius");
                        num_row(ui, "Diameter", id("d"), c.radius * 2.0, &mut set, "diameter");
                        ro_row(ui, "Area", format!("{:.4}", c.radius * c.radius * std::f64::consts::PI));
                        if let Some((k, v)) = &set {
                            if k == "cx" {
                                set = Some(("center".into(), json!([v, c.center.y])));
                            } else if k == "cy" {
                                set = Some(("center".into(), json!([c.center.x, v])));
                            }
                        }
                    }
                    Some(EntityKind::Arc(a)) => {
                        num_row(ui, "Radius", id("r"), a.radius, &mut set, "radius");
                        num_row(ui, "Start angle", id("sa"), a.start.to_degrees(), &mut set, "startAngle");
                        num_row(ui, "End angle", id("ea"), a.end.to_degrees(), &mut set, "endAngle");
                    }
                    Some(EntityKind::LwPolyline(p)) => {
                        let g = cadcraft_geom::Polyline { vertices: p.vertices.clone(), closed: p.closed };
                        ro_row(ui, "Length", format!("{:.4}", g.len()));
                        if p.closed {
                            ro_row(ui, "Area", format!("{:.4}", g.area().abs()));
                        }
                        num_row(ui, "Global width", id("w"), p.const_width, &mut set, "width");
                    }
                    Some(EntityKind::Text(tx)) => {
                        let label = Text::new(crate::tl!("Contents")).shade(Shade::Muted).show(ui);
                        // Blank, the text would be left in the drawing with nothing to see or pick.
                        if let Some(v) = crate::parametric::text_commit(ui, id("txt"), &tx.value, Some(label.id))
                            && !v.trim().is_empty()
                        {
                            set = Some(("text".into(), json!(v)));
                        }
                        ui.end_row();
                        num_row(ui, "Height", id("h"), tx.height, &mut set, "height");
                        num_row(ui, "Rotation", id("rot"), angles.shown(tx.rotation).to_degrees(), &mut set, "rotation");
                    }
                    Some(EntityKind::ArcText(tx)) => {
                        let label = Text::new(crate::tl!("Contents")).shade(Shade::Muted).show(ui);
                        if let Some(v) = crate::parametric::text_commit(ui, id("atxt"), &tx.value, Some(label.id))
                            && !v.trim().is_empty()
                        {
                            set = Some(("text".into(), json!(v)));
                        }
                        ui.end_row();
                        num_row(ui, "Height", id("h"), tx.height, &mut set, "height");
                        num_row(ui, "Radius", id("r"), tx.radius, &mut set, "radius");
                    }
                    Some(EntityKind::MText(tx)) => {
                        let label = Text::new(crate::tl!("Contents")).shade(Shade::Muted).show(ui);
                        if let Some(v) = crate::parametric::text_commit(ui, id("mtxt"), &tx.contents, Some(label.id))
                            && !v.trim().is_empty()
                        {
                            set = Some(("text".into(), json!(v)));
                        }
                        ui.end_row();
                        num_row(ui, "Text height", id("h"), tx.height, &mut set, "height");
                    }
                    Some(EntityKind::Insert(i)) => {
                        ro_row(ui, "Name", i.block.clone());
                        num_row(ui, "Rotation", id("rot"), angles.shown(i.rotation).to_degrees(), &mut set, "rotation");
                        num_row(ui, "Scale", id("sc"), i.scale.x, &mut set, "scale");
                    }
                    Some(EntityKind::Dimension(dm)) => {
                        let label = Text::new(crate::tl!("Text override")).shade(Shade::Muted).show(ui);
                        // Emptied, the dimension shows its measurement again.
                        if let Some(v) = crate::parametric::text_commit(ui, id("dt"), &dm.text, Some(label.id)) {
                            set = Some(("textOverride".into(), json!(v)));
                        }
                        ui.end_row();
                    }
                    _ => {}
                }
            });
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if Button::new(crate::tl!("Close"))
                        .size(craft::theme::ControlSize::Sm)
                        .show(ui)
                        .response
                        .on_hover_text(crate::tl!("Turn Quick Properties off (QPMODE)"))
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
        },
    );
    let focused = ctx.memory(|m| m.focused()).filter(|f| ctx.read_response(*f).is_some_and(|r| r.layer_id == window.response.layer_id));
    if let Some((k, mut v)) = set {
        // A rotation is typed as shown; properties.set takes it from +X counterclockwise.
        if k == "rotation"
            && let Some(f) = v.as_f64()
        {
            v = json!(angles.unshown(f.to_radians()).to_degrees());
        }
        let _ = app.run("properties.set", json!({ "handles": ids, k: v }));
    }
    // After the window's own edit, which is no reason to drop what is typed next.
    st.focused = focused.zip(drawing_now(app));
    ctx.data_mut(|dd| dd.insert_temp(sid, st));
    if close {
        let _ = app.run("qpmode", json!({ "on": false }));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pretty_names() {
        assert_eq!(super::pretty("centerX"), "Center X");
        assert_eq!(super::pretty("layer"), "Layer");
    }
}
