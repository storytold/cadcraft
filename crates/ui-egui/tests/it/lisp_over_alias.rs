//! A command the drawing's LISP defines beats an alias of its name in the app too (#4193): LT is
//! the alias of LINETYPE, which opens the Linetype manager, but a routine's `c:lt` runs when one
//! is defined. A built-in command's own name keeps the interface's behaviour.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_ui_egui::menus::Entry;
use cadcraft_ui_egui::{CadApp, Services, context_menu};

fn circles(app: &CadApp) -> usize {
    app.session.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Circle(_))).count()
}

#[test]
fn a_lisp_command_runs_before_the_dialog_its_alias_opens() {
    let mut app = CadApp::new(Session::new(), Services::default());
    // Without a definition, LT is LINETYPE: the interface takes it, so nothing is drawn.
    app.cmdline("lt");
    assert_eq!(circles(&app), 0);
    app.session.cmdline("(defun c:lt () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    app.cmdline("lt");
    assert_eq!(circles(&app), 1, "c:lt ran");
    app.cmdline("LT");
    assert_eq!(circles(&app), 2, "in any case");
}

#[test]
fn starting_a_command_by_name_again_runs_the_lisp_command_too() {
    // The right-click Repeat starts `last_command` through `CadApp::start`, which skips the
    // command line: it must apply the same rule.
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.cmdline("(defun c:lt () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    app.start("lt");
    assert_eq!(circles(&app), 1, "c:lt ran");
}

#[test]
fn the_idle_menu_repeats_an_alias_named_lisp_command() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.cmdline("(defun c:ls () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    app.cmdline("ls");
    assert_eq!(circles(&app), 1);
    let repeat = context_menu::entries(&app)
        .into_iter()
        .flatten()
        .find_map(|e| match e {
            Entry::Item { label, id, enabled, .. } if label.starts_with("Repeat") => Some((label, id, enabled)),
            _ => None,
        })
        .expect("a Repeat row");
    assert_eq!((repeat.0.as_str(), repeat.2), ("Repeat LS", true));
    // The row starts the routine again.
    context_menu::choose(&mut app, &repeat.1);
    assert_eq!(circles(&app), 2);
}

#[test]
fn a_greek_word_in_another_case_runs_the_lisp_command_not_the_dialog() {
    let _one = crate::alias_dialog::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.execute("aliasedit", &serde_json::json!({ "set": { "ΛΤ": "linetype" } })).unwrap();
    app.session.cmdline("(defun c:ΛΤ () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    app.cmdline("λτ");
    assert_eq!(circles(&app), 1, "c:ΛΤ ran");
    app.session.execute("aliasedit", &serde_json::json!({ "clear": true })).unwrap();
}

#[test]
fn the_repeat_row_of_a_routine_named_like_a_menu_id_runs_that_routine() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.cmdline("(defun c:type:line () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    app.cmdline("type:line");
    assert_eq!(circles(&app), 1);
    let id = context_menu::entries(&app)
        .into_iter()
        .flatten()
        .find_map(|e| match e {
            Entry::Item { label, id, .. } if label.starts_with("Repeat") => Some(id),
            _ => None,
        })
        .expect("a Repeat row");
    context_menu::choose(&mut app, &id);
    assert_eq!(circles(&app), 2, "the routine again, not LINE");
}

#[test]
fn an_exact_ui_command_name_is_not_ceded_to_a_routine_of_that_name() {
    // `ui.quit` is the app's own command, not an alias: a loaded c:ui.quit does not take it, so a
    // typed quit still reaches the desktop handler (and its unsaved-drawing prompt).
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.cmdline("(defun c:ui.quit () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    assert!(app.session.lisp_commands().iter().any(|c| c.eq_ignore_ascii_case("ui.quit")));
    app.cmdline("ui.quit");
    assert_eq!(circles(&app), 0, "the routine did not run");
    assert!(app.quit_requested, "the quit reached its handler");
}

#[test]
fn a_ui_command_missing_from_the_command_table_is_not_ceded_either() {
    // `ui.toggle.palettes` is dispatched by the app (a toolbar button) though the UI command table
    // does not list it: every `ui.` name is the app's own.
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.cmdline("(defun c:ui.toggle.palettes () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    assert!(app.session.lisp_commands().iter().any(|c| c.eq_ignore_ascii_case("ui.toggle.palettes")));
    app.start("ui.toggle.palettes");
    assert_eq!(circles(&app), 0, "the routine did not run");
}

#[test]
fn textscr_which_only_the_app_handles_is_not_ceded_to_a_routine() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.cmdline("(defun c:textscr () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    app.start("textscr");
    assert_eq!(circles(&app), 0, "the routine did not run");
}

#[test]
fn typed_textscr_is_not_ceded_to_a_routine_either() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.cmdline("(defun c:textscr () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    app.cmdline("textscr");
    assert_eq!(circles(&app), 0, "the routine did not run");
}

#[test]
fn textscr_in_capitals_is_not_ceded_to_a_routine() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.cmdline("(defun c:textscr () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    app.start("TEXTSCR");
    assert_eq!(circles(&app), 0, "the routine did not run");
}

#[test]
fn the_repeat_row_of_a_routine_named_like_an_app_command_runs_the_routine() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.cmdline("(defun c:ui.quit () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    // The underscore spelling runs the routine; the app's own `ui.quit` is the name without it.
    app.cmdline("_ui.quit");
    assert_eq!(circles(&app), 1);
    let id = context_menu::entries(&app)
        .into_iter()
        .flatten()
        .find_map(|e| match e {
            Entry::Item { label, id, .. } if label.starts_with("Repeat") => Some(id),
            _ => None,
        })
        .expect("a Repeat row");
    context_menu::choose(&mut app, &id);
    assert_eq!(circles(&app), 2, "the routine again");
    assert!(!app.quit_requested, "the app did not quit");
}

#[test]
fn an_unknown_ui_name_does_not_run_a_routine_of_that_name() {
    let mut app = CadApp::new(Session::new(), Services::default());
    app.session.cmdline("(defun c:ui.foo () (command \"_.CIRCLE\" '(0 0) 5) (princ))").unwrap();
    app.cmdline("ui.foo");
    app.start("ui.foo");
    assert_eq!(circles(&app), 0, "the name stays with the app");
    // The underscore spelling asks for the routine.
    app.cmdline("_ui.foo");
    assert_eq!(circles(&app), 1);
}
