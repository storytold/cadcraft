//! ATTEDIT / -ATTEDIT typed at the command line, and attribute tags matched in any case.

use cadcraft_doc::{EntityKind, Handle};
use cadcraft_engine::Session;
use serde_json::{Value, json};

/// Block B: a line from 0,0 to 10,0 with attributes T (default "one") and U (default "u").
fn with_block() -> Session {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "T", "default": "one", "at": [0, 1]})).unwrap();
    s.execute("attdef", &json!({"tag": "U", "default": "u", "at": [0, 2]})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
    s
}

fn insert(s: &mut Session, x: f64, attribs: Value) -> Value {
    s.execute("insert", &json!({"name": "B", "at": [x, 0], "attribs": attribs})).unwrap()
}

fn handle(r: &Value) -> Handle {
    Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap()
}

fn value(s: &Session, h: Handle, tag: &str) -> String {
    let EntityKind::Insert(i) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not an insert") };
    i.attribs.iter().find(|a| a.tag == tag).unwrap().text.value.clone()
}

fn type_lines(s: &mut Session, lines: &[&str]) {
    for l in lines {
        s.cmdline(l).unwrap();
    }
}

#[test]
fn attedit_asks_for_a_block_then_each_value() {
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({})));
    s.cmdline("attedit").unwrap();
    assert!(s.prompt_text().contains("Select block reference"), "{}", s.prompt_text());
    s.cmdline("105,0").unwrap();
    assert!(s.prompt_text().contains("Enter value for T <one>"), "{}", s.prompt_text());
    // A value with spaces; Enter keeps U as it was.
    type_lines(&mut s, &["new value", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(value(&s, h, "T"), "new value");
    assert_eq!(value(&s, h, "U"), "u");
    // One undo step.
    s.undo().unwrap();
    assert_eq!(value(&s, h, "T"), "one");

    // EATTEDIT is the same command; a pick on nothing editable re-prompts.
    s.execute("line", &json!({"points": [[0, 50], [10, 50]]})).unwrap();
    type_lines(&mut s, &["eattedit", "5,50"]);
    assert!(s.log.iter().any(|l| l.contains("Select a block reference.")), "{:?}", s.log);
    type_lines(&mut s, &["105,0", "x", "y"]);
    assert!(s.running.is_none());
    assert_eq!((value(&s, h, "T"), value(&s, h, "U")), ("x".into(), "y".into()));
}

#[test]
fn dash_attedit_global_replaces_a_string_in_matching_attributes() {
    let mut s = with_block();
    let a = handle(&insert(&mut s, 100.0, json!({"T": "A-1", "U": "A-9"})));
    let b = handle(&insert(&mut s, 200.0, json!({"T": "A-2"})));
    // Not one at a time, not only visible ones: every reference of B, tag T, any value.
    s.script("-attedit\nn\nn\nb\nt\n\nA-\nX-\n").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!((value(&s, a, "T"), value(&s, b, "T")), ("X-1".into(), "X-2".into()));
    assert_eq!(value(&s, a, "U"), "A-9", "tag specification filters");
    assert!(s.log.iter().any(|l| l == "2 attributes changed."), "{:?}", s.log);

    // The JSON form does the same.
    let r = s.execute("-attedit", &json!({"tag": "u", "find": "9", "replace": "8"})).unwrap();
    assert_eq!(r["changed"], 1);
    assert_eq!(value(&s, a, "U"), "A-8");
}

/// #4577: without `replace`, -ATTEDIT lists the matches and changes nothing (as FIND does);
/// deleting the matched text takes an explicit replace:"".
#[test]
fn dash_attedit_without_replace_lists_the_matches_and_changes_nothing() {
    let mut s = with_block();
    let a = handle(&insert(&mut s, 100.0, json!({"T": "AB-1 TEST", "U": "AB-9"})));
    let b = handle(&insert(&mut s, 200.0, json!({"T": "AB-2"})));
    let r = s.execute("-attedit", &json!({"find": "AB-"})).unwrap();
    assert_eq!(r["total"], 3, "{r}");
    let m = r["matches"].as_array().unwrap();
    assert!(m.iter().any(|x| x["handle"] == json!(a.hex()) && x["block"] == "B" && x["tag"] == "T" && x["value"] == "AB-1 TEST"), "{r}");
    assert!(m.iter().any(|x| x["handle"] == json!(b.hex()) && x["tag"] == "T"), "{r}");
    assert!(r.get("changed").is_none(), "{r}");
    assert_eq!(value(&s, a, "T"), "AB-1 TEST", "nothing changed");
    assert_eq!(value(&s, a, "U"), "AB-9");
    // An explicit empty replacement deletes the match.
    let r = s.execute("-attedit", &json!({"find": "AB-", "replace": ""})).unwrap();
    assert_eq!(r["changed"], 3);
    assert_eq!(value(&s, a, "T"), "1 TEST");
}

#[test]
fn dash_attedit_one_at_a_time_edits_the_selected_attributes() {
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({"T": "abc"})));
    type_lines(&mut s, &["-attedit", "y", "", "T", "", "105,0", ""]);
    assert!(s.prompt_text().contains("[Value/Position/Height/Angle/Style/Layer/Color/Next] <N>"), "{}", s.prompt_text());
    // Edit Position, Height, Angle, and Style
    type_lines(&mut s, &["p", "10,20", "h", "2.5", "a", "45", "s", "Standard"]);
    // Edit Value: change and replace
    type_lines(&mut s, &["v", "c", "b", "B", "v", "r", "replaced value", "n"]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(value(&s, h, "T"), "replaced value");
    assert_eq!(value(&s, h, "U"), "u");

    let EntityKind::Insert(ins) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not an insert") };
    let att = ins.attribs.iter().find(|a| a.tag == "T").unwrap();
    assert!((att.text.insert.x - 10.0).abs() < 1e-6);
    assert!((att.text.insert.y - 20.0).abs() < 1e-6);
    assert!((att.text.height - 2.5).abs() < 1e-6);
    assert!((att.text.rotation.to_degrees() - 45.0).abs() < 1e-4);
    assert_eq!(att.text.style, "Standard");
}

