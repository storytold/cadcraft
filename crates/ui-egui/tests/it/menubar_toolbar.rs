//! MENUBAR and TOOLBAR at the command line bring a hidden menu bar and tool bar back (#1341):
//! on Windows and Linux the in-window menu bar is the only menu, so with it hidden typing these
//! is the way back, as in AutoCAD.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services};
use serde_json::json;

fn app() -> CadApp {
    CadApp::new(Session::new(), Services::default())
}

#[test]
fn typed_menubar_shows_and_hides_the_menu_bar() {
    let mut app = app();
    app.ui.in_window_menu = false;
    app.cmdline("MENUBAR");
    assert_eq!(app.session.prompt_text(), "MENUBAR Enter new value for MENUBAR <0>:");
    app.cmdline("1");
    assert!(app.session.running.is_none());
    assert!(app.ui.in_window_menu);
    // 0 hides it again; anything else is refused and asked again.
    app.cmdline("MENUBAR");
    app.cmdline("2");
    assert!(app.session.running.is_some(), "still asking");
    app.cmdline("0");
    assert!(!app.ui.in_window_menu);
}

#[test]
fn typed_toolbar_shows_the_tool_bar_by_default() {
    let mut app = app();
    app.ui.show_toolbar = false;
    app.cmdline("TOOLBAR");
    assert_eq!(app.session.prompt_text(), "TOOLBAR Enter tool bar option or [Show/Hide] <Show>:");
    app.cmdline("");
    assert!(app.ui.show_toolbar);
    app.cmdline("TOOLBAR");
    app.cmdline("H");
    assert!(!app.ui.show_toolbar);
}

#[test]
fn the_json_forms_report_and_set_the_bars() {
    let mut app = app();
    app.ui.in_window_menu = true;
    app.ui.show_toolbar = false;
    app.cmdline("MENUBAR");
    app.cmdline("");
    assert_eq!(app.session.execute("menubar", &json!({})).unwrap(), json!({ "value": 1 }));
    assert_eq!(app.session.execute("toolbar", &json!({})).unwrap(), json!({ "show": false }));
    app.session.execute("toolbar", &json!({ "show": true })).unwrap();
    app.cmdline("MENUBAR");
    app.cmdline("");
    assert!(app.ui.show_toolbar && app.ui.in_window_menu);
    assert!(app.session.execute("menubar", &json!({ "value": 3 })).is_err());
}

/// MENUBAR changes only the menu bar: a tool bar change made before the request is applied
/// stays (a control-API `ui.set` can come between them).
#[test]
fn menubar_leaves_a_later_tool_bar_change() {
    let mut app = app();
    app.ui.in_window_menu = true;
    app.ui.show_toolbar = true;
    app.session.execute("menubar", &json!({ "value": 0 })).unwrap();
    app.ui.show_toolbar = false;
    app.cmdline("'REDRAW");
    assert!(!app.ui.in_window_menu, "MENUBAR applied");
    assert!(!app.ui.show_toolbar, "the tool bar keeps its later change");
}

/// A bar query through `CadApp::run` reports the bars as the interface shows them now, even when
/// a UI change came just before it with no frame drawn in between.
#[test]
fn a_bar_query_sees_a_ui_change_just_made() {
    let mut app = app();
    app.ui.show_toolbar = true;
    assert_eq!(app.run("toolbar", json!({})).unwrap(), json!({ "show": true }));
    app.ui.show_toolbar = false;
    assert_eq!(app.run("toolbar", json!({})).unwrap(), json!({ "show": false }));
    app.run("toolbar", json!({ "show": true })).unwrap();
    assert!(app.ui.show_toolbar, "the request is applied at once");
}

#[test]
fn menubar_started_from_the_ui_offers_the_bar_as_shown_now() {
    let mut app = app();
    app.ui.in_window_menu = true;
    app.cmdline("");
    app.ui.in_window_menu = false;
    app.start("menubar");
    let prompt = app.session.prompt_text();
    assert!(prompt.contains("<0>"), "{prompt}");
}

#[test]
fn enter_through_the_control_api_applies_the_bar_before_the_next_request() {
    let mut app = app();
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    app.ui.show_toolbar = false;
    app.start("toolbar");
    let (req, _pending) = cadcraft_ui_egui::control::ControlRequest::new("cmdline.key", serde_json::json!({ "key": "enter" }));
    cadcraft_ui_egui::control::handle(&mut app, &ctx, &req);
    assert!(app.session.running.is_none());
    assert!(app.ui.show_toolbar, "TOOLBAR's default Show is applied before the next request");
}

// ---- A hidden menu bar can be brought back from the window (#3836) ----

