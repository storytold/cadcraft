//! A command the drawing's LISP defines (`(defun c:NAME …)`) beats an alias of the same name, the
//! built-in set's or the user's (#4193). A built-in command's own name still starts the built-in
//! command, and a leading `.` names it. The user's aliases are process-wide, so these tests take
//! the one lock.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::resolve_alias;
use cadcraft_engine::doc::EntityKind;
use serde_json::json;

use crate::ONE_AT_A_TIME;

fn circles(s: &Session) -> usize {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Circle(_))).count()
}

fn lines(s: &Session) -> usize {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count()
}

/// `(defun c:NAME …)`, a routine that draws one circle.
fn defun_circle(name: &str) -> String {
    format!("(defun c:{name} () (command \"_.CIRCLE\" '(0 0) 5) (princ))")
}

#[test]
fn a_lisp_command_beats_a_built_in_alias_defined_before_or_after_the_first_use() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // LS is the built-in alias of LIST, which asks what to list.
    assert_eq!(resolve_alias("ls"), "list");
    // Defined before the name is typed.
    let mut s = Session::new();
    s.cmdline(&defun_circle("ls")).unwrap();
    s.cmdline("ls").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(circles(&s), 1, "c:ls ran, not LIST");
    // Defined after the alias was used: LIST runs first, then the definition takes over.
    let mut s = Session::new();
    s.cmdline("LS").unwrap();
    assert!(s.running.is_some(), "LIST is waiting for objects");
    s.cancel();
    s.cmdline(&defun_circle("ls")).unwrap();
    s.cmdline("LS").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(circles(&s), 1);
}

#[test]
fn a_lisp_command_beats_a_user_alias() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.execute("aliasedit", &json!({ "set": { "zzl": "line" } })).unwrap();
    assert_eq!(resolve_alias("zzl"), "line");
    s.cmdline("zzl").unwrap();
    assert!(s.running.is_some(), "the alias starts LINE");
    s.cancel();
    s.cmdline(&defun_circle("zzl")).unwrap();
    s.cmdline("zzl").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!((circles(&s), lines(&s)), (1, 0));
    s.execute("aliasedit", &json!({ "clear": true })).unwrap();
}

#[test]
fn a_built_in_command_name_and_a_dot_prefix_still_start_the_built_in_command() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    // A routine that draws a line, under the names of CIRCLE and of the alias LS.
    for name in ["circle", "ls"] {
        s.cmdline(&format!("(defun c:{name} () (command \"_.LINE\" '(0 0) '(1 0) \"\") (princ))")).unwrap();
    }
    s.cmdline("circle").unwrap();
    assert!(s.running.is_some(), "CIRCLE asks for its centre: {}", s.prompt_text());
    s.cancel();
    s.cmdline(".ls").unwrap();
    assert!(s.running.is_some(), "a leading period names the built-in alias target: {}", s.prompt_text());
    s.cancel();
    assert_eq!(lines(&s), 0, "no c: routine ran");
    s.cmdline("ls").unwrap();
    assert_eq!(lines(&s), 1, "plain ls is the routine");
}

#[test]
fn repeating_an_alias_named_routine_runs_the_routine_again() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.cmdline(&defun_circle("ls")).unwrap();
    s.cmdline("ls").unwrap();
    assert_eq!(s.last_command.as_deref(), Some("ls"), "the CIRCLE the routine ran is not what repeats");
    // Enter on an empty line.
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(circles(&s), 2, "c:ls ran again");
}

#[test]
fn a_routine_that_waits_for_a_point_repeats_as_itself_once_it_ends() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.cmdline("(defun c:ls () (command \"_.CIRCLE\" (getpoint \"Centre: \") 5) (princ))").unwrap();
    s.cmdline("ls").unwrap();
    assert!(s.running.is_some() || s.prompting(), "the routine waits for its point");
    s.cmdline("1,1").unwrap();
    assert_eq!(circles(&s), 1);
    assert_eq!(s.last_command.as_deref(), Some("ls"));
}

#[test]
fn a_greek_word_in_another_case_has_the_precedence_the_engine_gives_it() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.execute("aliasedit", &json!({ "set": { "ΛΤ": "linetype" } })).unwrap();
    s.cmdline(&defun_circle("ΛΤ")).unwrap();
    // The interface asks this before it routes the typed word to a dialog.
    assert!(s.lisp_command_beats_alias("λτ"));
    assert!(s.lisp_command_beats_alias("ΛΤ"));
    s.cmdline("λτ").unwrap();
    assert_eq!(circles(&s), 1, "c:ΛΤ ran, not LINETYPE");
    s.execute("aliasedit", &json!({ "clear": true })).unwrap();
}

#[test]
fn a_later_routine_does_not_bring_an_earlier_command_name_back() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.cmdline(&defun_circle("ls")).unwrap();
    s.cmdline("ls").unwrap();
    s.cmdline("line").unwrap();
    s.cancel();
    assert_eq!(s.last_command.as_deref(), Some("line"));
    // A typed expression is a routine too; its end must not put `ls` back.
    s.cmdline("(setq a 1)").unwrap();
    assert_eq!(s.last_command.as_deref(), Some("line"));
}
