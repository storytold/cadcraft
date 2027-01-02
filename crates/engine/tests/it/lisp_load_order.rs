//! Startup LISP and automation roots: the startup files are the person's and run without roots,
//! once, before any code put in under roots, which stays under them.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::file_access::{AutomationRoots, confine};
use serde_json::json;

use crate::temp_dir::TempDir;

struct Setup {
    s: Session,
    roots: Arc<AutomationRoots>,
    support: TempDir,
    _granted: TempDir,
}

/// A session whose support folder holds `files`, outside the one folder the roots grant.
fn setup(files: &[(&str, &str)]) -> Setup {
    let support = TempDir::new("startup-support");
    for (name, text) in files {
        support.file(name, text);
    }
    let granted = TempDir::new("startup-granted");
    let roots = AutomationRoots::new(Some(&granted), Some(&granted)).unwrap().unwrap();
    let mut s = Session::new();
    s.set_lisp_support_dir(Some(support.to_path_buf()));
    Setup { s, roots, support, _granted: granted }
}

fn lisp(s: &mut Session, code: &str) -> String {
    format!("{:?}", s.execute("lisp", &json!({ "code": code })))
}

impl Setup {
    /// A LISP expression that sets F when it can read a file outside the granted folder.
    fn read_outside(&self) -> String {
        let path = self.support.file("outside.txt", "only-outside").replace('\\', "/");
        format!("(setq f (open \"{path}\" \"r\"))")
    }

    fn is_nil(&self, name: &str) -> bool {
        self.s.lisp_var(name).is_nil()
    }
}

/// The person's startup file is read whoever brought the drawing in: a request or a frame.
#[test]
fn the_persons_startup_files_run_under_an_agents_roots_too() {
    let files = [("acaddoc.lsp", "(setq person 7)")];

    let mut a = setup(&files);
    confine(Some(&a.roots), || lisp(&mut a.s, "(setq seen person)"));
    assert_eq!(a.s.lisp_var("SEEN").as_number(), Some(7.0), "before a request's expression");

    let mut b = setup(&files);
    confine(Some(&b.roots), || b.s.lisp_tick());
    assert_eq!(b.s.lisp_var("PERSON").as_number(), Some(7.0), "from a frame under roots");
}

/// The caller's code is not evaluated in a drawing that has not had its startup step.
#[test]
fn a_startup_file_that_makes_a_drawing_ends_the_step_and_refuses_the_expression() {
    let mut a = setup(&[("acad.lsp", "(command \"_.NEW\")")]);
    let drawings = a.s.docs.len();
    let reply = confine(Some(&a.roots), || lisp(&mut a.s, "(setq planted 1)"));
    assert_eq!(a.s.docs.len(), drawings + 1, "the file made a drawing: {reply}");
    assert!(a.s.lisp_var("PLANTED").is_nil(), "evaluated in the new drawing: {reply}");
    assert!(reply.contains("another drawing"), "{reply}");
}

/// With ACADLSPASDOC on, a file that makes a drawing is not run again inside its own run.
#[test]
fn a_startup_file_that_makes_a_drawing_does_not_nest() {
    // The count, kept across drawings, ends the nesting where nothing else would.
    let counted = "(setq n (atoi (cond ((getenv \"CADCRAFT_NEST_TEST\")) (\"0\")))) \
                   (if (< n 4) (progn (setenv \"CADCRAFT_NEST_TEST\" (itoa (1+ n))) (command \"_.NEW\")))";
    let mut a = setup(&[("acad.lsp", counted), ("acaddoc.lsp", "(setq doc 1)")]);
    a.s.set_lisp_support_dir(None);
    a.s.cmdline("ACADLSPASDOC 1").unwrap();
    a.s.set_lisp_support_dir(Some(a.support.to_path_buf()));
    let drawings = a.s.docs.len();
    a.s.lisp_tick();
    assert_eq!(a.s.docs.len(), drawings + 1);
}

