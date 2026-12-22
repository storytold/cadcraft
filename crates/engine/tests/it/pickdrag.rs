//! The saved two-click preference disables drag windows without changing typed selection.
use cadcraft_engine::doc::Drawing;
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Session, cmd::options};
use serde_json::json;

#[test]
fn pickdrag_is_saved_reset_and_validated() {
    let mut s = Session::new();
    assert_eq!(options::profile(&s)["PICKDRAG"], 2);
    s.execute("options", &json!({"PICKDRAG":0})).unwrap();
    let saved = options::profile(&s);
    let mut restored = Session::new();
    options::restore(&mut restored, &saved);
    assert!(!restored.settings.pickdrag);
    for value in [json!(1), json!(-1), json!(3), json!("bad"), json!(null), json!([0]), json!(1e300)] {
        assert!(s.execute("options", &json!({"PICKDRAG":value})).is_err());
        assert_eq!(options::profile(&s), saved);
    }
    s.execute("options", &json!({"reset":true})).unwrap();
    assert!(s.settings.pickdrag);
    options::restore(&mut restored, &json!({"PICKDRAG":1}));
    assert!(!restored.settings.pickdrag, "unsupported saved modes are ignored");
}

/// Two drawings, each with a line, the first active with an idle selection window open from an
/// empty click at (-5,-5).
fn session_with_idle_window() -> Session {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.new_drawing(false);
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.set_selection(Vec::new());
    s.idle_click(Vec2::new(-5.0, -5.0), false).unwrap();
    assert!(s.pending_window.is_some(), "the empty click opens a selection window");
    s
}

/// The window was cleared: an empty click in the new drawing opens a new one instead of closing
/// the old drawing's window over the new drawing's line.
fn assert_window_cleared(s: &mut Session) {
    assert!(s.pending_window.is_none(), "the idle selection window did not carry over");
    s.idle_click(Vec2::new(15.0, 5.0), false).unwrap();
    assert!(s.selection().is_empty(), "the old window selected the new drawing's line");
}

#[test]
fn an_idle_selection_window_is_cleared_on_drawing_changes() {
    let mut s = session_with_idle_window();
    s.execute("document.switch", &json!({"index": 1})).unwrap();
    assert_window_cleared(&mut s);

    let mut s = session_with_idle_window();
    s.execute("document.next", &json!({})).unwrap();
    assert_window_cleared(&mut s);

    let mut s = session_with_idle_window();
    s.execute("document.prev", &json!({})).unwrap();
    assert_window_cleared(&mut s);

    let mut s = session_with_idle_window();
    s.execute("close", &json!({})).unwrap();
    assert_window_cleared(&mut s);

    let mut s = session_with_idle_window();
    s.execute("closeall", &json!({})).unwrap();
    assert!(s.pending_window.is_none(), "CLOSEALL cleared the idle window");
    s.execute("new", &json!({})).unwrap();
    assert!(s.pending_window.is_none(), "the window did not return after CLOSEALL and NEW");

    let mut s = session_with_idle_window();
    s.execute("new", &json!({})).unwrap();
    assert!(s.pending_window.is_none(), "NEW cleared the idle window");

    let mut s = session_with_idle_window();
    s.open_drawing(Drawing::new_metric(), "Opened", None);
    assert!(s.pending_window.is_none(), "OPEN cleared the idle window");
}

#[test]
fn two_click_selection_works_with_drag_disabled() {
    let mut s = Session::new();
    s.execute("line", &json!({"points":[[0,0],[10,0]]})).unwrap();
    s.cmdline("PICKDRAG 0").unwrap();
    assert!(!s.begin_window(Vec2::new(-5.0, -5.0)));
    assert!(s.pending_window.is_none());
    s.idle_click(Vec2::new(-5.0, -5.0), false).unwrap();
    assert!(s.pending_window.is_some());
    s.idle_click(Vec2::new(15.0, 5.0), false).unwrap();
    assert!(s.pending_window.is_none());
    assert_eq!(s.selection().len(), 1);
    s.set_selection(Vec::new());
    s.cmdline("ERASE W -5,-5 15,5").unwrap();
    s.cmdline("").unwrap();
    assert!(s.doc().unwrap().model.is_empty());
    s.execute("setvar", &json!({"name":"PICKDRAG","value":2})).unwrap();
    assert!(s.begin_window(Vec2::new(-5.0, -5.0)));
}
