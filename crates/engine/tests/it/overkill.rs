//! OVERKILL (#439): duplicates within a tolerance, ignored properties, overlapping and end-to-end
//! collinear lines, arcs on one circle, polyline segments, associativity, typed options.

use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::{Input, Session};
use serde_json::{Value, json};

fn line(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Handle {
    s.execute("line", &json!({ "points": [a, b] })).unwrap();
    s.doc().unwrap().model.last().unwrap().handle
}

fn arc(s: &mut Session, start: f64, end: f64) -> Handle {
    s.execute("arc", &json!({ "center": [0, 0], "radius": 5, "start": start, "end": end })).unwrap();
    s.doc().unwrap().model.last().unwrap().handle
}

fn lines(s: &Session) -> Vec<[f64; 4]> {
    let mut v: Vec<[f64; 4]> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Line(l) => {
                let (a, b) = if (l.a.x, l.a.y) <= (l.b.x, l.b.y) { (l.a, l.b) } else { (l.b, l.a) };
                Some([a.x, a.y, b.x, b.y].map(|x| (x * 1e6).round() / 1e6))
            }
            _ => None,
        })
        .collect();
    v.sort_by(|x, y| x.partial_cmp(y).unwrap());
    v
}

fn count(s: &Session) -> usize {
    s.doc().unwrap().model.len()
}

fn ok(s: &mut Session, p: Value) -> Value {
    s.execute("overkill", &p).unwrap()
}

#[test]
fn duplicates_tolerance_and_ignored_properties() {
    let mut s = Session::new();
    line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.execute("circle", &json!({ "center": [50, 50], "radius": 3 })).unwrap();
    s.execute("circle", &json!({ "center": [50.001, 50], "radius": 3 })).unwrap();
    let red = {
        s.execute("circle", &json!({ "center": [80, 80], "radius": 3 })).unwrap();
        s.execute("circle", &json!({ "center": [80, 80], "radius": 3 })).unwrap();
        s.doc().unwrap().model.last().unwrap().handle
    };
    s.execute("properties.set", &json!({ "handles": [red.hex()], "color": "red" })).unwrap();
    let r = ok(&mut s, json!({}));
    assert_eq!((r["duplicates"].as_u64(), r["overlapping"].as_u64()), (Some(1), Some(0)), "{r}");
    assert_eq!(count(&s), 5);
    // A coarser tolerance catches the shifted circle; ignoring colour the red one.
    let r = ok(&mut s, json!({ "tolerance": 0.01 }));
    assert_eq!(r["deleted"], 1);
    let r = ok(&mut s, json!({ "ignore": ["color"] }));
    assert_eq!(r["deleted"], 1);
    assert_eq!(count(&s), 3);
    assert!(r["message"].as_str().unwrap().contains("duplicate(s) deleted"));
}

