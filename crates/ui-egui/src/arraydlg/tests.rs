use cadcraft_doc::{ArrayKind, Space};
use cadcraft_engine::doc::Handle;
use cadcraft_engine::{ArrayLiveKind, Session};
use cadcraft_geom::Vec2;
use serde_json::json;

use super::*;
use crate::{CadApp, Services};

fn session_with_rect() -> (Session, Handle) {
    let mut s = Session::new();
    let r = s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
    (s, Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap())
}

fn app_with_rect() -> (CadApp, Handle) {
    let (s, r) = session_with_rect();
    (CadApp::new(s, Services::default()), r)
}

/// A selected rectangle: the array commands go straight to their option loop.
fn ready(kind: ArrayLiveKind) -> (CadApp, Handle) {
    let (mut app, r) = app_with_rect();
    app.session.set_selection(vec![r]);
    open(&mut app, kind);
    (app, r)
}

fn frames(app: &mut CadApp) -> egui::Context {
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    app.logic(&ctx);
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), ..Default::default() };
    for _ in 0..10 {
        let mut output = ctx.run_ui(input.clone(), |ui| app.ui(ui));
        output.textures_delta.clear();
    }
    ctx
}

#[test]
fn open_starts_the_command_and_opens_the_window() {
    let (mut app, r) = app_with_rect();
    app.session.set_selection(vec![r]);
    open(&mut app, ArrayLiveKind::Rectangular);
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
    let st = app.array_dlg.clone().unwrap();
    assert_eq!(st.space, Space::Model);
    assert_eq!(st.error, None);
    // The real command runs: the command line keeps its prompts and the canvas its preview.
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("arrayrect"));
    let live = app.session.array_live().unwrap();
    assert_eq!(live.kind, ArrayLiveKind::Rectangular);
    assert_eq!((live.cols, live.rows, live.levels), (4, 3, 1));
    assert_eq!(live.center, None);
}

#[test]
fn open_polar_centres_on_the_selection() {
    let (app, _) = ready(ArrayLiveKind::Polar);
    assert_eq!(app.session.array_live().unwrap().center, Some(Vec2::new(5.0, 5.0)));
    // An empty selection leaves the command's own centre.
    let (mut app, _) = app_with_rect();
    open(&mut app, ArrayLiveKind::Polar);
    assert_eq!(app.session.array_live().unwrap().center, Some(Vec2::ZERO));
}

#[test]
fn open_without_a_drawing_changes_nothing() {
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.ui.dialog = Some("layers".into());
    open(&mut app, ArrayLiveKind::Rectangular);
    assert_eq!(app.ui.dialog.as_deref(), Some("layers"));
    assert!(app.array_dlg.is_none());
}

#[test]
fn ok_with_no_live_array_returns_true() {
    let mut app = CadApp::new(Session::new(), Services::default());
    assert!(ok(&mut app));
}

#[test]
fn ok_commits_the_running_array() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    assert!(ok(&mut app));
    assert!(app.array_dlg.is_none());
    assert!(app.session.running.is_none());
    assert!(app.session.array_live().is_none());
    let n = app.session.doc().unwrap().model.iter().filter(|e| matches!(&e.kind, cadcraft_doc::EntityKind::Insert(_))).count();
    assert_eq!(n, 1, "the array was not created");
}

#[test]
fn ok_while_selecting_keeps_the_window() {
    let (mut app, _) = app_with_rect();
    open(&mut app, ArrayLiveKind::Rectangular);
    assert!(app.session.current_prompt().is_some_and(|p| p.accept.select));
    assert!(!ok(&mut app));
    assert!(app.array_dlg.is_some());
    assert!(app.session.running.is_some());
}

#[test]
fn ok_reports_a_refused_commit_and_stays_open() {
    let (mut app, r) = app_with_rect();
    app.session.set_selection(vec![r]);
    open(&mut app, ArrayLiveKind::Rectangular);
    // A value the engine refuses: the fill angle of a polar array.
    app.session.cancel();
    open(&mut app, ArrayLiveKind::Polar);
    let mut live = app.session.array_live().unwrap();
    live.fill = 0.0;
    assert!(app.session.set_array_live(&live).is_err(), "the engine must refuse it");
    // The window is still bound to the command; committing at the untouched centre is refused.
    assert!(!ok(&mut app));
    assert!(app.array_dlg.is_some());
}

#[test]
fn ok_at_the_polar_centre_stage_keeps_the_window_and_the_prompt() {
    let (mut app, _) = ready(ArrayLiveKind::Polar);
    let message = |app: &CadApp| app.session.current_prompt().map(|p| p.message.clone());
    assert_eq!(message(&app).as_deref(), Some("Specify center point of array"));
    assert!(!ok(&mut app), "the polar centre is not specified yet");
    assert!(app.array_dlg.is_some());
    assert!(app.session.running.is_some());
    assert_eq!(message(&app).as_deref(), Some("Specify center point of array"));
}

