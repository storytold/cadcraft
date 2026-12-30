//! Shift+left over the drawing area is a zoom modifier: a press-and-drag sets a region and runs
//! the transparent `zoom.window` command, and a double-click runs `zoom.previous`. These fire
//! whenever Shift is held in the drawing area, with or without a command running.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_engine::geom::Vec2 as WVec2;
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

/// One frame with an explicit event list. `time` advances so double-clicks are seen as such.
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

fn view_height(app: &CadApp) -> f64 {
    app.session.state().map(|s| s.view().height).unwrap_or(f64::NAN)
}

fn new_app() -> (egui::Context, CadApp) {
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let mut app = CadApp::new(Session::new(), Services::default());
    for i in 0..4 {
        step(&mut app, &ctx, vec![], f64::from(i) * 0.05);
    }
    assert!(app.synthetic.is_empty());
    assert!(app.canvas.rect.is_some());
    (ctx, app)
}

fn shift() -> Modifiers {
    Modifiers { shift: true, ..Default::default() }
}

/// A real Shift+left press, move and release through egui (the control channel's `ui.drag` cannot
/// carry a modifier).
fn shift_drag(app: &mut CadApp, ctx: &egui::Context, from: Pos2, to: Pos2, mut t: f64) {
    let s = shift();
    step(
        app,
        ctx,
        vec![
            Event::ModifiersChanged(s),
            Event::PointerMoved(from),
            Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: s },
        ],
        t,
    );
    for i in 1..=8 {
        t += 0.02;
        let p = from + (to - from) * (i as f32 / 8.0);
        step(app, ctx, vec![Event::ModifiersChanged(s), Event::PointerMoved(p)], t);
    }
    t += 0.02;
    step(
        app,
        ctx,
        vec![Event::ModifiersChanged(s), Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: s }],
        t,
    );
}

#[test]
fn shift_drag_when_idle_applies_zoom_window() {
    let (ctx, mut app) = new_app();
    let r = app.canvas.rect.unwrap();
    let h0 = view_height(&app);
    let from = r.center() + Vec2::new(-r.width() * 0.15, -r.height() * 0.15);
    let to = r.center() + Vec2::new(r.width() * 0.15, r.height() * 0.15);
    shift_drag(&mut app, &ctx, from, to, 0.2);
    let h1 = view_height(&app);
    assert!(h1 < h0 * 0.5, "a Shift+drag region must zoom the view in (h0={h0}, h1={h1})");
}

#[test]
fn shift_drag_while_command_runs_applies_zoom_window() {
    let (ctx, mut app) = new_app();
    call(&mut app, &ctx, "cmdline.input", json!({"text": "LINE"}));
    for i in 0..4 {
        step(&mut app, &ctx, vec![], 1.0 + f64::from(i) * 0.05);
    }
    let started = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(started["running"], "line");
    let r = app.canvas.rect.unwrap();
    let h0 = view_height(&app);
    let from = r.center() + Vec2::new(-r.width() * 0.15, -r.height() * 0.15);
    let to = r.center() + Vec2::new(r.width() * 0.15, r.height() * 0.15);
    shift_drag(&mut app, &ctx, from, to, 2.0);
    let h1 = view_height(&app);
    assert!(h1 < h0 * 0.5, "a Shift+drag region must zoom the view in while a command runs (h0={h0}, h1={h1})");
    let after = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(after["running"], "line", "the zoom gesture must not cancel the running command");
}

#[test]
fn shift_double_click_returns_to_the_previous_view() {
    let (ctx, mut app) = new_app();
    let center = app.canvas.rect.unwrap().center();
    let start = view_height(&app);
    call(&mut app, &ctx, "engine.execute", json!({"command": "zoom", "params": {"mode": "in"}}));
    let zoomed_in = view_height(&app);
    assert!(zoomed_in < start, "zoom in must shrink the view height (start={start}, in={zoomed_in})");

    let s = shift();
    let mut t = 2.0;
    for _ in 0..2 {
        t += 0.05;
        step(
            &mut app,
            &ctx,
            vec![
                Event::ModifiersChanged(s),
                Event::PointerMoved(center),
                Event::PointerButton { pos: center, button: PointerButton::Primary, pressed: true, modifiers: s },
            ],
            t,
        );
        t += 0.05;
        step(
            &mut app,
            &ctx,
            vec![Event::ModifiersChanged(s), Event::PointerButton { pos: center, button: PointerButton::Primary, pressed: false, modifiers: s }],
            t,
        );
    }
    let back = view_height(&app);
    assert!((back - start).abs() < 1e-6, "a Shift+double-click must restore the previous view (start={start}, back={back})");
}

