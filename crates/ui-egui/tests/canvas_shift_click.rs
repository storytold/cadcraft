//! Shift+left over the drawing area is a zoom modifier, but a plain Shift+click (press and
//! release without a Shift+drag Zoom Window) still counts as a click where the button went down,
//! with the Shift of its press: LINE takes its point (and Shift's ortho override), a prompt that
//! selects objects runs in remove mode (Shift+click removes selected objects instead of adding
//! unselected ones), and TRIM/EXTEND or VERTEXEDIT's Toggle get their Shift click. Only a Shift drag (Zoom Window) and the second click of a Shift+double-click
//! (Zoom Previous) feed the running command nothing.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2 as WVec2;
use cadcraft_engine::prompt::Input;
use cadcraft_ui_egui::control::{ControlRequest, Outcome, handle};
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use serde_json::{Value, json};

fn call(app: &mut CadApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _reply) = ControlRequest::new(method, params);
    match handle(app, ctx, &req) {
        Outcome::Done(v) => {
            assert_eq!(v["ok"], true, "{v}");
            v["result"].clone()
        }
        _ => panic!("unexpected screenshot"),
    }
}

fn frame(app: &mut CadApp, ctx: &egui::Context) {
    let mut raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() };
    app.raw_input_hook(ctx, &mut raw);
    app.before_input(ctx);
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
}

fn pump(app: &mut CadApp, ctx: &egui::Context) {
    for _ in 0..4 {
        frame(app, ctx);
    }
    assert!(app.synthetic.is_empty());
    assert!(app.canvas.rect.is_some());
}

/// One frame with an explicit event list and time, for a real press/move/release with modifiers.
fn step(app: &mut CadApp, ctx: &egui::Context, events: Vec<Event>, time: f64) {
    let mut raw =
        RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(time), events, ..Default::default() };
    app.raw_input_hook(ctx, &mut raw);
    app.before_input(ctx);
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
}

fn shift() -> Modifiers {
    Modifiers { shift: true, ..Default::default() }
}

fn new_app() -> (egui::Context, CadApp) {
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let mut app = CadApp::new(Session::new(), Services::default());
    for i in 0..4 {
        step(&mut app, &ctx, vec![], 0.05 * f64::from(i));
    }
    assert!(app.synthetic.is_empty());
    assert!(app.canvas.rect.is_some());
    (ctx, app)
}

/// A Shift+left press and release with no drag, through real egui events.
fn shift_click(app: &mut CadApp, ctx: &egui::Context, at: Pos2, t: f64) {
    let s = shift();
    step(
        app,
        ctx,
        vec![
            Event::ModifiersChanged(s),
            Event::PointerMoved(at),
            Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: s },
        ],
        t,
    );
    step(
        app,
        ctx,
        vec![Event::ModifiersChanged(s), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: s }],
        t + 0.05,
    );
    step(app, ctx, vec![Event::ModifiersChanged(Modifiers::NONE)], t + 0.1);
}

fn line_count(app: &CadApp) -> usize {
    app.session.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count()
}

/// The document's line endpoints (world coordinates).
fn doc_lines(app: &CadApp) -> Vec<(WVec2, WVec2)> {
    app.session
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some((WVec2::new(l.a.x, l.a.y), WVec2::new(l.b.x, l.b.y))),
            _ => None,
        })
        .collect()
}

#[test]
fn shift_click_places_the_first_point_in_line() {
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let mut app = CadApp::new(Session::new(), Services::default());
    pump(&mut app, &ctx);
    let center = app.canvas.rect.unwrap().center();

    call(&mut app, &ctx, "cmdline.input", json!({"text": "LINE"}));
    let started = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(started["running"], "line");

    call(&mut app, &ctx, "ui.click", json!({"x": center.x, "y": center.y, "shift": true}));
    pump(&mut app, &ctx);
    let after_shift = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(after_shift["running"], "line", "Shift+click must not cancel the running command");
    assert_ne!(after_shift["prompt"], started["prompt"], "Shift+click places LINE's first point, as a plain click on main");
    assert_eq!(line_count(&app), 0, "the line is drawn only once its second point is in");

    // LINE still takes the next plain click as its second point, and the line is drawn.
    let other = center + Vec2::new(80.0, 40.0);
    call(&mut app, &ctx, "ui.click", json!({"x": other.x, "y": other.y}));
    pump(&mut app, &ctx);
    assert_eq!(line_count(&app), 1, "the next plain click is LINE's second point");
}

