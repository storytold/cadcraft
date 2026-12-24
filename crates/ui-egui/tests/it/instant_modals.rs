//! "Save changes?" is fully drawn, dim included, in the frame of the Close that asks it.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, menus};
use egui::accesskit::Role;
use egui::epaint::Shape;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

/// The opacity of each painted text containing `needle`.
fn text_opacity(shapes: &[egui::epaint::ClippedShape], needle: &str) -> Vec<f32> {
    fn walk(shape: &Shape, needle: &str, out: &mut Vec<f32>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, needle, out)),
            Shape::Text(text) if text.galley.text().contains(needle) => out.push(text.opacity_factor),
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|s| walk(&s.shape, needle, &mut out));
    out
}

fn close_prompt() -> Harness<'static, CadApp> {
    let mut app = CadApp::new(Session::default(), Services::default());
    app.ui.start_tab = false;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h.state_mut().run("line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
    h.run_steps(2);
    menus::activate(h.state_mut(), "close");
    h.step();
    h
}

#[test]
fn close_prompt_is_fully_drawn_in_the_frame_of_the_menu_choice() {
    let h = close_prompt();
    assert_eq!(text_opacity(&h.output().shapes, "Save changes to"), [1.0]);
}

#[test]
fn close_action_is_centred_between_the_prompt_edge_and_its_divider() {
    let mut h = close_prompt();
    h.run_steps(3);
    let prompt = h.get_by_role_and_label(Role::Dialog, "CADCraft");
    let close = prompt.get_by_role_and_label(Role::Button, "Close").rect();
    let frame = prompt.rect();
    // The heading and its close action can be aligned with each other while both
    // sit too low in the title bar. Measure against the painted divider instead.
    let rule = h
        .output()
        .shapes
        .iter()
        .map(|s| s.shape.visual_bounding_rect())
        .filter(|r| r.width() > frame.width() * 0.8 && r.height() <= 2.0 && frame.contains(r.center()) && r.center().y > close.center().y)
        .map(|r| r.center().y)
        .min_by(f32::total_cmp)
        .expect("title divider");
    let above = close.top() - frame.top();
    let below = rule - close.bottom();
    assert!((above - below).abs() <= 2.0, "close action has {above} pt above and {below} pt below");
}