#[test]
fn attribute_tags_match_in_any_case_and_unknown_tags_are_reported() {
    let mut s = with_block();
    let r = insert(&mut s, 100.0, json!({"t": "two", "nope": "x"}));
    let h = handle(&r);
    assert_eq!(value(&s, h, "T"), "two");
    assert_eq!(r["unknownTags"], json!(["nope"]));

    let r = s.execute("attedit", &json!({"handle": h.hex(), "values": {"t": "three", "u": 4, "W": "w"}})).unwrap();
    assert_eq!(r["changed"], 2);
    assert_eq!(r["unknownTags"], json!(["W"]));
    assert_eq!((value(&s, h, "T"), value(&s, h, "U")), ("three".into(), "4".into()));

    let r = s.execute("attedit", &json!({"handle": h.hex(), "values": {"T": "four"}})).unwrap();
    assert_eq!(r, json!({"changed": 1}));
}

#[test]
fn attedit_takes_a_selected_block_reference_at_once() {
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({})));
    s.set_selection(vec![h]);
    s.cmdline("attedit").unwrap();
    assert!(s.prompt_text().contains("Enter value for T <one>"), "{}", s.prompt_text());
    type_lines(&mut s, &["picked", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!((value(&s, h, "T"), value(&s, h, "U")), ("picked".into(), "u".into()));
}

#[test]
fn attedit_ignores_a_preselected_line_but_reports_a_locked_pick() {
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({})));
    s.execute("line", &json!({"points": [[0, 50], [10, 50]]})).unwrap();
    s.execute("layer.set", &json!({"name": "0", "locked": true})).unwrap();
    assert_eq!(s.execute("select", &json!({"at": [5, 50]})).unwrap()["selected"], 1);
    s.log.clear();
    s.cmdline("attedit").unwrap();
    assert!(s.prompt_text().contains("Select block reference"), "{}", s.prompt_text());
    assert!(s.log.iter().all(|l| l.starts_with("Command:")), "{:?}", s.log);

    s.cmdline("105,0").unwrap();
    assert!(s.log.iter().any(|l| l.contains("the reference is on a locked layer")), "{:?}", s.log);
    assert!(s.prompt_text().contains("Select block reference"), "{}", s.prompt_text());
    assert_eq!((value(&s, h, "T"), value(&s, h, "U")), ("one".into(), "u".into()));
}

