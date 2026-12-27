//! -ATTEDIT leaves block references on locked layers alone, as `attedit` with parameters does,
//! and, while a reference is edited in place (REFEDIT), those outside the working set: the global
//! replacement (parameters and command line) and the one-at-a-time edits.

use cadcraft_doc::{EntityKind, Handle};
use cadcraft_engine::{Input, Session};
use cadcraft_geom::Vec2;
use serde_json::json;

/// Block B (a line and attributes T and U); reference `locked` at 0,0 on the locked layer L and
/// reference `free` at 100,0 on layer 0, each with T "abc" and U "ubu".
struct Drawing {
    s: Session,
    locked: Handle,
    free: Handle,
}

fn drawing() -> Drawing {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "T", "default": "t", "at": [0, 1]})).unwrap();
    s.execute("attdef", &json!({"tag": "U", "default": "u", "at": [0, 2]})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
    let mut insert = |x: f64| {
        let r = s.execute("insert", &json!({"name": "B", "at": [x, 0], "attribs": {"T": "abc", "U": "ubu"}})).unwrap();
        Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap()
    };
    let (locked, free) = (insert(0.0), insert(100.0));
    s.doc_mut().unwrap().ensure_layer("L");
    s.doc_mut().unwrap().modify_entity(locked, |e| e.common.layer = "L".into()).unwrap();
    s.execute("layer.set", &json!({"name": "L", "locked": true})).unwrap();
    s.log.clear();
    Drawing { s, locked, free }
}

/// The values of attributes T and U of block reference `h`.
fn values(s: &Session, h: Handle) -> (String, String) {
    let EntityKind::Insert(i) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a block reference") };
    let v = |tag: &str| i.attribs.iter().find(|a| a.tag == tag).unwrap().text.value.clone();
    (v("T"), v("U"))
}

/// Whether the command line showed `text` as a whole line.
fn said(s: &Session, text: &str) -> bool {
    s.log.iter().any(|l| l == text)
}

fn type_lines(s: &mut Session, lines: &[&str]) {
    for l in lines {
        s.cmdline(l).unwrap();
    }
}

fn unchanged() -> (String, String) {
    ("abc".into(), "ubu".into())
}

#[test]
fn dash_attedit_with_parameters_skips_references_on_locked_layers() {
    let Drawing { mut s, locked, free } = drawing();
    let r = s.execute("-attedit", &json!({"find": "b", "replace": "X"})).unwrap();
    assert_eq!((r["changed"].as_u64(), r["locked"].as_u64()), (Some(2), Some(1)), "{r}");
    assert_eq!(values(&s, locked), unchanged());
    assert_eq!(values(&s, free), ("aXc".into(), "uXu".into()));

    // Only the locked reference given: nothing changes, and the result says why.
    let r = s.execute("-attedit", &json!({"find": "a", "replace": "Y", "handles": [locked.hex()]})).unwrap();
    assert_eq!((r["changed"].as_u64(), r["locked"].as_u64()), (Some(0), Some(1)), "{r}");
    assert_eq!(values(&s, locked), unchanged());

    // A locked reference none of whose attributes match is not counted.
    let r = s.execute("-attedit", &json!({"find": "a", "replace": "Y", "tag": "NONE"})).unwrap();
    assert_eq!((r["changed"].as_u64(), r["locked"].as_u64()), (Some(0), Some(0)), "{r}");
}

/// A reference given more than once is one object: it is counted once when left out, and its
/// attributes are changed once (the replacement here contains the string replaced).
#[test]
fn dash_attedit_with_parameters_takes_a_repeated_handle_once() {
    let Drawing { mut s, locked, free } = drawing();
    let hs = [locked.hex(), locked.hex(), free.hex(), free.hex()];
    let r = s.execute("-attedit", &json!({"find": "b", "replace": "bb", "handles": hs})).unwrap();
    assert_eq!((r["changed"].as_u64(), r["locked"].as_u64()), (Some(2), Some(1)), "{r}");
    assert_eq!(values(&s, locked), unchanged());
    assert_eq!(values(&s, free), ("abbc".into(), "ubbu".into()));
}

