//! AutoLISP with no drawing open (the Start page) is refused, and the refusal leaves no routine
//! running: it did, so every later one was refused until restart (#4526).

use cadcraft_engine::Session;
use serde_json::json;

#[test]
fn a_refused_expression_leaves_lisp_usable() {
    let mut s = Session::empty();
    let refused = s.lisp_eval("(+ 1 2)", false, true, Vec::new()).unwrap_err().to_string();
    assert!(refused.contains("no drawing is open"), "{refused}");
    assert!(!s.lisp_running());

    s.new_drawing(false);
    let r = s.execute("lisp", &json!({ "code": "(+ 1 2)" })).unwrap();
    assert_eq!(r["value"], "3", "{r}");
    // A later command keeps its undo step too.
    s.execute("line", &json!({ "points": [[0, 0], [10, 0]] })).unwrap();
    s.cmdline("u").unwrap();
    assert!(s.doc().unwrap().model.iter().next().is_none(), "the line is undone");
}

/// The way a dropped `.lsp` file comes in.
#[test]
fn a_refused_file_leaves_lisp_usable() {
    let mut s = Session::empty();
    let refused = s.lisp_load("a.lsp", "(setq loaded 5)", false).unwrap_err().to_string();
    assert!(refused.contains("no drawing is open"), "{refused}");

    s.new_drawing(false);
    s.lisp_load("a.lsp", "(setq loaded 5)", false).unwrap();
    assert_eq!(s.execute("lisp", &json!({ "code": "loaded" })).unwrap()["value"], "5");
}