#[test]
fn apply_live_without_a_change_leaves_the_live_array() {
    let (mut app, _) = ready(ArrayLiveKind::Polar);
    let before = app.session.array_live().unwrap();
    let mut edited = before.clone();
    edited.items += 1;
    apply_live(&mut app, &edited, false);
    assert_eq!(app.session.array_live().unwrap(), before);
}

#[test]
fn apply_live_applies_a_changed_value() {
    let (mut app, _) = ready(ArrayLiveKind::Polar);
    let mut edited = app.session.array_live().unwrap();
    edited.items = 7;
    apply_live(&mut app, &edited, true);
    assert_eq!(app.session.array_live().unwrap().items, 7);
    assert_eq!(app.array_dlg.as_ref().unwrap().error, None);
}

#[test]
fn dialog_returns_immediately_without_state() {
    let mut app = CadApp::new(Session::new(), Services::default());
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let mut open = true;
    dialog(&mut app, &ctx, &mut open);
    assert!(open, "no state: the window is left untouched");
}

#[test]
fn dialog_draws_both_kinds_and_stays_open() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    frames(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
    app.session.cancel();
    open(&mut app, ArrayLiveKind::Polar);
    frames(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
}

#[test]
fn dialog_follows_the_command_line_and_the_window_writes_back() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    // The command line changes the columns: the next frame shows them.
    app.session.cmdline("columns").unwrap();
    app.session.cmdline("6").unwrap();
    frames(&mut app);
    assert_eq!(app.session.array_live().unwrap().cols, 6);
    // The window changes the rows through set_array_live.
    let mut v = app.session.array_live().unwrap();
    v.rows = 5;
    app.session.set_array_live(&v).unwrap();
    assert_eq!(app.session.array_live().unwrap().rows, 5);
}

#[test]
fn polar_angle_between_field_resolves_the_fill_angle() {
    let (mut app, _) = ready(ArrayLiveKind::Polar);
    let before = app.session.array_live().unwrap();
    assert!(before.between.is_some(), "polar reads its between");
    // Editing Angle between leaves fill at live.fill; the engine resolves it.
    let mut v = before.clone();
    v.items = 4;
    v.between = Some(45.0);
    v.fill = before.fill;
    app.session.set_array_live(&v).unwrap();
    let after = app.session.array_live().unwrap();
    assert_eq!(after.between, Some(45.0));
    assert!((after.fill - 135.0).abs() < 1e-9, "items 4 / between 45 -> fill 135, got {}", after.fill);
    // The window stays open and re-reads the resolved values on the next frame.
    frames(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
}

#[test]
fn rectangular_has_no_angle_between() {
    let (app, _) = ready(ArrayLiveKind::Rectangular);
    assert_eq!(app.session.array_live().unwrap().between, None);
}

#[test]
fn dialog_keeps_the_old_values_when_a_value_is_refused() {
    let (mut app, _) = ready(ArrayLiveKind::Polar);
    let before = app.session.array_live().unwrap();
    let mut bad = before.clone();
    bad.fill = 0.0;
    assert!(app.session.set_array_live(&bad).is_err());
    assert_eq!(app.session.array_live().unwrap(), before, "the old values stay");
    frames(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
}

#[test]
fn dialog_closes_when_the_command_ends_from_the_command_line() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    app.session.cmdline("x").unwrap();
    assert!(app.session.running.is_none());
    frames(&mut app);
    assert!(app.array_dlg.is_none());
    assert_eq!(app.ui.dialog, None);
}

#[test]
fn dialog_drops_on_a_drawing_switch() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    app.session.new_drawing(false);
    frames(&mut app);
    assert!(app.array_dlg.is_none());
}

