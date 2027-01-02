//! #4588: an agent can list the session's open drawings, CLOSE says which file went and whether
//! unsaved changes were lost, and OPEN of an already-open path warns about the second copy.

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, set_io};
use serde_json::json;

use crate::temp_dir::TempDir;

fn dxf(dir: &TempDir, name: &str) -> String {
    dir.file(name, cadcraft_io::write(&cadcraft_engine::doc::Drawing::new_metric(), "x.dxf").unwrap())
}

#[test]
fn a_stale_list_index_cannot_close_or_switch_to_the_wrong_drawing() {
    let mut s = Session::new();
    s.execute("new", &json!({})).unwrap();
    s.execute("new", &json!({})).unwrap();
    s.execute("line", &json!({"points": [[1, 0], [2, 0]]})).unwrap();
    let list = s.execute("document.list", &json!({})).unwrap();
    let target = &list["documents"][1];
    let survivor = &list["documents"][2];
    let choice = json!({"index": target["index"], "uid": target["uid"]});
    s.execute("document.switch", &choice).unwrap();
    s.execute("close", &json!({"index": 0})).unwrap();
    for command in ["document.switch", "close"] {
        assert!(s.execute(command, &choice).is_err(), "{command}");
    }
    let current = s.execute("document.list", &json!({})).unwrap();
    assert_eq!(current["documents"][0]["current"], true);
    assert_eq!(current["documents"][1]["uid"], survivor["uid"]);
    assert_eq!(current["documents"][1]["modified"], true);
    s.execute("close", &json!({"index": 0, "uid": target["uid"]})).unwrap();
    assert_eq!(s.docs.len(), 1);
    assert!(s.state().unwrap().is_dirty());
}

#[test]
fn a_replacement_window_cannot_reuse_a_listed_drawing_identity() {
    let mut first = Session::new();
    first.lock_instance = Some("first".into());
    let item = &first.execute("document.list", &json!({})).unwrap()["documents"][0];
    let choice = json!({"index": item["index"], "uid": item["uid"]});

    let mut second = Session::new();
    second.lock_instance = Some("second".into());
    // Each process starts numbering its tabs at the same value.
    second.docs[0].uid = first.docs[0].uid;
    second.execute("line", &json!({"points": [[1, 0], [3, 0]]})).unwrap();
    for command in ["document.switch", "close"] {
        assert!(second.execute(command, &choice).is_err(), "{command}");
    }
    assert!(second.state().unwrap().is_dirty());
}