/// On main, Shift held on LINE's second point with ORTHOMODE off turns ortho on for that point
/// (the Shift ortho override): the line is horizontal, not towards the pointer.
#[test]
fn shift_click_second_point_in_line_turns_ortho_on() {
    let (ctx, mut app) = new_app();
    call(&mut app, &ctx, "engine.execute", json!({"command": "view.set", "params": {"center": [5.0, 0.0], "height": 20.0}}));
    app.session.settings.osmode = 0;
    app.session.settings.snapmode = false;
    app.session.settings.orthomode = false;
    pump(&mut app, &ctx);
    call(&mut app, &ctx, "cmdline.input", json!({"text": "LINE"}));
    let started = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(started["running"], "line");
    let xf = app.canvas.xf.unwrap();
    let first = xf.to_screen(WVec2::new(0.0, 0.0));
    let second = xf.to_screen(WVec2::new(10.0, 3.0));

    call(&mut app, &ctx, "ui.click", json!({"x": first.x, "y": first.y}));
    pump(&mut app, &ctx);
    shift_click(&mut app, &ctx, second, 2.0);
    pump(&mut app, &ctx);

    let lines = doc_lines(&app);
    assert_eq!(lines.len(), 1, "the Shift+click placed LINE's second point");
    let (a, b) = lines[0];
    assert!(a.y.abs() < 1e-6 && b.y.abs() < 1e-6, "Shift turned ortho on at the second point: horizontal from (0, 0), got ({}, {})", b.x, b.y);
    assert!((b.x - 10.0).abs() < 1e-3, "ortho keeps the pointer's X: {}", b.x);
}

/// At MOVE's "Select objects" prompt, Shift+click runs in remove mode: an unselected line is not
/// added, and an already-selected line is removed without canceling MOVE or opening a window.
#[test]
fn shift_click_subtracts_a_line_at_move_select_objects() {
    let (ctx, mut app) = new_app();
    call(&mut app, &ctx, "engine.execute", json!({"command": "line", "params": {"points": [[20.0, 20.0], [60.0, 20.0]]}}));
    call(&mut app, &ctx, "engine.execute", json!({"command": "view.set", "params": {"center": [50.0, 50.0], "height": 100.0}}));
    app.session.settings.osmode = 0;
    app.session.settings.snapmode = false;
    app.session.settings.orthomode = false;
    pump(&mut app, &ctx);
    call(&mut app, &ctx, "cmdline.input", json!({"text": "MOVE"}));
    pump(&mut app, &ctx);
    let started = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(started["running"], "move");
    let line = app.session.doc().unwrap().model.last().unwrap().handle;
    let at = app.canvas.xf.unwrap().to_screen(WVec2::new(40.0, 20.0));

    shift_click(&mut app, &ctx, at, 2.0);
    pump(&mut app, &ctx);

    let after = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(after["running"], "move", "the Shift+click must not cancel MOVE");
    assert!(app.session.selection().is_empty(), "Shift+click at Select objects does not add an unselected line");
    assert!(app.session.pending_window.is_none(), "the Shift click opened no selection window");

    call(&mut app, &ctx, "ui.click", json!({"x": at.x, "y": at.y}));
    pump(&mut app, &ctx);
    assert_eq!(app.session.selection(), vec![line]);

    shift_click(&mut app, &ctx, at, 2.5);
    pump(&mut app, &ctx);

    let after = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(after["running"], "move", "the Shift+click must not cancel MOVE");
    assert!(app.session.selection().is_empty(), "Shift+click at Select objects removes an already-selected line");
    assert!(app.session.pending_window.is_none(), "the Shift click opened no selection window");
}

#[test]
fn shift_click_released_before_the_button_still_toggles_a_vertex() {
    let (ctx, mut app) = new_app();
    call(&mut app, &ctx, "engine.execute", json!({"command": "line", "params": {"points": [[20.0, 20.0], [60.0, 20.0]]}}));
    call(&mut app, &ctx, "engine.execute", json!({"command": "view.set", "params": {"center": [50.0, 50.0], "height": 100.0}}));
    app.session.settings.osmode = 0;
    app.session.settings.snapmode = false;
    app.session.settings.orthomode = false;
    let line = app.session.doc().unwrap().model.last().unwrap().handle;
    app.session.set_selection(vec![line]);
    app.session.start("vertexedit").unwrap();
    for i in 0..4 {
        step(&mut app, &ctx, vec![], 1.0 + 0.05 * f64::from(i));
    }
    let at = app.canvas.xf.unwrap().to_screen(WVec2::new(60.0, 20.0));
    let s = shift();
    step(
        &mut app,
        &ctx,
        vec![
            Event::ModifiersChanged(s),
            Event::PointerMoved(at),
            Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: s },
        ],
        2.0,
    );
    step(&mut app, &ctx, vec![Event::ModifiersChanged(Modifiers::NONE)], 2.05);
    step(&mut app, &ctx, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }], 2.1);

    let session = &mut app.session;
    session.input(Input::Enter).unwrap();
    session.input(Input::Point(WVec2::new(0.0, 0.0))).unwrap();
    session.input(Input::Point(WVec2::new(5.0, 0.0))).unwrap();
    let EntityKind::Line(edited) = &session.doc().unwrap().entity(line).unwrap().kind else { panic!("the line is still a line") };
    assert_eq!((edited.a.x, edited.b.x), (20.0, 65.0), "Shift held on the press still toggles the vertex when Shift is let go before the button");
}

