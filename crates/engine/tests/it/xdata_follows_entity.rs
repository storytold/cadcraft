//! Other applications' xdata is part of its object, as in AutoCAD: COPY, MIRROR, ARRAY and paste
//! give the copies the same xdata, so it is saved on them too; the pieces of an exploded object
//! don't keep it.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Handle, Line, RawTag, Unknown};
use cadcraft_engine::geom::Vec3;
use serde_json::json;

/// A LINE with a hyperlink (`PE_URL`) and another application's data, and an LWPOLYLINE with
/// the same, read from DXF.
const DXF: &str = "0\nSECTION\n2\nENTITIES\n\
0\nLINE\n5\n2A\n8\n0\n10\n0\n20\n0\n30\n0\n11\n10\n21\n0\n31\n0\n\
1001\nPE_URL\n1000\nhttps://example.com/door-7\n1002\n{\n1000\nDoor 7\n1002\n}\n\
1001\nACME_TAGS\n1000\nD-07\n1070\n3\n1040\n2.5\n\
0\nLWPOLYLINE\n5\n2B\n8\n0\n90\n3\n70\n0\n10\n0\n20\n5\n10\n5\n20\n5\n10\n5\n20\n10\n\
1001\nACME_TAGS\n1000\nP-01\n\
0\nENDSEC\n0\nEOF\n";

fn tags(xdata: &[RawTag]) -> Vec<(i32, String)> {
    xdata.iter().map(|t| (t.code, t.value.trim().to_string())).collect()
}

fn session() -> (Session, Handle, Handle) {
    let d = cadcraft_io::read_dxf(DXF.as_bytes()).unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "xdata", None);
    let doc = s.doc().unwrap();
    let find = |line: bool| doc.model.iter().find(|e| matches!(e.kind, EntityKind::Line(_)) == line).map(|e| e.handle).unwrap();
    let (l, p) = (find(true), find(false));
    (s, l, p)
}

fn xdata_of(d: &Drawing, h: Handle) -> Vec<(i32, String)> {
    tags(&d.entity(h).unwrap().common.xdata)
}

fn new_handles(s: &Session, before: &[Handle]) -> Vec<Handle> {
    s.doc().unwrap().model.iter().map(|e| e.handle).filter(|h| !before.contains(h)).collect()
}

fn model_handles(s: &Session) -> Vec<Handle> {
    s.doc().unwrap().model.iter().map(|e| e.handle).collect()
}

#[test]
fn reading_puts_xdata_on_the_entity() {
    let (s, l, p) = session();
    let d = s.doc().unwrap();
    let x = xdata_of(d, l);
    assert_eq!(x.first(), Some(&(1001, "PE_URL".to_string())));
    assert!(x.contains(&(1001, "ACME_TAGS".to_string())) && x.contains(&(1000, "D-07".to_string())));
    assert_eq!(xdata_of(d, p), vec![(1001, "ACME_TAGS".to_string()), (1000, "P-01".to_string())]);
    assert!(d.foreign.entities.values().all(|x| x.xdata.is_empty()), "entity xdata is not kept twice");
}

#[test]
fn copies_keep_the_xdata() {
    let (mut s, l, _) = session();
    let want = xdata_of(s.doc().unwrap(), l);

    let before = model_handles(&s);
    s.execute("copy", &json!({ "handles": [l.hex()], "delta": [0, 20] })).unwrap();
    let copied = new_handles(&s, &before);
    assert_eq!(copied.len(), 1);
    assert_eq!(xdata_of(s.doc().unwrap(), copied[0]), want, "COPY");

    let before = model_handles(&s);
    s.execute("mirror", &json!({ "handles": [l.hex()], "p1": [0, -1], "p2": [10, -1] })).unwrap();
    let mirrored = new_handles(&s, &before);
    assert_eq!(mirrored.len(), 1);
    assert_eq!(xdata_of(s.doc().unwrap(), mirrored[0]), want, "MIRROR");

    let before = model_handles(&s);
    s.execute("arrayrect", &json!({ "handles": [l.hex()], "rows": 1, "cols": 3, "colSpacing": 20, "associative": false })).unwrap();
    let arrayed = new_handles(&s, &before);
    assert_eq!(arrayed.len(), 2);
    for h in arrayed {
        assert_eq!(xdata_of(s.doc().unwrap(), h), want, "ARRAYRECT");
    }

    s.execute("copyclip", &json!({ "handles": [l.hex()] })).unwrap();
    let before = model_handles(&s);
    s.execute("pasteclip", &json!({ "at": [100, 100] })).unwrap();
    let pasted = new_handles(&s, &before);
    assert_eq!(pasted.len(), 1);
    assert_eq!(xdata_of(s.doc().unwrap(), pasted[0]), want, "PASTECLIP");

    // Undo takes the copy away; the original keeps its xdata.
    s.execute("u", &json!({})).unwrap();
    assert!(s.doc().unwrap().entity(pasted[0]).is_none());
    assert_eq!(xdata_of(s.doc().unwrap(), l), want);
}

