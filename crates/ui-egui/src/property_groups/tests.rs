use super::*;
use crate::{Services, palettes::properties_section};
use cadcraft_doc::EntityKind;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

struct Electrical;

impl PropertyGroup for Electrical {
    fn applies(&self, session: &Session, selection: &[Handle]) -> bool {
        let [handle] = selection else { return false };
        session.doc().ok().and_then(|d| d.entity(*handle)).is_some_and(|e| matches!(e.kind, EntityKind::Line(_)) && e.common.layer == "E-LIGHTING")
    }

    fn items(&self, _: &Session, selection: &[Handle]) -> Vec<PropertyItem> {
        vec![
            PropertyItem::Field { label: "Circuit type", value: "Lighting".into() },
            PropertyItem::Action {
                label: "Move to power layer",
                command: "properties.set",
                params: json!({"handles": [selection[0].hex()], "layer": "E-POWER"}),
            },
        ]
    }
}

fn fixture() -> (CadApp, Handle, Handle) {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("layer.new", json!({"name":"E-POWER"})).unwrap();
    app.run("layer.new", json!({"name":"E-LIGHTING","current":true})).unwrap();
    let line = app.run("line", json!({"points":[[0,0],[12,0]]})).unwrap();
    let circle = app.run("circle", json!({"center":[0,0],"radius":2})).unwrap();
    let handle = |v: &Value| Handle::parse_hex(v.as_str().unwrap()).unwrap();
    (app, handle(&line["handles"][0]), handle(&circle["handle"]))
}

#[test]
fn groups_follow_selection_collapse_and_undo() {
    let (mut app, line, circle) = fixture();
    assert!(app.register_property_group("example.electrical", "Electrical", Electrical));
    assert!(!app.register_property_group("example.electrical", "Duplicate", Electrical));
    let shots = std::env::var_os("CRAFT_UI_SUITE_SHOTS").map(std::path::PathBuf::from);
    let mut builder = Harness::builder().with_size(egui::vec2(360., 660.));
    if shots.is_some() {
        builder = builder.wgpu();
    }
    let mut h = builder.build_ui_state(
        |ui, app: &mut CadApp| {
            crate::theme::apply(ui.ctx(), egui::Theme::Dark, false);
            app.logic(ui.ctx());
            properties_section(app, ui);
        },
        app,
    );
    for selection in [vec![], vec![circle], vec![line, circle]] {
        h.state_mut().session.set_selection(selection);
        h.run_steps(4);
        assert!(h.query_by_label("Electrical").is_none());
    }
    h.state_mut().session.set_selection(vec![line]);
    h.run_steps(5);
    let capture = |h: &mut Harness<'_, CadApp>, name: &str| {
        if let Some(dir) = &shots {
            std::fs::create_dir_all(dir).unwrap();
            h.render().unwrap().save(dir.join(name)).unwrap();
        }
    };
    h.get_by_label("Move to power layer");
    h.get_by_label("Circuit type");
    h.get_by_label("E-LIGHTING");
    assert_eq!(h.get_by_label("Electrical").accesskit_node().data().is_expanded(), Some(true));
    capture(&mut h, "electrical-expanded.png");
    h.get_by_label("Electrical").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(20);
    assert!(h.query_by_label("Move to power layer").is_none());
    h.get_by_label("E-LIGHTING");
    assert_eq!(h.get_by_label("Electrical").accesskit_node().data().is_expanded(), Some(false));
    capture(&mut h, "electrical-collapsed.png");
    h.get_by_label("Electrical").click();
    h.run_steps(20);
    h.get_by_label("Move to power layer").click();
    h.run_steps(4);
    assert!(h.query_by_label("Electrical").is_none());
    assert_eq!(h.state().session.doc().unwrap().entity(line).unwrap().common.layer, "E-POWER");
    h.state_mut().run("undo", Value::Null).unwrap();
    h.state_mut().session.set_selection(vec![line]);
    h.run_steps(4);
    h.get_by_label("Move to power layer");
}

#[test]
fn a_focused_action_cannot_edit_a_different_selection() {
    let (mut app, first, _) = fixture();
    let line = app.run("line", json!({"points":[[5,3],[9,3]]})).unwrap();
    let second = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![first]);
    assert!(app.register_property_group("example.electrical", "Electrical", Electrical));
    let mut h = Harness::builder().with_size(egui::vec2(360., 660.)).build_ui_state(|ui, app: &mut CadApp| properties_section(app, ui), app);
    h.run_steps(3);
    h.get_by_label("Move to power layer").focus();
    h.run_steps(2);
    assert!(h.get_by_label("Move to power layer").is_focused());
    h.state_mut().session.set_selection(vec![second]);
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().session.doc().unwrap().entity(second).unwrap().common.layer, "E-LIGHTING");
    assert!(!h.get_by_label("Move to power layer").is_focused());

    // Keyboard activation still works once the user focuses the new target.
    h.get_by_label("Move to power layer").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let doc = h.state().session.doc().unwrap();
    assert_eq!(doc.entity(second).unwrap().common.layer, "E-POWER");
    assert_eq!(doc.entity(first).unwrap().common.layer, "E-LIGHTING");
}