#[test]
fn eattedit_reports_a_locked_preselection_before_asking_for_values() {
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({})));
    s.execute("layer.set", &json!({"name": "0", "locked": true})).unwrap();
    s.set_selection(vec![h]);
    s.cmdline("eattedit").unwrap();
    assert!(s.log.iter().any(|l| l.contains("the reference is on a locked layer")), "{:?}", s.log);
    assert!(s.prompt_text().contains("Select block reference"), "{}", s.prompt_text());
}

#[test]
fn attedit_rechecks_the_lock_before_applying_any_answers() {
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({})));
    type_lines(&mut s, &["attedit", "105,0", "first"]);
    s.execute("layer.set", &json!({"name": "0", "locked": true})).unwrap();
    s.cmdline("refused").unwrap();
    assert_eq!((value(&s, h, "T"), value(&s, h, "U")), ("one".into(), "u".into()));
    assert!(s.log.iter().any(|l| l.contains("the reference is on a locked layer")), "{:?}", s.log);
    assert!(s.prompt_text().contains("Enter value for U"), "{}", s.prompt_text());

    s.execute("layer.set", &json!({"name": "0", "locked": false})).unwrap();
    s.cmdline("retry").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!((value(&s, h, "T"), value(&s, h, "U")), ("first".into(), "retry".into()));
}

#[test]
fn attedit_leaves_constant_attributes_and_locked_references_alone() {
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({})));
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs[1].constant = true;
            }
        })
        .unwrap();
    let rows = cadcraft_engine::attributes(s.doc().unwrap(), h);
    assert_eq!(rows.iter().map(|r| (r.tag.as_str(), r.editable)).collect::<Vec<_>>(), [("T", true), ("U", false)]);

    let r = s.execute("attedit", &json!({"handle": h.hex(), "values": {"T": "t2", "U": "u2"}})).unwrap();
    assert_eq!((r["changed"].clone(), r["constantTags"].clone()), (json!(1), json!(["U"])));
    assert_eq!((value(&s, h, "T"), value(&s, h, "U")), ("t2".into(), "u".into()));
    // One undo step.
    s.undo().unwrap();
    assert_eq!(value(&s, h, "T"), "one");

    // Not a block reference, a value too long, a locked layer.
    let line = s.execute("line", &json!({"points": [[0, 50], [10, 50]]})).unwrap()["handles"][0].clone();
    assert!(s.execute("attedit", &json!({"handle": line, "values": {"T": "x"}})).is_err());
    assert!(s.execute("attedit", &json!({"handle": h.hex(), "values": {"T": "x".repeat(70_000)}})).is_err());
    s.execute("layer.set", &json!({"name": "0", "locked": true})).unwrap();
    let e = s.execute("attedit", &json!({"handle": h.hex(), "values": {"T": "x"}})).unwrap_err().to_string();
    assert!(e.contains("locked"), "{e}");
    assert_eq!(value(&s, h, "T"), "one");
}

#[test]
fn attedit_at_changes_one_of_two_attributes_sharing_a_tag() {
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({})));
    // As a DXF reference may carry them: the second attribute's tag is T too.
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs[1].tag = "T".into();
            }
        })
        .unwrap();
    let values = |s: &Session| -> Vec<String> {
        let EntityKind::Insert(i) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not an insert") };
        i.attribs.iter().map(|a| a.text.value.clone()).collect()
    };
    let r = s.execute("attedit", &json!({"handle": h.hex(), "at": {"1": "second"}})).unwrap();
    assert_eq!(r, json!({"changed": 1}));
    assert_eq!(values(&s), ["one", "second"]);
    // By tag, every attribute with it, as before.
    s.execute("attedit", &json!({"handle": h.hex(), "values": {"t": "both"}})).unwrap();
    assert_eq!(values(&s), ["both", "both"]);
    // Hostile places are refused and change nothing.
    for at in [json!({"2": "x"}), json!({"-1": "x"}), json!({"one": "x"}), json!({"0": [1]}), json!([1]), json!({"18446744073709551616": "x"})] {
        assert!(s.execute("attedit", &json!({"handle": h.hex(), "at": at})).is_err(), "{at}");
    }
    assert_eq!(values(&s), ["both", "both"]);
}

