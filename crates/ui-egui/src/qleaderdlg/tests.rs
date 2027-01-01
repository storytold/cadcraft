use cadcraft_engine::{QLeaderAnnotation, QLeaderAttach, QLeaderReuse, QLeaderSettings, Session};
use serde_json::json;

use super::*;
use crate::{CadApp, Services};

fn app() -> CadApp {
    CadApp::new(Session::new(), Services::default())
}

fn frames(app: &mut CadApp) {
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    app.logic(&ctx);
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), ..Default::default() };
    for _ in 0..4 {
        let mut output = ctx.run_ui(input.clone(), |ui| app.ui(ui));
        output.textures_delta.clear();
    }
}

/// One frame on a new context, after one without input: `k` pressed with nothing focused.
fn key(app: &mut CadApp, k: egui::Key) {
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let screen = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0)));
    let idle = egui::RawInput { screen_rect: screen, ..Default::default() };
    let mut output = ctx.run_ui(idle, |ui| app.ui(ui));
    output.textures_delta.clear();
    let input = egui::RawInput {
        screen_rect: screen,
        events: vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.ui(ui));
    output.textures_delta.clear();
}

/// QLEADER typed, then Settings: the dialog is up.
fn opened() -> CadApp {
    let mut app = app();
    app.cmdline("qleader");
    app.cmdline("s");
    frames(&mut app);
    app
}

#[test]
fn settings_open_the_dialog_with_the_sessions_settings() {
    let mut app = app();
    app.session.execute("qleader.settings", &json!({ "annotation": "none", "maxPoints": 5 })).unwrap();
    app.cmdline("qleader");
    frames(&mut app);
    assert!(app.qleader_dlg.is_none());
    // Enter at the first prompt is Settings too.
    app.cmdline("");
    frames(&mut app);
    let st = app.qleader_dlg.clone().unwrap();
    assert_eq!(st.draft, app.session.last_used.qleader);
    assert_eq!((st.draft.annotation, st.draft.max_points), (QLeaderAnnotation::None, Some(5)));
    assert_eq!(st.tab, 0);
}

#[test]
fn ok_sets_the_draft_and_goes_back_to_the_first_point() {
    let mut app = opened();
    {
        let st = app.qleader_dlg.as_mut().unwrap();
        st.draft.annotation = QLeaderAnnotation::Copy;
        st.draft.spline = true;
        st.draft.arrowhead = Some("_DOT".into());
        st.draft.max_points = None;
        st.draft.angles = [std::f64::consts::FRAC_PI_2, std::f64::consts::TAU];
        st.draft.attach_right = QLeaderAttach::BottomOfBottomLine;
        st.draft.underline = true;
    }
    assert!(ok(&mut app));
    frames(&mut app);
    assert!(app.qleader_dlg.is_none());
    assert_eq!(app.session.settings_dialog(), None);
    let q = &app.session.last_used.qleader;
    assert_eq!(q.annotation, QLeaderAnnotation::Copy);
    assert!(q.spline && q.underline && q.max_points.is_none());
    assert_eq!(q.arrowhead.as_deref(), Some("_DOT"));
    assert!((q.angles[0] - std::f64::consts::FRAC_PI_2).abs() < 1e-12 && (q.angles[1] - std::f64::consts::TAU).abs() < 1e-12);
    assert_eq!(q.attach_right, QLeaderAttach::BottomOfBottomLine);
    // QLEADER goes on, at its first point.
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("qleader"));
    assert_eq!(app.session.current_prompt().unwrap().display(), "Specify first leader point, or [Settings] <Settings>:");
}

#[test]
fn cancel_and_escape_set_nothing() {
    let mut app = opened();
    app.qleader_dlg.as_mut().unwrap().draft.annotation = QLeaderAnnotation::Block;
    cancel(&mut app);
    frames(&mut app);
    assert!(app.qleader_dlg.is_none());
    assert_eq!(app.session.last_used.qleader, QLeaderSettings::default());
    assert!(app.session.running.is_some());
    // Escape closes the dialog the same way; the command waits at its first point (the command
    // line leaves Escape to the dialog).
    let mut app = opened();
    app.qleader_dlg.as_mut().unwrap().draft.underline = true;
    key(&mut app, egui::Key::Escape);
    assert!(app.qleader_dlg.is_none());
    assert!(!app.session.last_used.qleader.underline);
    assert_eq!(app.session.settings_dialog(), None);
    assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("qleader"));
    assert_eq!(app.session.current_prompt().unwrap().display(), "Specify first leader point, or [Settings] <Settings>:");
}