struct Action(&'static str, Value);

impl PropertyGroup for Action {
    fn applies(&self, _: &Session, _: &[Handle]) -> bool {
        true
    }

    fn items(&self, _: &Session, _: &[Handle]) -> Vec<PropertyItem> {
        vec![PropertyItem::Action { label: "Run action", command: self.0, params: self.1.clone() }]
    }
}

fn with_action(mut app: CadApp, command: &'static str, params: Value) -> Harness<'static, CadApp> {
    assert!(app.register_property_group("example.action", "Drawing", Action(command, params)));
    let mut h = Harness::builder().with_size(egui::vec2(400., 900.)).build_ui_state(|ui, app: &mut CadApp| properties_section(app, ui), app);
    h.run_steps(3);
    h
}

fn edit_scale_and_click(h: &mut Harness<'_, CadApp>) {
    h.get_all_by_value("1.0000").next().unwrap().focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.get_all_by_value("1.0000").next().unwrap().type_text("2");
    h.run_steps(2);
    assert!(h.get_all_by_value("2").any(|field| field.is_focused()));
    h.get_by_label("Run action").click();
    h.run_steps(3);
}

#[test]
fn group_action_runs_after_the_focused_field_commits() {
    let (mut app, line, _) = fixture();
    app.session.set_selection(vec![line]);
    let mut h = with_action(app, "properties.set", json!({"handles":[line.hex()], "ltscale":3.0}));
    edit_scale_and_click(&mut h);
    assert_eq!(h.state().session.doc().unwrap().entity(line).unwrap().common.ltscale, 3.0);
    h.state_mut().run("undo", Value::Null).unwrap();
    assert_eq!(h.state().session.doc().unwrap().entity(line).unwrap().common.ltscale, 2.0);
}

#[test]
fn close_actions_prompt_before_discarding_unsaved_changes() {
    for command in ["close", "CLOSEALL"] {
        let (mut app, line, _) = fixture();
        let title = app.session.state().unwrap().title.clone();
        app.run("new", json!({})).unwrap();
        let created = app.run("line", json!({"points":[[0,0],[1,1]]})).unwrap();
        app.session.set_selection(vec![Handle::parse_hex(created["handles"][0].as_str().unwrap()).unwrap()]);
        let mut h = with_action(app, command, json!({"index":0}));
        h.get_by_label("Run action").click();
        h.run_steps(3);
        assert_eq!(h.state().close_prompt(), Some(title.as_str()));
        h.state_mut().answer_close(crate::closing::Choice::Cancel);
        assert_eq!(h.state().session.docs.len(), 2);
        assert!(h.state().session.docs[0].doc.entity(line).is_some());
    }
}

#[test]
fn renumbered_tabs_do_not_inherit_a_focused_switch_action() {
    let (mut app, _, _) = fixture();
    for _ in 0..2 {
        app.run("new", json!({})).unwrap();
    }
    let created = app.run("line", json!({"points":[[0,0],[1,1]]})).unwrap();
    let line = Handle::parse_hex(created["handles"][0].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![line]);
    let active = app.session.state().unwrap().uid;
    let mut h = with_action(app, "document.switch", json!({"index":0}));
    h.get_by_label("Run action").focus();
    h.run_steps(2);
    assert!(h.get_by_label("Run action").is_focused());
    h.state_mut().run("close", json!({"index":0})).unwrap();
    h.state_mut().session.set_selection(vec![line]);
    h.run_steps(2);
    assert!(!h.get_by_label("Run action").is_focused());
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert_eq!(h.state().session.state().unwrap().uid, active);
}

#[test]
fn switching_drawings_does_not_commit_another_drawings_draft() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let add_line = |app: &mut CadApp| {
        let line = app.run("line", json!({"points":[[0,0],[12,0]]})).unwrap();
        let handle = Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
        app.session.set_selection(vec![handle]);
        handle
    };
    let line = add_line(&mut app);
    app.run("properties.set", json!({"handles":[line.hex()], "ltscale":3.0})).unwrap();
    let target = app.session.state().unwrap().uid;
    // Creating a drawing preserves the first drawing's selection. Switching away would clear it.
    app.run("new", json!({})).unwrap();
    assert_eq!(add_line(&mut app), line);
    let mut h = with_action(app, "document.switch", json!({"index":0}));
    edit_scale_and_click(&mut h);
    let session = &h.state().session;
    assert_eq!(session.state().unwrap().uid, target);
    assert_eq!(session.selection(), vec![line]);
    assert_eq!(session.doc().unwrap().entity(line).unwrap().common.ltscale, 3.0);
}