#[test]
fn objects_within_the_tolerance_are_duplicates_on_either_side_of_a_rounding_step() {
    // Each pair is closer than the tolerance, but its numbers round to different multiples of it
    // (50.004 → 5000, 50.006 → 5001 at 0.01).
    let pairs = [
        (json!({ "tolerance": 0.01 }), "circle", json!({ "center": [50.004, 50], "radius": 3 }), json!({ "center": [50.006, 50], "radius": 3 })),
        (json!({ "tolerance": 0.01 }), "circle", json!({ "center": [50, 50], "radius": 3.004 }), json!({ "center": [50, 50], "radius": 3.006 })),
        (json!({}), "circle", json!({ "center": [0.0000014, 0], "radius": 3 }), json!({ "center": [0.0000016, 0], "radius": 3 })),
        (json!({ "tolerance": 0.01 }), "point", json!({ "at": [10.004, 0] }), json!({ "at": [10.006, 0] })),
        (
            json!({ "tolerance": 0.01 }),
            "text",
            json!({ "at": [0.004, 0], "text": "A", "height": 2.5 }),
            json!({ "at": [0.006, 0], "text": "A", "height": 2.5 }),
        ),
    ];
    for (opts, cmd, a, b) in pairs {
        let mut s = Session::new();
        s.execute(cmd, &a).unwrap();
        s.execute(cmd, &b).unwrap();
        let r = ok(&mut s, opts);
        assert_eq!(r["deleted"], 1, "{cmd} {a} {b}: {r}");
        assert_eq!(count(&s), 1, "{cmd} {a} {b}");
    }
    // Arcs on (about) one circle are combined the same way.
    let mut s = Session::new();
    s.execute("arc", &json!({ "center": [0.004, 0], "radius": 5, "start": 0, "end": 90 })).unwrap();
    s.execute("arc", &json!({ "center": [0.006, 0], "radius": 5, "start": 45, "end": 180 })).unwrap();
    let r = ok(&mut s, json!({ "tolerance": 0.01 }));
    assert_eq!(r["overlapping"], 1, "{r}");
    assert_eq!(count(&s), 1);
    // Farther apart than the tolerance, they stay.
    let mut s = Session::new();
    s.execute("circle", &json!({ "center": [50.004, 50], "radius": 3 })).unwrap();
    s.execute("circle", &json!({ "center": [50.016, 50], "radius": 3 })).unwrap();
    s.execute("point", &json!({ "at": [10.004, 0] })).unwrap();
    s.execute("point", &json!({ "at": [10.016, 0] })).unwrap();
    let r = ok(&mut s, json!({ "tolerance": 0.01 }));
    assert_eq!(r["deleted"], 0, "{r}");
    assert_eq!(count(&s), 4);
}

#[test]
fn collinear_lines_overlap_and_end_to_end() {
    let mut s = Session::new();
    line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    line(&mut s, [15.0, 0.0], [5.0, 0.0]); // partial overlap, reversed
    line(&mut s, [2.0, 0.0], [3.0, 0.0]); // inside
    line(&mut s, [15.0, 0.0], [20.0, 0.0]); // end to end
    line(&mut s, [0.0, 0.5], [10.0, 0.5]); // parallel
    line(&mut s, [0.0, 0.0], [0.0, 8.0]); // another direction
    let undo = s.state().unwrap().undo.len();
    // Partial overlap off: only the contained line goes.
    let r = ok(&mut s, json!({ "partialOverlap": false }));
    assert_eq!(r["overlapping"], 1);
    assert_eq!(count(&s), 5);
    let r = ok(&mut s, json!({}));
    assert_eq!(r["overlapping"], 1);
    assert_eq!(lines(&s), [[0.0, 0.0, 0.0, 8.0], [0.0, 0.0, 15.0, 0.0], [0.0, 0.5, 10.0, 0.5], [15.0, 0.0, 20.0, 0.0]]);
    let r = ok(&mut s, json!({ "endToEnd": true }));
    assert_eq!(r["overlapping"], 1);
    assert_eq!(lines(&s), [[0.0, 0.0, 0.0, 8.0], [0.0, 0.0, 20.0, 0.0], [0.0, 0.5, 10.0, 0.5]]);
    assert_eq!(s.state().unwrap().undo.len(), undo + 3, "one undo step each");
    // Diagonal lines far from the origin.
    let mut s = Session::new();
    line(&mut s, [1e5, 1e5], [1e5 + 30.0, 1e5 + 40.0]);
    line(&mut s, [1e5 + 15.0, 1e5 + 20.0], [1e5 + 60.0, 1e5 + 80.0]);
    let r = ok(&mut s, json!({}));
    assert_eq!(r["overlapping"], 1);
    assert_eq!(lines(&s), [[1e5, 1e5, 1e5 + 60.0, 1e5 + 80.0]]);
}

