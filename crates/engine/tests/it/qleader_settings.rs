//! QLEADER's Settings: the Leader Settings dialog's tabs as Autodesk describes them
//! (<https://help.autodesk.com/view/ACD/2024/ENU/?guid=GUID-3351DB2D-FDD5-42AD-981F-782862C524BD>),
//! held for the session and set with `qleader.settings`, change what QLEADER asks and draws.
//! Where a setting's geometry isn't described there, the tests pin our own choice (named so).

use cadcraft_engine::doc::{EntityKind, Insert, Leader, MText, Tolerance};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Input, QLeaderAnnotation, QLeaderAttach, QLeaderReuse, QLeaderReused, QLeaderSettings, Session};
use serde_json::{Value, json};

/// A drawing with DIMTAD 1, DIMGAP 0.625, DIMASZ 2.5, DIMSCALE 1 and DIMTXT 2.5, as `qleader.rs`.
fn session() -> Session {
    let mut s = Session::new();
    for (name, v) in [("DIMTAD", 1.0), ("DIMGAP", 0.625), ("DIMASZ", 2.5), ("DIMSCALE", 1.0), ("DIMTXT", 2.5)] {
        s.execute("setvar", &json!({ "name": name, "value": v })).unwrap();
    }
    s
}

fn set(s: &mut Session, p: Value) -> Value {
    s.execute("qleader.settings", &p).unwrap()
}

fn leaders(s: &Session) -> Vec<Leader> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Leader(l) = &e.kind { Some(l.clone()) } else { None }).collect()
}

fn mtexts(s: &Session) -> Vec<MText> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::MText(m) = &e.kind { Some(m.clone()) } else { None }).collect()
}

fn inserts(s: &Session) -> Vec<Insert> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.clone()) } else { None }).collect()
}

fn tolerances(s: &Session) -> Vec<Tolerance> {
    s.doc().unwrap().model.iter().filter_map(|e| if let EntityKind::Tolerance(t) = &e.kind { Some(t.clone()) } else { None }).collect()
}