#[test]
fn a_refused_draft_keeps_the_dialog_with_the_reason() {
    let mut app = opened();
    // A block that isn't in the drawing (say, purged while the dialog was open).
    app.qleader_dlg.as_mut().unwrap().draft.arrowhead = Some("GONE".into());
    assert!(!ok(&mut app));
    let st = app.qleader_dlg.clone().unwrap();
    assert!(st.error.as_deref().is_some_and(|e| e.contains("GONE")), "{:?}", st.error);
    assert_eq!(app.session.settings_dialog(), Some("qleader"));
    assert_eq!(app.session.last_used.qleader, QLeaderSettings::default());
    // A draft kept across frames: the error stays until the draft is fixed.
    frames(&mut app);
    assert!(app.qleader_dlg.as_ref().unwrap().error.is_some());
    app.qleader_dlg.as_mut().unwrap().draft.arrowhead = None;
    assert!(ok(&mut app));
}

#[test]
fn the_draft_belongs_to_the_command_that_opened_it() {
    let mut app = opened();
    app.qleader_dlg.as_mut().unwrap().draft.annotation = QLeaderAnnotation::Tolerance;
    // Another QLEADER replaces this one: its dialog starts from the session's settings.
    app.session.cancel();
    app.cmdline("qleader");
    app.cmdline("s");
    frames(&mut app);
    assert_eq!(app.qleader_dlg.as_ref().unwrap().draft.annotation, QLeaderAnnotation::MText);
    // A command that is no QLEADER closes it.
    app.session.cancel();
    frames(&mut app);
    assert!(app.qleader_dlg.is_none());
}

#[test]
fn every_tab_draws_and_reuse_round_trips() {
    for tab in 0..3 {
        let mut app = opened();
        app.qleader_dlg.as_mut().unwrap().tab = tab;
        frames(&mut app);
        assert_eq!(app.qleader_dlg.as_ref().unwrap().tab, tab);
    }
    // The Attachment tab is for multiline text only: another type goes back to the first tab.
    let mut app = opened();
    {
        let st = app.qleader_dlg.as_mut().unwrap();
        st.draft.annotation = QLeaderAnnotation::None;
        st.tab = 2;
    }
    frames(&mut app);
    assert_eq!(app.qleader_dlg.as_ref().unwrap().tab, 0);
    // Reuse Next set in the dialog, then a text drawn: Current keeps it, and OK with Current
    // unchanged keeps what is kept.
    let mut app = opened();
    app.qleader_dlg.as_mut().unwrap().draft.reuse = QLeaderReuse::Next;
    assert!(ok(&mut app));
    for t in ["0,0", "20,15", "40,15", "0", "AB", ""] {
        app.cmdline(t);
    }
    assert_eq!(app.session.last_used.qleader.reuse, QLeaderReuse::Current);
    app.cmdline("qleader");
    app.cmdline("s");
    frames(&mut app);
    assert!(ok(&mut app));
    assert!(app.session.last_used.qleader.reused.is_some());
    app.session.cancel();
}

#[test]
fn the_params_are_what_qleader_settings_takes() {
    let mut s = Session::new();
    let q = QLeaderSettings {
        annotation: QLeaderAnnotation::Tolerance,
        prompt_width: false,
        left_justify: true,
        reuse: QLeaderReuse::Next,
        spline: true,
        arrowhead: Some("_OPEN30".into()),
        max_points: Some(64),
        angles: [std::f64::consts::TAU, 0.25],
        attach_left: QLeaderAttach::TopOfTopLine,
        attach_right: QLeaderAttach::MiddleOfText,
        underline: true,
        reused: None,
    };
    s.execute("qleader.settings", &params(&q)).unwrap();
    let got = &s.last_used.qleader;
    assert!((got.angles[1] - 0.25).abs() < 1e-9);
    assert_eq!(QLeaderSettings { angles: q.angles, ..got.clone() }, q);
}