#[test]
fn arcs_on_one_circle() {
    let mut s = Session::new();
    arc(&mut s, 0.0, 90.0);
    arc(&mut s, 45.0, 180.0);
    arc(&mut s, 100.0, 120.0);
    let r = ok(&mut s, json!({}));
    assert_eq!(r["overlapping"], 2);
    let arcs: Vec<(f64, f64)> = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter_map(|e| if let EntityKind::Arc(a) = &e.kind { Some((a.start.to_degrees().round(), a.end.to_degrees().round())) } else { None })
        .collect();
    assert_eq!(arcs, [(0.0, 180.0)]);
    // End to end across 0°, then a full circle.
    arc(&mut s, 270.0, 360.0);
    let r = ok(&mut s, json!({ "endToEnd": true }));
    assert_eq!(r["overlapping"], 1);
    arc(&mut s, 180.0, 270.0);
    ok(&mut s, json!({ "endToEnd": true }));
    let kinds: Vec<&str> = s.doc().unwrap().model.iter().map(|e| e.kind.type_name()).collect();
    assert_eq!(kinds, ["Circle"]);
    // A circle covers the arcs on it.
    arc(&mut s, 10.0, 20.0);
    let r = ok(&mut s, json!({}));
    assert_eq!(r["overlapping"], 1);
    assert_eq!(count(&s), 1);
}

#[test]
fn polyline_segments() {
    let mut s = Session::new();
    let pts = json!([[0, 0], [5, 0], [5, 0], [10, 0], [10, 10]]);
    s.execute("pline", &json!({ "vertices": pts })).unwrap();
    let r = ok(&mut s, json!({ "plines": false }));
    assert_eq!(r["deleted"], 0);
    let r = ok(&mut s, json!({}));
    assert_eq!(r["segments"], 2);
    match &s.doc().unwrap().model.last().unwrap().kind {
        EntityKind::LwPolyline(p) => {
            assert_eq!(p.vertices.iter().map(|v| [v.p.x, v.p.y]).collect::<Vec<_>>(), [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]])
        }
        k => panic!("{k:?}"),
    }
}

#[test]
fn associated_objects_stay() {
    let mut s = Session::new();
    let followed = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.execute("dimlinear", &json!({ "object": followed.hex(), "at": [5, 5] })).unwrap();
    let dup = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    // The duplicate comes first in draw order, so it would normally stay.
    s.execute("draworder.back", &json!({ "handles": [dup.hex()] })).unwrap();
    let r = ok(&mut s, json!({}));
    assert_eq!(r["duplicates"], 1);
    assert!(s.doc().unwrap().entity(followed).is_some(), "the line the dimension follows stays");
    assert!(s.doc().unwrap().entity(dup).is_none());
    let dup = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.execute("draworder.back", &json!({ "handles": [dup.hex()] })).unwrap();
    ok(&mut s, json!({ "associativity": false }));
    assert!(s.doc().unwrap().entity(dup).is_some(), "the first in draw order stays");
    assert_eq!(lines(&s).len(), 1);
}

#[test]
fn hostile_params_are_refused() {
    let mut s = Session::new();
    line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    for p in [
        json!({ "tolerance": -1 }),
        json!({ "tolerance": 1e300 }),
        json!({ "tolerance": "big" }),
        json!({ "ignore": ["colour"] }),
        json!({ "ignore": "color" }),
        json!({ "plines": 1 }),
        json!({ "endToEnd": "yes" }),
        json!({ "handles": "1A" }),
    ] {
        assert!(s.execute("overkill", &p).is_err(), "{p}");
    }
    assert_eq!(count(&s), 2);
    // Zero and the largest tolerance are fine.
    ok(&mut s, json!({ "tolerance": 0 }));
    ok(&mut s, json!({ "tolerance": 1e6 }));
    assert_eq!(count(&s), 1);
    assert!(s.running.is_none(), "JSON calls never prompt");
}

