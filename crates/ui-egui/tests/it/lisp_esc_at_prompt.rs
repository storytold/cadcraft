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