#[test]
fn a_copy_saves_its_xdata() {
    let (mut s, l, _) = session();
    s.execute("copy", &json!({ "handles": [l.hex()], "delta": [0, 20] })).unwrap();
    let text = cadcraft_io::write_dxf(s.doc().unwrap());
    let groups: Vec<&str> = text.lines().map(str::trim).collect();
    let count = |code: &str, value: &str| groups.chunks(2).filter(|g| *g == [code, value]).count();
    assert_eq!(count("1001", "PE_URL"), 2, "on the line and on its copy");
    assert_eq!(count("1000", "https://example.com/door-7"), 2);
    assert_eq!((count("2", "PE_URL"), count("2", "ACME_TAGS")), (1, 1), "the applications stay registered");
    let back = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let lines: Vec<_> = back.model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(tags(&lines[0].common.xdata), tags(&lines[1].common.xdata));
}

#[test]
fn exploded_pieces_do_not_keep_the_xdata() {
    let (mut s, _, p) = session();
    let before = model_handles(&s);
    s.execute("explode", &json!({ "handles": [p.hex()] })).unwrap();
    let pieces = new_handles(&s, &before);
    assert_eq!(pieces.len(), 2);
    for h in pieces {
        assert!(s.doc().unwrap().entity(h).unwrap().common.xdata.is_empty());
    }
}

/// The numbers of the groups `code` starts in `h`'s xdata: a point's x and y, or one real.
fn world(s: &Session, h: Handle, code: i32) -> Vec<f64> {
    let codes = if code < 1020 { vec![code, code + 10] } else { vec![code] };
    let x = xdata_of(s.doc().unwrap(), h);
    codes.iter().map(|c| x.iter().find(|(k, _)| k == c).unwrap().1.parse().unwrap()).collect()
}

/// The world-space groups follow their object, each by its code; the plain point and real stay
/// (#4377).
#[test]
fn world_space_xdata_follows_its_object() {
    let point = |c: i32, x: i32, y: i32| format!("{c}\n{x}\n{}\n{y}\n{}\n0\n", c + 10, c + 20);
    let text = format!(
        "0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n31\n8\n0\n10\n0\n20\n0\n30\n0\n11\n10\n21\n10\n31\n0\n1001\nDEMOAPP\n{}{}{}{}1040\n3\n1041\n3\n1042\n3\n0\nENDSEC\n0\nEOF\n",
        point(1010, 1, 2),
        point(1011, 1, 2),
        point(1012, 1, 2),
        point(1013, 1, 0)
    );
    // Command, parameters, then the position, displacement, direction, distance and scale factor.
    let cases = [
        ("move", json!({ "delta": [4, 5] }), [5.0, 7.0], [1.0, 2.0], [1.0, 0.0], 3.0),
        ("rotate", json!({ "base": [0, 0], "angle": 90 }), [-2.0, 1.0], [-2.0, 1.0], [0.0, 1.0], 3.0),
        ("scale", json!({ "base": [0, 0], "factor": 2 }), [2.0, 4.0], [2.0, 4.0], [1.0, 0.0], 6.0),
        ("mirror", json!({ "p1": [0, 0], "p2": [0, 1], "erase": true }), [-1.0, 2.0], [-1.0, 2.0], [-1.0, 0.0], 3.0),
    ];
    for (cmd, mut params, position, displacement, direction, size) in cases {
        let mut s = Session::empty();
        s.open_drawing(cadcraft_io::read_dxf(text.as_bytes()).unwrap(), "world", None);
        let h = s.doc().unwrap().model.iter().next().unwrap().handle;
        params["handles"] = json!([h.hex()]);
        s.execute(cmd, &params).unwrap();
        let near = |code: i32, want: &[f64]| {
            let got = world(&s, h, code);
            assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{cmd} {code}: {got:?}, not {want:?}");
        };
        near(1010, &[1.0, 2.0]);
        near(1011, &position);
        near(1012, &displacement);
        near(1013, &direction);
        near(1040, &[3.0]);
        near(1041, &[size]);
        near(1042, &[size]);
    }
}