#[test]
fn typed_options() {
    let mut s = Session::new();
    let a = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let b = line(&mut s, [10.2, 0.0], [20.0, 0.0]);
    let c = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    s.cmdline("overkill").unwrap();
    s.input(Input::Pick(vec![a, b, c])).unwrap();
    s.cmdline("").unwrap();
    assert!(s.prompt_text().contains("[Done/Ignore/tOlerance/Plines/parTial overlap/Endtoend/Associativity] <Done>"), "{}", s.prompt_text());
    s.cmdline("o").unwrap();
    s.cmdline("-2").unwrap();
    assert!(s.log.iter().any(|l| l.contains("tolerance must be")), "{:?}", s.log);
    s.cmdline("0.5").unwrap();
    s.cmdline("e").unwrap();
    s.cmdline("y").unwrap();
    s.cmdline("i").unwrap();
    s.cmdline("c").unwrap();
    assert!(s.prompt_text().contains("ignored: Color"), "{}", s.prompt_text());
    s.cmdline("").unwrap();
    s.cmdline("").unwrap();
    assert!(s.running.is_none());
    assert!(s.log.iter().any(|l| l == "1 duplicate(s) deleted"), "{:?}", s.log);
    assert!(s.log.iter().any(|l| l.starts_with("1 overlapping object(s)")), "{:?}", s.log);
    assert_eq!(lines(&s), [[0.0, 0.0, 20.0, 0.0]]);
}

#[test]
fn many_objects_stay_fast() {
    let mut s = Session::new();
    // 4000 touching collinear pieces plus 4000 distinct short lines.
    for i in 0..4000 {
        let x = f64::from(i);
        line(&mut s, [x, 0.0], [x + 1.0, 0.0]);
        line(&mut s, [x, 10.0 + x * 0.001], [x + 0.5, 12.0]);
    }
    let t = std::time::Instant::now();
    let r = ok(&mut s, json!({ "endToEnd": true }));
    assert_eq!(r["overlapping"], 3999);
    assert_eq!(count(&s), 4001);
    assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
}

#[test]
fn within_the_tolerance_does_not_chain() {
    // At 0.01, the arc is within the tolerance of both circles, but the circles are 0.016 apart:
    // the arc goes, both circles stay, whichever comes first in draw order.
    let circle = |s: &mut Session, x: f64| s.execute("circle", &json!({ "center": [x, 0], "radius": 3 })).unwrap();
    let arc_at = |s: &mut Session, x: f64, start: f64, end: f64| {
        s.execute("arc", &json!({ "center": [x, 0], "radius": 3, "start": start, "end": end })).unwrap()
    };
    let kinds = |s: &Session| s.doc().unwrap().model.iter().map(|e| e.kind.type_name()).collect::<Vec<_>>();
    let mut s = Session::new();
    circle(&mut s, 50.0);
    arc_at(&mut s, 50.008, 0.0, 90.0);
    circle(&mut s, 50.016);
    let r = ok(&mut s, json!({ "tolerance": 0.01 }));
    assert_eq!((r["duplicates"].as_u64(), r["overlapping"].as_u64()), (Some(0), Some(1)), "{r}");
    assert_eq!(kinds(&s), ["Circle", "Circle"]);
    let mut s = Session::new();
    arc_at(&mut s, 50.008, 0.0, 90.0);
    circle(&mut s, 50.0);
    circle(&mut s, 50.016);
    let r = ok(&mut s, json!({ "tolerance": 0.01 }));
    assert_eq!(r["deleted"], 1, "{r}");
    assert_eq!(kinds(&s), ["Circle", "Circle"]);
    // Arcs alone: the third is 0.016 from the first, so it is not combined with it.
    let mut s = Session::new();
    arc_at(&mut s, 0.0, 0.0, 90.0);
    arc_at(&mut s, 0.008, 45.0, 180.0);
    arc_at(&mut s, 0.016, 100.0, 200.0);
    let r = ok(&mut s, json!({ "tolerance": 0.01 }));
    assert_eq!(r["overlapping"], 1, "{r}");
    assert_eq!(kinds(&s), ["Arc", "Arc"]);
    // A followed line displaces the first one, which a third line matched: the third is 0.016 from
    // the followed line, so it stays.
    let mut s = Session::new();
    let first = line(&mut s, [0.0, 0.0], [10.0, 0.0]);
    let third = line(&mut s, [0.0, 0.008], [10.0, 0.008]);
    let followed = line(&mut s, [0.0, -0.008], [10.0, -0.008]);
    s.execute("dimlinear", &json!({ "object": followed.hex(), "at": [5, 5] })).unwrap();
    let r = ok(&mut s, json!({ "tolerance": 0.01 }));
    assert_eq!(r["deleted"], 1, "{r}");
    let d = s.doc().unwrap();
    assert!(d.entity(first).is_none() && d.entity(third).is_some() && d.entity(followed).is_some());
}