#[test]
fn enter_is_ok_and_the_first_frame_takes_no_answer() {
    let mut app = opened();
    app.qleader_dlg.as_mut().unwrap().draft.annotation = QLeaderAnnotation::None;
    key(&mut app, egui::Key::Enter);
    assert!(app.qleader_dlg.is_none());
    assert_eq!(app.session.last_used.qleader.annotation, QLeaderAnnotation::None);
    assert_eq!(app.session.current_prompt().unwrap().display(), "Specify first leader point, or [Settings] <Settings>:");
    // Enter on the frame the dialog first shows is no answer to it: it stays, nothing set.
    let mut app = CadApp::new(Session::new(), Services::default());
    app.cmdline("qleader");
    app.cmdline("s");
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
        events: vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.ui(ui));
    output.textures_delta.clear();
    assert!(app.qleader_dlg.is_some());
    assert_eq!(app.session.settings_dialog(), Some("qleader"));
}

#[test]
fn an_arrowhead_left_as_it_was_isnt_checked_again() {
    // A block arrowhead set in another drawing: this one lacks it, yet OK with only another
    // setting changed goes through and keeps it (drawing falls back to the style's arrowhead).
    let mut app = app();
    app.session.last_used.qleader.arrowhead = Some("GONE".into());
    app.cmdline("qleader");
    app.cmdline("s");
    frames(&mut app);
    app.qleader_dlg.as_mut().unwrap().draft.prompt_width = false;
    assert!(ok(&mut app));
    let q = &app.session.last_used.qleader;
    assert!(!q.prompt_width && q.arrowhead.as_deref() == Some("GONE"), "{q:?}");
    // Chosen again in the dialog, a missing block is still refused.
    app.cmdline("s");
    frames(&mut app);
    app.qleader_dlg.as_mut().unwrap().draft.arrowhead = Some("ALSO_GONE".into());
    assert!(!ok(&mut app));
}

#[test]
fn a_second_enter_in_the_frame_that_opens_the_dialog_doesnt_close_it() {
    let mut app = app();
    app.cmdline("qleader");
    frames(&mut app);
    let ctx = egui::Context::default();
    crate::framework::install_headless(&ctx);
    let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
        events: vec![enter.clone(), enter],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.ui(ui));
    output.textures_delta.clear();
    assert_eq!(app.session.settings_dialog(), Some("qleader"));
    assert!(app.qleader_dlg.is_some());
}

#[test]
fn keys_go_to_the_save_prompt_over_the_dialog() {
    // A drawing with changes, QLEADER waiting on its Leader Settings, then the window is closed:
    // "Save changes?" is up over the dialog.
    let mut app = app();
    app.session.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap();
    app.cmdline("qleader");
    app.cmdline("s");
    frames(&mut app);
    app.qleader_dlg.as_mut().unwrap().draft.underline = true;
    assert!(app.request_quit());
    assert!(app.close_prompt().is_some());
    // A bare Enter neither saves the drawing nor confirms the dialog underneath.
    key(&mut app, egui::Key::Enter);
    assert!(app.close_prompt().is_some());
    assert!(app.qleader_dlg.as_ref().is_some_and(|st| st.draft.underline));
    assert!(!app.session.last_used.qleader.underline);
    // Escape cancels the prompt only: the dialog keeps its draft and QLEADER still waits on it.
    key(&mut app, egui::Key::Escape);
    assert!(app.close_prompt().is_none());
    assert!(app.qleader_dlg.as_ref().is_some_and(|st| st.draft.underline));
    assert_eq!(app.session.settings_dialog(), Some("qleader"));
    // With the prompt gone, Escape is the dialog's again.
    key(&mut app, egui::Key::Escape);
    assert!(app.qleader_dlg.is_none());
    assert!(!app.session.last_used.qleader.underline);
}