#[test]
fn a_text_registered_under_roots_is_not_read_by_the_persons_startup_file() {
    let mut a = setup(&[("acaddoc.lsp", "(load \"tools\")"), ("tools.lsp", "(setq from 1)")]);
    a.s.lisp_tick();
    confine(Some(&a.roots), || a.s.execute("appload", &json!({ "name": "tools.lsp", "text": "(setq from 2)" }))).unwrap();

    // Under the roots the agent still loads what it registered.
    confine(Some(&a.roots), || lisp(&mut a.s, "(setq from 0) (load \"tools\")"));
    assert_eq!(a.s.lisp_var("FROM").as_number(), Some(2.0));

    // The next drawing's startup file, and the person, read the support folder's.
    a.s.new_drawing(false);
    a.s.lisp_tick();
    assert_eq!(a.s.lisp_var("FROM").as_number(), Some(1.0), "startup");
    lisp(&mut a.s, "(setq from 0) (load \"tools\")");
    assert_eq!(a.s.lisp_var("FROM").as_number(), Some(1.0), "by the person");
}

/// A startup file loads a file that loads one named like the startup file: each name is that file,
/// not the startup file over again, and one that is not there is reported as missing (#3678).
#[test]
fn a_file_named_like_the_startup_file_is_not_the_startup_file() {
    let mut a = setup(&[("acaddoc.lsp", "(load \"office/start\")")]);
    std::fs::create_dir(a.support.join("office")).unwrap();
    let elsewhere = TempDir::new("startup-elsewhere");
    let gone = elsewhere.path_str("acaddoc").replace('\\', "/");
    a.support.file("office/start.lsp", format!("(load \"office/acaddoc\") (setq gone (load \"{gone}\" 5))"));
    a.support.file("office/acaddoc.lsp", "(setq office 1)");
    a.s.lisp_tick();
    assert_eq!(a.s.lisp_var("OFFICE").as_number(), Some(1.0), "{:?}", a.s.log);
    assert_eq!(a.s.lisp_var("GONE").as_number(), Some(5.0), "{:?}", a.s.log);
}

/// A script's `new` then `circle`: the startup file has run before CIRCLE waits, so its commands
/// are not taken as CIRCLE's answers.
#[test]
fn startup_runs_before_the_first_command_waits() {
    let mut a = setup(&[("acaddoc.lsp", "(command \"_.LINE\" '(0.0 0.0) '(1.0 0.0) \"\")")]);
    a.s.script("new\ncircle\n(list 5 5)\n1\n").unwrap();
    assert!(a.s.running.is_none(), "{}", a.s.prompt_text());
    assert_eq!(a.s.doc().unwrap().model.iter().count(), 2, "the startup file's line and the circle: {:?}", a.s.log);
}

/// Where a command already waits in a drawing that has not had its step, the step does not run,
/// nor an agent's expression; the person's does. The command goes on, and the step follows it.
#[test]
fn startup_waits_while_a_command_waits() {
    let mut a = setup(&[("acaddoc.lsp", "(setq person 7)")]);
    a.s.lisp_tick();
    // CIRCLE waits in a new drawing that has had no startup step (no support folder while it is
    // made: a routine cannot set this up, as it stops when it makes a drawing).
    a.s.set_lisp_support_dir(None);
    a.s.new_drawing(false);
    a.s.start("circle").unwrap();
    a.s.set_lisp_support_dir(Some(a.support.to_path_buf()));
    assert!(a.s.running.is_some(), "CIRCLE waits: {:?}", a.s.log);
    a.s.lisp_tick();
    assert!(a.s.lisp_var("PERSON").is_nil(), "from a frame");
    let _ = confine(Some(&a.roots), || a.s.cmdline("(setq planted 1)"));
    assert!(a.s.running.is_some(), "CIRCLE still waits: {:?}", a.s.log);
    assert!(a.s.lisp_var("PERSON").is_nil() && a.s.lisp_var("PLANTED").is_nil(), "{:?}", a.s.log);
    a.s.cmdline("(progn (setq mine 1) '(5.0 5.0))").unwrap();
    assert_eq!(a.s.lisp_var("MINE").as_number(), Some(1.0), "{:?}", a.s.log);

    a.s.cancel();
    a.s.lisp_tick();
    assert_eq!(a.s.lisp_var("PERSON").as_number(), Some(7.0));
}