/// Data another program keeps on an object (its extension dictionary) is compared too: deleting the
/// only copy of a record would lose it, whichever of the lines comes first (#4425).
#[test]
fn lines_with_different_data_of_their_own_are_both_kept() {
    use cadcraft_engine::doc::RawTag;
    use cadcraft_engine::doc::foreign::{ForeignExtra, ForeignObject};
    let raw = |code: i32, value: String| RawTag { code, value };
    // The lines left of two, the second `end` long, carrying `notes`.
    let left = |notes: [Option<&str>; 2], end: f64| {
        let mut s = Session::new();
        let lines = [line(&mut s, [0.0, 0.0], [10.0, 0.0]), line(&mut s, [0.0, 0.0], [end, 0.0])];
        let f = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
        for (i, (h, note)) in lines.into_iter().zip(notes).enumerate() {
            let Some(note) = note else { continue };
            let (dict, record) = (Handle(0x9000 + 2 * i as u64), Handle(0x9001 + 2 * i as u64));
            f.objects.push(ForeignObject {
                handle: dict,
                kind: "DICTIONARY".into(),
                tags: vec![raw(5, dict.hex()), raw(330, h.hex()), raw(3, "NOTE".into()), raw(360, record.hex())],
            });
            f.objects.push(ForeignObject {
                handle: record,
                kind: "XRECORD".into(),
                tags: vec![raw(5, record.hex()), raw(330, dict.hex()), raw(1, note.into())],
            });
            f.entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
        }
        ok(&mut s, json!({}));
        count(&s)
    };
    // Coincident, then one lying on the other.
    for end in [10.0, 6.0] {
        assert_eq!(left([None, Some("A")], end), 2);
        assert_eq!(left([Some("A"), None], end), 2);
        assert_eq!(left([Some("A"), Some("B")], end), 2);
        assert_eq!(left([Some("A"), Some("A")], end), 1, "each has its own copy of the same data");
        assert_eq!(left([None, None], end), 1);
    }
}

/// Two coincident lines whose extension dictionaries are built by `make(line, dict, record_base)`:
/// how many are left.
fn lines_left_with(make: impl Fn(Handle, Handle, u64) -> Vec<cadcraft_engine::doc::foreign::ForeignObject>) -> usize {
    use cadcraft_engine::doc::foreign::ForeignExtra;
    let mut s = Session::new();
    let lines = [line(&mut s, [0.0, 0.0], [10.0, 0.0]), line(&mut s, [0.0, 0.0], [10.0, 0.0])];
    let f = std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().foreign);
    for (i, h) in lines.into_iter().enumerate() {
        let dict = Handle(0x9000 + 0x10 * i as u64);
        f.objects.extend(make(h, dict, dict.0 + 1));
        f.entities.insert(h, ForeignExtra { xdict: Some(dict), ..ForeignExtra::default() });
    }
    ok(&mut s, json!({}));
    count(&s)
}