/// A Shift+double-click Zoom Previous while LINE runs: the first click places LINE's first point
/// (as a plain click on main), the second click (Zoom Previous) places none, and the view goes
/// back to where it was.
#[test]
fn shift_double_click_while_line_runs_zooms_previous_and_places_no_point() {
    let (ctx, mut app) = new_app();
    let start = view_height(&app);
    call(&mut app, &ctx, "engine.execute", json!({"command": "zoom", "params": {"mode": "in"}}));
    let zoomed_in = view_height(&app);
    assert!(zoomed_in < start, "zoom in must shrink the view height (start={start}, in={zoomed_in})");

    call(&mut app, &ctx, "cmdline.input", json!({"text": "LINE"}));
    for i in 0..4 {
        step(&mut app, &ctx, vec![], 1.0 + f64::from(i) * 0.05);
    }
    let started = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(started["running"], "line");
    let center = app.canvas.rect.unwrap().center();

    let s = shift();
    let mut t = 2.0;
    for click in 0..2 {
        t += 0.05;
        step(
            &mut app,
            &ctx,
            vec![
                Event::ModifiersChanged(s),
                Event::PointerMoved(center),
                Event::PointerButton { pos: center, button: PointerButton::Primary, pressed: true, modifiers: s },
            ],
            t,
        );
        t += 0.05;
        step(
            &mut app,
            &ctx,
            vec![Event::ModifiersChanged(s), Event::PointerButton { pos: center, button: PointerButton::Primary, pressed: false, modifiers: s }],
            t,
        );
        if click == 0 {
            let after_first = call(&mut app, &ctx, "cmdline.state", json!({}));
            assert_eq!(after_first["running"], "line");
            assert_ne!(after_first["prompt"], started["prompt"], "the first Shift click places LINE's first point, as on main");
            assert!(!app.session.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_))), "the line waits for its second point");
        }
    }
    step(&mut app, &ctx, vec![Event::ModifiersChanged(Modifiers::NONE)], t + 0.05);

    let back = view_height(&app);
    assert!((back - start).abs() < 1e-6, "a Shift+double-click must restore the previous view (start={start}, back={back})");
    let after = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(after["running"], "line", "the zoom gesture must not cancel the running LINE");
    assert_ne!(after["prompt"], started["prompt"], "the first click of the Shift+double-click placed LINE's first point");
    assert!(
        !app.session.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_))),
        "the second click placed no point: no line was drawn"
    );
}

/// Shift can be let go before the button: the release still belongs to the zoom drag and must not
/// reach the running command as a point.
#[test]
fn shift_drag_released_after_shift_places_no_point() {
    let (ctx, mut app) = new_app();
    call(&mut app, &ctx, "cmdline.input", json!({"text": "LINE"}));
    for i in 0..4 {
        step(&mut app, &ctx, vec![], 1.0 + f64::from(i) * 0.05);
    }
    let started = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(started["running"], "line");
    let r = app.canvas.rect.unwrap();
    let from = r.center() + Vec2::new(-r.width() * 0.15, -r.height() * 0.15);
    let to = r.center() + Vec2::new(r.width() * 0.15, r.height() * 0.15);

    let s = shift();
    let none = Modifiers::default();
    let mut t = 2.0;
    step(
        &mut app,
        &ctx,
        vec![
            Event::ModifiersChanged(s),
            Event::PointerMoved(from),
            Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: s },
        ],
        t,
    );
    for i in 1..=8 {
        t += 0.02;
        let p = from + (to - from) * (i as f32 / 8.0);
        step(&mut app, &ctx, vec![Event::ModifiersChanged(s), Event::PointerMoved(p)], t);
    }
    t += 0.02;
    step(&mut app, &ctx, vec![Event::ModifiersChanged(none)], t);
    t += 0.02;
    step(&mut app, &ctx, vec![Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: none }], t);

    let after = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(after["running"], "line");
    assert_eq!(after["prompt"], started["prompt"], "the release that ends a Shift zoom drag must not place a point");
}

/// A Shift+left press where Shift is let go before the button comes up.
fn shift_press_released_after_shift(app: &mut CadApp, ctx: &egui::Context, at: Pos2, t: f64) {
    let s = shift();
    let none = Modifiers::default();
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
    step(app, ctx, vec![Event::ModifiersChanged(none)], t + 0.05);
    step(app, ctx, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: none }], t + 0.10);
}