/// -ATTEDIT Position moves an aligned or fit attribute without losing its baseline: both of its
/// points move by the same offset (setting both to the picked point would leave no direction or
/// length to fit the text between).
#[test]
fn dash_attedit_position_keeps_an_aligned_attributes_baseline() {
    use cadcraft_doc::HAlign;
    use cadcraft_geom::Vec3;
    for halign in [HAlign::Aligned, HAlign::Fit] {
        let mut s = with_block();
        let h = handle(&insert(&mut s, 100.0, json!({"T": "abc"})));
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    for a in i.attribs.iter_mut().filter(|a| a.tag == "T") {
                        a.text.halign = halign;
                        a.text.insert = Vec3::new(100.0, 1.0, 0.0);
                        a.text.align_pt = Some(Vec3::new(104.0, 1.0, 0.0));
                    }
                }
            })
            .unwrap();
        type_lines(&mut s, &["-attedit", "y", "", "T", "", "105,0", "", "p", "10,20", "n"]);
        assert!(s.running.is_none(), "{}", s.prompt_text());
        let EntityKind::Insert(ins) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not an insert") };
        let t = &ins.attribs.iter().find(|a| a.tag == "T").unwrap().text;
        assert!(t.insert.xy().near(cadcraft_geom::Vec2::new(10.0, 20.0), 1e-9), "{halign:?}: {:?}", t.insert);
        assert!(t.align_pt.is_some_and(|p| p.xy().near(cadcraft_geom::Vec2::new(14.0, 20.0), 1e-9)), "{halign:?}: {:?}", t.align_pt);
    }
}

/// Change attribute T of reference `h` in place.
fn set_t(s: &mut Session, h: Handle, f: impl Fn(&mut cadcraft_doc::Attrib)) {
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                for a in i.attribs.iter_mut().filter(|a| a.tag == "T") {
                    f(a);
                }
            }
        })
        .unwrap();
}

fn attrib_t(s: &Session, h: Handle) -> cadcraft_doc::Attrib {
    let EntityKind::Insert(i) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not an insert") };
    i.attribs.iter().find(|a| a.tag == "T").unwrap().clone()
}

/// -ATTEDIT Angle turns an aligned or fit attribute's baseline (which sets its direction) about
/// its insertion point, keeping its length.
#[test]
fn dash_attedit_angle_turns_an_aligned_attributes_baseline() {
    use cadcraft_doc::HAlign;
    use cadcraft_geom::{Vec2, Vec3};
    for halign in [HAlign::Aligned, HAlign::Fit] {
        let mut s = with_block();
        let h = handle(&insert(&mut s, 100.0, json!({"T": "abc"})));
        set_t(&mut s, h, |a| {
            a.text.halign = halign;
            a.text.insert = Vec3::new(100.0, 1.0, 0.0);
            a.text.align_pt = Some(Vec3::new(104.0, 1.0, 0.0));
        });
        type_lines(&mut s, &["-attedit", "y", "", "T", "", "105,0", "", "a", "90", "n"]);
        assert!(s.running.is_none(), "{}", s.prompt_text());
        let t = attrib_t(&s, h).text;
        assert!(t.insert.xy().near(Vec2::new(100.0, 1.0), 1e-9), "{halign:?}: {:?}", t.insert);
        assert!(t.align_pt.is_some_and(|p| p.xy().near(Vec2::new(100.0, 5.0), 1e-9)), "{halign:?}: {:?}", t.align_pt);
        assert!((t.rotation.to_degrees() - 90.0).abs() < 1e-9, "{halign:?}: {}", t.rotation);
    }
}

