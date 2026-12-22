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

/// What a real window sends for Alt going down or up: the change of the modifiers and a key event
/// of Alt's own (egui-winit emits both; which comes first depends on the platform, so both orders run).
fn alt_key(key: egui::Key, pressed: bool) -> egui::Event {
    let modifiers = if pressed { egui::Modifiers::ALT } else { egui::Modifiers::NONE };
    egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers }
}

fn native_alt(down: bool, modifiers_first: bool) -> Vec<egui::Event> {
    let m = if down { egui::Modifiers::ALT } else { egui::Modifiers::NONE };
    let key = egui::Event::Key { key: egui::Key::AltLeft, physical_key: Some(egui::Key::AltLeft), pressed: down, repeat: false, modifiers: m };
    let mods = egui::Event::ModifiersChanged(m);
    if modifiers_first { vec![mods, key] } else { vec![key, mods] }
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
fn alt_as_a_real_window_reports_it_shows_a_hidden_menu_bar() {
    for modifiers_first in [true, false] {
        // Down and up in separate frames, and both within one frame.
        let (mut app, ctx) = hidden_menu_app();
        frame(&mut app, &ctx, native_alt(true, modifiers_first));
        assert!(!app.ui.in_window_menu, "pressing Alt is not enough (modifiers_first={modifiers_first})");
        frame(&mut app, &ctx, native_alt(false, modifiers_first));
        assert!(app.ui.in_window_menu, "Alt as a window reports it did not show the bar (modifiers_first={modifiers_first})");

        let (mut app, ctx) = hidden_menu_app();
        let both = [native_alt(true, modifiers_first), native_alt(false, modifiers_first)].concat();
        frame(&mut app, &ctx, both);
        assert!(app.ui.in_window_menu, "Alt down and up in one frame did not show the bar (modifiers_first={modifiers_first})");
    }
}

#[test]
fn a_tap_with_both_alt_keys_shows_a_hidden_menu_bar() {
    let (mut app, ctx) = hidden_menu_app();
    frame(&mut app, &ctx, native_alt(true, true));
    frame(&mut app, &ctx, vec![alt_key(egui::Key::AltRight, true)]);
    frame(&mut app, &ctx, vec![alt_key(egui::Key::AltLeft, false)]);
    assert!(!app.ui.in_window_menu, "one Alt key let go while the other is down is not a tap");
    frame(&mut app, &ctx, vec![alt_key(egui::Key::AltRight, false), alt(false)]);
    assert!(app.ui.in_window_menu, "both Alt keys pressed and released alone did not show the bar");
}

#[test]
fn alt_down_and_up_in_one_frame_shows_a_hidden_menu_bar() {
    let (mut app, ctx) = hidden_menu_app();
    frame(&mut app, &ctx, vec![alt(true), alt(false)]);
    assert!(app.ui.in_window_menu, "a tap that starts and ends within one frame was missed");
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
    let key_alone = |pressed| egui::Event::Key { key: egui::Key::L, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let cases: Vec<(&str, Vec<Vec<egui::Event>>)> = vec![
        (
            "Alt tapped while a mouse button is held (a drag in progress)",
            vec![vec![click(true)], vec![alt(true)], vec![alt(false)], vec![click(false)]],
        ),
        (
            "Alt tapped while a mouse button is held, released in between",
            vec![vec![click(true)], vec![alt(true)], vec![click(false)], vec![alt(false)]],
        ),
        (
            "Alt tapped in one frame while a key is held, the key let go after it in that frame",
            vec![vec![key_alone(true)], vec![alt(true), alt(false), key_alone(false)]],
        ),
        (
            "Alt tapped in one frame while a button is held, the button let go after it in that frame",
            vec![vec![click(true)], vec![alt(true), alt(false), click(false)]],
        ),
        (
            "Both Alt keys: the other goes down and the first up, a key comes and goes, then the second goes up (one frame)",
            vec![
                native_alt(true, true),
                vec![
                    alt_key(egui::Key::AltRight, true),
                    alt_key(egui::Key::AltLeft, false),
                    key_alone(true),
                    key_alone(false),
                    alt_key(egui::Key::AltRight, false),
                    alt(false),
                ],
            ],
        ),
        ("Alt tapped while another key is held", vec![vec![key_alone(true)], vec![alt(true)], vec![alt(false)], vec![key_alone(false)]]),
        (
            "Alt as a window reports it, with a key in between",
            vec![native_alt(true, true), vec![key(true)], vec![key(false)], native_alt(false, true)],
        ),
        (
            "Alt as a window reports it, while a key is held",
            vec![vec![key_alone(true)], native_alt(true, false), native_alt(false, false), vec![key_alone(false)]],
        ),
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
        (
            // winit reports Alt as released before the focus change, in the same frame.
            "Alt-Tab as a window reports it (Alt released, then the focus change)",
            vec![native_alt(true, true), [native_alt(false, true), vec![egui::Event::WindowFocused(false)]].concat()],
        ),
        (
            "Both Alt keys down, one let go, then a key with the other",
            vec![
                native_alt(true, true),
                vec![alt_key(egui::Key::AltRight, true)],
                vec![alt_key(egui::Key::AltLeft, false)],
                vec![key(true)],
                vec![key(false)],
                native_alt(false, true),
            ],
        ),
    ];
    let mut showed = Vec::new();
    for (what, frames) in cases {
        let (mut app, ctx) = hidden_menu_app();
        for events in frames {
            frame(&mut app, &ctx, events);
        }
        if app.ui.in_window_menu {
            showed.push(what);
        }
    }
    assert!(showed.is_empty(), "these showed the menu bar: {showed:#?}");
}

/// A key or button whose release never arrived must not stop Alt from showing the bar for good:
/// what is down is taken from egui's own state each frame, which here forgets it.
#[test]
fn a_lost_release_does_not_block_a_later_alt_tap() {
    let l = |pressed| egui::Event::Key { key: egui::Key::L, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let click = egui::Event::PointerButton {
        pos: egui::pos2(700.0, 400.0),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    };
    for (what, down) in [("key", l(true)), ("button", click)] {
        let (mut app, ctx) = hidden_menu_app();
        frame(&mut app, &ctx, vec![down]);
        // Alt tapped while it is still down: not a tap.
        frame(&mut app, &ctx, native_alt(true, true));
        frame(&mut app, &ctx, native_alt(false, true));
        assert!(!app.ui.in_window_menu, "Alt with a {what} held showed the bar");
        // egui no longer has it down, and no release event ever came.
        ctx.input_mut(|i| {
            i.keys_down.clear();
            i.pointer = Default::default();
        });
        frame(&mut app, &ctx, native_alt(true, true));
        frame(&mut app, &ctx, native_alt(false, true));
        assert!(app.ui.in_window_menu, "a {what} release that never came blocked Alt for good");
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