#[test]
fn shift_click_toggles_a_vertex_in_vertexedit() {
    let (ctx, mut app) = new_app();
    call(&mut app, &ctx, "engine.execute", json!({"command": "line", "params": {"points": [[20.0, 20.0], [60.0, 20.0]]}}));
    call(&mut app, &ctx, "engine.execute", json!({"command": "view.set", "params": {"center": [50.0, 50.0], "height": 100.0}}));
    app.session.settings.osmode = 0;
    app.session.settings.snapmode = false;
    app.session.settings.orthomode = false;
    let line = app.session.doc().unwrap().model.last().unwrap().handle;
    app.session.set_selection(vec![line]);
    app.session.start("vertexedit").unwrap();
    for i in 0..4 {
        step(&mut app, &ctx, vec![], 1.0 + 0.05 * f64::from(i));
    }
    let at = app.canvas.xf.unwrap().to_screen(WVec2::new(60.0, 20.0));
    shift_click(&mut app, &ctx, at, 2.0);

    let session = &mut app.session;
    session.input(Input::Enter).unwrap();
    session.input(Input::Point(WVec2::new(0.0, 0.0))).unwrap();
    session.input(Input::Point(WVec2::new(5.0, 0.0))).unwrap();
    let EntityKind::Line(edited) = &session.doc().unwrap().entity(line).unwrap().kind else { panic!("the line is still a line") };
    assert_eq!((edited.a.x, edited.b.x), (20.0, 65.0), "Shift+click toggles the end vertex, which the displacement moves by 5");
}

/// Lines for TRIM/EXTEND: cutting edges at x=4 and x=10, target line 0..8 along y=0.
fn trim_lines(ctx: &egui::Context, app: &mut CadApp, command: &str) -> cadcraft_engine::doc::Handle {
    for pts in [[[4.0, -5.0], [4.0, 5.0]], [[10.0, -5.0], [10.0, 5.0]], [[0.0, 0.0], [8.0, 0.0]]] {
        call(app, ctx, "engine.execute", json!({"command": "line", "params": {"points": pts}}));
    }
    call(app, ctx, "engine.execute", json!({"command": "view.set", "params": {"center": [5.0, 0.0], "height": 20.0}}));
    app.session.settings.osmode = 0;
    app.session.settings.snapmode = false;
    app.session.settings.orthomode = false;
    let line = app.session.doc().unwrap().model.last().unwrap().handle;
    app.session.start(command).unwrap();
    for i in 0..4 {
        step(app, ctx, vec![], 1.0 + 0.05 * f64::from(i));
    }
    line
}

fn target_line(app: &CadApp, line: cadcraft_engine::doc::Handle) -> (f64, f64) {
    let EntityKind::Line(l) = &app.session.doc().unwrap().entity(line).unwrap().kind else { panic!("the target is still a line") };
    (l.a.x, l.b.x)
}

#[test]
fn trim_shift_click_extends_to_the_next_edge() {
    let (ctx, mut app) = new_app();
    let line = trim_lines(&ctx, &mut app, "trim");
    let at = app.canvas.xf.unwrap().to_screen(WVec2::new(6.0, 0.0));
    shift_click(&mut app, &ctx, at, 2.0);
    for i in 0..4 {
        step(&mut app, &ctx, vec![], 2.2 + 0.05 * f64::from(i));
    }
    assert_eq!(target_line(&app, line), (0.0, 10.0), "Shift+click in TRIM extends the line to the cutting edge at x=10");
}

#[test]
fn extend_shift_click_trims_to_the_previous_edge() {
    let (ctx, mut app) = new_app();
    let line = trim_lines(&ctx, &mut app, "extend");
    let at = app.canvas.xf.unwrap().to_screen(WVec2::new(6.0, 0.0));
    shift_click(&mut app, &ctx, at, 2.0);
    for i in 0..4 {
        step(&mut app, &ctx, vec![], 2.2 + 0.05 * f64::from(i));
    }
    assert_eq!(target_line(&app, line), (0.0, 4.0), "Shift+click in EXTEND trims the line back to the edge at x=4");
}