#[test]
fn dash_attedit_global_at_the_command_line_skips_references_on_locked_layers() {
    // Every attribute in the drawing: no selection asked for.
    let Drawing { mut s, locked, free } = drawing();
    type_lines(&mut s, &["-attedit", "n", "n", "", "", "", "b", "X"]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(said(&s, "1 object was on a locked layer."), "{:?}", s.log);
    assert!(said(&s, "2 attributes changed."), "{:?}", s.log);
    assert_eq!(values(&s, locked), unchanged());
    assert_eq!(values(&s, free), ("aXc".into(), "uXu".into()));

    // Visible attributes only: both references selected.
    let Drawing { mut s, locked, free } = drawing();
    type_lines(&mut s, &["-attedit", "n", "y", "", "", ""]);
    s.input(Input::Pick(vec![locked, free])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(said(&s, "1 object was on a locked layer."), "{:?}", s.log);
    type_lines(&mut s, &["b", "X"]);
    assert_eq!(values(&s, locked), unchanged());
    assert_eq!(values(&s, free), ("aXc".into(), "uXu".into()));
}

/// Two references left out: the command line counts them.
#[test]
fn dash_attedit_counts_every_reference_left_out() {
    let Drawing { mut s, locked, free } = drawing();
    s.doc_mut().unwrap().modify_entity(free, |e| e.common.layer = "L".into()).unwrap();
    type_lines(&mut s, &["-attedit", "n", "n", "", "", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert!(said(&s, "2 objects were on a locked layer."), "{:?}", s.log);
    assert!(said(&s, "0 attributes selected."), "{:?}", s.log);
    assert_eq!((values(&s, locked), values(&s, free)), (unchanged(), unchanged()));
}

#[test]
fn dash_attedit_one_at_a_time_offers_only_unlocked_references() {
    let Drawing { mut s, locked, free } = drawing();
    type_lines(&mut s, &["-attedit", "y", "", "", ""]);
    s.input(Input::Pick(vec![locked, free])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(said(&s, "1 object was on a locked layer."), "{:?}", s.log);
    assert!(said(&s, "2 attributes selected."), "{:?}", s.log);
    // A new value for each of the two attributes offered.
    for _ in 0..2 {
        type_lines(&mut s, &["v", "r", "NEW", "n"]);
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(values(&s, locked), unchanged());
    assert_eq!(values(&s, free), ("NEW".into(), "NEW".into()));

    // Only the locked reference selected: nothing to edit.
    let Drawing { mut s, locked, .. } = drawing();
    type_lines(&mut s, &["-attedit", "y", "", "", ""]);
    s.input(Input::Pick(vec![locked])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(said(&s, "1 object was on a locked layer."), "{:?}", s.log);
    assert!(said(&s, "0 attributes selected."), "{:?}", s.log);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(values(&s, locked), unchanged());
}

/// Answering that only visible attributes are to be edited, or editing them one at a time, takes
/// the attributes that are drawn: none with ATTDISP Off, and never one a visibility state hides.
#[test]
fn dash_attedit_on_screen_takes_only_attributes_that_are_drawn() {
    for ways in [["n", "y"].as_slice(), &["y"]] {
        let choose = |s: &mut Session, h: Handle| {
            type_lines(s, &["-attedit"]);
            type_lines(s, ways);
            type_lines(s, &["", "", ""]);
            s.log.clear();
            s.input(Input::Pick(vec![h])).unwrap();
            s.input(Input::Enter).unwrap();
        };
        let Drawing { mut s, free, .. } = drawing();
        s.execute("attdisp", &json!({"mode": "off"})).unwrap();
        choose(&mut s, free);
        assert!(said(&s, "0 attributes selected."), "{ways:?}: {:?}", s.log);
        assert!(s.running.is_none(), "{ways:?}: {}", s.prompt_text());

        // On shows the invisible attributes, not those a visibility state hides.
        s.execute("attdisp", &json!({"mode": "on"})).unwrap();
        s.doc_mut()
            .unwrap()
            .modify_entity(free, |e| {
                let EntityKind::Insert(i) = &mut e.kind else { panic!("not a block reference") };
                i.attribs.iter_mut().find(|a| a.tag == "T").unwrap().modes.hidden = true;
            })
            .unwrap();
        choose(&mut s, free);
        assert!(said(&s, "1 attribute selected."), "{ways:?}: {:?}", s.log);
    }
    // Every attribute, visible or not: what is drawn does not matter.
    let Drawing { mut s, free, .. } = drawing();
    s.execute("attdisp", &json!({"mode": "off"})).unwrap();
    type_lines(&mut s, &["-attedit", "n", "n", "", "", "", "b", "X"]);
    assert_eq!(values(&s, free), ("aXc".into(), "uXu".into()));
}

/// The layer is locked after the references were chosen: each change is refused with the message
/// `attedit` gives (shown on the command line), and nothing changes.
#[test]
fn dash_attedit_refuses_a_reference_locked_after_it_was_chosen() {
    let cases: [(&[&str], Input); 8] = [
        (&["v", "r"], Input::Text("NEW".into())),
        (&["v", "c", "b"], Input::Text("X".into())),
        (&["p"], Input::Point(Vec2::new(5.0, 5.0))),
        (&["h"], Input::Text("3".into())),
        (&["a"], Input::Text("45".into())),
        (&["s"], Input::Text("Notes".into())),
        (&["l"], Input::Text("0".into())),
        (&["c"], Input::Text("1".into())),
    ];
    for (lines, last) in cases {
        let Drawing { mut s, free, .. } = drawing();
        s.execute("style", &json!({"name": "Notes"})).unwrap();
        type_lines(&mut s, &["-attedit", "y", "", "", ""]);
        s.input(Input::Pick(vec![free])).unwrap();
        s.input(Input::Enter).unwrap();
        s.execute("layer.set", &json!({"name": "0", "locked": true})).unwrap();
        let before = s.doc().unwrap().entity(free).unwrap().kind.clone();
        type_lines(&mut s, lines);
        s.log.clear();
        let _ = s.input(last);
        assert!(said(&s, "the reference is on a locked layer"), "{lines:?}: {:?}", s.log);
        assert_eq!(s.doc().unwrap().entity(free).unwrap().kind, before, "{lines:?}");
    }

    // The global replacement: one of two chosen references is locked between the selection and
    // the new string. Neither changes; once unlocked, the same answer goes through.
    let Drawing { mut s, locked, free } = drawing();
    s.execute("layer.set", &json!({"name": "L", "locked": false})).unwrap();
    type_lines(&mut s, &["-attedit", "n", "y", "", "", ""]);
    s.input(Input::Pick(vec![free, locked])).unwrap();
    s.input(Input::Enter).unwrap();
    s.cmdline("b").unwrap();
    s.execute("layer.set", &json!({"name": "L", "locked": true})).unwrap();
    s.log.clear();
    let _ = s.input(Input::Text("X".into()));
    assert!(said(&s, "the reference is on a locked layer"), "{:?}", s.log);
    assert_eq!((values(&s, free), values(&s, locked)), (unchanged(), unchanged()));
    s.execute("layer.set", &json!({"name": "L", "locked": false})).unwrap();
    s.input(Input::Text("X".into())).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!((values(&s, free), values(&s, locked)), (("aXc".into(), "uXu".into()), ("aXc".into(), "uXu".into())));

    // One at a time, Change: refused while locked, then retried with the same string.
    let Drawing { mut s, free, .. } = drawing();
    type_lines(&mut s, &["-attedit", "y", "", "", ""]);
    s.input(Input::Pick(vec![free])).unwrap();
    s.input(Input::Enter).unwrap();
    type_lines(&mut s, &["v", "c", "b"]);
    s.execute("layer.set", &json!({"name": "0", "locked": true})).unwrap();
    let _ = s.input(Input::Text("X".into()));
    assert_eq!(values(&s, free), unchanged());
    s.execute("layer.set", &json!({"name": "0", "locked": false})).unwrap();
    s.input(Input::Text("X".into())).unwrap();
    assert_eq!(values(&s, free).0, "aXc");
}

/// A chosen reference is erased before the new string: the replacement is refused before anything
/// changes, so once the reference is back the same answer makes each change once (the new string
/// contains the old one, so a second pass would show).
#[test]
fn dash_attedit_global_replacement_refused_for_an_erased_reference_changes_nothing() {
    let Drawing { mut s, locked, free } = drawing();
    s.execute("layer.set", &json!({"name": "L", "locked": false})).unwrap();
    type_lines(&mut s, &["-attedit", "n", "y", "", "", ""]);
    // `free` comes first: it would be written before `locked` is found missing.
    s.input(Input::Pick(vec![free, locked])).unwrap();
    s.input(Input::Enter).unwrap();
    s.cmdline("b").unwrap();
    s.execute("erase", &json!({"handles": [locked.hex()]})).unwrap();
    s.log.clear();
    let _ = s.input(Input::Text("bb".into()));
    assert_eq!(values(&s, free), unchanged());
    assert!(said(&s, "the reference was erased"), "{:?}", s.log);
    assert!(s.running.is_some(), "the new string is asked for again");

    s.execute("oops", &json!({})).unwrap();
    s.input(Input::Text("bb".into())).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let once = |(t, u): (String, String)| (t.replace('b', "bb"), u.replace('b', "bb"));
    assert_eq!((values(&s, free), values(&s, locked)), (once(unchanged()), once(unchanged())));
}

/// While another reference is edited in place, references outside the working set are left out
/// as such, not as on a locked layer, whichever layer they are on.
#[test]
fn dash_attedit_counts_references_outside_the_refedit_working_set_apart() {
    let Drawing { mut s, locked, free } = drawing();
    let r = s.execute("insert", &json!({"name": "B", "at": [200, 0]})).unwrap();
    s.execute("refedit", &json!({"handle": r["handle"]})).unwrap();
    let given = [locked.hex(), free.hex()];
    let r = s.execute("-attedit", &json!({"find": "b", "replace": "X", "handles": given})).unwrap();
    assert_eq!((r["changed"].as_u64(), r["locked"].as_u64(), r["outside"].as_u64()), (Some(0), Some(0), Some(given.len() as u64)), "{r}");
    assert_eq!((values(&s, locked), values(&s, free)), (unchanged(), unchanged()));

    s.log.clear();
    type_lines(&mut s, &["-attedit", "n", "y", "", "", ""]);
    s.input(Input::Pick(vec![locked, free])).unwrap();
    s.input(Input::Enter).unwrap();
    assert!(said(&s, "2 objects were not in the working set."), "{:?}", s.log);
    assert!(!s.log.iter().any(|l| l.contains("locked layer")), "{:?}", s.log);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!((values(&s, locked), values(&s, free)), (unchanged(), unchanged()));
}

/// A reference chosen before another one is edited in place is refused as outside the working set.
#[test]
fn dash_attedit_refuses_a_reference_outside_the_working_set_after_it_was_chosen() {
    let Drawing { mut s, free, .. } = drawing();
    let r = s.execute("insert", &json!({"name": "B", "at": [200, 0]})).unwrap();
    type_lines(&mut s, &["-attedit", "y", "", "", ""]);
    s.input(Input::Pick(vec![free])).unwrap();
    s.input(Input::Enter).unwrap();
    s.execute("refedit", &json!({"handle": r["handle"]})).unwrap();
    type_lines(&mut s, &["v", "r"]);
    s.log.clear();
    let _ = s.input(Input::Text("NEW".into()));
    assert!(said(&s, "the reference is not in the working set"), "{:?}", s.log);
    assert_eq!(values(&s, free), unchanged());
}

/// A reference outside the working set is refused as that, not as a locked layer, with one handle and with several.
#[test]
fn attedit_refuses_a_reference_outside_the_working_set_in_those_words() {
    let Drawing { mut s, locked, free } = drawing();
    let r = s.execute("insert", &json!({"name": "B", "at": [200, 0]})).unwrap();
    s.execute("refedit", &json!({"handle": r["handle"]})).unwrap();
    let one = s.execute("attedit", &json!({"handle": free.hex(), "values": {"T": "x"}})).unwrap_err().to_string();
    assert!(one.contains("working set") && !one.contains("locked layer"), "{one}");
    let all = s.execute("attedit", &json!({"handles": [locked.hex(), free.hex()], "values": {"T": "x"}})).unwrap_err().to_string();
    assert!(all.contains("working set"), "{all}");
    assert_eq!((values(&s, locked), values(&s, free)), (unchanged(), unchanged()));
}

/// Every value given is checked, a tag no reference has and a tag an `at` place replaces included.
#[test]
fn attedit_refuses_a_value_too_long_whatever_it_is_given_for() {
    let Drawing { mut s, free, .. } = drawing();
    let long = "x".repeat(70_000);
    assert!(s.execute("attedit", &json!({"handle": free.hex(), "values": {"NOSUCH": long}})).is_err());
    assert!(s.execute("attedit", &json!({"handle": free.hex(), "values": {"T": long}, "at": {"0": "y"}})).is_err());
    assert!(s.execute("attedit", &json!({"handle": free.hex(), "at": {"0": long}})).is_err());
    assert_eq!(values(&s, free), unchanged());
}