#[test]
fn pick_center_asks_the_command_and_keeps_the_window() {
    let (mut app, _) = ready(ArrayLiveKind::Polar);
    // The "Pick center" button.
    assert!(app.session.array_pick_center());
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
    frames(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
    // The command asks for the point; feeding it moves it on and the window follows.
    app.session.input(cadcraft_engine::Input::Point(Vec2::new(3.0, 4.0))).unwrap();
    assert_eq!(app.session.array_live().unwrap().center, Some(Vec2::new(3.0, 4.0)));
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
}

#[test]
fn menu_and_typed_commands_open_the_window_but_json_does_not() {
    for (typed, kind) in [("arrayrect", ArrayLiveKind::Rectangular), ("arraypolar", ArrayLiveKind::Polar), ("ARRAYRECT", ArrayLiveKind::Rectangular)]
    {
        let (mut app, r) = app_with_rect();
        app.session.set_selection(vec![r]);
        app.cmdline(typed);
        assert_eq!(app.ui.dialog.as_deref(), Some("array"), "{typed}");
        assert_eq!(app.session.array_live().unwrap().kind, kind, "{typed}");
        assert!(app.session.running.is_some(), "{typed} runs the command");
        app.session.cancel();
    }
    // ARRAY and -ARRAY stay on the command line.
    for typed in ["array", "-array"] {
        let (mut app, r) = app_with_rect();
        app.session.set_selection(vec![r]);
        app.cmdline(typed);
        assert_eq!(app.ui.dialog, None, "{typed}");
        assert!(app.session.running.is_some(), "{typed}");
        app.session.cancel();
    }
    // JSON: runs, never opens.
    let (mut app, r) = app_with_rect();
    app.session.set_selection(vec![r]);
    app.run("arrayrect", json!({ "handles": [r.hex()], "rows": 2, "cols": 2, "associative": false })).unwrap();
    assert_eq!(app.ui.dialog, None);
    assert!(app.array_dlg.is_none());
}

#[test]
fn ok_refused_at_the_polar_centre_sets_the_hint() {
    let (mut app, _) = ready(ArrayLiveKind::Polar);
    assert!(!ok(&mut app), "the polar centre is not specified yet");
    let st = app.array_dlg.as_ref().unwrap();
    assert_eq!(st.hint.as_deref(), Some("Specify center point of array"));
    assert!(app.session.running.is_some());
    assert_eq!(app.session.current_prompt().map(|p| p.message).as_deref(), Some("Specify center point of array"));
    // Two clicks in a row: still refused, the hint is shown both times.
    assert!(!ok(&mut app));
    assert_eq!(app.array_dlg.as_ref().unwrap().hint.as_deref(), Some("Specify center point of array"));
}

#[test]
fn ok_refused_while_selecting_sets_no_hint() {
    let (mut app, _) = app_with_rect();
    open(&mut app, ArrayLiveKind::Rectangular);
    assert!(app.session.current_prompt().is_some_and(|p| p.accept.select));
    assert!(!ok(&mut app));
    assert_eq!(app.array_dlg.as_ref().unwrap().hint, None);
    assert!(app.array_dlg.is_some());
}

#[test]
fn ok_commits_once_the_polar_centre_is_given() {
    let (mut app, _) = ready(ArrayLiveKind::Polar);
    assert!(!ok(&mut app));
    assert!(app.array_dlg.as_ref().unwrap().hint.is_some());
    // Give the centre on the canvas: the stage advances, so OK commits and the window closes.
    app.session.array_pick_center();
    app.session.input(cadcraft_engine::Input::Point(Vec2::new(3.0, 4.0))).unwrap();
    assert!(ok(&mut app), "the array commits once the centre is given");
    assert!(app.array_dlg.is_none());
    assert!(app.session.running.is_none());
    assert!(app.session.array_live().is_none());
}

#[test]
fn suspended_array_keeps_the_window_and_draws_nothing() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    let ctx = frames(&mut app);
    assert!(craft::ui::runtime::overlay::entry(&ctx, egui::Id::unique("array_dialog")).map(|entry| entry.rect).is_some());
    // A transparent 'ZOOM suspends the array.
    app.session.start("'zoom").unwrap();
    assert!(app.session.array_live().is_none());
    assert!(app.session.suspended.is_some());

    // Direct call: the window is kept, nothing drawn, `open` untouched.
    let mut open = false;
    dialog(&mut app, &ctx, &mut open);
    assert!(!open, "the caller's open is untouched");
    assert!(app.array_dlg.is_some(), "the state stays");
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));

    // A full frame draws no array window while the array is suspended.
    let ctx = frames(&mut app);
    assert!(craft::ui::runtime::overlay::entry(&ctx, egui::Id::unique("array_dialog")).map(|entry| entry.rect).is_none());
    assert!(app.array_dlg.is_some());

    // Cmd+W does not take the window from the array that goes on later.
    crate::menus::activate_native(&mut app, &ctx, "close");
    frames(&mut app);
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
}

#[test]
fn resumed_array_restores_the_window_with_the_same_values() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    let before = app.session.array_live().unwrap();
    app.session.start("'zoom").unwrap();
    frames(&mut app);
    assert!(app.session.array_live().is_none());
    // 'ZOOM Enter (realtime) then Enter (end).
    app.session.input(cadcraft_engine::Input::Enter).unwrap();
    app.session.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(app.session.suspended.is_none());
    assert_eq!(app.session.array_live().unwrap(), before);
    frames(&mut app);
    assert!(app.array_dlg.is_some());
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
}

#[test]
fn no_array_running_closes_as_before() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    // Suspend a non-array command: no array is running, so the window closes.
    app.session.cancel();
    app.session.start("line").unwrap();
    app.session.start("'zoom").unwrap();
    assert!(app.session.suspended.as_ref().is_some_and(|r| r.id == "line"));
    frames(&mut app);
    assert!(app.array_dlg.is_none());
    assert_eq!(app.ui.dialog, None);
}

