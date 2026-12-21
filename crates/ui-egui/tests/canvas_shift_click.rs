//! Shift+left over the drawing area: a click (press and release without a Shift+drag Zoom
//! Window) still reaches a running command that uses Shift+click (TRIM/EXTEND, VERTEXEDIT's
//! Toggle) as a Shift click at the press point, while a Shift drag is the zoom gesture and feeds
//! the command nothing. A plain point command such as LINE gets nothing from Shift.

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

#[test]
fn shift_click_places_no_point_in_line() {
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
    assert_eq!(after_shift["prompt"], started["prompt"], "Shift+click is the zoom gesture, not a point for LINE");
    assert_eq!(line_count(&app), 0, "no line was drawn from the Shift click");

    // LINE is still waiting for its first point: a plain click gives it one.
    call(&mut app, &ctx, "ui.click", json!({"x": center.x, "y": center.y}));
    pump(&mut app, &ctx);
    let after_click = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_ne!(after_click["prompt"], started["prompt"], "LINE still takes the next plain click");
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
