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

#[test]
fn a_greek_word_with_an_alias_of_its_own_in_each_case_starts_the_routine() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.execute("aliasedit", &json!({ "set": { "ΛΤ": "line", "λτ": "linetype" } })).unwrap();
    s.cmdline(&defun_circle("ΛΤ")).unwrap();
    // The answer the interface is given and the command the engine starts agree.
    assert!(s.lisp_command_beats_alias("λτ"));
    s.cmdline("λτ").unwrap();
    assert_eq!(circles(&s), 1, "c:ΛΤ ran, not an alias of its spelling");
    assert_eq!(s.last_command.as_deref(), Some("ΛΤ"));
    s.execute("aliasedit", &json!({ "clear": true })).unwrap();
}

#[test]
fn repeat_does_not_run_another_drawings_routine_of_the_same_name() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.cmdline(&defun_circle("ls")).unwrap();
    s.cmdline("ls").unwrap();
    // Another drawing that has its own c:ls: Enter does not run it as a repeat.
    s.new_drawing(true);
    s.cmdline(&defun_circle("ls")).unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(circles(&s), 0, "the other drawing's c:ls did not run");
    // Back in the drawing that defined it, Repeat is there again.
    s.active = 0;
    s.cmdline("").unwrap();
    assert_eq!(circles(&s), 2);
}

#[test]
fn a_waiting_routine_does_not_take_repeat_from_a_command_started_meanwhile() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.cmdline("(defun c:ls () (getpoint \"Point: \") (princ))").unwrap();
    s.cmdline("ls").unwrap();
    assert!(s.prompting(), "the routine waits for its point");
    // A person starts LINE while the routine waits.
    s.start("line").unwrap();
    assert_eq!(s.last_command.as_deref(), Some("line"));
    let routine_prompt = s.prompt_text();
    // The routine takes the next point and ends, leaving LINE's prompt: Repeat stays with the
    // newer command.
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(1.0, 1.0))).unwrap();
    assert_ne!(s.prompt_text(), routine_prompt, "the routine took the point and ended");
    assert!(s.prompt_text().contains("LINE"), "{}", s.prompt_text());
    assert_eq!(s.last_command.as_deref(), Some("line"));
}

#[test]
fn a_transparent_command_at_a_routines_prompt_leaves_repeat_with_the_routine() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.cmdline("(defun c:ls () (getpoint \"Point: \") (princ))").unwrap();
    s.cmdline("ls").unwrap();
    s.start("'zoom").unwrap();
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(1.0, 1.0))).unwrap();
    assert_eq!(s.last_command.as_deref(), Some("ls"));
}

/// A routine that waits for a point and then runs a command of its own.
fn defun_wait_then_circle(name: &str) -> String {
    format!("(defun c:{name} () (setq p (getpoint \"Point: \")) (command \"_.CIRCLE\" p 5) (princ))")
}

#[test]
fn a_transparent_spec_command_started_while_a_routine_waits_leaves_repeat_with_the_routine() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.cmdline(&defun_wait_then_circle("ls")).unwrap();
    s.cmdline("ls").unwrap();
    // A toolbar's Zoom Extents starts the command without an apostrophe.
    s.start("zoom.extents").unwrap();
    assert_eq!(s.last_command.as_deref(), Some("zoom.extents"));
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(1.0, 1.0))).unwrap();
    assert_eq!(circles(&s), 1, "the routine ran its own CIRCLE");
    assert_eq!(s.last_command.as_deref(), Some("ls"), "not the CIRCLE the routine ran");
}

#[test]
fn a_newer_command_stays_the_repeat_after_the_routine_runs_commands_of_its_own() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.cmdline(&defun_wait_then_circle("ls")).unwrap();
    s.cmdline("ls").unwrap();
    // A command with no prompt ends at once: the routine's own CIRCLE then starts and ends after it.
    s.start("selectall").unwrap();
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(1.0, 1.0))).unwrap();
    assert_eq!(circles(&s), 1, "the routine ran its own CIRCLE");
    assert_eq!(s.last_command.as_deref(), Some("selectall"), "the command the person started, not the routine's CIRCLE");
}

#[test]
fn repeat_after_the_routine_is_undefined_does_not_run_the_alias() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.cmdline(&defun_circle("ls")).unwrap();
    s.cmdline("ls").unwrap();
    assert_eq!(s.repeat_command(), Some("ls"));
    s.cmdline("(setq c:ls nil)").unwrap();
    assert_eq!(s.repeat_command(), None, "ls is the alias of LIST again, not what was repeated");
}