#[test]
fn end_frame_keeps_a_fresh_error_then_clears_it_on_a_blur() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    let st = app.array_dlg.as_mut().unwrap();
    st.error = Some("bad".into());
    st.error_new = true;
    st.error_seen = false;
    // The frame that first paints the error keeps it and marks it seen.
    st.end_frame(false);
    assert_eq!(st.error.as_deref(), Some("bad"));
    assert!(!st.error_new);
    assert!(st.error_seen);
    // A later frame without a blur keeps the seen error.
    st.end_frame(false);
    assert_eq!(st.error.as_deref(), Some("bad"));
    // A blur clears an error the user has already seen.
    st.end_frame(true);
    assert!(st.error.is_none());
    assert!(!st.error_new);
    assert!(!st.error_seen);
}

#[test]
fn ok_refuses_while_an_error_is_set_and_commits_once_cleared() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    app.array_dlg.as_mut().unwrap().error = Some("bad".into());
    assert!(!ok(&mut app), "an error blocks OK");
    assert!(app.array_dlg.is_some());
    assert!(app.session.running.is_some());
    app.array_dlg.as_mut().unwrap().error = None;
    assert!(ok(&mut app), "a cleared error lets OK commit");
    assert!(app.array_dlg.is_none());
}

#[test]
fn ok_with_a_refusal_blocks_until_the_field_loses_focus() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    // A refused value (0 columns): the engine rejects it and the window keeps the error.
    let mut bad = app.session.array_live().unwrap();
    bad.cols = 0;
    apply_live(&mut app, &bad, true);
    assert!(app.array_dlg.as_ref().unwrap().error.is_some(), "the refusal is shown");
    // The same frame: OK is blocked, the window and the running command stay.
    assert!(!ok(&mut app));
    assert!(app.array_dlg.as_ref().is_some_and(|st| st.error.is_some()));
    assert!(app.session.running.is_some());
    assert!(app.session.array_live().is_some());
    // Later frames paint the error but do not clear it: OK stays blocked while it is set.
    frames(&mut app);
    assert!(app.array_dlg.as_ref().is_some_and(|st| st.error.is_some()));
    assert!(!ok(&mut app), "still blocked while the error is set");
    // The user leaves the field: the seen error clears at the end of the frame.
    app.array_dlg.as_mut().unwrap().end_frame(true);
    assert!(app.array_dlg.as_ref().unwrap().error.is_none());
    assert!(ok(&mut app));
    assert!(app.array_dlg.is_none());
    assert!(app.session.running.is_none());
    assert!(app.session.array_live().is_none());
}

#[test]
fn leaving_a_refused_polar_angle_allows_ok_without_another_edit() {
    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};

    let (mut app, _) = ready(ArrayLiveKind::Polar);
    app.session.input(cadcraft_engine::Input::Point(Vec2::new(3.0, 4.0))).unwrap();
    let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);
    h.get_by_role_and_label(Role::SpinButton, "Fill angle").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    for digit in ["4", "0", "0"] {
        h.event(egui::Event::Text(digit.into()));
        h.run_steps(2);
    }
    assert_eq!(h.state().session.array_live().unwrap().fill, 40.0);
    assert!(h.state().array_dlg.as_ref().unwrap().error.is_some());
    h.get_by_role_and_label(Role::SpinButton, "Rows").focus();
    h.run_steps(2);
    assert!(h.state().array_dlg.as_ref().unwrap().error.is_none());
    assert_eq!(h.state().session.array_live().unwrap().fill, 40.0);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(3);
    assert!(h.state().array_dlg.is_none());
    assert!(h.state().session.array_live().is_none());
}

#[test]
fn ok_commits_once_a_successful_edit_clears_the_error() {
    let (mut app, _) = ready(ArrayLiveKind::Rectangular);
    let mut bad = app.session.array_live().unwrap();
    bad.cols = 0;
    apply_live(&mut app, &bad, true);
    assert!(app.array_dlg.as_ref().unwrap().error.is_some());
    // Correct the value (4 columns) in a later frame: apply_live succeeds and clears the error.
    frames(&mut app);
    let mut good = app.session.array_live().unwrap();
    good.cols = 4;
    apply_live(&mut app, &good, true);
    assert!(app.array_dlg.as_ref().unwrap().error.is_none());
    assert!(ok(&mut app), "a cleared error lets OK commit");
    assert!(app.array_dlg.is_none());
    assert!(app.session.running.is_none());
}