fn close_on_cancel(s: &mut Session) {
    s.cmdline(r#"(defun *error* (msg) (command "_.CLOSE") (princ))"#).unwrap();
    s.cmdline(r#"(command "LINE" "0,0" pause)"#).unwrap();
    assert!(s.running.is_some());
}

#[test]
fn switching_rechecks_the_target_when_cancellation_closes_a_tab() {
    for (active, target) in [(0, 1_usize), (2, 2)] {
        let mut s = Session::new();
        s.execute("new", &json!({})).unwrap();
        s.execute("new", &json!({})).unwrap();
        s.execute("document.switch", &json!({"index": active})).unwrap();
        let list = s.execute("document.list", &json!({})).unwrap();
        let choice = json!({"index": target, "uid": list["documents"][target]["uid"]});
        close_on_cancel(&mut s);
        let result = s.execute("document.switch", &choice);
        assert_eq!(s.docs.len(), 2, "the handler closed a tab");
        assert!(result.is_err(), "a shifted or closed drawing must be selected again");
        assert_eq!(s.active, if active == 0 { 0 } else { 1 });
        assert!(s.state().is_ok());
    }
}

#[test]
fn duplicate_open_reports_only_a_copy_still_present_after_cancellation() {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("open-after-close");
    let path = dxf(&dir, "Plan.dxf");
    for active in [0, 1] {
        let mut s = Session::new();
        s.execute("open", &json!({"path": path})).unwrap();
        s.execute("document.switch", &json!({"index": active})).unwrap();
        close_on_cancel(&mut s);
        let result = s.execute("open", &json!({"path": path})).unwrap();
        assert_eq!(result["index"], 1, "the handler closed a tab");
        let warnings = result["warnings"].as_array().unwrap().iter().filter_map(|v| v.as_str());
        let copies: Vec<_> = warnings.filter(|w| w.contains("already open as index")).collect();
        if active == 0 {
            assert_eq!(copies.len(), 1);
            assert!(copies[0].contains("already open as index 0"), "{result}");
        } else {
            assert!(copies.is_empty(), "{result}");
        }
    }
}

#[test]
fn sessions_without_file_locks_have_independent_drawing_identities() {
    let mut first = Session::new();
    let mut second = Session::new();
    // Independently loaded web apps both start their tab counters at one.
    second.docs[0].uid = first.docs[0].uid;
    let item = &first.execute("document.list", &json!({})).unwrap()["documents"][0];
    let choice = json!({"index": item["index"], "uid": item["uid"]});
    for cmd in ["document.switch", "close"] {
        assert!(second.execute(cmd, &choice).is_err(), "{cmd}");
    }
    assert!(second.state().is_ok());
    first.lock_instance = Some("autosaver".into());
    first.execute("document.switch", &choice).unwrap();
}

#[test]
fn close_reports_what_is_still_unsaved_after_cancelling_a_routine() {
    crate::refedit_xref::hooks();
    let dir = TempDir::new("close-after-save");
    let path = dxf(&dir, "Plan.dxf");
    let before = std::fs::read(&path).unwrap();
    let mut s = Session::new();
    s.execute("open", &json!({"path": path})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [3, 5]]})).unwrap();
    s.cmdline(r#"(defun *error* (msg) (command "_.QSAVE") (princ))"#).unwrap();
    s.cmdline("(getpoint)").unwrap();
    assert!(s.state().unwrap().is_dirty());
    let result = s.execute("close", &json!({})).unwrap();
    assert_ne!(std::fs::read(&path).unwrap(), before, "the cancellation handler saved the drawing");
    assert_eq!(result["closed"], path);
    assert_eq!(result["discarded"], false);
}

#[test]
fn document_list_close_and_duplicate_open() {
    set_io(IoHooks {
        read: |b, n| cadcraft_io::read(b, n).map_err(|e| e.to_string()),
        write: |d, n| cadcraft_io::write(d, n).map_err(|e| e.to_string()),
        plot: None,
    });
    let dir = TempDir::new("doc-session");
    let a = dxf(&dir, "A.dxf");
    let b = dxf(&dir, "B.dxf");
    let mut s = Session::new();
    // A new session starts with an empty drawing; closing it reports its title, no file lost.
    let r = s.execute("close", &json!({})).unwrap();
    assert_eq!(r["closed"], "Drawing1");
    assert_eq!(r["discarded"], false);
    s.execute("open", &json!({ "path": a })).unwrap();
    s.execute("open", &json!({ "path": b })).unwrap();
    s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap();

    let list = s.execute("document.list", &json!({})).unwrap();
    let docs = list["documents"].as_array().unwrap();
    assert_eq!(docs.len(), 2, "{list}");
    assert_eq!(docs[0]["path"], json!(a));
    assert_eq!(docs[0]["modified"], false);
    assert_eq!(docs[0]["current"], false);
    assert_eq!(docs[1]["path"], json!(b));
    assert_eq!(docs[1]["modified"], true);
    assert_eq!(docs[1]["current"], true);

    // Opening A again adds a copy, and says which index already holds it.
    let r = s.execute("open", &json!({ "path": a })).unwrap();
    assert_eq!(r["index"], 2);
    let w = r["warnings"].as_array().unwrap();
    assert!(w.iter().any(|x| x.as_str().unwrap().contains("already open as index 0")), "{r}");

    // CLOSE names the file and whether unsaved changes went with it.
    let r = s.execute("close", &json!({ "index": 1 })).unwrap();
    assert_eq!(r["closed"], json!(b));
    assert_eq!(r["discarded"], true);
    let r = s.execute("close", &json!({ "index": 0 })).unwrap();
    assert_eq!(r["closed"], json!(a));
    assert_eq!(r["discarded"], false);
    assert_eq!(s.execute("document.list", &json!({})).unwrap()["documents"].as_array().unwrap().len(), 1);
}
