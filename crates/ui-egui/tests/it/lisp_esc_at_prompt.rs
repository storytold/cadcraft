//! Esc in the window stops an AutoLISP expression typed at a command's prompt (#3666): the
//! expression runs a slice per frame, so the key is read while it runs.

use cadcraft_engine::Session;
use cadcraft_ui_egui::control::{ControlRequest, Outcome, handle};
use cadcraft_ui_egui::{CadApp, Services};
use serde_json::{Value, json};

/// Send one control request and return its result.
fn call(app: &mut CadApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _reply) = ControlRequest::new(method, params);
    match handle(app, ctx, &req) {
        Outcome::Done(v) => {
            assert_eq!(v["ok"], true, "{v}");
            v["result"].clone()
        }
        Outcome::Screenshot { .. } => Value::Null,
    }
}

/// Draw one frame of the window, with the keys queued for it.
fn frame(app: &mut CadApp, ctx: &egui::Context) {
    let mut raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), ..Default::default() };
    app.raw_input_hook(ctx, &mut raw);
    app.before_input(ctx);
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    // No renderer here: drop the texture updates deliberately.
    out.textures_delta.clear();
}

/// The Esc key, pressed while the expression runs, ends it and its command within a few frames and
/// long before its step allowance would; the command line then takes the next command.
#[test]
fn esc_stops_an_expression_typed_at_a_prompt() {
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let mut app = CadApp::new(Session::new(), Services::default());
    for _ in 0..3 {
        frame(&mut app, &ctx);
    }
    call(&mut app, &ctx, "cmdline.input", json!({"text": "circle 0,0"}));
    call(&mut app, &ctx, "cmdline.input", json!({"text": "(progn (setq i 0) (while (< i 2000000000) (setq i (1+ i))) 5)"}));
    frame(&mut app, &ctx);
    assert!(app.session.lisp_running(), "the expression runs across frames: {:?}", app.session.log);
    assert_eq!(call(&mut app, &ctx, "cmdline.state", json!({}))["running"], "circle");
    call(&mut app, &ctx, "ui.key", json!({"key": "escape"}));
    let mut frames = 0;
    while app.session.lisp_running() && frames < 5 {
        frame(&mut app, &ctx);
        frames += 1;
    }
    assert!(!app.session.lisp_running(), "Esc stopped the expression");
    assert!(app.session.running.is_none(), "and the command it was typed in");
    assert!(!app.session.log.iter().any(|l| l.contains("steps")), "Esc stopped it, not its allowance: {:?}", app.session.log);
    call(&mut app, &ctx, "cmdline.input", json!({"text": "circle 0,0 2"}));
    assert_eq!(app.session.doc().unwrap().model.len(), 1, "the next command runs");
}

/// What is selected after CIRCLE got its radius from an expression typed at its prompt and the
/// drawing was then clicked on the new circle: through the window's own click (`control` false)
/// or the control channel's pointer call. With `wait` the frames finish the expression before the
/// click; without it the click comes while the value is still being worked out.
fn selected_by_a_click_after_the_radius(wait: bool, control: bool) -> Vec<cadcraft_doc::Handle> {
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    let mut app = CadApp::new(Session::new(), Services::default());
    for _ in 0..3 {
        frame(&mut app, &ctx);
    }
    let xf = app.canvas.xf.unwrap();
    let radius = f64::from(xf.rect.height()) / xf.scale / 8.0;
    let on_circle = cadcraft_geom::Vec2::new(xf.center.x + radius, xf.center.y);
    call(&mut app, &ctx, "cmdline.input", json!({"text": format!("circle {},{}", xf.center.x, xf.center.y)}));
    call(&mut app, &ctx, "cmdline.input", json!({"text": format!("(progn (setq i 0) (while (< i 400000) (setq i (1+ i))) {radius})")}));
    frame(&mut app, &ctx);
    assert!(app.session.lisp_running(), "the expression runs across frames: {:?}", app.session.log);
    let mut frames = 0;
    while wait && app.session.lisp_running() && frames < 500 {
        frame(&mut app, &ctx);
        frames += 1;
    }
    assert_eq!(app.session.lisp_running(), !wait, "wait {wait}: the value is in only where the frames were waited for");
    if control {
        call(&mut app, &ctx, "ui.pointer", json!({"x": on_circle.x, "y": on_circle.y}));
    } else {
        let at = xf.to_screen(on_circle);
        call(&mut app, &ctx, "ui.click", json!({"x": at.x, "y": at.y}));
    }
    for _ in 0..3 {
        frame(&mut app, &ctx);
    }
    assert!(app.session.running.is_none(), "wait {wait}, control {control}: the radius ended CIRCLE: {:?}", app.session.log);
    assert_eq!(app.session.doc().unwrap().model.len(), 1, "wait {wait}, control {control}: one circle");
    app.session.selection()
}

/// A click on the drawing while an expression typed at a prompt is still being worked out comes
/// after its value: where the value ends the command, the click picks the object under it, as it
/// does when the value was already in. The window's click and the control channel's agree.
#[test]
fn a_click_comes_after_a_pending_expressions_value() {
    for control in [false, true] {
        let waited = selected_by_a_click_after_the_radius(true, control);
        assert_eq!(waited.len(), 1, "control {control}: the click picks the new circle");
        assert_eq!(selected_by_a_click_after_the_radius(false, control), waited, "control {control}: the same click while the value is pending");
    }
}