#[test]
fn a_command_that_refuses_to_start_does_not_take_repeat_from_a_waiting_routine() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.cmdline(&defun_wait_then_circle("ls")).unwrap();
    s.cmdline("ls").unwrap();
    // Nothing is selected, so VERTEXEDIT does not start.
    assert!(s.start("vertexedit").is_err());
    s.input(cadcraft_engine::Input::Point(cadcraft_engine::geom::Vec2::new(1.0, 1.0))).unwrap();
    assert_eq!(circles(&s), 1, "the routine ran its own CIRCLE");
    assert_eq!(s.last_command.as_deref(), Some("ls"));
}

#[test]
fn a_command_that_ends_a_waiting_routine_keeps_repeat() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.execute("new", &json!({})).unwrap();
    s.cmdline("(defun c:ls () (getpoint \"Point: \") (princ))").unwrap();
    s.cmdline("ls").unwrap();
    // Switching drawings ends the routine as the command runs.
    s.start("document.next").unwrap();
    assert!(!s.prompting(), "the routine ended");
    assert_eq!(s.last_command.as_deref(), Some("document.next"));
}

#[test]
fn repeat_is_declined_while_a_routine_runs_between_frames() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.cmdline("LINE 0,0 10,10 ").unwrap();
    // E is also the alias of ERASE. The loop is long enough to need more than one frame.
    s.cmdline("(defun c:e () (setq i 0) (while (< i 400000) (setq i (1+ i))) (princ))").unwrap();
    s.cmdline("e").unwrap();
    assert!(s.lisp_busy(), "the routine gave the interface a frame");
    let line = s.doc().unwrap().model.handles()[0];
    s.set_selection(vec![line]);
    assert_eq!(s.repeat_command(), None);
    s.input(cadcraft_engine::Input::Enter).unwrap();
    assert_eq!(lines(&s), 1, "Enter did not run ERASE");
    s.lisp_run_until_input();
    assert_eq!(s.repeat_command(), Some("e"));
}

#[test]
fn a_routines_own_command_is_not_offered_while_it_runs_between_frames() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    // The routine draws a circle, then loops for more than a frame: `last_command` is CIRCLE.
    let looping = "(command \"_.CIRCLE\" '(0 0) 5) (setq i 0) (while (< i 400000) (setq i (1+ i)))";
    s.cmdline(&format!("(defun c:e () {looping} (princ))")).unwrap();
    for (run, after) in [("e".to_string(), "e"), (format!("(progn {looping})"), "circle")] {
        s.cmdline(&run).unwrap();
        assert!(s.lisp_busy(), "the run gave the interface a frame");
        assert_eq!(s.repeat_command(), None, "{run}");
        s.input(cadcraft_engine::Input::Enter).unwrap();
        assert!(s.running.is_none(), "Enter started nothing: {}", s.prompt_text());
        s.lisp_run_until_input();
        assert_eq!(s.repeat_command(), Some(after), "{run}");
    }
    // A command a person starts meanwhile is offered.
    s.cmdline("e").unwrap();
    assert!(s.lisp_busy());
    // LINE is left at its prompt: Escape would stop the routine too.
    s.start("line").unwrap();
    assert!(s.lisp_busy(), "the routine still runs");
    assert_eq!(s.repeat_command(), Some("line"));
}

#[test]
fn a_prefix_on_a_greek_word_still_asks_for_the_command_not_the_routine() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Session::new();
    s.execute("aliasedit", &json!({ "set": { "ΛΤ": "linetype" } })).unwrap();
    s.cmdline(&defun_circle("ΛΤ")).unwrap();
    for typed in [".λτ", "-λτ"] {
        s.last_command = None;
        let _ = s.start(typed);
        assert_eq!(circles(&s), 0, "{typed} ran the routine");
        assert_eq!(s.last_command.as_deref(), Some("linetype"), "{typed}");
        s.cancel();
    }
    s.start("λτ").unwrap();
    assert_eq!(circles(&s), 1, "the bare word still runs c:ΛΤ");
    s.execute("aliasedit", &json!({ "clear": true })).unwrap();
}

#[test]
fn an_empty_line_of_a_script_a_routine_starts_still_repeats() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let file = std::env::temp_dir().join(format!("cadcraft-repeat-{}.scr", std::process::id()));
    std::fs::write(&file, "circle 0,0 5\n\n20,0 5\n").unwrap();
    let path = file.to_string_lossy().replace('\\', "/");
    let mut s = Session::new();
    s.cmdline(&format!("(command \"_.SCRIPT\" \"{path}\")")).unwrap();
    s.lisp_run_until_input();
    std::fs::remove_file(&file).unwrap();
    assert_eq!(circles(&s), 2, "the empty line repeated CIRCLE");
}