/// Block B, a line with a world-space position at (`x`,0), base point (`base`,0), and the
/// reference to it `insert` places.
fn world_block(x: f64, base: f64, insert: serde_json::Value) -> (Session, String) {
    let mut s = Session::new();
    let l = s.execute("line", &json!({ "points": [[10, 0], [20, 0]] })).unwrap()["handles"][0].clone();
    s.execute("properties.set", &json!({ "handles": [l], "xdata": { "DEMOAPP": [[1011, [x, 0, 0]]] } })).unwrap();
    s.execute("block", &json!({ "name": "B", "base": [base, 0], "handles": [l], "keep": "delete" })).unwrap();
    let r = s.execute("insert", &insert).unwrap()["handle"].as_str().unwrap().to_string();
    (s, r)
}

/// The xdata of block B's line.
fn block_xdata(s: &Session) -> Vec<(i32, String)> {
    let b = s.doc().unwrap().block("B").unwrap();
    tags(&b.entities.iter().next().unwrap().common.xdata)
}

fn assert_position(s: &Session, want: [f64; 2], what: &str) {
    let x = block_xdata(s);
    let at = |c: i32| x.iter().find(|(k, _)| *k == c).unwrap().1.parse::<f64>().unwrap();
    assert!((at(1011) - want[0]).abs() < 1e-9 && (at(1021) - want[1]).abs() < 1e-9, "{what}: {x:?}, not {want:?}");
}

/// The Block Editor shows a block with its base point at the origin: its xdata goes there and back
/// with it.
#[test]
fn block_editor_keeps_world_space_xdata_in_block_coordinates() {
    let at_origin = json!({ "name": "B", "at": [0, 0] });
    for (cmd, params, want) in [("rotate", json!({ "angle": 90 }), [10.0, 1.0]), ("scale", json!({ "factor": 2 }), [12.0, 0.0])] {
        let (mut s, _) = world_block(11.0, 10.0, at_origin.clone());
        s.execute("bedit", &json!({ "name": "B" })).unwrap();
        let mut params = params;
        params["base"] = json!([0, 0]);
        params["handles"] = json!([model_handles(&s)[0].hex()]);
        s.execute(cmd, &params).unwrap();
        s.execute("bclose", &json!({})).unwrap();
        assert_position(&s, want, cmd);
    }
    // Saved with another object added, or with only its colour changed, its numbers are not rounded.
    let (mut s, _) = world_block(0.1, 0.3, at_origin);
    let before = block_xdata(&s);
    s.execute("bedit", &json!({ "name": "B" })).unwrap();
    let l = model_handles(&s)[0].hex();
    s.execute("line", &json!({ "points": [[0, 0], [0, 5]] })).unwrap();
    s.execute("bsave", &json!({})).unwrap();
    assert_eq!(block_xdata(&s), before);
    s.execute("properties.set", &json!({ "handles": [l], "color": "red" })).unwrap();
    s.execute("bclose", &json!({})).unwrap();
    assert_eq!(block_xdata(&s), before);
}