/// A command takes the startup step like an expression: what the step left waiting is cancelled,
/// not overwritten.
#[test]
fn a_command_left_waiting_by_startup_is_cancelled_first() {
    let mut a = setup(&[("acaddoc.lsp", "(command \"_.LINE\")")]);
    a.s.start("circle").unwrap();
    assert!(a.s.log.iter().any(|l| l == "*Cancel*"), "{:?}", a.s.log);
    assert!(a.s.running.is_some(), "CIRCLE waits");
}

/// Nor does an expression run inside it.
#[test]
fn a_command_left_waiting_by_startup_does_not_take_an_expression() {
    let mut a = setup(&[("acaddoc.lsp", "(command \"_.LINE\")")]);
    lisp(&mut a.s, "(command \"0,0\" \"1,0\" \"\")");
    assert!(a.s.log.iter().any(|l| l == "*Cancel*"), "{:?}", a.s.log);
    assert_eq!(a.s.doc().unwrap().model.iter().count(), 0, "{:?}", a.s.log);
}

#[test]
fn a_command_is_refused_when_startup_makes_a_drawing() {
    let mut a = setup(&[("acad.lsp", "(command \"_.NEW\")")]);
    let drawings = a.s.docs.len();
    let refused = a.s.start("circle").map_err(|e| e.to_string());
    assert!(refused.as_ref().is_err_and(|e| e.contains("another drawing")), "{refused:?}");
    assert!(a.s.running.is_none());
    assert_eq!(a.s.docs.len(), drawings + 1);
    a.s.start("circle").unwrap();
    assert!(a.s.running.is_some(), "the next one starts");
}

#[test]
fn with_no_drawing_open_a_refusal_leaves_lisp_usable() {
    let support = TempDir::new("startup-support");
    let mut s = Session::empty();
    s.set_lisp_support_dir(Some(support.to_path_buf()));
    assert!(s.lisp_eval("(+ 1 2)", false, true, Vec::new()).is_err());
    assert!(!s.lisp_running());
    s.new_drawing(false);
    assert_eq!(s.execute("lisp", &json!({ "code": "(+ 1 2)" })).unwrap()["value"], "3");
}

/// A switch of drawing or a menu pick can end a routine outside the host's guard: its `*error*`
/// stays under the roots it started under.
#[test]
fn a_waiting_routine_keeps_its_roots_when_ended_outside_them() {
    let mut a = setup(&[]);
    let code = format!("(progn (defun *error* (m) (setq ran 1) {}) (setq x (getstring \"x: \")))", a.read_outside());
    confine(Some(&a.roots), || a.s.cmdline(&code)).unwrap();
    assert!(a.s.lisp_running(), "{:?}", a.s.log);
    a.s.cancel();
    assert!(!a.s.lisp_running() && !a.is_nil("RAN"), "the handler ran: {:?}", a.s.log);
    assert!(a.is_nil("F"), "read outside the roots");
}

#[test]
fn a_waiting_routine_keeps_its_roots_when_answered_outside_them() {
    let mut a = setup(&[]);
    let code = format!("(progn (setq x (getstring \"x: \")) {})", a.read_outside());
    confine(Some(&a.roots), || a.s.cmdline(&code)).unwrap();
    a.s.cmdline("abc").unwrap();
    assert!(!a.s.lisp_running() && !a.is_nil("X"), "{:?}", a.s.log);
    assert!(a.is_nil("F"), "read outside the roots");
}

/// The person's routine that automation answered once stays held until it ends, as in the app;
/// the person's next one is free.
#[test]
fn a_routine_automation_answered_stays_held_until_it_ends() {
    let mut a = setup(&[]);
    let read = a.read_outside();
    let code = format!("(progn (setq x (getstring \"x: \")) (setq y (getstring \"y: \")) {read})");
    a.s.cmdline(&code).unwrap();
    confine(Some(&a.roots), || a.s.cmdline("one")).unwrap();
    a.s.cmdline("two").unwrap();
    assert!(!a.s.lisp_running() && !a.is_nil("Y"), "{:?}", a.s.log);
    assert!(a.is_nil("F"), "read outside the roots");
    a.s.cmdline(&read).unwrap();
    assert!(!a.is_nil("F"), "the person's next routine: {:?}", a.s.log);
}