#[test]
fn dictionary_entries_compare_in_any_order_and_raw_text_stays_text() {
    use cadcraft_engine::doc::RawTag;
    use cadcraft_engine::doc::foreign::ForeignObject;
    let raw = |code: i32, value: String| RawTag { code, value };
    let obj = |h: Handle, kind: &str, tags: Vec<RawTag>| ForeignObject { handle: h, kind: kind.into(), tags };
    // The same two entries, listed in opposite orders: still equal.
    let entries = |reverse: bool| {
        move |line: Handle, dict: Handle, base: u64| {
            let (a, b) = (Handle(base), Handle(base + 1));
            let mut pairs = vec![(String::from("NOTE"), a, "A"), (String::from("META"), b, "B")];
            if reverse {
                pairs.reverse();
            }
            let mut tags = vec![raw(5, dict.hex()), raw(330, line.hex())];
            for (name, h, _) in &pairs {
                tags.extend([raw(3, name.clone()), raw(360, h.hex())]);
            }
            let rec = |h: Handle, v: &str| obj(h, "XRECORD", vec![raw(5, h.hex()), raw(330, dict.hex()), raw(1, v.into())]);
            vec![obj(dict, "DICTIONARY", tags), rec(a, "A"), rec(b, "B")]
        }
    };
    let (fwd, rev) = (entries(false), entries(true));
    assert_eq!(lines_left_with(|l, d, b| if d.0 == 0x9000 { fwd(l, d, b) } else { rev(l, d, b) }), 1);
    // Raw handle-group text equal to the mark of a reference is not that reference.
    let held = |value: fn(Handle, Handle) -> String| {
        move |line: Handle, dict: Handle, base: u64| {
            let rec = Handle(base);
            vec![
                obj(dict, "DICTIONARY", vec![raw(5, dict.hex()), raw(330, line.hex()), raw(3, "N".into()), raw(360, rec.hex())]),
                obj(rec, "XRECORD", vec![raw(5, rec.hex()), raw(330, dict.hex()), raw(340, value(line, dict))]),
            ]
        }
    };
    let by_line = held(|line, _| line.hex());
    let by_text = held(|_, _| "@".into());
    assert_eq!(lines_left_with(|l, d, b| if d.0 == 0x9000 { by_line(l, d, b) } else { by_text(l, d, b) }), 2);
    assert_eq!(lines_left_with(by_line), 1);
    let by_dict = held(|_, dict| dict.hex());
    let by_place = held(|_, _| "#0".into());
    assert_eq!(lines_left_with(|l, d, b| if d.0 == 0x9000 { by_dict(l, d, b) } else { by_place(l, d, b) }), 2);
    // A record only its owner handle ties to the dictionary is data of the line too.
    let orphan = |value: &'static str| {
        move |line: Handle, dict: Handle, base: u64| {
            let rec = Handle(base);
            vec![
                obj(dict, "DICTIONARY", vec![raw(5, dict.hex()), raw(330, line.hex())]),
                obj(rec, "XRECORD", vec![raw(5, rec.hex()), raw(330, dict.hex()), raw(1, value.into())]),
            ]
        }
    };
    let (a, b) = (orphan("A"), orphan("B"));
    assert_eq!(lines_left_with(|l, d, base| if d.0 == 0x9000 { a(l, d, base) } else { b(l, d, base) }), 2);
    assert_eq!(lines_left_with(a), 1);
}