/// A height or angle picked at -ATTEDIT is measured from the point the text is placed by: the
/// alignment point of justified text.
#[test]
fn dash_attedit_picked_height_and_angle_start_at_the_justification_point() {
    use cadcraft_doc::HAlign;
    use cadcraft_geom::Vec3;
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({"T": "abc"})));
    set_t(&mut s, h, |a| {
        a.text.halign = HAlign::Center;
        a.text.insert = Vec3::new(100.0, 1.0, 0.0);
        a.text.align_pt = Some(Vec3::new(110.0, 1.0, 0.0));
    });
    type_lines(&mut s, &["-attedit", "y", "", "T", "", "105,0", "", "h", "110,6", "a", "110,6", "n"]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let t = attrib_t(&s, h).text;
    assert!((t.height - 5.0).abs() < 1e-9, "{}", t.height);
    assert!((t.rotation.to_degrees() - 90.0).abs() < 1e-9, "{}", t.rotation.to_degrees());
}

/// A multiline attribute is drawn as its multiline text: -ATTEDIT Position, Height and Angle
/// change that text, and a picked angle starts at its insertion point.
#[test]
fn dash_attedit_edits_a_multiline_attributes_text() {
    use cadcraft_doc::{MText, MultilineAttrib};
    use cadcraft_geom::{Vec2, Vec3};
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({"T": "abc"})));
    let mtext = MText {
        insert: Vec3::new(120.0, 3.0, 0.0),
        height: 2.0,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: "abc".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    set_t(&mut s, h, |a| a.multiline = Some(MultilineAttrib { mtext: mtext.clone(), read_as: "abc".into() }));
    let before = attrib_t(&s, h).text.insert;
    type_lines(&mut s, &["-attedit", "y", "", "T", "", "105,0", "", "p", "10,20", "h", "2.5", "a", "10,30", "n"]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let a = attrib_t(&s, h);
    let m = a.multiline.as_ref().unwrap().mtext.clone();
    assert!(m.insert.xy().near(Vec2::new(10.0, 20.0), 1e-9), "{:?}", m.insert);
    // The single-line text moves with it.
    assert!((a.text.insert - before).xy().near(Vec2::new(-110.0, 17.0), 1e-9), "{:?}", a.text.insert);
    assert!((m.height - 2.5).abs() < 1e-9 && (a.text.height - 2.5).abs() < 1e-9, "{} {}", m.height, a.text.height);
    assert!((m.rotation.to_degrees() - 90.0).abs() < 1e-9, "{}", m.rotation.to_degrees());
}

/// The Height, Angle and Style defaults of a multiline attribute are its multiline text's, which
/// is what is drawn; a single-line attribute's are its text's.
#[test]
fn dash_attedit_defaults_of_a_multiline_attribute_come_from_its_multiline_text() {
    use cadcraft_doc::{MText, MultilineAttrib};
    use cadcraft_geom::Vec3;
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({"T": "abc"})));
    let mtext = MText {
        insert: Vec3::new(120.0, 3.0, 0.0),
        height: 3.5,
        width: 0.0,
        attach: 1,
        rotation: 30f64.to_radians(),
        style: "NOTES".into(),
        contents: "abc".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    };
    set_t(&mut s, h, |a| {
        a.text.height = 1.25;
        a.text.rotation = 0.0;
        a.text.style = "Standard".into();
        a.multiline = Some(MultilineAttrib { mtext: mtext.clone(), read_as: "abc".into() });
    });
    type_lines(&mut s, &["-attedit", "y", "", "T", "", "105,0", "", "h"]);
    assert!(s.prompt_text().contains("<3.5000>"), "{}", s.prompt_text());
    type_lines(&mut s, &["", "a"]);
    assert!(s.prompt_text().contains("<30.0000>"), "{}", s.prompt_text());
    type_lines(&mut s, &["", "s"]);
    assert!(s.prompt_text().contains("<NOTES>"), "{}", s.prompt_text());
    type_lines(&mut s, &["", "n"]);
    assert!(s.running.is_none(), "{}", s.prompt_text());

    // A single-line attribute keeps its text's.
    let g = handle(&insert(&mut s, 200.0, json!({"T": "abc"})));
    set_t(&mut s, g, |a| {
        a.text.height = 1.25;
        a.text.style = "Standard".into();
    });
    type_lines(&mut s, &["-attedit", "y", "", "T", "", "205,0", "", "h"]);
    assert!(s.prompt_text().contains("<1.2500>"), "{}", s.prompt_text());
    type_lines(&mut s, &["", "s"]);
    assert!(s.prompt_text().contains("<Standard>"), "{}", s.prompt_text());
}

