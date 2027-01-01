//! The Properties palette on 3D polylines (#4005): a vertex to look at, its coordinates, the
//! length and whether it is closed.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle, Polyline3d};
use cadcraft_engine::geom::Vec3;
use cadcraft_ui_egui::{CadApp, Services, theme};
use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

/// The palettes with `polys` in the drawing, all selected.
fn palettes(polys: &[(&[[f64; 3]], bool)]) -> (Harness<'static, CadApp>, Vec<Handle>) {
    let mut app = CadApp::new(Session::default(), Services::default());
    let handles: Vec<Handle> = polys
        .iter()
        .map(|(points, closed)| {
            let points = points.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
            app.session.add_entity(EntityKind::Polyline3d(Polyline3d { points, closed: *closed })).unwrap()
        })
        .collect();
    app.run("select", json!({ "handles": handles.iter().map(|h| h.hex()).collect::<Vec<_>>() })).unwrap();
    let mut h = Harness::builder()
        .with_size(vec2(400.0, 1400.0))
        .with_context_setup(|ctx| {
            cadcraft_ui_egui::framework::install_headless(ctx);
            theme::install_fonts(ctx, "en")
        })
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                cadcraft_ui_egui::palettes::right_palettes(app, ui);
            },
            app,
        );
    h.run_steps(4);
    (h, handles)
}

fn points(app: &CadApp, h: Handle) -> Vec<Vec3> {
    match &app.session.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Polyline3d(p) => p.points.clone(),
        _ => panic!("not a 3D polyline"),
    }
}

/// The live control, excluding the hidden node used to measure a row.
fn control<'a>(h: &'a Harness<'static, CadApp>, role: Role, label: &'a str) -> egui_kittest::Node<'a> {
    h.get(by().role(role).label(label).predicate(|node| !node.is_hidden()))
}

/// What the field named `label` shows.
fn shown(h: &Harness<'static, CadApp>, role: Role, label: &str) -> String {
    control(h, role, label).accesskit_node().value().unwrap_or_default()
}

fn coordinates(h: &Harness<'static, CadApp>) -> [f64; 3] {
    ["Vertex X", "Vertex Y", "Vertex Z"].map(|l| shown(h, Role::TextInput, l).parse().unwrap())
}

/// Types `text` over what the field has, leaving the focus in it.
fn type_over(h: &mut Harness<'static, CadApp>, role: Role, label: &str, text: &str) {
    control(h, role, label).focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(2);
}

fn press(h: &mut Harness<'static, CadApp>, key: Key) {
    h.key_press(key);
    h.run_steps(3);
}

const THREE: &[[f64; 3]] = &[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]];

#[test]
fn the_keyboard_walks_the_vertices() {
    let (mut h, _) = palettes(&[(THREE, false)]);
    assert_eq!(coordinates(&h), THREE[0]);
    type_over(&mut h, Role::SpinButton, "Vertex", "3");
    press(&mut h, Key::Enter);
    assert_eq!(coordinates(&h), THREE[2]);
    // The buttons go round, and the focus stays on the one pressed.
    control(&h, Role::Button, "Next vertex").focus();
    h.run_steps(2);
    press(&mut h, Key::Space);
    assert_eq!(coordinates(&h), THREE[0]);
    press(&mut h, Key::Space);
    assert_eq!(coordinates(&h), THREE[1]);
    assert!(control(&h, Role::Button, "Next vertex").accesskit_node().is_focused());
    assert_eq!(control(&h, Role::SpinButton, "Vertex").accesskit_node().live(), egui::accesskit::Live::Polite, "announced");
}

#[test]
fn a_typed_coordinate_goes_to_the_vertex_it_was_typed_for() {
    let (mut h, hs) = palettes(&[(THREE, false)]);
    type_over(&mut h, Role::TextInput, "Vertex Z", "30");
    // Picking the next vertex ends the typing.
    control(&h, Role::Button, "Next vertex").click();
    h.run_steps(4);
    let now = points(h.state(), hs[0]);
    assert_eq!(now[0], Vec3::new(1.0, 2.0, 30.0));
    assert_eq!(now[1], Vec3::new(4.0, 5.0, 6.0));
    assert_eq!(coordinates(&h), THREE[1]);
}

#[test]
fn the_vertex_shown_stays_inside_a_polyline_that_got_shorter() {
    let (mut h, hs) = palettes(&[(THREE, false)]);
    control(&h, Role::Button, "Previous vertex").click();
    h.run_steps(3);
    assert_eq!(coordinates(&h), THREE[2]);
    h.state_mut()
        .session
        .doc_mut()
        .unwrap()
        .modify_entity(hs[0], |e| {
            if let EntityKind::Polyline3d(p) = &mut e.kind {
                p.points.truncate(2)
            }
        })
        .unwrap();
    h.run_steps(3);
    assert_eq!(coordinates(&h), THREE[1]);
}

#[test]
fn closing_it_keeps_the_coordinate_being_typed() {
    let (mut h, hs) = palettes(&[(THREE, false)]);
    type_over(&mut h, Role::TextInput, "Vertex Z", "30");
    control(&h, Role::CheckBox, "Closed").click();
    h.run_steps(4);
    assert_eq!(points(h.state(), hs[0])[0], Vec3::new(1.0, 2.0, 30.0));
    assert!(matches!(&h.state().session.doc().unwrap().entity(hs[0]).unwrap().kind, EntityKind::Polyline3d(p) if p.closed));
}

#[test]
fn a_vertex_number_typed_for_one_is_not_taken_by_the_next() {
    let (mut h, hs) = palettes(&[(THREE, false), (THREE, false)]);
    let select = |h: &mut Harness<'static, CadApp>, one: Handle| {
        h.state_mut().run("select", json!({ "handles": [one.hex()] })).unwrap();
        h.run_steps(3);
    };
    select(&mut h, hs[0]);
    type_over(&mut h, Role::SpinButton, "Vertex", "3");
    select(&mut h, hs[1]);
    press(&mut h, Key::Enter);
    assert_eq!(coordinates(&h), THREE[0]);
}

#[test]
fn several_show_what_they_share() {
    // The same length along Z, one of them closed; then different lengths.
    let (h, _) = palettes(&[(&[[0.0; 3], [0.0, 0.0, 4.0]], false), (&[[9.0; 3], [9.0, 9.0, 11.0]], true)]);
    h.get_by_label("Length: 4.0000");
    assert_eq!(shown(&h, Role::ComboBox, "Closed"), "*VARIES*");
    assert!(h.query_by_label("Vertex X").is_none());
    let (h, _) = palettes(&[(&[[0.0; 3], [0.0, 0.0, 4.0]], false), (THREE, false)]);
    h.get_by_label("Length: *VARIES*");
    assert_eq!(shown(&h, Role::ComboBox, "Closed"), "No");
}