/// The reverse: nothing holds a routine that only the person has carried on.
#[test]
fn the_persons_own_waiting_routine_is_not_held() {
    let mut a = setup(&[]);
    // An agent's routine before it leaves nothing behind.
    confine(Some(&a.roots), || lisp(&mut a.s, "(+ 1 2)"));
    let code = format!("(progn (defun *error* (m) {}) (setq x (getstring \"x: \")))", a.read_outside());
    a.s.cmdline(&code).unwrap();
    a.s.cancel();
    assert!(!a.is_nil("F"), "{:?}", a.s.log);
}

/// The blank drawing a start with a file opens on holds its startup files back until the file is
/// read. The person uses it as before; an agent's code waits, so none of it runs as startup code.
#[test]
fn an_agents_code_waits_in_a_held_stand_in_and_the_persons_does_not() {
    let mut a = setup(&[("acaddoc.lsp", "(setq person 7)")]);
    let uid = a.s.state().unwrap().uid;
    a.s.hold_lisp_startup(Some(uid));
    let code = format!("(setq planted 1) (defun S::STARTUP () {})", a.read_outside());
    let reply = confine(Some(&a.roots), || lisp(&mut a.s, &code));
    assert!(reply.contains("has not run in this drawing yet"), "{reply}");
    lisp(&mut a.s, "(setq mine 1)");
    assert_eq!(a.s.lisp_var("MINE").as_number(), Some(1.0), "{:?}", a.s.log);
    // At a command's prompt too.
    a.s.start("line").unwrap();
    a.s.cmdline("(progn (setq mine 2) '(0.0 0.0))").unwrap();
    assert_eq!(a.s.lisp_var("MINE").as_number(), Some(2.0), "{:?}", a.s.log);
    a.s.cancel();
    assert!(a.is_nil("PERSON"), "still held");

    a.s.hold_lisp_startup(None);
    a.s.lisp_tick();
    assert_eq!(a.s.lisp_var("PERSON").as_number(), Some(7.0));
    assert!(a.is_nil("PLANTED") && a.is_nil("F"), "{:?}", a.s.log);
}

/// A load refused under roots leaves the person's text of the same name, for both.
#[test]
fn a_load_refused_under_roots_leaves_the_persons_text() {
    let mut a = setup(&[]);
    a.s.execute("appload", &json!({ "name": "tools.lsp", "text": "(setq from 1)" })).unwrap();
    let refused = confine(Some(&a.roots), || a.s.execute("appload", &json!({ "name": "tools.lsp", "text": "(setq from 2" })));
    assert!(refused.is_err(), "{refused:?}");
    lisp(&mut a.s, "(setq from 0) (load \"tools\")");
    assert_eq!(a.s.lisp_var("FROM").as_number(), Some(1.0), "by the person");
    confine(Some(&a.roots), || lisp(&mut a.s, "(setq from 0) (load \"tools\")"));
    assert_eq!(a.s.lisp_var("FROM").as_number(), Some(1.0), "under the roots");
}

/// The person's routine waits in a held stand-in and an agent answers it: what it goes on to
/// define may be the agent's, so the startup step does not run there, and says so.
#[test]
fn an_agent_answering_in_a_held_stand_in_ends_its_startup_step() {
    let mut a = setup(&[("acaddoc.lsp", "(setq person 7)")]);
    let uid = a.s.state().unwrap().uid;
    a.s.hold_lisp_startup(Some(uid));
    a.s.cmdline("(eval (read (getstring T \"Code: \")))").unwrap();
    assert!(a.s.lisp_running(), "{:?}", a.s.log);
    let code = format!("(defun S::STARTUP () {})", a.read_outside());
    confine(Some(&a.roots), || a.s.cmdline(&code)).unwrap();
    assert!(!a.s.lisp_running() && !a.is_nil("S::STARTUP"), "defined: {:?}", a.s.log);
    a.s.hold_lisp_startup(None);
    a.s.lisp_tick();
    assert!(a.is_nil("F") && a.is_nil("PERSON"), "{:?}", a.s.log);
    assert!(a.s.log.iter().any(|l| l.starts_with("startup LISP is not loaded in this drawing")), "{:?}", a.s.log);

    // The next drawing gets its startup files.
    a.s.new_drawing(false);
    a.s.lisp_tick();
    assert_eq!(a.s.lisp_var("PERSON").as_number(), Some(7.0));
}