#[test]
fn keys_go_to_a_framework_dialog_over_the_dialog() {
    // One of the framework's modal dialogs (an alert) over Leader Settings takes Enter and Escape
    // too, from the frame it opens in (egui's modal layer is last frame's). One key each: the alert
    // may close on it, and then the next key is the dialog's again.
    for k in [egui::Key::Enter, egui::Key::Escape] {
        let mut app = opened();
        app.qleader_dlg.as_mut().unwrap().draft.underline = true;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let screen = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0)));
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: screen, ..Default::default() }, |ui| app.ui(ui));
        output.textures_delta.clear();
        app.framework_dialogs.open(craft::ui::dialog::HostedAlert::new(craft::ui::dialog::Alert::new("Alert", "Over the dialog")));
        let input = egui::RawInput {
            screen_rect: screen,
            events: vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.ui(ui));
        output.textures_delta.clear();
        assert!(app.qleader_dlg.as_ref().is_some_and(|st| st.draft.underline), "{k:?}");
        assert_eq!(app.session.settings_dialog(), Some("qleader"), "{k:?}");
        assert!(!app.session.last_used.qleader.underline, "{k:?}");
    }
}

#[test]
fn the_drawing_takes_no_click_while_the_dialog_is_up() {
    // Leader Settings is modal: a click on empty drawing area beside it is no point for QLEADER (which
    // would start the leader and drop the draft), and a right-click is no Enter.
    for button in [egui::PointerButton::Primary, egui::PointerButton::Secondary] {
        let mut app = opened();
        app.qleader_dlg.as_mut().unwrap().draft.underline = true;
        crate::canvas::tests::click_drawing(&mut app, button);
        assert!(app.qleader_dlg.as_ref().is_some_and(|st| st.draft.underline), "{button:?}");
        assert_eq!(app.session.settings_dialog(), Some("qleader"), "{button:?}");
        assert!(!app.session.last_used.qleader.underline, "{button:?}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_dropped_pdf_waits_for_the_settings_dialog() {
    // The Import PDF window would open beside Leader Settings and share its Enter and Escape.
    let mut app = opened();
    app.ui.start_tab = false;
    app.open_dropped(&egui::Context::default(), std::path::Path::new("plan.pdf"), false);
    assert!(app.status.as_ref().is_some_and(|(s, _)| s.contains("not imported")), "{:?}", app.status);
}

/// The whole app in a test window, with `app` in it.
fn app_harness(app: CadApp) -> egui_kittest::Harness<'static, CadApp> {
    egui_kittest::Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    )
}

/// Tab leaves keyboard focus on OK or Cancel, and egui turns Enter on a focused button into
/// a click. "Save changes?" opens over the dialog in the frame the Enter arrives in, where egui's own
/// modal layer (last frame's) does not yet block the buttons: that click is not the dialog's answer.
fn enter_on_a_focused_button_leaves_the_dialog_to_the_prompt(label: &str) {
    use egui_kittest::kittest::Queryable;
    let mut app = app();
    app.session.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap();
    app.cmdline("qleader");
    app.cmdline("s");
    let mut h = app_harness(app);
    h.run_steps(2);
    h.state_mut().qleader_dlg.as_mut().expect("the dialog is up").draft.underline = true;
    h.get_by_role_and_label(egui::accesskit::Role::Button, label).focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(egui::accesskit::Role::Button, label).is_focused(), "{label}: the button has the keyboard");
    assert!(h.state_mut().request_quit());
    h.key_press(egui::Key::Enter);
    h.run_steps(1);
    let app = h.state();
    assert!(app.qleader_dlg.as_ref().is_some_and(|st| st.draft.underline), "{label}: the dialog and its draft are still there");
    assert!(!app.session.last_used.qleader.underline, "{label}: nothing was applied");
    assert_eq!(app.session.settings_dialog(), Some("qleader"), "{label}");
    assert!(app.close_prompt().is_some(), "{label}: the save prompt is still up");
}

#[test]
fn enter_on_focused_ok_in_the_frame_a_prompt_opens_leaves_the_dialog_to_the_prompt() {
    enter_on_a_focused_button_leaves_the_dialog_to_the_prompt(crate::tl!("OK"));
}

#[test]
fn enter_on_focused_cancel_in_the_frame_a_prompt_opens_leaves_the_dialog_to_the_prompt() {
    enter_on_a_focused_button_leaves_the_dialog_to_the_prompt(crate::tl!("Cancel"));
}

