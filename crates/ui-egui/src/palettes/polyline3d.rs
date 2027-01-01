//! The Properties rows of one 3D polyline (#4005): a vertex to look at, its coordinates, and the
//! polyline's length and whether it is closed.

use cadcraft_doc::{EntityKind, Polyline3d};
use egui::vec2;
use serde_json::{Value, json};

use super::{closed_menu, edit_field, number, prop_row, read_only_value_box};
use crate::canvas::path_len;

/// Draws the rows of `pl`. `key` tells this polyline from every other, in any open drawing: the
/// vertex being looked at is kept under it. `len` writes a distance in the drawing's units.
pub(super) fn rows(
    ui: &mut egui::Ui,
    pl: &Polyline3d,
    key: egui::Id,
    ids: &[String],
    len: &dyn Fn(f64) -> String,
    set: &mut Option<Value>,
    bad: &mut Option<String>,
) {
    let kept = key.with("vertex");
    // An undo or another command may have taken vertices away since the last frame.
    let current = ui.data(|d| d.get_temp::<usize>(kept)).unwrap_or(0).min(pl.points.len().saturating_sub(1));
    if let Some(p) = pl.points.get(current) {
        // Under the polyline's own id: a number typed for one is not taken by the next one selected.
        let picked = ui.push_id(kept, |ui| vertex_row(ui, current, pl.points.len())).inner;
        for (label, name, value) in [("Vertex X", "vertexX", p.x), ("Vertex Y", "vertexY", p.y), ("Vertex Z", "vertexZ", p.z)] {
            prop_row(ui, label, |ui| {
                // The vertex is part of the field's id: text typed for one never reaches another.
                if let Some(v) = number(edit_field(ui, label, key.with((name, current)), len(value)), bad) {
                    *set = Some(json!({ "handles": ids, "vertex": current, name: v }));
                }
            });
        }
        // Kept only now: the click that picks another vertex is also what ends typing in a field
        // above, which must still be drawn to take its text.
        ui.data_mut(|d| d.insert_temp(kept, picked));
    }
    length_row(ui, &len(path_len(&pl.points, pl.closed)));
    prop_row(ui, "Closed", |ui| {
        let mut closed = pl.closed;
        let shown = crate::i18n::t(if pl.closed { "Yes" } else { "No" });
        if ui.checkbox(&mut closed, shown).accessible_name(crate::tl!("Closed")).changed() {
            // With the coordinate whose typing this click ended, if any.
            set.get_or_insert_with(|| json!({ "handles": ids }))["closed"] = json!(closed);
        }
    });
}

/// Works out what several polylines share under a key, or `*VARIES*`.
type Shared<'a> = dyn Fn(&'static str, &dyn Fn(&EntityKind) -> Option<String>) -> String + 'a;

/// Draws the rows of several 3D polylines. `len` writes a distance so that two which only look the
/// same still differ.
pub(super) fn shared_rows(ui: &mut egui::Ui, shared: &Shared<'_>, len: &dyn Fn(f64) -> String, ids: &[String], set: &mut Option<Value>) {
    let poly = |k: &EntityKind, f: &dyn Fn(&Polyline3d) -> String| if let EntityKind::Polyline3d(p) = k { Some(f(p)) } else { None };
    let length = shared("poly3d.length", &|k| poly(k, &|p| len(path_len(&p.points, p.closed))));
    length_row(ui, &length);
    let closed = shared("poly3d.closed", &|k| poly(k, &|p| if p.closed { "Yes" } else { "No" }.to_string()));
    closed_menu(ui, &closed, ids, set);
}

fn length_row(ui: &mut egui::Ui, length: &str) {
    prop_row(ui, "Length", |ui| {
        let length = crate::i18n::t(length);
        read_only_value_box(ui, length, &format!("{}: {length}", crate::tl!("Length"))).on_hover_text(crate::tl!("Read-only"));
    });
}

/// The row that picks the vertex, counted from 1 as people do; returns the vertex to look at next.
/// The buttons go round from the last vertex to the first, so neither is ever disabled while it
/// has the keyboard focus.
fn vertex_row(ui: &mut egui::Ui, current: usize, count: usize) -> usize {
    let mut shown = current + 1;
    prop_row(ui, "Vertex", |ui| {
        const BUTTON: f32 = 24.0;
        let gap = ui.spacing().item_spacing.x;
        let w = (ui.available_width() - 10.0 - 2.0 * (BUTTON + gap)).max(BUTTON);
        let number = egui::DragValue::new(&mut shown).range(1..=count).suffix(format!(" / {count}")).update_while_editing(false).clip_text(true);
        // Its suffix would otherwise be taken for its name.
        let number = ui.add_sized([w, 20.0], number).accessible_name(crate::tl!("Vertex"));
        let mut step = |ui: &mut egui::Ui, arrow: &str, name: &str, to: usize| {
            let button = ui.add(egui::Button::new(arrow).min_size(vec2(BUTTON, BUTTON))).on_hover_text(name).accessible_name(name);
            if button.clicked() {
                shown = to + 1;
            }
            button.has_focus()
        };
        let previous = step(ui, "◀", crate::tl!("Previous vertex"), (current + count - 1) % count);
        let next = step(ui, "▶", crate::tl!("Next vertex"), (current + 1) % count);
        // The number changes away from the focus when a button is pressed: say it.
        if previous || next {
            ui.ctx().accesskit_node_builder(number.id, |node| node.set_live(egui::accesskit::Live::Polite));
        }
    });
    shown.clamp(1, count) - 1
}
