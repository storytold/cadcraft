//! Guided access to dynamic-block authoring commands.

use crate::CadApp;
use crate::theme::Tokens;
use egui::{RichText, vec2};

/// The BParameter helper keeps the command prompts discoverable while retaining
/// the command-line workflow and its automation interface.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let t = Tokens::get();
    let mut launch = None;
    let mut pick = None;
    let id = egui::Id::unique("block-repetition-settings");
    let (mut repeat, mut angle, mut spacing, mut count) = ctx.data_mut(|d| d.get_temp::<(bool, f64, f64, u32)>(id)).unwrap_or((false, 0., 600., 5));
    let mut apply = false;
    egui::Window::new(crate::tl!("Dynamic Block Manager")).open(open).resizable(true).vscroll(true).default_width(360.0).show(ctx, |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.collapsing(crate::tl!("Existing parameters and actions"), |ui| {
            let Some(model) = app.session.state().ok().and_then(|st| cadcraft_doc::dynblock::dynamic_block(&st.doc, st.block_editor()?)) else {
                ui.label(crate::tl!("No dynamic elements in this block."));
                return;
            };
            let selected = app.session.picked_elements();
            let params = model.parameters.iter().map(|p| (p.node, p.kind.label().unwrap_or(&p.element)));
            let actions = model.actions.iter().map(|a| (a.node, a.name.as_str()));
            for (node, label) in params.chain(actions) {
                if ui
                    .push_id(node, |ui| ui.selectable_label(selected.contains(&node), label).on_hover_text(crate::tl!("Select in the block editor")))
                    .inner
                    .clicked()
                {
                    pick = Some(node);
                }
            }
        });
        ui.heading(crate::tl!("Parameters"));
        ui.label(RichText::new(crate::tl!("Choose a parameter, then place it in the block.")).color(t.text_dim));
        ui.add_space(8.0);
        for (icon, label, help, command) in [
            ("↔", crate::tl!("Linear parameter"), crate::tl!("Pick the endpoints of the adjustable distance."), "Linear"),
            ("↻", crate::tl!("Rotation parameter"), crate::tl!("Pick the pivot and the reference direction."), "Rotation"),
            ("•", crate::tl!("Position parameter"), crate::tl!("Place a point parameter to move an element in the block."), "Point"),
            ("↕", crate::tl!("Visibility parameter"), crate::tl!("Create visibility states for alternative block contents."), "Visibility"),
            ("≋", crate::tl!("Lookup parameter"), crate::tl!("Place a parameter for a property lookup table."), "Lookup"),
            (
                "⚙",
                crate::tl!("Add block action"),
                crate::tl!("Select a parameter to add an action. Linear parameters support Scale and Array. Rotation parameters turn the selection."),
                "baction",
            ),
            ("≋", crate::tl!("Edit lookup table"), crate::tl!("Edit the values of a lookup action."), "blookuptable"),
            ("↕", crate::tl!("Visibility states"), crate::tl!("Manage the visibility states of this block."), "bvstate"),
            (
                "↔",
                crate::tl!("Linear repetition"),
                crate::tl!("Select the direction, enter the spacing and choose the number of occurrences."),
                "repeat",
            ),
        ] {
            if command == "baction" {
                ui.separator();
                ui.heading(crate::tl!("Actions"));
                ui.label(RichText::new(crate::tl!("Select a parameter for Move, Stretch, Scale, Array, Rotate or Lookup.")).color(t.text_dim));
            }
            if command == "repeat" {
                ui.separator();
                ui.heading(crate::tl!("Repetition"));
            }
            ui.horizontal(|ui| {
                if ui.button(format!("{icon}  {label}")).on_hover_text(help).clicked() {
                    if command == "repeat" {
                        repeat = !repeat;
                    } else {
                        launch = Some(command);
                    }
                }
            });
        }
        if repeat {
            ui.separator();
            ui.label(crate::tl!("Select the objects in the block, then set the repetition."));
            for (label, value) in [(crate::tl!("Direction (degrees)"), &mut angle), (crate::tl!("Spacing"), &mut spacing)] {
                ui.horizontal(|ui| {
                    let label = ui.label(label);
                    ui.add(egui::DragValue::new(value)).labelled_by(label.id);
                });
            }
            ui.horizontal(|ui| {
                let label = ui.label(crate::tl!("Occurrences (including original)"));
                ui.add(egui::DragValue::new(&mut count).range(1..=10000)).labelled_by(label.id);
            });
            let selected = app.session.selection().len();
            ui.label(crate::tf!("Selected objects: {count}", count = selected));
            apply = ui
                .add_enabled(selected > 0 && spacing > 0. && angle.is_finite(), egui::Button::new(crate::tl!("Create linear repetition")))
                .clicked();
        }
        ui.add_space(8.0);

        ui.set_min_size(vec2(340.0, 0.0));
    });
    ctx.data_mut(|d| d.insert_temp(id, (repeat, angle, spacing, count)));
    if let Some(node) = pick
        && app.run("blocks.element.select", serde_json::json!({"nodes":[node]})).is_ok()
    {
        *open = false;
    }
    if apply && app.run("bparameter", serde_json::json!({"type":"repeat","angle":angle,"spacing":spacing,"count":count})).is_ok() {
        *open = false;
    }
    if let Some(command) = launch {
        *open = false;
        app.ui.dialog = None;
        if matches!(command, "blookuptable" | "bvstate" | "baction") {
            app.start(command);
        } else {
            app.start("bparameter");
            if app.session.running.is_some() {
                app.cmdline(command);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use cadcraft_doc::Space;
    use cadcraft_engine::Session;
    use serde_json::json;
    #[test]
    fn repetition_in_saved_block_has_five_occurrences_at_600() {
        let mut s = Session::new();
        s.execute("bedit", &json!({"name":"Battens","create":true})).unwrap();
        s.execute("line", &json!({"points":[[0,0],[0,20]]})).unwrap();
        let h = s.doc().unwrap().model.iter().next().unwrap().handle.hex();
        s.execute("bparameter", &json!({"type":"repeat","handles":[h],"count":5,"spacing":600,"angle":0})).unwrap();
        s.execute("bclose", &json!({"save":true})).unwrap();
        s.execute("insert", &json!({"name":"Battens","at":[0,0]})).unwrap();
        let d = s.doc().unwrap();
        let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
        for drawing in [d, &reopened] {
            let list = cadcraft_render::build(drawing, &Space::Model, &Default::default());
            let mut x: Vec<_> = list
                .prims
                .iter()
                .filter(|p| p.kind == cadcraft_render::Kind::Polyline)
                .map(|p| list.verts[p.start as usize].x.round() as i32)
                .collect();
            x.sort();
            assert_eq!(x, [0, 600, 1200, 1800, 2400]);
        }
    }
}