/// REFEDIT shows a block where its reference stands: its xdata goes there and back with it.
#[test]
fn refedit_keeps_world_space_xdata_in_block_coordinates() {
    let (mut s, r) = world_block(1.0, 0.0, json!({ "name": "B", "at": [100, 0] }));
    let w = s.execute("refedit", &json!({ "handle": r })).unwrap()["working"][0].clone();
    s.execute("rotate", &json!({ "handles": [w], "base": [100, 0], "angle": 90 })).unwrap();
    s.execute("refclose", &json!({})).unwrap();
    assert_position(&s, [0.0, 1.0], "rotate");
    // Through a turned and scaled reference, saved without an edit, its numbers are not rounded.
    let (mut s, r) = world_block(0.1, 0.0, json!({ "name": "B", "at": [0.3, 7], "scale": 3, "rotation": 30 }));
    let before = block_xdata(&s);
    s.execute("refedit", &json!({ "handle": r })).unwrap();
    s.execute("refclose", &json!({})).unwrap();
    assert_eq!(block_xdata(&s), before);
}

/// SCALE from a base point with a height: a polyline facing down has its elevation along -Z, while
/// the Z of its world-space position is a world height as anyone's.
#[test]
fn scale_from_a_height_keeps_a_position_level_with_a_polyline_facing_down() {
    let mut s = Session::new();
    s.execute("pline", &json!({ "points": [[1, 2], [5, 2]] })).unwrap();
    let h = model_handles(&s)[0];
    s.execute("properties.set", &json!({ "handles": [h.hex()], "xdata": { "DEMOAPP": [[1011, [1, 2, -5]]] } })).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            e.common.extrusion = Vec3::new(0.0, 0.0, -1.0);
            if let EntityKind::LwPolyline(p) = &mut e.kind {
                p.elevation = 5.0;
            }
        })
        .unwrap();
    s.execute("scale", &json!({ "handles": [h.hex()], "base": [0, 0, 1], "factor": 2 })).unwrap();
    let EntityKind::LwPolyline(p) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a polyline") };
    assert_eq!(p.elevation, 11.0, "at Z -11");
    let x = xdata_of(s.doc().unwrap(), h);
    let z = x.iter().find(|(c, _)| *c == 1031).unwrap().1.parse::<f64>().unwrap();
    assert_eq!((world(&s, h, 1011), z), (vec![2.0, 4.0], -11.0));
}

/// ALIGN takes the source height to the destination height: a position does the same, and a
/// displacement is only scaled.
#[test]
fn align_takes_xdata_to_the_destination_height() {
    let point = |code: i32| json!([[code, [3, 0, 5]]]);
    // (second pair and scale, then the x, y and z of the position and of the displacement)
    let cases = [
        (json!({}), [7.0, 5.0, 11.0], [3.0, 0.0, 5.0]),
        (json!({ "s2": [12, 0, 2], "d2": [28, 5, 8], "scale": true }), [10.0, 5.0, 14.0], [6.0, 0.0, 10.0]),
    ];
    for (more, position, displacement) in cases {
        for (code, want) in [(1011, position), (1012, displacement)] {
            let mut s = Session::new();
            let h = s.add_entity(EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 2.0), b: Vec3::new(12.0, 0.0, 2.0) })).unwrap();
            s.execute("properties.set", &json!({ "handles": [h.hex()], "xdata": { "DEMOAPP": point(code) } })).unwrap();
            let mut params = json!({ "handles": [h.hex()], "s1": [0, 0, 2], "d1": [4, 5, 8] });
            params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            s.execute("align", &params).unwrap();
            let x = xdata_of(s.doc().unwrap(), h);
            for (i, want) in want.into_iter().enumerate() {
                let group = code + 10 * i as i32;
                let got: f64 = x.iter().find(|t| t.0 == group).unwrap().1.parse().unwrap();
                assert!((got - want).abs() < 1e-9, "{params}: {group} is {got}, not {want}");
            }
        }
    }
}