#[test]
fn application_groups_other_roots_and_unlisted_records_in_any_handle_order() {
    use cadcraft_engine::doc::RawTag;
    use cadcraft_engine::doc::foreign::ForeignObject;
    let raw = |code: i32, value: String| RawTag { code, value };
    let obj = |h: Handle, kind: &str, tags: Vec<RawTag>| ForeignObject { handle: h, kind: kind.into(), tags };
    // Groups inside an application's `102` group are payload: their order is not sorted away.
    let grouped = |reverse: bool| {
        move |line: Handle, dict: Handle, base: u64| {
            let rec = Handle(base);
            let mut payload = [(3, "A"), (1, "one"), (3, "B"), (1, "two")].map(|(c, v)| raw(c, v.into()));
            if reverse {
                payload = [(3, "B"), (1, "one"), (3, "A"), (1, "two")].map(|(c, v)| raw(c, v.into()));
            }
            let mut tags = vec![raw(5, dict.hex()), raw(330, line.hex()), raw(102, "{APP".into())];
            tags.extend(payload);
            tags.extend([raw(102, "}".into()), raw(3, "N".into()), raw(360, rec.hex())]);
            vec![obj(dict, "DICTIONARY", tags), obj(rec, "XRECORD", vec![raw(5, rec.hex()), raw(330, dict.hex()), raw(1, "x".into())])]
        }
    };
    let (fwd, rev) = (grouped(false), grouped(true));
    assert_eq!(lines_left_with(|l, d, b| if d.0 == 0x9000 { fwd(l, d, b) } else { rev(l, d, b) }), 2);
    assert_eq!(lines_left_with(fwd), 1);
    // A root that is not a dictionary holds data all the same.
    let root = |value: &'static str| {
        move |line: Handle, dict: Handle, _: u64| vec![obj(dict, "XRECORD", vec![raw(5, dict.hex()), raw(330, line.hex()), raw(1, value.into())])]
    };
    let empty = |line: Handle, dict: Handle, _: u64| vec![obj(dict, "DICTIONARY", vec![raw(5, dict.hex()), raw(330, line.hex())])];
    let (a, b) = (root("A"), root("B"));
    assert_eq!(lines_left_with(|l, d, base| if d.0 == 0x9000 { a(l, d, base) } else { empty(l, d, base) }), 2);
    assert_eq!(lines_left_with(|l, d, base| if d.0 == 0x9000 { a(l, d, base) } else { b(l, d, base) }), 2);
    assert_eq!(lines_left_with(a), 1);
    // So does a dictionary without entries that an application keeps data in, in any group code.
    for (code, value) in [(1, "x"), (280, "1")] {
        let noted = |line: Handle, dict: Handle, _: u64| {
            let tags = vec![raw(5, dict.hex()), raw(102, "{APP".into()), raw(code, value.into()), raw(102, "}".into()), raw(330, line.hex())];
            vec![obj(dict, "DICTIONARY", tags)]
        };
        assert_eq!(lines_left_with(|l, d, base| if d.0 == 0x9000 { noted(l, d, base) } else { empty(l, d, base) }), 2, "group {code}");
    }
    // Records the dictionary does not list, given handles in opposite orders.
    let unlisted = |reverse: bool| {
        move |line: Handle, dict: Handle, base: u64| {
            let rec = |h: u64, v: &str| obj(Handle(h), "XRECORD", vec![raw(5, Handle(h).hex()), raw(330, dict.hex()), raw(1, v.into())]);
            let (x, y) = if reverse { (("B", base + 1), ("A", base + 2)) } else { (("A", base + 1), ("B", base + 2)) };
            vec![
                obj(dict, "DICTIONARY", vec![raw(5, dict.hex()), raw(330, line.hex()), raw(3, "N".into()), raw(360, Handle(base).hex())]),
                obj(Handle(base), "XRECORD", vec![raw(5, Handle(base).hex()), raw(330, dict.hex()), raw(1, "n".into())]),
                rec(x.1, x.0),
                rec(y.1, y.0),
            ]
        }
    };
    let (fwd, rev) = (unlisted(false), unlisted(true));
    assert_eq!(lines_left_with(|l, d, b| if d.0 == 0x9000 { fwd(l, d, b) } else { rev(l, d, b) }), 1);
}

#[test]
fn entries_pointing_at_records_owned_elsewhere_compare_by_handle() {
    use cadcraft_engine::doc::RawTag;
    use cadcraft_engine::doc::foreign::ForeignObject;
    let raw = |code: i32, value: String| RawTag { code, value };
    let obj = |h: Handle, kind: &str, tags: Vec<RawTag>| ForeignObject { handle: h, kind: kind.into(), tags };
    // Two records of the same content, owned by the drawing's own dictionary, not by the lines'.
    let (shared_a, shared_b, nod) = (Handle(0x8001), Handle(0x8002), Handle(0x8000));
    let points_at = |target: fn(Handle, Handle) -> Handle| {
        move |line: Handle, dict: Handle, _: u64| {
            let mut v = vec![obj(
                dict,
                "DICTIONARY",
                vec![raw(5, dict.hex()), raw(330, line.hex()), raw(3, "S".into()), raw(360, target(shared_a, shared_b).hex())],
            )];
            if dict.0 == 0x9000 {
                for h in [shared_a, shared_b] {
                    v.push(obj(h, "XRECORD", vec![raw(5, h.hex()), raw(330, nod.hex()), raw(1, "same".into())]));
                }
            }
            v
        }
    };
    let (a, b) = (points_at(|a, _| a), points_at(|_, b| b));
    assert_eq!(lines_left_with(|l, d, base| if d.0 == 0x9000 { a(l, d, base) } else { b(l, d, base) }), 2);
    assert_eq!(lines_left_with(a), 1);
}
