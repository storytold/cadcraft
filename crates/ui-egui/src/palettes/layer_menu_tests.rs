use super::{layers_section, properties_section};
use crate::{CadApp, Services};
use cadcraft_engine::Session;
use egui::accesskit::Role;
use egui::{Rect, Shape, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};
use serde_json::json;

fn texts(shape: &Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect)>) {
    match shape {
        Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect(), clip)),
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, clip, out)),
        _ => {}
    }
}

#[test]
fn selected_entity_layer_menu_scrolls_to_its_last_layer() {
    let mut app = CadApp::new(Session::default(), Services::default());
    for i in 0..60 {
        app.run("layer.new", json!({ "name": format!("Property Layer {i:02}") })).unwrap();
    }
    app.run("layer.current", json!({ "name": "Property Layer 00" })).unwrap();
    let line = app.run("line", json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    app.run("select", json!({ "handles": [line["handles"][0].clone()] })).unwrap();

    let shot_dir = std::env::var_os("CRAFT_UI_SUITE_SHOTS").map(std::path::PathBuf::from);
    let mut builder = Harness::builder()
        .with_context_setup(|ctx| {
            crate::framework::install_headless(ctx);
            crate::theme::install_fonts(ctx, "en");
        })
        .with_size(vec2(400.0, 600.0));
    if shot_dir.is_some() {
        builder = builder.wgpu();
    }
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            properties_section(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h.get(by().role(Role::ComboBox).label("Layer").value("Property Layer 00")).click();
    h.run_steps(3);
    // The list virtualizes its options. End must reveal the final layer.
    h.key_press(egui::Key::End);
    h.run_steps(4);
    let last = "Property Layer 59";
    h.get_by_label(last).scroll_to_me();
    h.run_steps(4);

    let mut painted = Vec::new();
    for shape in &h.output().shapes {
        texts(&shape.shape, shape.clip_rect, &mut painted);
    }
    let shown = painted.iter().find(|(text, _, _)| text == last).is_some_and(|(_, at, clip)| clip.contains_rect(*at));
    assert!(shown, "{last} was not scrolled into the visible layer menu: {painted:?}");
    if let Some(directory) = shot_dir {
        std::fs::create_dir_all(&directory).unwrap();
        h.render().unwrap().save(directory.join("cadcraft-properties-layer-menu.png")).unwrap();
    }
}

/// A drawing with 60 layers, "Many 00" current.
fn many_layers() -> CadApp {
    let mut app = CadApp::new(Session::default(), Services::default());
    for i in 0..60 {
        app.run("layer.new", json!({ "name": format!("Many {i:02}") })).unwrap();
    }
    app.run("layer.current", json!({ "name": "Many 00" })).unwrap();
    app
}

/// Opens the drop-down named `combo` in `section` on a short screen, scrolls its last layer into
/// view, and checks the layer is painted inside the list's visible area.
fn last_layer_scrolls_into_view(app: CadApp, section: fn(&mut CadApp, &mut egui::Ui), combo: &str, properties: bool) {
    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            crate::framework::install_headless(ctx);
            crate::theme::install_fonts(ctx, "en");
        })
        .with_size(vec2(400.0, 600.0))
        .build_ui_state(
            move |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                section(app, ui);
            },
            app,
        );
    h.run_steps(4);
    if properties {
        h.get(by().role(Role::ComboBox).label("Layer").value(combo)).click();
    } else {
        h.get_by_label(combo).click();
    }
    h.run_steps(3);
    if properties {
        h.key_press(egui::Key::End);
        h.run_steps(4);
    }
    let last = "Many 59";
    h.get_by_label(last).scroll_to_me();
    h.run_steps(4);
    let mut painted = Vec::new();
    for shape in &h.output().shapes {
        texts(&shape.shape, shape.clip_rect, &mut painted);
    }
    let shown = painted.iter().any(|(text, at, clip)| text == last && clip.contains_rect(*at) && at.bottom() <= 600.0);
    assert!(shown, "{last} can't be scrolled into the list opened from {combo}: {painted:?}");
}

#[test]
fn layers_palette_current_layer_list_scrolls_to_its_last_layer() {
    // #3400: the list under the Layers palette's current layer ran off the bottom of the screen.
    let mut app = many_layers();
    app.ui.show_layer_list = false;
    last_layer_scrolls_into_view(app, layers_section, "Many 00", false);
}

#[test]
fn properties_current_layer_menu_scrolls_to_its_last_layer() {
    // #3400: with nothing selected, Properties > Layer sets the current layer from the same
    // kind of list.
    last_layer_scrolls_into_view(many_layers(), properties_section, "Many 00", true);
}
