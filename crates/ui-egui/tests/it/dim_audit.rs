//! The same handle can refer to different objects across drawings. The check
//! is read-only until a user chooses a result, and stale rows can't be used.
use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, ControlRequest, Services, dialogs, framework, theme};
use egui::{Key, accesskit::Role};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

fn dimension(app: &mut CadApp, text: &str) -> String {
    let d = app.run("dimlinear", json!({"p1":[1000,0],"p2":[1555,0],"at":[1250,50],"text":text})).unwrap();
    d["handle"].as_str().unwrap().to_owned()
}

fn open(mut app: CadApp) -> Harness<'static, CadApp> {
    app.cmdline("DIMAUDIT");
    let mut h = Harness::builder().with_size(egui::vec2(900., 700.)).with_context_setup(|ctx| theme::install_fonts(ctx, "en")).build_ui_state(
        |ui, app: &mut CadApp| {
            theme::apply(ui.ctx(), egui::Theme::Dark, false);
            dialogs::show(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    h
}

fn tab_to(h: &mut Harness<'_, CadApp>, label: &str) {
    for _ in 0..40 {
        if h.get_by_label(label).is_focused() {
            return;
        }
        h.key_press(Key::Tab);
        h.run_steps(2);
    }
    panic!("Tab did not reach {label}");
}

#[test]
fn keyboard_can_reach_a_paper_dimension_and_return_to_the_drawing() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.run("layout.set", json!({"name":"Layout1"})).unwrap();
    let handle = dimension(&mut app, "556");
    app.run("view.set", json!({"center":[-400,0],"height":100})).unwrap();
    app.run("layout.set", json!({"name":"Model"})).unwrap();
    let result = app.run("dimaudit", json!({})).unwrap();
    assert!(app.ui.dialog.is_none());
    assert_eq!(result["flagged"][0]["handle"], handle);
    let mut h = open(app);
    assert!(h.state().session.selection().is_empty());
    assert!(h.get_by_role_and_label(Role::TextInput, "Layers").is_focused());
    tab_to(&mut h, &format!("Select and zoom to {handle}"));
    h.key_press(Key::Enter);
    h.run_steps(3);
    let s = &h.state().session;
    assert_eq!(s.space().layout(), Some("Layout1"));
    assert_eq!(s.selection()[0].hex(), handle);
    assert!(s.state().unwrap().view().center.x > 1000.);
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.state().ui.dialog.is_none());
}

#[test]
fn inspecting_a_result_keeps_keyboard_focus_for_the_next_one() {
    let mut app = CadApp::new(Session::new(), Services::default());
    // Scroll far enough that feedback at the top would be out of sight.
    for _ in 0..18 {
        dimension(&mut app, "558");
    }
    let first = dimension(&mut app, "556");
    let second = dimension(&mut app, "557");
    let mut h = open(app);
    let action = |handle: &str| format!("Select and zoom to {handle}");
    tab_to(&mut h, &action(&first));
    for handle in [&first, &second] {
        let button = action(handle);
        assert!(h.get_by_label(&button).is_focused());
        h.key_press(Key::Enter);
        h.run_steps(15);
        assert_eq!(h.state().session.selection()[0].hex(), *handle);
        assert!(h.get_by_label(&button).is_focused(), "focus lost after inspecting {handle}");
        let selected = format!("Selected {handle}");
        let status = h.get_by_label_contains(&selected);
        assert_eq!(status.accesskit_node().live(), egui::accesskit::Live::Polite);
        let rect = status.accesskit_node().bounding_box().unwrap();
        let window = h.ctx.memory(|m| m.area_rect(egui::Id::unique("dimaudit"))).unwrap();
        assert!(rect.y0 >= f64::from(window.top()) && rect.y1 <= f64::from(window.bottom()), "status outside the dialog");
        h.key_press(Key::Tab);
        h.run_steps(2);
    }
}

#[test]
fn editing_a_filter_or_the_drawing_retires_the_old_results() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let other = dimension(&mut app, "99");
    app.run("layer.new", json!({"name":"DIM-A","current":true})).unwrap();
    let target = dimension(&mut app, "VERIFY");
    let mut h = open(app);
    let first = format!("Select and zoom to {other}");
    let note = format!("Select and zoom to {target}");
    assert!(h.query_by_label(&first).is_some());
    h.get_by_role_and_label(Role::TextInput, "Layers").type_text("dim*");
    h.run_steps(2);
    assert!(h.query_by_label(&first).is_none());
    h.get_by_label("Run check").click();
    h.run_steps(3);
    assert!(h.query_by_label(&first).is_none());
    assert!(h.query_by_label(&note).is_some());
    assert!(h.query_by_label_contains("VERIFY").is_some());
    h.state_mut().run("erase", json!({"handles":[target]})).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label(&note).is_none());
    assert!(h.query_by_label_contains("Drawing changed").is_some());
}

#[test]
fn the_menu_can_inspect_a_chain_while_automation_runs_an_independent_check() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = CadApp::new(Session::new(), Services::default()).with_control(rx);
    let total = dimension(&mut app, "556");
    for (x, y) in [(1000, 1300), (1300, 1555)] {
        app.run("dimlinear", json!({"p1": [x,0], "p2": [y,0], "at": [x,25]})).unwrap();
    }
    let mut h = Harness::builder().with_size(egui::vec2(1200., 800.)).with_context_setup(framework::install_headless).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    let (open, opened) = ControlRequest::new("ui.menu.invoke", json!({"command": "dimaudit"}));
    tx.send(open).unwrap();
    h.run_steps(4);
    assert_eq!(opened.try_reply().unwrap()["ok"], true);
    h.get_by_label("Check chain totals").click();
    h.run_steps(2);
    h.get_by_label("Run check").click();
    h.run_steps(3);
    h.get_by_label("Chains (1)").click();
    h.run_steps(3);
    let (query, response) = ControlRequest::new("engine.execute", json!({"command": "dimaudit", "params": {"tolerance": 2}}));
    tx.send(query).unwrap();
    h.run_steps(3);
    let result = response.try_reply().unwrap();
    assert_eq!(result["result"]["flaggedCount"], 0, "{result}");
    assert!(h.query_by_label_contains("Parts add up to 555").is_some());
    h.get_by_label(&format!("Select and zoom to {total}")).click();
    h.run_steps(3);
    assert_eq!(h.state().session.selection()[0].hex(), total);
}

#[test]
fn a_new_result_group_does_not_inherit_an_offset_and_hidden_results_leave_the_view_alone() {
    let mut app = CadApp::new(Session::new(), Services::default());
    // A full page of discrepancies, and one hidden note on another layer.
    for _ in 0..30 {
        dimension(&mut app, "559");
    }
    app.run("layer.new", json!({"name":"Notes","current":true})).unwrap();
    let note = dimension(&mut app, "EQ");
    app.run("layer.current", json!({"name":"0"})).unwrap();
    app.run("layer.set", json!({"name":"Notes","on":false})).unwrap();
    let before = app.session.state().unwrap().view();
    let mut h = open(app);
    h.get_by_label("Next page").click();
    h.run_steps(3);
    h.get_by_label("Review (1)").click();
    h.run_steps(3);
    h.get_by_label(&format!("Select and zoom to {note}")).click();
    h.run_steps(3);
    let notice = h.get_by_label_contains("is hidden");
    assert_eq!(notice.accesskit_node().live(), egui::accesskit::Live::Polite);
    assert!(h.state().session.selection().is_empty());
    assert_eq!(h.state().session.state().unwrap().view(), before);
}
