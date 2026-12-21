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
    assert_eq!(repeat, ("Repeat LS".to_string(), "ls".to_string(), true));
    // The row starts the routine again.
    app.start(&repeat.1);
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
