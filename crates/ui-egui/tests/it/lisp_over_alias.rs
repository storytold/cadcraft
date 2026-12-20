//! A command the drawing's LISP defines beats an alias of its name in the app too (#4193): LT is
//! the alias of LINETYPE, which opens the Linetype manager, but a routine's `c:lt` runs when one
//! is defined. A built-in command's own name keeps the interface's behaviour.

use cadcraft_engine::Session;
use cadcraft_engine::doc::EntityKind;
use cadcraft_ui_egui::{CadApp, Services};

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