#[test]
fn attedit_gives_the_values_to_every_reference_among_several_handles() {
    let mut s = with_block();
    let a = handle(&insert(&mut s, 100.0, json!({"T": "a"})));
    let b = handle(&insert(&mut s, 200.0, json!({"T": "b"})));
    let ids = json!([a.hex(), b.hex()]);
    // No reference has `X`: only a tag that no reference has is unknown.
    let r = s.execute("attedit", &json!({"handles": ids, "values": {"t": "same", "X": "x"}})).unwrap();
    assert_eq!((r["changed"].clone(), r["unknownTags"].clone()), (json!(2), json!(["X"])));
    assert_eq!((value(&s, a, "T"), value(&s, b, "T")), ("same".into(), "same".into()));
    // One undo step for all of them.
    s.undo().unwrap();
    assert_eq!((value(&s, a, "T"), value(&s, b, "T")), ("a".into(), "b".into()));
}

#[test]
fn attedit_among_several_handles_leaves_locked_references_alone_and_refuses_a_bad_request_whole() {
    let mut s = with_block();
    let a = handle(&insert(&mut s, 100.0, json!({"T": "a"})));
    s.execute("layer.new", &json!({"name": "L", "current": true})).unwrap();
    let b = handle(&insert(&mut s, 200.0, json!({"T": "b"})));
    s.execute("layer.set", &json!({"name": "L", "locked": true})).unwrap();
    let ids = json!([a.hex(), b.hex()]);
    let r = s.execute("attedit", &json!({"handles": ids, "values": {"T": "new"}})).unwrap();
    assert_eq!((r["changed"].clone(), r["locked"].clone()), (json!(1), json!(1)));
    assert_eq!((value(&s, a, "T"), value(&s, b, "T")), ("new".into(), "b".into()));
    // A request that cannot be done changes none of the references: a value too long for the second.
    let before = (value(&s, a, "T"), value(&s, b, "T"));
    let line = s.execute("line", &json!({"points": [[0, 50], [10, 50]]})).unwrap()["handles"][0].clone();
    assert!(s.execute("attedit", &json!({"handles": [a.hex(), line], "values": {"T": "x"}})).is_err());
    assert!(s.execute("attedit", &json!({"handles": [a.hex(), b.hex()], "values": {"T": "x".repeat(70_000)}})).is_err());
    assert_eq!(before, (value(&s, a, "T"), value(&s, b, "T")));
    // Every reference locked is refused; a place goes with one handle only.
    assert!(s.execute("attedit", &json!({"handles": [b.hex()], "values": {"T": "x"}})).is_err());
    assert!(s.execute("attedit", &json!({"handles": [a.hex(), b.hex()], "at": {"0": "x"}})).is_err());
    // Handles that are one reference are one place to edit: `at` works as with `handle`.
    s.execute("attedit", &json!({"handles": [a.hex(), a.hex()], "at": {"0": "z"}})).unwrap();
    assert_eq!(value(&s, a, "T"), "z");
}