/// An object taken out of REFEDIT's working set and put back goes to the block and comes again: its
/// xdata does too, and without an edit its numbers are not rounded.
#[test]
fn refset_remove_and_add_keep_world_space_xdata() {
    let out_and_in = |s: &mut Session, w: &serde_json::Value| {
        s.execute("refset", &json!({ "remove": [w] })).unwrap();
        let faded = model_handles(s).last().unwrap().hex();
        s.execute("refset", &json!({ "add": [faded] })).unwrap()["working"][0].clone()
    };
    let (mut s, r) = world_block(0.1, 0.0, json!({ "name": "B", "at": [0.3, 7], "scale": 3, "rotation": 30 }));
    let before = block_xdata(&s);
    let w = s.execute("refedit", &json!({ "handle": r })).unwrap()["working"][0].clone();
    assert!(out_and_in(&mut s, &w).is_string());
    s.execute("refclose", &json!({})).unwrap();
    assert_eq!(block_xdata(&s), before);

    let (mut s, r) = world_block(1.0, 0.0, json!({ "name": "B", "at": [100, 0] }));
    let w = s.execute("refedit", &json!({ "handle": r })).unwrap()["working"][0].clone();
    s.execute("rotate", &json!({ "handles": [w], "base": [100, 0], "angle": 90 })).unwrap();
    let w = out_and_in(&mut s, &w);
    s.execute("rotate", &json!({ "handles": [w], "base": [100, 0], "angle": 90 })).unwrap();
    s.execute("refclose", &json!({})).unwrap();
    assert_position(&s, [-1.0, 0.0], "turned before and after");
}

/// An application's xdata put on an object while its block is edited leaves the numbers of
/// another's as they were, in the Block Editor and in REFEDIT.
#[test]
fn xdata_added_while_a_block_is_edited_does_not_round_another_applications() {
    for in_place in [false, true] {
        let at =
            if in_place { json!({ "name": "B", "at": [512345.67, 7], "scale": 3, "rotation": 30 }) } else { json!({ "name": "B", "at": [0, 0] }) };
        let (mut s, r) = world_block(0.1, 512345.67, at);
        let before = block_xdata(&s);
        let l = if in_place {
            s.execute("refedit", &json!({ "handle": r })).unwrap()["working"][0].clone()
        } else {
            s.execute("bedit", &json!({ "name": "B" })).unwrap();
            json!(model_handles(&s)[0].hex())
        };
        s.execute("properties.set", &json!({ "handles": [l], "xdata": { "OTHER": [[1070, 1]] } })).unwrap();
        s.execute(if in_place { "refclose" } else { "bclose" }, &json!({})).unwrap();
        let after = block_xdata(&s);
        assert!(after.contains(&(1001, "OTHER".to_string())), "{after:?}");
        assert!(before.iter().all(|t| after.contains(t)), "{after:?}, not {before:?}");
    }
}

/// An object CADCraft can't move stays where it is, and so does its xdata: pasted elsewhere, and in
/// a block edited with BEDIT or REFEDIT.
#[test]
fn an_object_that_cannot_be_moved_keeps_its_xdata_in_place() {
    let text =
        "0\nSECTION\n2\nENTITIES\n0\nACME_THING\n5\n31\n8\n0\n10\n1\n20\n2\n30\n0\n1001\nDEMOAPP\n1011\n1\n1021\n2\n1031\n0\n0\nENDSEC\n0\nEOF\n";
    let mut s = Session::empty();
    s.open_drawing(cadcraft_io::read_dxf(text.as_bytes()).unwrap(), "thing", None);
    let h = model_handles(&s)[0];
    assert!(!s.doc().unwrap().entity(h).unwrap().kind.transforms());
    let before = xdata_of(s.doc().unwrap(), h);
    assert_eq!(world(&s, h, 1011), [1.0, 2.0]);
    s.execute("copybase", &json!({ "base": [0, 0], "handles": [h.hex()] })).unwrap();
    s.execute("pasteclip", &json!({ "at": [4, 5] })).unwrap();
    let pasted = new_handles(&s, &[h]);
    assert_eq!(pasted.len(), 1);
    assert_eq!(xdata_of(s.doc().unwrap(), pasted[0]), before);

    let thing = (**s.doc().unwrap().entity(h).unwrap()).clone();
    let put_in = |s: &mut Session| {
        let d = s.doc_mut().unwrap();
        let mut thing = thing.clone();
        thing.handle = d.new_handle();
        std::sync::Arc::make_mut(d.blocks.get_mut("B").unwrap()).entities.push(thing);
    };
    let kept = |s: &Session| tags(&s.doc().unwrap().block("B").unwrap().entities.iter().last().unwrap().common.xdata);
    for in_place in [false, true] {
        let (mut s, r) = world_block(1.0, 10.0, json!({ "name": "B", "at": [100, 0] }));
        put_in(&mut s);
        if in_place {
            s.execute("refedit", &json!({ "handle": r })).unwrap();
        } else {
            s.execute("bedit", &json!({ "name": "B" })).unwrap();
        }
        let shown = *model_handles(&s).last().unwrap();
        assert_eq!(xdata_of(s.doc().unwrap(), shown), before, "in place: {in_place}");
        s.execute("properties.set", &json!({ "handles": [shown.hex()], "color": "red" })).unwrap();
        s.execute(if in_place { "refclose" } else { "bclose" }, &json!({})).unwrap();
        assert_eq!(kept(&s), before, "in place: {in_place}");
    }
}

