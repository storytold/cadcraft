//! Under automation roots LISP `getenv` answers only what `setenv` set under them in that session
//! (#3874): it fell back to the process's variables, tokens included. No value of the process
//! leaves the interpreter here: `(null (getenv …))` says only whether one came back.
//! `PATH` stands for any variable of the process; the test checks that it is set.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::file_access::{AutomationRoots, confine};
use serde_json::json;

use crate::temp_dir::TempDir;

/// Run `code` with `roots` in force (`None`: without any): its value as LISP prints it, or the
/// routine's error.
fn eval(s: &mut Session, roots: Option<&Arc<AutomationRoots>>, code: &str) -> Result<String, String> {
    let r = confine(roots, || s.execute("lisp", &json!({ "code": code }))).map_err(|e| e.to_string())?;
    match r["value"].as_str() {
        Some(value) => Ok(value.to_string()),
        None => Err(r["error"].as_str().unwrap_or_default().to_string()),
    }
}

/// Roots that read and write `dir`.
fn roots(dir: &TempDir) -> Arc<AutomationRoots> {
    AutomationRoots::new(Some(dir), Some(dir)).unwrap().unwrap()
}

#[test]
fn any_roots_hide_the_process_variables() {
    assert!(std::env::var_os("PATH").is_some(), "the test needs a variable of the process");
    let dir = TempDir::new("getenv-roots");
    for (name, roots) in [
        ("both", roots(&dir)),
        ("read root only", AutomationRoots::new(Some(&dir), None).unwrap().unwrap()),
        ("write root only", AutomationRoots::new(None, Some(&dir)).unwrap().unwrap()),
        ("roots that grant nothing", AutomationRoots::none()),
    ] {
        let mut s = Session::new();
        assert_eq!(eval(&mut s, Some(&roots), "(null (getenv \"PATH\"))").unwrap(), "T", "{name}");
        // Typed at the command line.
        confine(Some(&roots), || s.cmdline("(null (getenv \"PATH\"))")).unwrap();
        assert_eq!(s.log.last().map(String::as_str), Some("T"), "{name}, typed");
    }
}

#[test]
fn setenv_under_roots_stays_in_its_session() {
    let dir = TempDir::new("getenv-sessions");
    let r = roots(&dir);
    let (mut first, mut second) = (Session::new(), Session::new());
    eval(&mut first, Some(&r), "(setenv \"Cc3874Confined\" \"first\")").unwrap();
    assert_eq!(eval(&mut first, Some(&r), "(getenv \"CC3874CONFINED\")").unwrap(), "\"first\"", "names ignore case");
    first.new_drawing(false);
    assert_eq!(eval(&mut first, Some(&r), "(getenv \"cc3874confined\")").unwrap(), "\"first\"", "in another drawing");

    // Another session under the same roots neither sees it nor changes it.
    assert_eq!(eval(&mut second, Some(&r), "(getenv \"Cc3874Confined\")").unwrap(), "nil");
    eval(&mut second, Some(&r), "(setenv \"Cc3874Confined\" \"second\")").unwrap();
    assert_eq!(eval(&mut first, Some(&r), "(getenv \"Cc3874Confined\")").unwrap(), "\"first\"");

    // Nor does anything without roots see it, in this session or another.
    assert_eq!(eval(&mut first, None, "(getenv \"Cc3874Confined\")").unwrap(), "nil");
    assert_eq!(eval(&mut Session::new(), None, "(getenv \"Cc3874Confined\")").unwrap(), "nil");

    // And what was set without roots stays out of the confined session.
    eval(&mut first, None, "(setenv \"Cc3874Open\" \"open\")").unwrap();
    assert_eq!(eval(&mut first, Some(&r), "(getenv \"Cc3874Open\")").unwrap(), "nil");
}

#[test]
fn a_confined_session_fills_only_its_own_table() {
    let dir = TempDir::new("getenv-cap");
    let r = roots(&dir);
    let mut full = Session::new();
    eval(&mut full, Some(&r), "(setq i 0) (while (< i 4096) (setenv (strcat \"CC3874FILL\" (itoa i)) \"x\") (setq i (1+ i)))").unwrap();
    let refused = eval(&mut full, Some(&r), "(setenv \"CC3874ONEMORE\" \"x\")").unwrap_err();
    assert!(refused.contains("too many environment variables"), "the table is capped: {refused}");
    assert_eq!(eval(&mut full, Some(&r), "(setenv \"CC3874FILL0\" \"y\")").unwrap(), "\"y\"", "a name it holds can still change");
    // Another session has room of its own, and so has the program's table.
    assert_eq!(eval(&mut Session::new(), Some(&r), "(setenv \"CC3874ONEMORE\" \"x\")").unwrap(), "\"x\"");
    assert_eq!(eval(&mut Session::new(), None, "(setenv \"CC3874ONEMORE\" \"x\")").unwrap(), "\"x\"");
}

/// A routine that waits for input is under the roots of whoever answers it, also when it started
/// without any: an agent can't name a variable of the process for it to read.
#[test]
fn an_agents_answer_to_a_waiting_routine_cannot_reach_the_process() {
    let dir = TempDir::new("getenv-answer");
    let mut s = Session::new();
    s.cmdline("(setq got (getenv (getstring \"Name: \")))").unwrap();
    assert!(s.lisp_running(), "the routine waits for the name");
    confine(Some(&roots(&dir)), || s.cmdline("PATH")).unwrap();
    assert!(!s.lisp_running(), "the answer ended it");
    assert_eq!(eval(&mut s, None, "(null got)").unwrap(), "T");
}

/// Without roots nothing changes: one table for the program, then the system's variables.
#[test]
fn without_roots_setenv_is_shared_and_getenv_falls_back_to_the_system() {
    let (mut first, mut second) = (Session::new(), Session::new());
    eval(&mut first, None, "(setenv \"Cc3874Shared\" \"1\")").unwrap();
    assert_eq!(eval(&mut second, None, "(getenv \"CC3874SHARED\")").unwrap(), "\"1\"");
    assert_eq!(eval(&mut second, None, "(null (getenv \"PATH\"))").unwrap(), "nil");
}