/// Choosing an annotation from the keyboard must update the draft and its dependent controls,
/// while Escape in the arrowhead list only closes that list.
#[test]
fn settings_keep_the_draft_through_keyboard_picks_and_popup_dismissal() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};

    let mut app = app();
    app.cmdline("qleader");
    app.cmdline("s");
    let mut h = app_harness(app);
    h.run_steps(8);
    h.get_by_role_and_label(Role::RadioButton, "Copy an Object").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Space);
    h.run_steps(4);
    assert_eq!(h.state().qleader_dlg.as_ref().unwrap().draft.annotation, QLeaderAnnotation::Copy);
    assert!(h.get_by_role_and_label(Role::CheckBox, "Prompt for width").accesskit_node().is_disabled());
    assert!(h.get_by_label("Attachment").accesskit_node().is_disabled());
    h.get_by_label("Leader Line & Arrow").click();
    h.run_steps(6);
    h.get_by_role_and_label(Role::ComboBox, "Arrowhead").click();
    h.run_steps(6);
    h.get_by_label("Closed filled");
    h.key_press(egui::Key::Escape);
    h.run_steps(6);
    assert!(h.query_by_label("Closed filled").is_none());
    let draft = &h.state().qleader_dlg.as_ref().unwrap().draft;
    assert_eq!(draft.annotation, QLeaderAnnotation::Copy);
    assert!(draft.arrowhead.is_none());
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert!(h.state().qleader_dlg.is_none());
    assert_eq!(h.state().session.last_used.qleader.annotation, QLeaderAnnotation::MText);
}

/// Run the same input hooks as the host, so settled views can replay between interactions.
fn host_steps(h: &mut egui_kittest::Harness<'_, CadApp>, n: usize) {
    for _ in 0..n {
        let ctx = h.ctx.clone();
        let mut input = std::mem::take(h.input_mut());
        h.state_mut().raw_input_hook(&ctx, &mut input);
        h.state_mut().before_input(&ctx);
        *h.input_mut() = input;
        h.run_steps(1);
    }
}

/// Without pointer input the frame after a page change can replay before the dialog
/// learns the new size. Make sure a taller page still shows the whole footer.
#[test]
fn changing_pages_without_pointer_input_keeps_the_footer_inside_the_tool() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let mut app = app();
    app.cmdline("qleader");
    app.cmdline("s");
    let mut h = app_harness(app);
    host_steps(&mut h, 10);
    for tab in [1, 2, 0] {
        h.state_mut().qleader_dlg.as_mut().unwrap().tab = tab;
        host_steps(&mut h, 8);
        let bounds = h.get_by_role_and_label(Role::Dialog, "Leader Settings").rect();
        for action in ["OK", "Cancel"] {
            let rect = h.get_by_role_and_label(Role::Button, action).rect();
            assert!(rect.is_positive() && bounds.contains_rect(rect), "{action} on {}", TABS[tab]);
        }
    }
}

/// A common description sits between two radio groups. Each row must still identify both
/// controls, and activating the right-hand button must not change the left attachment.
#[test]
fn attachment_labels_line_up_with_both_independent_choices() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let mut app = app();
    app.cmdline("qleader");
    app.cmdline("s");
    let mut h = app_harness(app);
    h.run_steps(8);
    h.get_by_label("Attachment").click();
    // Advance the host runtime too. AccessKit must retain both radio names when the
    // settled form is replayed, including after the pointer has moved away.
    h.run_steps(2);
    h.event(egui::Event::PointerGone);
    host_steps(&mut h, 8);
    let before = h.state().qleader_dlg.as_ref().unwrap().draft.attach_left;
    let name = "Bottom of bottom line";
    {
        let label = h.get_by_role_and_label(Role::Label, name).rect();
        let mut choices: Vec<_> = h.query_all_by_role_and_label(Role::RadioButton, name).collect();
        choices.sort_by(|a, b| a.rect().left().total_cmp(&b.rect().left()));
        assert_eq!(choices.len(), 2);
        assert!(choices[0].rect().right() < label.left() && label.right() < choices[1].rect().left());
        for button in &choices {
            assert!((button.rect().center().y - label.center().y).abs() <= 1.0, "the description is centred on its row");
        }
        choices[1].click();
    }
    h.run_steps(4);
    let draft = &h.state().qleader_dlg.as_ref().unwrap().draft;
    assert_eq!(draft.attach_left, before);
    assert_eq!(draft.attach_right, QLeaderAttach::BottomOfBottomLine);
}