/// Shift held on the press is the Shift of that click: even if Shift is let go before the button,
/// the release places LINE's point with the press-time Shift. The first Shift+click gives LINE its
/// first point (as on main), and the next gives the second with ortho turned on while ORTHOMODE is
/// off, so the line comes out horizontal.
#[test]
fn shift_click_released_before_the_button_places_a_point_in_line() {
    let (ctx, mut app) = new_app();
    call(&mut app, &ctx, "engine.execute", json!({"command": "view.set", "params": {"center": [5.0, 0.0], "height": 20.0}}));
    app.session.settings.osmode = 0;
    app.session.settings.snapmode = false;
    app.session.settings.orthomode = false;
    call(&mut app, &ctx, "cmdline.input", json!({"text": "LINE"}));
    for i in 0..4 {
        step(&mut app, &ctx, vec![], 1.0 + f64::from(i) * 0.05);
    }
    let started = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(started["running"], "line");
    let xf = app.canvas.xf.unwrap();
    let first = xf.to_screen(WVec2::new(0.0, 0.0));
    let second = xf.to_screen(WVec2::new(10.0, 3.0));

    shift_press_released_after_shift(&mut app, &ctx, first, 2.0);
    let after_first = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(after_first["running"], "line", "the Shift click must not cancel LINE");
    assert_ne!(after_first["prompt"], started["prompt"], "Shift+click released before the button places LINE's first point, as on main");
    assert!(!app.session.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_))), "the line waits for its second point");

    shift_press_released_after_shift(&mut app, &ctx, second, 3.0);

    let lines: Vec<_> = app
        .session
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some((WVec2::new(l.a.x, l.a.y), WVec2::new(l.b.x, l.b.y))),
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 1, "the second Shift+click placed LINE's second point");
    let (a, b) = lines[0];
    assert!(
        a.y.abs() < 1e-6 && b.y.abs() < 1e-6,
        "the press-time Shift turned ortho on at the second point: horizontal from (0, 0), got ({}, {})",
        b.x,
        b.y
    );
    assert!((b.x - 10.0).abs() < 1e-3, "ortho keeps the pointer's X: {}", b.x);
}

/// Both clicks of a Shift+double-click fed in one frame: the first click places LINE's first
/// point (as on main), the second places none, and Zoom Previous runs. (The framework's input hook
/// keeps one pointer press per pass, so the second click is delivered over the following frames,
/// with Shift still held.)
#[test]
fn shift_double_click_in_one_frame_places_the_first_point_and_zooms_previous() {
    let (ctx, mut app) = new_app();
    let start = view_height(&app);
    call(&mut app, &ctx, "engine.execute", json!({"command": "zoom", "params": {"mode": "in"}}));
    let zoomed_in = view_height(&app);
    assert!(zoomed_in < start, "zoom in must shrink the view height (start={start}, in={zoomed_in})");

    call(&mut app, &ctx, "cmdline.input", json!({"text": "LINE"}));
    for i in 0..4 {
        step(&mut app, &ctx, vec![], 1.0 + f64::from(i) * 0.05);
    }
    let started = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(started["running"], "line");
    let center = app.canvas.rect.unwrap().center();
    let next = center + Vec2::new(3.0, 0.0);

    // Both clicks in one frame: 3 points apart (inside egui's double-click distance) and at the
    // same time (inside its double-click delay).
    let s = shift();
    step(
        &mut app,
        &ctx,
        vec![
            Event::ModifiersChanged(s),
            Event::PointerMoved(center),
            Event::PointerButton { pos: center, button: PointerButton::Primary, pressed: true, modifiers: s },
            Event::PointerButton { pos: center, button: PointerButton::Primary, pressed: false, modifiers: s },
            Event::PointerButton { pos: next, button: PointerButton::Primary, pressed: true, modifiers: s },
            Event::PointerButton { pos: next, button: PointerButton::Primary, pressed: false, modifiers: s },
        ],
        2.0,
    );
    step(&mut app, &ctx, vec![], 2.02);
    step(&mut app, &ctx, vec![], 2.04);
    step(&mut app, &ctx, vec![Event::ModifiersChanged(Modifiers::NONE)], 2.06);

    let back = view_height(&app);
    assert!((back - start).abs() < 1e-6, "a Shift+double-click must restore the previous view (start={start}, back={back})");
    let after = call(&mut app, &ctx, "cmdline.state", json!({}));
    assert_eq!(after["running"], "line", "the zoom gesture must not cancel the running LINE");
    assert_ne!(after["prompt"], started["prompt"], "the first click placed LINE's first point");
    assert!(
        !app.session.doc().unwrap().model.iter().any(|e| matches!(e.kind, EntityKind::Line(_))),
        "the second click placed no point: no line was drawn"
    );
}