/// One UI frame of the app in a 1400×900 window with `events`.
fn frame(app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>) {
    let raw =
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    out.textures_delta.clear();
}

fn alt(down: bool) -> egui::Event {
    egui::Event::ModifiersChanged(if down { egui::Modifiers::ALT } else { egui::Modifiers::NONE })
}

/// An app with the host's menus in the window (Windows, Linux) and the menu bar hidden.
fn hidden_menu_app() -> (CadApp, egui::Context) {
    let mut app = app();
    app.set_native_menus(false);
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    app.run("ui.toggle.menubar", json!({ "on": false })).unwrap();
    frame(&mut app, &ctx, Vec::new());
    assert!(!app.ui.in_window_menu, "the test did not hide the menu bar");
    (app, ctx)
}

#[test]
fn alt_on_its_own_shows_a_hidden_menu_bar() {
    let (mut app, ctx) = hidden_menu_app();
    frame(&mut app, &ctx, vec![alt(true)]);
    assert!(!app.ui.in_window_menu, "pressing Alt is not enough: it may start a shortcut");
    frame(&mut app, &ctx, vec![alt(false)]);
    assert!(app.ui.in_window_menu, "releasing Alt alone did not bring the menu bar back");
}

#[test]
fn alt_with_something_else_leaves_the_menu_bar_hidden() {
    let key = |pressed| egui::Event::Key { key: egui::Key::L, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::ALT };
    let click = |pressed| egui::Event::PointerButton {
        pos: egui::pos2(700.0, 400.0),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::ALT,
    };
    let cases: Vec<(&str, Vec<Vec<egui::Event>>)> = vec![
        ("Alt+key in a later frame", vec![vec![alt(true)], vec![key(true)], vec![key(false)], vec![alt(false)]]),
        ("Alt+key in the frame Alt went down", vec![vec![alt(true), key(true)], vec![key(false)], vec![alt(false)]]),
        ("Alt+click", vec![vec![alt(true)], vec![click(true)], vec![click(false)], vec![alt(false)]]),
        (
            "Alt+wheel",
            vec![
                vec![alt(true)],
                vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, 1.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: egui::Modifiers::ALT,
                }],
                vec![alt(false)],
            ],
        ),
        (
            "Shift then Alt (a keyboard-layout switch)",
            vec![
                vec![egui::Event::ModifiersChanged(egui::Modifiers::SHIFT)],
                vec![egui::Event::ModifiersChanged(egui::Modifiers::SHIFT | egui::Modifiers::ALT)],
                vec![egui::Event::ModifiersChanged(egui::Modifiers::SHIFT)],
                vec![alt(false)],
            ],
        ),
        (
            "Alt then Shift",
            vec![
                vec![alt(true)],
                vec![egui::Event::ModifiersChanged(egui::Modifiers::SHIFT | egui::Modifiers::ALT)],
                vec![egui::Event::ModifiersChanged(egui::Modifiers::ALT)],
                vec![alt(false)],
            ],
        ),
        (
            "Alt+key typed in a floating panel (press and release apart)",
            vec![vec![alt(true), key(true)], vec![alt(false)], vec![alt(true), key(false)], vec![alt(false)]],
        ),
        ("Alt-Tab (the window loses focus)", vec![vec![alt(true)], vec![egui::Event::WindowFocused(false)], vec![alt(false)]]),
    ];
    for (what, frames) in cases {
        let (mut app, ctx) = hidden_menu_app();
        for events in frames {
            frame(&mut app, &ctx, events);
        }
        assert!(!app.ui.in_window_menu, "{what} showed the menu bar");
    }
}

#[test]
fn alt_does_nothing_where_the_menu_is_native() {
    let mut app = app();
    app.set_native_menus(true);
    app.ui.in_window_menu = false;
    let ctx = egui::Context::default();
    cadcraft_ui_egui::framework::install_headless(&ctx);
    frame(&mut app, &ctx, vec![alt(true)]);
    frame(&mut app, &ctx, vec![alt(false)]);
    assert!(!app.ui.in_window_menu, "Option on its own must not add a second menu bar on macOS");
}

#[test]
fn right_clicking_the_tool_bar_strip_offers_the_menu_bar() {
    use egui_kittest::kittest::Queryable;
    let mut app = app();
    app.set_native_menus(false);
    app.run("ui.toggle.menubar", json!({ "on": false })).unwrap();
    let mut h = egui_kittest::Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(2);
    // The right end of the strip holds no button.
    let at = egui::pos2(1350.0, 17.0);
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(2);
    }
    h.get_by_label("Show Menu Bar").click();
    h.run_steps(3);
    assert!(h.state().ui.in_window_menu, "the Show Menu Bar item did not bring the menu bar back");
}