/// Keep number edits in the command draft and convert the displayed angle to radians once.
#[test]
fn limits_and_angles_reach_the_command_only_on_accept() {
    use egui::accesskit::{Action, ActionData, ActionRequest, Role};
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut app = app();
    app.cmdline("qleader");
    app.cmdline("s");
    let mut h = app_harness(app);
    h.run_steps(8);
    h.get_by_label("Leader Line & Arrow").click();
    h.run_steps(6);
    h.get_by_role_and_label(Role::CheckBox, "No limit").click();
    h.run_steps(4);
    assert_eq!(h.state().qleader_dlg.as_ref().unwrap().draft.max_points, None);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Maximum").accesskit_node().is_disabled());
    h.get_by_role_and_label(Role::CheckBox, "No limit").click();
    h.run_steps(4);
    for (name, value) in [("Maximum", 7.0), ("First segment", 25.125), ("Second segment", 360.0)] {
        let (target_node, target_tree) = h.get_by_role_and_label(Role::SpinButton, name).accesskit_node().locate();
        h.event(egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::SetValue,
            target_node,
            target_tree,
            data: Some(ActionData::NumericValue(value)),
        }));
        h.run_steps(3);
    }
    let draft = &h.state().qleader_dlg.as_ref().unwrap().draft;
    assert_eq!(draft.max_points, Some(7));
    assert_eq!(draft.angles.map(degrees), [25.125, 360.0]);
    assert_eq!(h.state().session.last_used.qleader.max_points, Some(3));
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(h.state().qleader_dlg.is_none());
    assert_eq!(h.state().session.last_used.qleader.max_points, Some(7));
    assert_eq!(h.state().session.last_used.qleader.angles.map(degrees), [25.125, 360.0]);
}

/// Escape cancels Leader Settings even when an untouched number field has keyboard focus and the
/// MemoView has settled onto replays.
#[test]
fn escape_cancels_leader_settings_with_untouched_number_field_focused() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    for field_name in ["Maximum", "First segment", "Second segment"] {
        let mut a = app();
        a.cmdline("qleader");
        a.cmdline("s");
        let mut h = app_harness(a);
        host_steps(&mut h, 8);
        h.get_by_label("Leader Line & Arrow").click();
        host_steps(&mut h, 6);
        h.state_mut().qleader_dlg.as_mut().unwrap().draft.underline = true;
        h.get_by_role_and_label(Role::SpinButton, field_name).focus();
        host_steps(&mut h, 8);
        assert!(h.get_by_role_and_label(Role::SpinButton, field_name).is_focused(), "{field_name} focused");
        h.key_press(egui::Key::Escape);
        host_steps(&mut h, 4);
        assert!(h.state().qleader_dlg.is_none(), "{field_name}: Escape cancels Leader Settings");
        assert!(!h.state().session.last_used.qleader.underline, "{field_name}: draft was discarded");
        assert_eq!(h.state().session.settings_dialog(), None, "{field_name}");
        assert_eq!(
            h.state().session.current_prompt().unwrap().display(),
            "Specify first leader point, or [Settings] <Settings>:",
            "{field_name}: QLEADER resumes at the first point"
        );
    }
}