// Repeating the last command (empty line + Enter, or Space) must open the Array window, as
// typing the name does: the repeat goes through the UI dispatch, not the engine's repeat.
#[test]
fn repeat_after_arrayrect_opens_the_window_and_starts_the_command() {
    let (mut app, r) = app_with_rect();
    app.session.set_selection(vec![r]);
    app.cmdline("arrayrect");
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
    app.session.cancel();
    frames(&mut app);
    assert_eq!(app.ui.dialog, None);
    // Empty line + Enter repeats ARRAYRECT: the window opens and the command runs again.
    app.cmdline("");
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("arrayrect"));
    assert_eq!(app.session.array_live().unwrap().kind, ArrayLiveKind::Rectangular);
}

#[test]
fn repeat_after_arraypolar_opens_the_window_and_starts_the_command() {
    let (mut app, r) = app_with_rect();
    app.session.set_selection(vec![r]);
    app.cmdline("arraypolar");
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
    app.session.cancel();
    frames(&mut app);
    assert_eq!(app.ui.dialog, None);
    app.cmdline("");
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("arraypolar"));
    assert_eq!(app.session.array_live().unwrap().kind, ArrayLiveKind::Polar);
}

#[test]
fn repeat_after_arrayedit_opens_the_edit_window_and_starts_the_command() {
    let (mut app, r) = app_with_rect();
    let a = app.session.execute("arrayrect", &json!({ "handles": [r.hex()], "rows": 1, "cols": 3, "colSpacing": 2 })).unwrap();
    let a = Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![a]);
    // Empty line + Enter and whitespace-only input both repeat ARRAYEDIT and reopen the window.
    for text in ["", "   "] {
        app.cmdline("arrayedit");
        assert_eq!(app.ui.dialog.as_deref(), Some("array"), "{text:?}");
        app.session.cancel();
        frames(&mut app);
        assert_eq!(app.ui.dialog, None, "{text:?}");
        app.cmdline(text);
        assert_eq!(app.ui.dialog.as_deref(), Some("array"), "{text:?}");
        assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("arrayedit"), "{text:?}");
        assert!(app.session.array_live().unwrap().edit, "{text:?}");
        app.session.cancel();
        frames(&mut app);
    }
}

#[test]
fn repeat_of_line_still_starts_line() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.cmdline("line");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("line"));
    app.session.cancel();
    // Repeating LINE starts it again, with no window.
    app.cmdline("");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("line"));
    assert_eq!(app.ui.dialog, None);
}

fn app_with_selected_line() -> CadApp {
    let mut app = CadApp::new(Session::new(), Services::default());
    let r = app.session.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    let h = cadcraft_doc::Handle::parse_hex(r["handles"][0].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![h]);
    app
}

fn dispatch_events(app: &mut CadApp, events: Vec<egui::Event>) {
    let ctx = egui::Context::default();
    ctx.begin_pass(egui::RawInput { events, ..Default::default() });
    crate::menus::shortcuts(app, &ctx);
    let mut out = ctx.end_pass();
    out.textures_delta.clear();
}

#[test]
fn repeat_after_paste_table_restores_the_payload() {
    let mut app = app_with_selected_line();
    dispatch_events(&mut app, vec![egui::Event::Copy, egui::Event::Paste("A\tB\n1\t2".into())]);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pastetable"));
    // Esc drops the running Paste Table; an empty command line repeats it with the last payload.
    crate::cmdline::escape(&mut app);
    assert!(app.session.running.is_none());
    assert_eq!(app.session.last_command.as_deref(), Some("pastetable"));
    assert!(app.cmdline("").is_none(), "the repeat succeeds, no error");
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("pastetable"));
    assert!(!app.session.log.iter().any(|l| l.contains("error")), "{:?}", app.session.log);
}

// A repeat that fails (LINE with no document) returns the error from cmdline("").
#[test]
fn failing_repeat_returns_the_error() {
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.session.last_command = Some("line".to_string());
    assert!(app.cmdline("").is_some(), "LINE with no document fails");
}

// ARRAYEDIT typed or from the menu opens the Array window in edit mode and a field change
// applies live to the array. The edit window has no Cancel; its X ends the command.
#[test]
fn edit_window_opens_and_applies_a_field() {
    for via_menu in [false, true] {
        let (mut app, r) = app_with_rect();
        // An existing rectangular array (3 columns) to edit.
        let a = app.session.execute("arrayrect", &json!({ "handles": [r.hex()], "rows": 1, "cols": 3, "colSpacing": 2 })).unwrap();
        let a = Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap();
        app.session.set_selection(vec![a]);
        // Typed and menu both start the command and open the window on it.
        if via_menu {
            crate::menus::activate(&mut app, "arrayedit");
        } else {
            app.cmdline("arrayedit");
        }
        assert_eq!(app.ui.dialog.as_deref(), Some("array"), "via_menu={via_menu}");
        assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("arrayedit"), "via_menu={via_menu}");
        let live = app.session.array_live().unwrap();
        assert!(live.edit, "the edit session reports edit: true");
        assert_eq!(live.kind, ArrayLiveKind::Rectangular);
        assert_eq!(live.cols, 3);
        // A field change applies live to the array entity.
        let mut v = live.clone();
        v.cols = 2;
        apply_live(&mut app, &v, true);
        assert_eq!(app.session.array_live().unwrap().cols, 2, "via_menu={via_menu}");
        assert_eq!(app.array_dlg.as_ref().unwrap().error, None);
    }
}

