//! A routine belongs to the drawing it started in: it ends, without failing, as soon as a
//! command of its own makes another drawing current.

use cadcraft_engine::Session;
use serde_json::json;

const NOTICE: &str = "Another drawing became current";
const LINE: &str = "(command \"_.LINE\" \"0,0\" \"1,1\" \"\")";
const ENTMAKE: &str = "(entmake '((0 . \"LINE\") (10 0.0 0.0 0.0) (11 1.0 1.0 0.0)))";
/// Far more steps than one slice of the machine.
const LONG: &str = "(setq i 0) (while (< i 200000) (setq i (1+ i)))";

/// The reply to `code`, which must be a success that carries the notice.
fn ends(s: &mut Session, code: &str) -> String {
    let reply = s.execute("lisp", &json!({ "code": code })).unwrap();
    assert!(reply.get("error").is_none(), "{code}: {reply}");
    let reply = reply.to_string();
    assert!(reply.contains(NOTICE), "{code}: {reply}");
    reply
}

/// The number of objects in each open drawing's model space.
fn objects(s: &Session) -> Vec<usize> {
    s.docs.iter().map(|d| d.doc.model.len()).collect()
}

#[test]
fn nothing_runs_in_a_drawing_a_routine_made() {
    for after in [LINE.to_string(), format!("{LONG} {LINE}"), ENTMAKE.to_string(), format!("(setvar \"TEXTSIZE\" 7.5) {LINE}")] {
        let mut s = Session::new();
        let reply = ends(&mut s, &format!("(command \"_.NEW\") {after}"));
        assert_eq!(objects(&s), [0, 0], "{after}: {reply}");
        assert_ne!(s.doc().unwrap().header.f64("TEXTSIZE", 0.0), 7.5, "{after}");
    }
}

#[test]
fn the_rest_of_one_command_call_is_not_fed_to_the_new_drawing() {
    let mut s = Session::new();
    ends(&mut s, "(command \"_.NEW\" \"_.LINE\" \"0,0\" \"1,1\" \"\")");
    assert!(s.running.is_none());
    assert_eq!(objects(&s), [0, 0]);
}

#[test]
fn what_it_did_before_stays_one_undo_step() {
    let mut s = Session::new();
    ends(&mut s, &format!("{LINE} {LINE} (command \"_.NEW\") {LINE}"));
    assert_eq!(objects(&s), [2, 0]);
    s.execute("document.switch", &json!({ "index": 0 })).unwrap();
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(objects(&s), [0, 0]);
}

#[test]
fn closing_its_drawing_stops_it() {
    let mut s = Session::new();
    s.new_drawing(false);
    let reply = ends(&mut s, &format!("(command \"_.CLOSE\") {ENTMAKE} {LINE}"));
    assert_eq!(objects(&s), [0], "{reply}");
}

#[test]
fn a_loaded_file_that_makes_a_drawing_stops_the_routine() {
    let mut s = Session::new();
    // APPLOAD runs the file too: it makes a drawing only once asked.
    s.execute("appload", &json!({ "name": "open.lsp", "text": "(if go (command \"_.NEW\"))" })).unwrap();
    ends(&mut s, &format!("(setq go T) (load \"open\") {ENTMAKE}"));
    assert_eq!(objects(&s), [0, 0]);
}

#[test]
fn making_a_drawing_as_the_last_step_succeeds() {
    let mut s = Session::new();
    ends(&mut s, "(command \"_.NEW\")");
    assert_eq!(s.docs.len(), 2);
    let reply = s.execute("appload", &json!({ "name": "new.lsp", "text": "(command \"_.NEW\")" })).unwrap();
    assert!(reply.get("error").is_none(), "{reply}");
    let reply = reply.to_string();
    assert!(reply.contains(NOTICE) && reply.contains("new.lsp successfully loaded."), "{reply}");
    assert_eq!(s.docs.len(), 3);
}

/// Neither `vl-catch-all-apply` nor `*error*` carries the routine on in the other drawing.
#[test]
fn neither_a_catch_nor_the_error_handler_runs_there() {
    let mut s = Session::new();
    let code = format!(
        "(defun *error* (m) {ENTMAKE}) \
         (vl-catch-all-apply '(lambda () (command \"_.NEW\")) nil) {ENTMAKE}"
    );
    ends(&mut s, &code);
    assert_eq!(objects(&s), [0, 0]);
}