fn vertices(l: &Leader) -> Vec<(f64, f64)> {
    let r = |v: f64| (v * 1e9).round() / 1e9;
    l.vertices.iter().map(|p| (r(p.x), r(p.y))).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// Types each of `inputs` and gives the prompts asked before each.
fn typed(s: &mut Session, inputs: &[&str]) -> Vec<String> {
    let mut asked = Vec::new();
    for t in inputs {
        asked.push(s.current_prompt().map(|p| p.display()).unwrap_or_default());
        s.cmdline(t).unwrap();
    }
    asked
}

fn qleader(s: &mut Session, inputs: &[&str]) -> Vec<String> {
    s.cmdline("QLEADER").unwrap();
    let asked = typed(s, inputs);
    assert!(s.running.is_none(), "{inputs:?}: {}", s.prompt_text());
    asked
}

#[test]
fn the_defaults_are_what_qleader_did_and_json_lists_them() {
    assert_eq!(Session::new().last_used.qleader, QLeaderSettings::default());
    let mut s = session();
    let got = set(&mut s, json!({}));
    assert_eq!(
        got,
        json!({
            "annotation": "mtext", "promptWidth": true, "leftJustify": false, "reuse": "none", "leader": "straight",
            "arrowhead": null, "maxPoints": 3, "firstAngle": 0.0, "secondAngle": 0.0, "attachLeft": "middleOfBottomLine",
            "attachRight": "middleOfTopLine", "underline": false, "reused": false,
        })
    );
    // Null parameters are no change, as `{}`.
    assert_eq!(s.execute("qleader.settings", &Value::Null).unwrap(), got);
}

#[test]
fn settings_open_the_dialog_and_enter_closes_it() {
    let mut s = session();
    s.cmdline("QLEADER").unwrap();
    assert_eq!(s.settings_dialog(), None);
    s.cmdline("S").unwrap();
    assert_eq!(s.settings_dialog(), Some("qleader"));
    // What the dialog's OK does: the settings, then Enter back to the first point.
    set(&mut s, json!({ "annotation": "none" }));
    s.input(Input::Enter).unwrap();
    assert_eq!(s.settings_dialog(), None);
    assert_eq!(s.current_prompt().unwrap().display(), "Specify first leader point, or [Settings] <Settings>:");
    // The settings changed the command already running: no annotation is asked.
    typed(&mut s, &["0,0", "20,15", "40,15"]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(leaders(&s).len(), 1);
    assert!(mtexts(&s).is_empty());
    // A point given while the dialog is open closes it and is the first point; a keyword keeps
    // the first point's prompt.
    let mut s = session();
    s.cmdline("QLEADER").unwrap();
    s.cmdline("").unwrap();
    s.cmdline("S").unwrap();
    assert_eq!(s.settings_dialog(), None);
    s.cmdline("").unwrap();
    s.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
    assert_eq!(s.settings_dialog(), None);
    assert_eq!(s.current_prompt().unwrap().display(), "Specify next point:");
    // Escape while it is open cancels the command; nothing is drawn.
    let mut s = session();
    s.cmdline("QLEADER").unwrap();
    s.cmdline("S").unwrap();
    s.input(Input::Cancel).unwrap();
    assert!(s.running.is_none());
    assert_eq!(s.doc().unwrap().model.iter().count(), 0);
}

#[test]
fn a_script_gets_no_dialog() {
    let mut s = session();
    s.cmdline("(command \"_.QLEADER\" \"_S\")").unwrap();
    assert_eq!(s.settings_dialog(), None);
    assert!(s.log.iter().any(|l| l.contains("qleader.settings")), "{:?}", s.log);
    assert!(!s.log.iter().any(|l| l.contains("not available")), "{:?}", s.log);
}

#[test]
fn the_json_form_refuses_unknown_keys_and_values_and_changes_nothing() {
    let mut s = session();
    s.execute("line", &json!({ "points": [[100, 0], [110, 0]] })).unwrap();
    s.cmdline("(command \"_.-BLOCK\" \"QB\" '(100.0 0.0) (entlast) \"\")").unwrap();
    // An anonymous block (a dimension's, say) is no arrowhead to choose.
    let d = s.doc_mut().unwrap();
    let anon = cadcraft_engine::doc::Block { name: "*U9".into(), anonymous: true, ..d.block("QB").unwrap().as_ref().clone() };
    d.blocks.insert("*U9".into(), std::sync::Arc::new(anon));
    for bad in [
        json!({ "arrowhead": "*U9" }),
        json!({ "bogus": 1 }),
        json!({ "annotation": "Mtext" }),
        json!({ "annotation": "text" }),
        json!({ "annotation": 1 }),
        json!({ "reuse": "later" }),
        json!({ "leader": "curved" }),
        json!({ "arrowhead": "_NOPE" }),
        json!({ "arrowhead": 5 }),
        json!({ "maxPoints": 1 }),
        json!({ "maxPoints": 65 }),
        json!({ "maxPoints": 2.5 }),
        json!({ "maxPoints": "nolimit" }),
        json!({ "firstAngle": -1 }),
        json!({ "secondAngle": 361 }),
        json!({ "secondAngle": "15" }),
        json!({ "attachLeft": "middle" }),
        json!({ "attachRight": null }),
        json!({ "underline": "yes" }),
        json!({ "promptWidth": 1 }),
        json!({ "leftJustify": null }),
        json!({ "reused": "no" }),
        json!([1, 2]),
        // A valid key with an invalid one: neither is taken.
        json!({ "annotation": "none", "maxPoints": 0 }),
    ] {
        let e = s.execute("qleader.settings", &bad);
        assert!(e.is_err(), "{bad}");
        assert_eq!(s.last_used.qleader, QLeaderSettings::default(), "{bad}");
    }
    let e = s.execute("qleader.settings", &json!({ "bogus": 1 })).unwrap_err().to_string();
    assert!(e.contains("unknown key `bogus`"), "{e}");
    // Every key at once, the edges of each range.
    let got = set(
        &mut s,
        json!({
            "annotation": "block", "promptWidth": false, "leftJustify": true, "reuse": "next", "leader": "spline",
            "arrowhead": "_dot", "maxPoints": 64, "firstAngle": 360, "secondAngle": 0, "attachLeft": "topOfTopLine",
            "attachRight": "bottomOfBottomLine", "underline": true,
        }),
    );
    let q = &s.last_used.qleader;
    assert_eq!(q.annotation, QLeaderAnnotation::Block);
    assert_eq!(q.reuse, QLeaderReuse::Next);
    assert!(q.spline && q.left_justify && q.underline && !q.prompt_width);
    // An arrowhead is stored by its own name, whatever the case typed.
    assert_eq!(q.arrowhead.as_deref(), Some("_DOT"));
    assert_eq!(q.max_points, Some(64));
    assert!(near(q.angles[0], std::f64::consts::TAU) && q.angles[1] == 0.0);
    assert_eq!((q.attach_left, q.attach_right), (QLeaderAttach::TopOfTopLine, QLeaderAttach::BottomOfBottomLine));
    assert_eq!(got["arrowhead"], "_DOT");
    assert_eq!(got["firstAngle"], 360.0);
    // No limit, a block as the arrowhead, and back to the style's arrowhead.
    assert_eq!(set(&mut s, json!({ "maxPoints": "noLimit", "arrowhead": "QB" }))["maxPoints"], "noLimit");
    assert_eq!(s.last_used.qleader.arrowhead.as_deref(), Some("QB"));
    assert_eq!(set(&mut s, json!({ "arrowhead": null }))["arrowhead"], Value::Null);
}

#[test]
fn number_of_points_and_angle_constraints() {
    // 2 points: the annotation is asked after the second.
    let mut s = session();
    set(&mut s, json!({ "maxPoints": 2 }));
    let asked = qleader(&mut s, &["0,0", "20,15", "0", "ABC", ""]);
    assert_eq!(asked[2], "Specify text width <0>:");
    assert_eq!(vertices(&leaders(&s)[0]), [(0.0, 0.0), (17.5, 15.0), (20.0, 15.0)]);
    // No limit: points until Enter.
    let mut s = session();
    set(&mut s, json!({ "maxPoints": "noLimit", "annotation": "none" }));
    let asked = qleader(&mut s, &["0,0", "10,5", "20,5", "30,10", "40,10", ""]);
    assert_eq!(asked[4], "Specify next point:");
    assert_eq!(vertices(&leaders(&s)[0]), [(0.0, 0.0), (10.0, 5.0), (20.0, 5.0), (30.0, 10.0), (40.0, 10.0)]);
    // 4 points: the fourth ends them.
    let mut s = session();
    set(&mut s, json!({ "maxPoints": 4, "annotation": "none" }));
    qleader(&mut s, &["0,0", "10,5", "20,5", "30,10"]);
    assert_eq!(leaders(&s)[0].vertices.len(), 4);
    // Angles as MLEADER's (our choice where the page gives no rule): each segment keeps its length
    // and turns to the nearest multiple; the third segment is free.
    let mut s = session();
    set(&mut s, json!({ "maxPoints": 4, "annotation": "none", "firstAngle": 45, "secondAngle": 180 }));
    qleader(&mut s, &["0,0", "10,9", "30,12", "40,20"]);
    let v = &leaders(&s)[0].vertices;
    let r1 = (10f64 * 10.0 + 9.0 * 9.0).sqrt() / 2f64.sqrt();
    assert!(near(v[1].x, r1) && near(v[1].y, r1), "{v:?}");
    let r2 = (30.0 - r1).hypot(12.0 - r1);
    assert!(near(v[2].x, r1 + r2) && near(v[2].y, r1), "{v:?}");
    assert!(near(v[3].x, 40.0) && near(v[3].y, 20.0), "{v:?}");
}

#[test]
fn spline_and_arrowheads() {
    let mut s = session();
    set(&mut s, json!({ "leader": "spline", "arrowhead": "_DOT" }));
    qleader(&mut s, &["0,0", "20,15", "35,30", "0", "ABC", ""]);
    let l = &leaders(&s)[0];
    // A spline takes no hook line, as LEADER's.
    assert!(l.spline && l.arrow);
    assert_eq!(vertices(l), [(0.0, 0.0), (20.0, 15.0), (35.0, 30.0)]);
    assert_eq!(l.overrides.get("leaderArrowBlock"), Some(&json!("_DOT")));
    // None: no arrowhead, no override.
    let mut s = session();
    set(&mut s, json!({ "arrowhead": "_NONE" }));
    qleader(&mut s, &["0,0", "20,15", "40,15", "0", "ABC", ""]);
    let l = &leaders(&s)[0];
    assert!(!l.arrow && !l.spline);
    assert_eq!(l.overrides.get("leaderArrowBlock"), None);
    // The style's (the default): an arrowhead and no override of its own.
    let mut s = session();
    qleader(&mut s, &["0,0", "20,15", "40,15", "0", "ABC", ""]);
    let l = &leaders(&s)[0];
    assert!(l.arrow && l.overrides.get("leaderArrowBlock").is_none());
    // A block arrowhead the drawing no longer has (the settings outlive the drawing): the style's
    // arrowhead, said, and no reference to the missing block.
    let mut s = session();
    s.execute("line", &json!({ "points": [[100, 0], [110, 0]] })).unwrap();
    s.cmdline("(command \"_.-BLOCK\" \"ARR\" '(100.0 0.0) (entlast) \"\")").unwrap();
    set(&mut s, json!({ "arrowhead": "ARR" }));
    qleader(&mut s, &["0,0", "20,15", "40,15", "0", "ABC", ""]);
    assert_eq!(leaders(&s)[0].overrides.get("leaderArrowBlock"), Some(&json!("ARR")));
    s.last_used.qleader.arrowhead = Some("GONE".into());
    qleader(&mut s, &["0,50", "20,65", "40,65", "0", "ABC", ""]);
    let l = &leaders(&s)[1];
    assert!(l.arrow && l.overrides.get("leaderArrowBlock").is_none(), "{l:?}");
    assert!(s.log.iter().any(|t| t.contains("Block \"GONE\" not found")), "{:?}", s.log);
}

/// QLEADER with `settings`, a leader running right then one running left, each with two lines;
/// their texts.
fn two_texts(settings: Value) -> (MText, MText) {
    let mut s = session();
    set(&mut s, settings);
    qleader(&mut s, &["0,0", "20,15", "40,15", "0", "AB", "CD", ""]);
    qleader(&mut s, &["0,0", "-20,15", "-40,15", "0", "AB", "CD", ""]);
    let m = mtexts(&s);
    (m[0].clone(), m[1].clone())
}

#[test]
fn attachment_on_either_side() {
    // (attachment, the row's attach code offset, how far above the end the text's point is)
    for (name, row, lift) in [
        ("topOfTopLine", 0, 0.0),
        ("middleOfTopLine", 0, 1.25),
        ("middleOfText", 3, 0.0),
        ("middleOfBottomLine", 6, -1.25),
        ("bottomOfBottomLine", 6, 0.0),
    ] {
        let (right, left) = two_texts(json!({ "attachLeft": name, "attachRight": name }));
        assert_eq!((right.attach, near(right.insert.x, 40.625), near(right.insert.y, 15.0 + lift)), (row + 1, true, true), "{name}");
        assert_eq!((left.attach, near(left.insert.x, -40.625), near(left.insert.y, 15.0 + lift)), (row + 3, true, true), "{name}");
        assert_eq!(right.contents, "AB\\PCD");
    }
}

#[test]
fn underline_and_left_justify() {
    let (right, left) = two_texts(json!({ "underline": true }));
    assert_eq!(right.contents, "AB\\P\\LCD\\l");
    assert_eq!(left.contents, "AB\\P\\LCD\\l");
    // Always Left Justify: on the left the text is left-justified, its right side DIMGAP short of
    // the end (measured with the text's own layout); on the right nothing changes.
    let (right, left) = two_texts(json!({ "leftJustify": true }));
    assert_eq!((right.attach, near(right.insert.x, 40.625)), (1, true));
    assert_eq!(left.attach, 7);
    let s = session();
    let b = cadcraft_engine::render::layout_mtext_entity(s.doc().unwrap(), &left).bounds;
    assert!((b.max.x - -40.625).abs() < 1e-6, "{b:?}");
    assert!(left.insert.x < -40.625);
    // With a width the text's box is that wide, its right side DIMGAP short of the end.
    let mut s = session();
    set(&mut s, json!({ "leftJustify": true }));
    qleader(&mut s, &["0,0", "-20,15", "-40,15", "30", "AB", ""]);
    let m = &mtexts(&s)[0];
    assert!(near(m.insert.x, -70.625) && near(m.width, 30.0) && m.attach == 7, "{m:?}");
}

#[test]
fn prompt_for_width_off() {
    let mut s = session();
    set(&mut s, json!({ "promptWidth": false }));
    let asked = qleader(&mut s, &["0,0", "20,15", "40,15", "ABC", ""]);
    assert_eq!(asked[3], "Enter first line of annotation text <Mtext>:");
    assert!(near(mtexts(&s)[0].width, 0.0));
}

#[test]
fn copy_tolerance_block_and_none() {
    // Copy: the picked text, placed as LEADER places a copy.
    let mut s = session();
    s.cmdline("(command \"_.MTEXT\" '(60.0 40.0) '(90.0 30.0) \"MT\" \"\")").unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    set(&mut s, json!({ "annotation": "copy" }));
    s.cmdline("QLEADER").unwrap();
    let asked = typed(&mut s, &["0,0", "20,15", "40,15"]);
    assert_eq!(asked.len(), 3);
    assert_eq!(s.current_prompt().unwrap().display(), "Select an object to copy:");
    s.input(Input::Pick(vec![h])).unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let copy = mtexts(&s).into_iter().find(|m| m.contents == "MT" && near(m.insert.x, 40.625)).unwrap();
    assert!(near(copy.width, 30.0) && copy.attach == 4, "{copy:?}");
    // A copy of something that isn't text is refused and asked again.
    let line = s.execute("line", &json!({ "points": [[100, 0], [110, 0]] })).unwrap();
    let line = cadcraft_engine::doc::Handle::parse_hex(line["handles"][0].as_str().unwrap()).unwrap();
    s.cmdline("QLEADER").unwrap();
    typed(&mut s, &["0,0", "20,15", "40,15"]);
    s.input(Input::Pick(vec![line])).unwrap();
    assert_eq!(s.log.last().map(String::as_str), Some("The object is not text."));
    assert_eq!(s.current_prompt().unwrap().display(), "Select an object to copy:");
    s.cancel();

    // Tolerance: TOLERANCE's prompts, then the frame on the leader's end (our choice: the middle of
    // its near side there; the page doesn't say).
    let mut s = session();
    set(&mut s, json!({ "annotation": "tolerance" }));
    let asked = qleader(&mut s, &["0,0", "20,15", "40,15", "Flatness", "0.1", "", ""]);
    assert!(asked[3].starts_with("Enter geometric characteristic or [POsition/"), "{}", asked[3]);
    assert_eq!(asked[4], "Enter first tolerance value <none>:");
    let t = &tolerances(&s)[0];
    assert!(near(t.insert.x, 40.0) && near(t.insert.y, 15.0), "{t:?}");
    assert!(t.text.contains("0.1"), "{t:?}");
    // Running left: the frame's right side on the end. A sloped leader takes a hook line.
    let mut s = session();
    set(&mut s, json!({ "annotation": "tolerance", "maxPoints": 2 }));
    qleader(&mut s, &["0,0", "-20,15", "", "0.1", "", ""]);
    assert_eq!(vertices(&leaders(&s)[0]), [(0.0, 0.0), (-17.5, 15.0), (-20.0, 15.0)]);
    let t = tolerances(&s).remove(0);
    let b = cadcraft_engine::render::tolerance_in(s.doc().unwrap(), &t).bounds;
    assert!((b.max.x - -20.0).abs() < 1e-9 && ((b.min.y + b.max.y) / 2.0 - 15.0).abs() < 1e-9, "{b:?}");
    // An empty frame: said, and the leader stays alone.
    let mut s = session();
    set(&mut s, json!({ "annotation": "tolerance" }));
    qleader(&mut s, &["0,0", "20,15", "40,15", "None", "", "", ""]);
    assert!(s.log.iter().any(|l| l == "The feature control frame is empty."), "{:?}", s.log);
    assert_eq!(leaders(&s).len(), 1);
    assert!(tolerances(&s).is_empty());

    // Block: LEADER's block prompts; no hook line.
    let mut s = session();
    s.execute("line", &json!({ "points": [[100, 0], [110, 0]] })).unwrap();
    s.cmdline("(command \"_.-BLOCK\" \"QB\" '(100.0 0.0) (entlast) \"\")").unwrap();
    set(&mut s, json!({ "annotation": "block" }));
    let asked = qleader(&mut s, &["0,0", "20,15", "35,30", "?", "QB", "50,20", "2", "", "30"]);
    assert_eq!(asked[3], "Enter block name or [?]:");
    assert_eq!(asked[5], "Specify insertion point or [Basepoint/Scale/X/Y/Z/Rotate]:");
    assert!(s.log.iter().any(|l| l == "Defined blocks: QB"), "{:?}", s.log);
    assert_eq!(vertices(&leaders(&s)[0]), [(0.0, 0.0), (20.0, 15.0), (35.0, 30.0)]);
    let i = &inserts(&s)[0];
    assert!(i.block == "QB" && near(i.insert.x, 50.0) && near(i.insert.y, 20.0) && near(i.scale.y, 2.0), "{i:?}");
    assert!(near(i.rotation, 30f64.to_radians()));

    // None: the leader alone, right after its points.
    let mut s = session();
    set(&mut s, json!({ "annotation": "none" }));
    qleader(&mut s, &["0,0", "20,15", "35,30"]);
    assert_eq!(vertices(&leaders(&s)[0]), [(0.0, 0.0), (20.0, 15.0), (35.0, 30.0)]);
    assert_eq!(s.doc().unwrap().model.iter().count(), 1);
}

#[test]
fn reuse_next_keeps_the_next_annotation_for_later_leaders() {
    let mut s = session();
    set(&mut s, json!({ "reuse": "next" }));
    // A leader without text keeps nothing.
    qleader(&mut s, &["0,0", "20,15", "40,15", "0", ""]);
    assert_eq!(s.last_used.qleader.reuse, QLeaderReuse::Next);
    qleader(&mut s, &["0,0", "20,15", "40,15", "12", "AB", "CD", ""]);
    assert_eq!(s.last_used.qleader.reuse, QLeaderReuse::Current);
    assert_eq!(set(&mut s, json!({}))["reused"], true);
    // What qleader.settings returns goes back in unchanged.
    let all = set(&mut s, json!({}));
    assert_eq!(set(&mut s, all.clone()), all);
    // Current: the points, then the same text, unasked, at the new end.
    let asked = qleader(&mut s, &["100,0", "80,15", "60,15"]);
    assert_eq!(asked.len(), 3);
    let m = mtexts(&s).pop().unwrap();
    assert!(m.contents == "AB\\PCD" && near(m.width, 12.0) && near(m.insert.x, 59.375) && m.attach == 9, "{m:?}");
    // Reuse Next forgets it too (the next annotation is the one kept); Reuse None forgets it;
    // Current with nothing kept asks, then keeps what it got.
    assert_eq!(set(&mut s, json!({ "reuse": "next" }))["reused"], false);
    set(&mut s, json!({ "reuse": "none" }));
    assert_eq!(set(&mut s, json!({ "reuse": "current" }))["reused"], false);
    let asked = qleader(&mut s, &["0,0", "20,15", "40,15", "0", "XY", ""]);
    assert_eq!(asked.len(), 6);
    qleader(&mut s, &["0,0", "20,15", "40,15"]);
    assert_eq!(mtexts(&s).pop().unwrap().contents, "XY");
    // Another annotation type forgets the kept text (our choice; Autodesk's page doesn't say):
    // the next leader asks for that type.
    assert_eq!(set(&mut s, json!({ "annotation": "mtext", "reuse": "current" }))["reused"], true);
    assert_eq!(set(&mut s, json!({ "annotation": "none" }))["reused"], false);
    let texts = mtexts(&s).len();
    qleader(&mut s, &["0,0", "20,15", "40,15"]);
    assert_eq!(mtexts(&s).len(), texts, "no text with annotation None");

    // A block is kept with where it was from the leader's end.
    let mut s = session();
    s.execute("line", &json!({ "points": [[100, 0], [110, 0]] })).unwrap();
    s.cmdline("(command \"_.-BLOCK\" \"QB\" '(100.0 0.0) (entlast) \"\")").unwrap();
    set(&mut s, json!({ "annotation": "block", "reuse": "next" }));
    qleader(&mut s, &["0,0", "20,15", "40,15", "QB", "45,15", "", "", ""]);
    qleader(&mut s, &["0,100", "20,115", "40,115"]);
    let i = inserts(&s).pop().unwrap();
    assert!(near(i.insert.x, 45.0) && near(i.insert.y, 115.0), "{i:?}");
    // A tolerance and a copy are kept too.
    let mut s = session();
    set(&mut s, json!({ "annotation": "tolerance", "reuse": "next" }));
    qleader(&mut s, &["0,0", "20,15", "40,15", "Flatness", "0.1", "", ""]);
    qleader(&mut s, &["0,50", "20,65", "40,65"]);
    let t = tolerances(&s);
    assert!(t.len() == 2 && t[0].text == t[1].text && near(t[1].insert.y, 65.0), "{t:?}");
    // `reused` false forgets it; Reuse stays Current and the next leader asks again.
    assert_eq!(set(&mut s, json!({ "reused": false }))["reused"], false);
    assert_eq!(s.last_used.qleader.reused, None);
    assert_eq!(s.last_used.qleader.reuse, QLeaderReuse::Current);
}

#[test]
fn the_json_form_follows_the_settings() {
    let mut s = session();
    set(&mut s, json!({ "leader": "spline", "arrowhead": "_NONE", "attachRight": "middleOfText", "underline": true, "maxPoints": 4 }));
    let r = s.execute("qleader", &json!({ "points": [[0, 0], [10, 5], [20, 5], [30, 5]], "text": "AB" })).unwrap();
    assert_eq!(r["handles"].as_array().map(Vec::len), Some(2));
    let l = &leaders(&s)[0];
    assert!(l.spline && !l.arrow && l.vertices.len() == 4);
    let m = &mtexts(&s)[0];
    assert!(m.attach == 4 && m.contents == "\\LAB\\l" && near(m.insert.y, 5.0), "{m:?}");
    // More points than Number of Points is refused; No Limit takes any number from 2.
    let pts: Vec<[f64; 2]> = (0..5).map(|i| [f64::from(i) * 10.0, 0.0]).collect();
    let e = s.execute("qleader", &json!({ "points": pts })).unwrap_err().to_string();
    assert!(e.contains("2 to 4 points"), "{e}");
    set(&mut s, json!({ "maxPoints": "noLimit" }));
    s.execute("qleader", &json!({ "points": pts })).unwrap();
    assert!(s.execute("qleader", &json!({ "points": [[0, 0]] })).is_err());
}

#[test]
fn qleader_is_one_undo_step_and_settings_are_not_undone() {
    let mut s = session();
    set(&mut s, json!({ "annotation": "tolerance" }));
    qleader(&mut s, &["0,0", "20,15", "40,15", "Flatness", "0.1", "", ""]);
    assert_eq!(s.doc().unwrap().model.iter().count(), 2);
    s.cmdline("U").unwrap();
    assert_eq!(s.doc().unwrap().model.iter().count(), 0);
    assert_eq!(s.last_used.qleader.annotation, QLeaderAnnotation::Tolerance);
}

/// A drawing with block QB (a line from its base), as the tests above make it.
fn with_block(s: &mut Session, name: &str) {
    s.execute("line", &json!({ "points": [[100, 0], [110, 0]] })).unwrap();
    s.cmdline(&format!("(command \"_.-BLOCK\" \"{name}\" '(100.0 0.0) (entlast) \"\")")).unwrap();
}

#[test]
fn a_kept_block_the_drawing_lacks_is_asked_for_again() {
    // Settings outlive the drawing: the block kept for reuse may not be in this one (another
    // drawing, or purged). The leader's points stay, the block is asked for, and the answer is
    // kept in its place.
    let mut s = session();
    with_block(&mut s, "QB");
    set(&mut s, json!({ "annotation": "block", "reuse": "next" }));
    qleader(&mut s, &["0,0", "20,15", "40,15", "QB", "45,15", "", "", ""]);
    let qb = s.doc_mut().unwrap().blocks.remove("QB").unwrap();
    with_block(&mut s, "QC");
    // Cancelled at the block's name: QB stays kept (another drawing may have it).
    s.cmdline("QLEADER").unwrap();
    typed(&mut s, &["0,50", "20,65", "40,65"]);
    s.cancel();
    assert!(matches!(&s.last_used.qleader.reused, Some(QLeaderReused::Block { name, .. }) if name == "QB"));
    s.doc_mut().unwrap().blocks.insert("QB".into(), qb);
    qleader(&mut s, &["0,150", "20,165", "40,165"]);
    assert_eq!(inserts(&s).pop().unwrap().block, "QB");
    s.doc_mut().unwrap().blocks.remove("QB");
    s.cmdline("QLEADER").unwrap();
    typed(&mut s, &["0,50", "20,65", "40,65"]);
    assert!(s.log.iter().any(|t| t.contains("Block \"QB\" not found")), "{:?}", s.log);
    assert_eq!(s.current_prompt().unwrap().display(), "Enter block name or [?]:");
    typed(&mut s, &["QC", "45,65", "", "", ""]);
    assert!(s.running.is_none(), "{}", s.prompt_text());
    let i = inserts(&s).pop().unwrap();
    assert!(i.block == "QC" && near(i.insert.y, 65.0), "{i:?}");
    assert_eq!(vertices(leaders(&s).last().unwrap())[..3], [(0.0, 50.0), (20.0, 65.0), (40.0, 65.0)]);
    // QC is now the one reused.
    qleader(&mut s, &["0,100", "20,115", "40,115"]);
    let i = inserts(&s).pop().unwrap();
    assert!(i.block == "QC" && near(i.insert.y, 115.0), "{i:?}");
}

#[test]
fn a_failed_insert_keeps_the_leader_points_for_another_try() {
    // The block goes between its name and the rotation (a routine purging it, say): the insert
    // fails, nothing is drawn, and the same answer draws the leader once the block is back.
    let mut s = session();
    with_block(&mut s, "QB");
    set(&mut s, json!({ "annotation": "block" }));
    s.cmdline("QLEADER").unwrap();
    typed(&mut s, &["0,0", "20,15", "40,15", "QB", "45,15", "", ""]);
    let kept = s.doc_mut().unwrap().blocks.remove("QB").unwrap();
    // The failure is reported (the command line shows it) and the command waits.
    let _ = s.cmdline("");
    assert!(s.log.iter().any(|t| t.contains("Block \"QB\" not found")), "{:?}", s.log);
    assert!(leaders(&s).is_empty() && inserts(&s).is_empty());
    assert!(s.running.is_some());
    s.doc_mut().unwrap().blocks.insert("QB".into(), kept);
    s.cmdline("").unwrap();
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(vertices(&leaders(&s)[0]), [(0.0, 0.0), (20.0, 15.0), (40.0, 15.0)]);
    assert_eq!(inserts(&s).len(), 1);
}

#[test]
fn an_annotation_is_kept_only_under_the_type_it_was_asked_as() {
    // The type changes while the text is being typed (automation runs qleader.settings then):
    // the text is drawn but not kept as the block the settings now ask for.
    let mut s = session();
    set(&mut s, json!({ "reuse": "next" }));
    s.cmdline("QLEADER").unwrap();
    typed(&mut s, &["0,0", "20,15", "40,15", "0", "AB"]);
    set(&mut s, json!({ "annotation": "block" }));
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert_eq!(mtexts(&s).len(), 1);
    assert_eq!(s.last_used.qleader.reused, None);
    assert_eq!(s.last_used.qleader.reuse, QLeaderReuse::Next);
}

#[test]
fn a_constrained_point_is_the_base_of_the_next_relative_point() {
    // The second point turned to 90°: `@10,0` is from where it went, not from where it was typed.
    let mut s = session();
    set(&mut s, json!({ "annotation": "none", "firstAngle": 90 }));
    qleader(&mut s, &["0,0", "3,4", "@10,0"]);
    assert_eq!(vertices(&leaders(&s)[0]), [(0.0, 0.0), (0.0, 5.0), (10.0, 5.0)]);
    assert!(near(s.last_point.x, 10.0) && near(s.last_point.y, 5.0), "{:?}", s.last_point);
    // A typed Z stays with the point the constraint moved: `@0,0` is that point, at its Z.
    let mut s = session();
    set(&mut s, json!({ "annotation": "none", "firstAngle": 90, "maxPoints": 2 }));
    qleader(&mut s, &["0,0", "3,4,7"]);
    let p = s.last_point3();
    assert!(near(p.x, 0.0) && near(p.y, 5.0) && near(p.z, 7.0), "{p:?}");
}