// At the Main prompt the edit window shows the four action buttons; clicking `Reset` sends the
// keyword to the running command and leaves it at Main (no replacements -> no-op).
#[test]
fn edit_window_shows_action_buttons_and_reset_stays_at_main() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let (mut app, r) = app_with_rect();
    let a = app.session.execute("arrayrect", &json!({ "handles": [r.hex()], "rows": 1, "cols": 3, "colSpacing": 2 })).unwrap();
    let a = Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![a]);
    app.cmdline("arrayedit");
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
    assert!(app.session.current_prompt().is_some_and(|p| p.keywords.iter().any(|k| k == "REPlace")), "the edit window starts at Main");

    let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    assert!(h.query_by_label("OK").is_some(), "the edit window shows OK");
    assert!(h.query_by_label("Cancel").is_none(), "the edit window has no Cancel");
    // The command bar's own keyword buttons carry the same labels; count the window's on top of them.
    let prompt_keywords = h.state().session.current_prompt().unwrap().keywords;
    for kw in ["Source", "Replace", "Base point", "Reset"] {
        let in_bar = prompt_keywords.iter().filter(|k| k.as_str() == kw).count();
        assert_eq!(h.query_all_by_label(kw).count(), in_bar + 1, "the edit window shows the {kw} action button");
    }
    h.get_by_label("Reset").click();
    h.run_steps(2);
    let app = h.state();
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("arrayedit"), "RESet keeps the command running");
    assert!(app.session.current_prompt().is_some_and(|p| p.keywords.iter().any(|k| k == "REPlace")), "RESet leaves the command at Main");
}

// X in edit mode ends the command like Esc and keeps the changes; UNDO takes them back.
#[test]
fn edit_x_keeps_the_changes_like_esc() {
    let (mut app, r) = app_with_rect();
    let a = app.session.execute("arrayrect", &json!({ "handles": [r.hex()], "rows": 1, "cols": 3, "colSpacing": 2 })).unwrap();
    let a = Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![a]);
    app.cmdline("arrayedit");
    let undo_before = app.session.state().unwrap().undo.len();
    let mut v = app.session.array_live().unwrap();
    v.cols = 2;
    apply_live(&mut app, &v, true);
    assert_eq!(app.session.array_live().unwrap().cols, 2);
    let mut window = close_edit_window(app);
    let app = window.state_mut();
    assert!(app.array_dlg.is_none(), "the X closes the window");
    assert!(app.session.running.is_none(), "the X ends the edit command");
    let stored_cols = |app: &CadApp| {
        let st = app.session.state().unwrap();
        let params = st.doc.array_params(st.doc.entity(a).unwrap()).unwrap();
        match params.kind {
            ArrayKind::Rect(rect) => rect.cols,
            ArrayKind::Polar(_) => panic!("the edited array is rectangular"),
        }
    };
    assert_eq!(stored_cols(app), 2, "the X keeps the applied change");
    assert_eq!(app.session.state().unwrap().undo.len(), undo_before + 1, "exactly one undo step");
    let label = app.session.undo().unwrap();
    assert_eq!(label.as_deref(), Some("Edit Array"));
    assert_eq!(stored_cols(app), 3, "one UNDO restores the array from before ARRAYEDIT");
    assert!(!app.session.state().unwrap().redo.is_empty(), "redo is available after UNDO");
}

// X in edit mode with no change ends the command without pushing an undo step.
#[test]
fn edit_x_clean_pushes_no_undo() {
    let (mut app, r) = app_with_rect();
    let a = app.session.execute("arrayrect", &json!({ "handles": [r.hex()], "rows": 1, "cols": 3, "colSpacing": 2 })).unwrap();
    let a = Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![a]);
    app.cmdline("arrayedit");
    let undo_before = app.session.state().unwrap().undo.len();
    let mut window = close_edit_window(app);
    let app = window.state_mut();
    assert!(app.array_dlg.is_none(), "a clean X closes the window");
    assert!(app.session.running.is_none(), "a clean X ends the edit command");
    assert_eq!(app.session.state().unwrap().undo.len(), undo_before, "a clean X pushes no undo step");
}