/// After Enter commits a number field, or after an arrowhead is picked, focus is released so the
/// next Enter confirms OK.
#[test]
fn enter_confirms_ok_after_number_commit_or_arrowhead_pick() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    // 1. Commit Maximum with Enter, then Enter confirms OK.
    let mut a = app();
    a.cmdline("qleader");
    a.cmdline("s");
    let mut h = app_harness(a);
    host_steps(&mut h, 8);
    h.get_by_label("Leader Line & Arrow").click();
    host_steps(&mut h, 6);
    h.get_by_role_and_label(Role::SpinButton, "Maximum").focus();
    host_steps(&mut h, 3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    host_steps(&mut h, 1);
    h.event(egui::Event::Text("6".into()));
    host_steps(&mut h, 2);
    h.key_press(egui::Key::Enter);
    host_steps(&mut h, 4);
    assert!(h.state().qleader_dlg.is_some(), "first Enter commits the number without closing");
    assert_eq!(h.state().qleader_dlg.as_ref().unwrap().draft.max_points, Some(6));
    assert!(!h.get_by_role_and_label(Role::SpinButton, "Maximum").is_focused(), "focus released after commit");
    h.key_press(egui::Key::Enter);
    host_steps(&mut h, 4);
    assert!(h.state().qleader_dlg.is_none(), "second Enter confirms OK");
    assert_eq!(h.state().session.last_used.qleader.max_points, Some(6));

    // 2. Commit First segment with Enter, then Enter confirms OK.
    let mut a = app();
    a.cmdline("qleader");
    a.cmdline("s");
    let mut h = app_harness(a);
    host_steps(&mut h, 8);
    h.get_by_label("Leader Line & Arrow").click();
    host_steps(&mut h, 6);
    h.get_by_role_and_label(Role::SpinButton, "First segment").focus();
    host_steps(&mut h, 3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    host_steps(&mut h, 1);
    h.event(egui::Event::Text("45".into()));
    host_steps(&mut h, 2);
    h.key_press(egui::Key::Enter);
    host_steps(&mut h, 4);
    assert!(h.state().qleader_dlg.is_some(), "first Enter commits First segment without closing");
    assert!(!h.get_by_role_and_label(Role::SpinButton, "First segment").is_focused(), "focus released after commit");
    h.key_press(egui::Key::Enter);
    host_steps(&mut h, 4);
    assert!(h.state().qleader_dlg.is_none(), "second Enter confirms OK");
    assert!((degrees(h.state().session.last_used.qleader.angles[0]) - 45.0).abs() < 1e-6);

    // 3. Pick an arrowhead from the dropdown, then Enter confirms OK.
    let mut a = app();
    a.cmdline("qleader");
    a.cmdline("s");
    let mut h = app_harness(a);
    host_steps(&mut h, 8);
    h.get_by_label("Leader Line & Arrow").click();
    host_steps(&mut h, 6);
    h.get_by_role_and_label(Role::ComboBox, "Arrowhead").click();
    host_steps(&mut h, 4);
    h.get_by_label("Dot").click();
    host_steps(&mut h, 4);
    assert!(h.state().qleader_dlg.is_some(), "picking an arrowhead keeps the dialog open");
    assert!(!h.get_by_role_and_label(Role::ComboBox, "Arrowhead").is_focused(), "focus released after arrowhead pick");
    h.key_press(egui::Key::Enter);
    host_steps(&mut h, 4);
    assert!(h.state().qleader_dlg.is_none(), "Enter after arrowhead pick confirms OK");
    assert_eq!(h.state().session.last_used.qleader.arrowhead.as_deref(), Some("_DOT"));
}

/// Clicking Arrowhead and picking with arrow keys and Enter disarms the wheel on that list so
/// turning the wheel without moving the pointer does not step to another arrowhead.
#[test]
fn wheel_over_arrowhead_after_keyboard_pick_does_not_change_it() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;

    let mut a = app();
    a.cmdline("qleader");
    a.cmdline("s");
    let mut h = app_harness(a);
    host_steps(&mut h, 8);
    h.get_by_label("Leader Line & Arrow").click();
    host_steps(&mut h, 6);

    let arrow_center = h.get_by_role_and_label(Role::ComboBox, "Arrowhead").rect().center();
    h.get_by_role_and_label(Role::ComboBox, "Arrowhead").click();
    host_steps(&mut h, 4);
    h.key_press(egui::Key::ArrowDown);
    host_steps(&mut h, 3);
    h.key_press(egui::Key::Enter);
    host_steps(&mut h, 4);

    let picked = h.state().qleader_dlg.as_ref().unwrap().draft.arrowhead.clone();
    assert!(picked.is_some(), "ArrowDown + Enter picked a non-default arrowhead");
    assert!(!h.get_by_role_and_label(Role::ComboBox, "Arrowhead").is_focused(), "focus released after pick");

    // Turn the wheel down and up without moving the pointer off Arrowhead.
    for dy in [-1.0_f32, 1.0_f32] {
        h.event(egui::Event::PointerMoved(arrow_center));
        host_steps(&mut h, 2);
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, dy),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        host_steps(&mut h, 4);
        assert_eq!(h.state().qleader_dlg.as_ref().unwrap().draft.arrowhead, picked, "wheel (dy={dy}) after keyboard pick must not step Arrowhead");
    }
}