/// An OLE frame without its corners can't be moved, and its xdata stays with it.
#[test]
fn an_ole_frame_without_corners_keeps_its_xdata_in_place() {
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    let mut s = Session::new();
    let common = Common { xdata: vec![tag(1001, "DEMOAPP"), tag(1011, "30"), tag(1021, "-19"), tag(1031, "0")], ..Common::default() };
    // The second corner has no Y.
    let tags = vec![tag(10, "30"), tag(20, "-19"), tag(11, "35")];
    let kind = EntityKind::Unknown(Unknown { dxf_type: "OLE2FRAME".into(), tags, graphics: Vec::new() });
    let d = s.doc_mut().unwrap();
    let h = d.new_handle();
    let frame = cadcraft_engine::doc::Entity { handle: h, common, kind };
    d.model.push(frame.clone());
    let _ = s.execute("move", &json!({ "handles": [h.hex()], "from": [0, 0], "to": [5, 0] }));
    assert_eq!(**s.doc().unwrap().entity(h).unwrap(), frame);
    s.execute("copybase", &json!({ "base": [0, 0], "handles": [h.hex()] })).unwrap();
    s.execute("pasteclip", &json!({ "at": [4, 5] })).unwrap();
    let pasted = new_handles(&s, &[h]);
    assert_eq!(pasted.len(), 1);
    assert_eq!(s.doc().unwrap().entity(pasted[0]).unwrap().common.xdata, frame.common.xdata);
}

/// REFEDIT turns an OLE frame with its reference, though ROTATE refuses to: its xdata turns with it.
#[test]
fn an_ole_frame_turned_by_its_reference_takes_its_xdata_along() {
    let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
    let (mut s, r) = world_block(1.0, 0.0, json!({ "name": "B", "at": [100, 0], "rotation": 90 }));
    let d = s.doc_mut().unwrap();
    let common = Common { xdata: vec![tag(1001, "DEMOAPP"), tag(1011, "30"), tag(1021, "-19"), tag(1031, "0")], ..Common::default() };
    let tags = vec![tag(10, "30"), tag(20, "-19"), tag(11, "35"), tag(21, "-22")];
    let kind = EntityKind::Unknown(Unknown { dxf_type: "OLE2FRAME".into(), tags, graphics: Vec::new() });
    let frame = cadcraft_engine::doc::Entity { handle: d.new_handle(), common, kind };
    std::sync::Arc::make_mut(d.blocks.get_mut("B").unwrap()).entities.push(frame.clone());
    s.execute("refedit", &json!({ "handle": r })).unwrap();
    let shown = *model_handles(&s).last().unwrap();
    let at = world(&s, shown, 1011);
    assert!((at[0] - 119.0).abs() < 1e-9 && (at[1] - 30.0).abs() < 1e-9, "{at:?}");
    s.execute("properties.set", &json!({ "handles": [shown.hex()], "color": "red" })).unwrap();
    s.execute("refclose", &json!({})).unwrap();
    let kept = s.doc().unwrap().block("B").unwrap().entities.iter().last().unwrap().common.xdata.clone();
    assert_eq!(kept, frame.common.xdata);
}