// With UNDO Control None, X still closes the window and ends the command cleanly: the array
// keeps the applied change and no undo or redo step exists.
#[test]
fn edit_x_with_undo_control_none_closes_cleanly() {
    let (mut app, r) = app_with_rect();
    let a = app.session.execute("arrayrect", &json!({ "handles": [r.hex()], "rows": 1, "cols": 3, "colSpacing": 2 })).unwrap();
    let a = Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap();
    app.session.state_mut().unwrap().set_undo_control(cadcraft_engine::undoctl::Control::None);
    app.session.set_selection(vec![a]);
    app.cmdline("arrayedit");
    let mut v = app.session.array_live().unwrap();
    v.cols = 2;
    apply_live(&mut app, &v, true);
    let mut window = close_edit_window(app);
    let app = window.state_mut();
    assert!(app.array_dlg.is_none(), "the X closes the window");
    assert!(app.session.running.is_none(), "the X ends the edit command");
    let st = app.session.state().unwrap();
    let params = st.doc.array_params(st.doc.entity(a).unwrap()).unwrap();
    match params.kind {
        ArrayKind::Rect(rect) => assert_eq!(rect.cols, 2, "the array keeps the change"),
        ArrayKind::Polar(_) => panic!("the edited array is rectangular"),
    }
    assert!(st.undo.is_empty(), "no undo step with Control None");
    assert!(st.redo.is_empty(), "no redo step with Control None");
}

// A transparent 'ZOOM suspends the edit window: its state is kept and nothing is drawn. After
// resume the same live values come back.
#[test]
fn edit_suspended_keeps_the_window_and_the_values() {
    let (mut app, r) = app_with_rect();
    let a = app.session.execute("arrayrect", &json!({ "handles": [r.hex()], "rows": 1, "cols": 3, "colSpacing": 2 })).unwrap();
    let a = Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![a]);
    app.cmdline("arrayedit");
    let before = app.session.array_live().unwrap();
    let ctx = frames(&mut app);
    assert!(craft::ui::runtime::overlay::entry(&ctx, egui::Id::unique("array_dialog")).is_some());
    // A transparent 'ZOOM suspends the array.
    app.session.start("'zoom").unwrap();
    assert!(app.session.array_live().is_none());
    let mut open = false;
    dialog(&mut app, &ctx, &mut open);
    assert!(!open, "the caller's open is untouched");
    assert!(app.array_dlg.is_some(), "the state stays");
    let ctx = frames(&mut app);
    assert!(craft::ui::runtime::overlay::entry(&ctx, egui::Id::unique("array_dialog")).is_none(), "no window while suspended");
    assert!(app.array_dlg.is_some());
    // 'ZOOM Enter (realtime) then Enter (end).
    app.session.input(cadcraft_engine::Input::Enter).unwrap();
    app.session.input(cadcraft_engine::Input::Enter).unwrap();
    assert!(app.session.suspended.is_none());
    assert_eq!(app.session.array_live().unwrap(), before);
    frames(&mut app);
    assert!(app.array_dlg.is_some());
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));
}

// Source places the array's source objects and ends ARRAYEDIT; the window closes and ARRAYCLOSE
// still works afterwards.
#[test]
fn edit_source_then_item_pick_ends_and_closes() {
    let (mut app, r) = app_with_rect();
    let a = app.session.execute("arrayrect", &json!({ "handles": [r.hex()], "rows": 1, "cols": 3, "colSpacing": 2 })).unwrap();
    let a = Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![a]);
    app.cmdline("arrayedit");
    app.session.input(cadcraft_engine::Input::Keyword("Source".into())).unwrap();
    app.session.input(cadcraft_engine::Input::Point(Vec2::ZERO)).unwrap();
    assert!(app.session.running.is_none(), "Source and an item pick end ARRAYEDIT");
    frames(&mut app);
    assert!(app.array_dlg.is_none(), "the window closes");
    app.session.execute("arrayclose", &json!({ "save": false })).unwrap();
}

// The create window keeps OK and Cancel.
#[test]
fn create_window_shows_cancel() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let (app, _) = ready(ArrayLiveKind::Polar);
    let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    assert!(h.query_by_label("OK").is_some(), "the create window shows OK");
    assert!(h.query_by_label("Cancel").is_some(), "the create window shows Cancel");
}

// The edit window hides `Associative` and `Pick center` (they need a running create command);
// the create window keeps both.
#[test]
fn edit_window_hides_associative_and_pick_center() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let build = |app: CadApp| {
        let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
        h.run_steps(3);
        h
    };

    // Create (polar): both controls are shown.
    let (app, _) = ready(ArrayLiveKind::Polar);
    let h = build(app);
    assert!(h.query_by_label("Associative").is_some(), "the create window shows Associative");
    assert!(h.query_by_label("Pick center").is_some(), "the create window shows Pick center");

    // Edit (polar): neither control is shown.
    let (mut app, _) = app_with_rect();
    let c = app.session.execute("circle", &json!({ "center": [10, 0], "radius": 1 })).unwrap();
    let circle = Handle::parse_hex(c["handle"].as_str().unwrap()).unwrap();
    let a = app.session.execute("arraypolar", &json!({ "handles": [circle], "center": [0, 0], "count": 4 })).unwrap();
    let a = Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![a]);
    app.cmdline("arrayedit");
    let h = build(app);
    assert!(h.query_by_label("Associative").is_none(), "the edit window hides Associative");
    assert!(h.query_by_label("Pick center").is_none(), "the edit window hides Pick center");
}

