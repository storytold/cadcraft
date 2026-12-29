//! FRAME (#5220): one value for XCLIPFRAME, IMAGEFRAME and WIPEOUTFRAME, read from the three.

use cadcraft_engine::Session;
use serde_json::json;

const PARTS: [&str; 3] = ["XCLIPFRAME", "IMAGEFRAME", "WIPEOUTFRAME"];

fn var(s: &mut Session, name: &str) -> i64 {
    s.execute("getvar", &json!({ "name": name })).unwrap()["value"].as_i64().unwrap()
}

fn parts(s: &mut Session) -> [i64; 3] {
    PARTS.map(|n| var(s, n))
}

fn undo_steps(s: &Session) -> usize {
    s.state().unwrap().undo.len()
}

#[test]
fn frame_sets_the_three_frames_in_one_undo_step() {
    for (id, name) in [("frame", None), ("setvar", Some("FRAME"))] {
        let mut s = Session::new();
        let before = parts(&mut s);
        for mode in [0, 1, 2] {
            let steps = undo_steps(&s);
            let earlier = parts(&mut s);
            s.execute(id, &json!({ "name": name, "value": mode })).unwrap();
            assert_eq!(parts(&mut s), [mode; 3], "{id} {mode}");
            assert_eq!(var(&mut s, "FRAME"), mode);
            assert_eq!(undo_steps(&s), steps + 1, "{id} {mode}: one step");
            s.execute("undo", &json!({})).unwrap();
            assert_eq!(parts(&mut s), earlier, "{id} {mode}: one Undo brings all three back");
            s.execute("redo", &json!({})).unwrap();
            assert_eq!(parts(&mut s), [mode; 3]);
        }
        assert_ne!(parts(&mut s), before);
    }
}

#[test]
fn a_frame_variable_set_alone_changes_what_frame_shows() {
    for name in PARTS {
        let mut s = Session::new();
        s.execute("frame", &json!({ "value": 1 })).unwrap();
        s.execute("setvar", &json!({ "name": name, "value": 0 })).unwrap();
        assert_eq!(var(&mut s, "FRAME"), 3, "{name} differs");
        assert_eq!(s.execute("sysvars", &json!({})).unwrap()["FRAME"], 3, "SETVAR ? shows the same");
        for other in PARTS {
            s.execute("setvar", &json!({ "name": other, "value": 0 })).unwrap();
        }
        assert_eq!(var(&mut s, "FRAME"), 0, "the three agree again");
    }
}

#[test]
fn three_and_wrong_values_change_nothing() {
    let mut s = Session::new();
    s.execute("setvar", &json!({ "name": "IMAGEFRAME", "value": 0 })).unwrap();
    let (before, steps) = (parts(&mut s), undo_steps(&s));
    let report = s.execute("frame", &json!({ "value": 3 })).unwrap();
    assert_eq!(report["FRAME"], 3);
    s.execute("setvar", &json!({ "name": "FRAME", "value": 3 })).unwrap();
    for bad in [json!(4), json!(-1), json!(1.5), json!(true), json!(null), json!("on"), json!([1])] {
        for id in ["frame", "setvar"] {
            assert!(s.execute(id, &json!({ "name": "FRAME", "value": bad })).is_err(), "{id} took {bad}");
        }
    }
    s.execute("frame", &json!({})).unwrap();
    assert_eq!(parts(&mut s), before);
    assert_eq!(undo_steps(&s), steps, "no step was recorded");
}

#[test]
fn typed_frame_and_setvar_ask_for_the_value() {
    let mut s = Session::new();
    s.cmdline("FRAME").unwrap();
    assert!(s.prompt_text().contains("<3>"), "a new drawing's three differ: {}", s.prompt_text());
    s.cmdline("7").unwrap();
    assert!(s.current_prompt().is_some(), "it asks again");
    s.cmdline("0").unwrap();
    assert!(s.current_prompt().is_none());
    assert_eq!(parts(&mut s), [0; 3]);
    s.cmdline("SETVAR").unwrap();
    s.cmdline("FRAME").unwrap();
    assert!(s.prompt_text().contains("<0>"), "{}", s.prompt_text());
    s.cmdline("2").unwrap();
    assert_eq!(parts(&mut s), [2; 3]);
    // Enter keeps the value.
    s.cmdline("FRAME").unwrap();
    s.cmdline("").unwrap();
    assert!(s.current_prompt().is_none());
    assert_eq!(parts(&mut s), [2; 3]);
}