#[test]
fn attedit_among_several_handles_checks_every_value_and_names_only_tags_no_reference_has() {
    let mut s = with_block();
    // A second block whose only attribute, V, no reference of the first has.
    s.execute("attdef", &json!({"tag": "V", "default": "v", "at": [0, 1]})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "C", "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
    let a = handle(&insert(&mut s, 100.0, json!({})));
    s.execute("layer.new", &json!({"name": "L", "current": true})).unwrap();
    let c = handle(&s.execute("insert", &json!({"name": "C", "at": [200, 0]})).unwrap());
    s.execute("layer.set", &json!({"name": "L", "locked": true})).unwrap();
    let both = json!([a.hex(), c.hex()]);
    // A value too long for a tag only the locked reference has still refuses the whole request.
    assert!(s.execute("attedit", &json!({"handles": both, "values": {"T": "x", "V": "x".repeat(70_000)}})).is_err());
    assert_eq!(value(&s, a, "T"), "one");
    // That tag exists on a reference, though a locked one, so it is not reported as unknown.
    let r = s.execute("attedit", &json!({"handles": both, "values": {"T": "x", "V": "y", "W": "z"}})).unwrap();
    assert_eq!(r["unknownTags"], json!(["W"]));
    assert_eq!(value(&s, c, "V"), "v");
    // A place goes with one reference: a `handle`, or `handles` that are one, not with two.
    assert!(s.execute("attedit", &json!({"handles": both, "at": {"0": "z"}})).is_err());
    assert!(s.execute("attedit", &json!({"handles": [a.hex()], "at": {"0": "z"}})).is_ok());
    assert_eq!(value(&s, a, "T"), "z");
}

/// Two block references that are unlocked, of blocks with different attributes: `B` has T and U, `C` only V.
fn one_of_each_block() -> (Session, Handle, Handle) {
    let mut s = with_block();
    s.execute("attdef", &json!({"tag": "V", "default": "v", "at": [0, 1]})).unwrap();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "C", "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
    let a = handle(&insert(&mut s, 100.0, json!({})));
    let c = handle(&s.execute("insert", &json!({"name": "C", "at": [200, 0]})).unwrap());
    (s, a, c)
}

#[test]
fn attedit_refuses_a_value_too_long_for_a_later_reference_before_changing_the_first() {
    let (mut s, a, c) = one_of_each_block();
    assert!(s.execute("attedit", &json!({"handles": [a.hex(), c.hex()], "values": {"T": "x", "V": "x".repeat(70_000)}})).is_err());
    assert_eq!((value(&s, a, "T"), value(&s, c, "V")), ("one".into(), "v".into()), "neither reference changed");
}

#[test]
fn attedit_refuses_several_handles_that_are_all_on_a_locked_layer() {
    let mut s = with_block();
    s.execute("layer.new", &json!({"name": "L", "current": true})).unwrap();
    let a = handle(&insert(&mut s, 100.0, json!({"T": "a"})));
    let b = handle(&insert(&mut s, 200.0, json!({"T": "b"})));
    s.execute("layer.set", &json!({"name": "L", "locked": true})).unwrap();
    assert!(s.execute("attedit", &json!({"handles": [a.hex(), b.hex()], "values": {"T": "x"}})).is_err());
    assert_eq!((value(&s, a, "T"), value(&s, b, "T")), ("a".into(), "b".into()));
}

#[test]
fn attedit_among_several_handles_leaves_a_value_with_line_breaks_to_the_dialog() {
    let mut s = with_block();
    let a = handle(&insert(&mut s, 100.0, json!({"T": "a"})));
    let b = handle(&insert(&mut s, 200.0, json!({"T": "b"})));
    set_t(&mut s, b, |t| t.text.value = "two\nlines".into());
    let r = s.execute("attedit", &json!({"handles": [a.hex(), b.hex()], "values": {"T": "x"}})).unwrap();
    assert_eq!((value(&s, a, "T"), value(&s, b, "T")), ("x".into(), "two\nlines".into()));
    assert_eq!((r["changed"].clone(), r["multilineTags"].clone()), (json!(1), json!(["T"])));
    // One reference alone is edited whole, as the dialog does.
    s.execute("attedit", &json!({"handle": b.hex(), "values": {"T": "y"}})).unwrap();
    assert_eq!(value(&s, b, "T"), "y");
}

#[test]
fn attedit_without_a_handle_edits_only_the_first_selected_object() {
    let mut s = with_block();
    let a = handle(&insert(&mut s, 100.0, json!({"T": "a"})));
    let b = handle(&insert(&mut s, 200.0, json!({"T": "b"})));
    s.set_selection(vec![a, b]);
    s.execute("attedit", &json!({"values": {"T": "x"}})).unwrap();
    assert_eq!((value(&s, a, "T"), value(&s, b, "T")), ("x".into(), "b".into()));
}

#[test]
fn attedit_among_several_handles_treats_a_carriage_return_as_a_line_break() {
    let mut s = with_block();
    let a = handle(&insert(&mut s, 100.0, json!({"T": "a"})));
    let b = handle(&insert(&mut s, 200.0, json!({"T": "b"})));
    set_t(&mut s, b, |t| t.text.value = "one\rtwo".into());
    let r = s.execute("attedit", &json!({"handles": [a.hex(), b.hex()], "values": {"T": "x"}})).unwrap();
    assert_eq!((value(&s, a, "T"), value(&s, b, "T")), ("x".into(), "one\rtwo".into()));
    assert_eq!(r["multilineTags"], json!(["T"]));
}

#[test]
fn attedit_among_several_handles_does_not_spread_a_replacement_with_line_breaks() {
    let mut s = with_block();
    let a = handle(&insert(&mut s, 100.0, json!({"T": "a"})));
    let b = handle(&insert(&mut s, 200.0, json!({"T": "b"})));
    let r = s.execute("attedit", &json!({"handles": [a.hex(), b.hex()], "values": {"T": "one\ntwo"}})).unwrap();
    assert_eq!((value(&s, a, "T"), value(&s, b, "T")), ("a".into(), "b".into()));
    assert_eq!((r["changed"].clone(), r["multilineTags"].clone()), (json!(0), json!(["T"])));
    // One reference alone takes it, as before.
    s.execute("attedit", &json!({"handle": a.hex(), "values": {"T": "one\ntwo"}})).unwrap();
    assert_eq!(value(&s, a, "T"), "one\ntwo");
}

/// "Only attributes visible on screen" and one at a time take the attributes the drawing shows:
/// none while ATTDISP is Off, and none hidden with its definition by a visibility state.
#[test]
fn dash_attedit_takes_only_the_attributes_that_are_drawn() {
    let mut s = with_block();
    let h = handle(&insert(&mut s, 100.0, json!({"T": "A-1", "U": "A-2"})));
    let change = |s: &mut Session, f: &dyn Fn(&mut cadcraft_doc::Insert)| {
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let EntityKind::Insert(i) = &mut e.kind else { panic!("not an insert") };
                f(i);
            })
            .unwrap();
    };
    let selected = |s: &mut Session, one_at_a_time: bool| {
        s.log.clear();
        s.script(if one_at_a_time { "-attedit\ny\n\n\n\n100,0\n\n" } else { "-attedit\nn\ny\n\n\n\n100,0\n\n" }).unwrap();
        s.cancel();
        s.log.iter().find_map(|l| l.split_once(" attribute").filter(|(_, r)| r.contains("selected")).map(|(n, _)| n.to_string()))
    };
    for one_at_a_time in [false, true] {
        for (mode, hidden, invisible, expected) in [
            ("normal", false, false, "2"),
            ("off", false, false, "0"),
            ("normal", true, false, "1"),
            ("normal", false, true, "1"),
            ("on", false, true, "2"),
            ("on", true, true, "1"),
        ] {
            s.execute("attdisp", &json!({"mode": mode})).unwrap();
            change(&mut s, &|i| {
                i.attribs[0].modes.hidden = hidden;
                i.attribs[1].invisible = invisible && !hidden;
            });
            assert_eq!(selected(&mut s, one_at_a_time).as_deref(), Some(expected), "{mode} {hidden} {invisible} {one_at_a_time}");
        }
    }
    // Asked for the ones not on screen too, and in the JSON form, they are all changed.
    s.execute("attdisp", &json!({"mode": "off"})).unwrap();
    s.script("-attedit\nn\nn\n\n\n\nA-\nX-\n").unwrap();
    assert_eq!((value(&s, h, "T"), value(&s, h, "U")), ("X-1".into(), "X-2".into()));
    assert_eq!(s.execute("-attedit", &json!({"find": "X", "replace": "Y"})).unwrap()["changed"], 2);
}