// An external MOVE while the edit window is open must survive a later non-centre field edit: the
// window submits the centre only when the user actually edited it.
#[test]
fn edit_window_keeps_the_center_after_an_external_move() {
    use egui_kittest::{Harness, kittest::Queryable};

    let (mut app, _r) = app_with_rect();
    let c = app.session.execute("circle", &json!({ "center": [10, 0], "radius": 1 })).unwrap();
    let circle = Handle::parse_hex(c["handle"].as_str().unwrap()).unwrap();
    let a = app.session.execute("arraypolar", &json!({ "handles": [circle], "center": [0, 0], "count": 4 })).unwrap();
    let a = Handle::parse_hex(a["handle"].as_str().unwrap()).unwrap();
    app.session.set_selection(vec![a]);
    app.cmdline("arrayedit");
    assert_eq!(app.ui.dialog.as_deref(), Some("array"));

    // Move the array from outside the window. The live centre is read from the current array,
    // so the window sees the moved world centre at once.
    let before = app.session.array_live().unwrap().center.unwrap();
    let delta = [3.0, 7.0];
    app.session.execute("move", &json!({ "handles": [a.hex()], "delta": delta })).unwrap();
    let moved = before + Vec2::new(delta[0], delta[1]);
    assert_eq!(app.session.array_live().unwrap().center, Some(moved));

    // Edit a non-centre field (Items) through the window.
    let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    // The command bar may carry an "Items" keyword button too; the field is the spin button.
    h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Items").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "Items").type_text("6");
    h.run_steps(3);

    let app = h.state();
    assert_eq!(app.session.array_live().unwrap().items, 6);
    assert_eq!(app.session.array_live().unwrap().center, Some(moved), "the external move is kept");
}

/// Use the title-bar control so that the overlay receives the close on its own pass.
fn close_edit_window(app: CadApp) -> egui_kittest::Harness<'static, CadApp> {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let mut h =
        egui_kittest::Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.run_steps(5);
    h.get_by_role_and_label(Role::Dialog, "Edit Array").get_by_role_and_label(Role::Button, "Close").click();
    h.run_steps(3);
    h
}

#[test]
fn escape_in_live_array_number_field_restores_previous_count() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let (app, _) = ready(ArrayLiveKind::Rectangular);
    let before_rows = app.session.array_live().unwrap().rows;
    let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);

    h.get_by_role_and_label(Role::SpinButton, "Rows").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("7".into()));
    h.run_steps(3);
    assert_eq!(h.state().session.array_live().unwrap().rows, 7, "typing updates live array rows");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().session.array_live().unwrap().rows, before_rows, "Escape restores previous live array rows");
}

#[test]
fn escape_in_refused_polar_fill_angle_restores_value_and_clears_error() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let (mut app, _) = ready(ArrayLiveKind::Polar);
    app.session.input(cadcraft_engine::Input::Point(Vec2::new(3.0, 4.0))).unwrap();
    let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(5);

    assert_eq!(h.state().session.array_live().unwrap().fill, 360.0);
    h.get_by_role_and_label(Role::SpinButton, "Fill angle").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("0".into()));
    h.run_steps(3);

    let err = h.state().array_dlg.as_ref().and_then(|s| s.error.clone()).expect("refused fill angle sets an error");
    assert_eq!(err, "Requires a fill angle between -360 and 360 degrees (not 0).");
    assert!(h.query_by_label(&err).is_some(), "the refusal message is displayed");
    assert_eq!(h.state().session.array_live().unwrap().fill, 360.0);

    h.key_press(egui::Key::Escape);
    h.run_steps(3);

    let fill = h.get_by_role_and_label(Role::SpinButton, "Fill angle");
    assert!(fill.is_focused(), "focus stays in Fill angle after Escape");
    assert_eq!(fill.accesskit_node().numeric_value(), Some(360.0), "Escape restores 360 in Fill angle");
    assert_eq!(h.state().session.array_live().unwrap().fill, 360.0);
    assert_eq!(h.state().array_dlg.as_ref().and_then(|s| s.error.as_deref()), None, "Escape clears the refusal error");
    assert!(h.query_by_label(&err).is_none(), "the refusal message is no longer displayed");
}
