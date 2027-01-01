//! A multileader's landing (dogleg) length and arrowhead size through `properties.set`, and
//! EXPLODE of a multileader into the objects it draws (#3134).

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Attrib, EntityKind, Handle, Linetype, MLeader, Text};
use cadcraft_engine::geom::Vec3;
use serde_json::json;

fn mleader(s: &mut Session) -> Handle {
    s.execute("mleader", &json!({"points": [[0, 0], [10, 10]], "text": "LABEL"})).unwrap();
    s.doc().unwrap().model.last().unwrap().handle
}

fn get(s: &Session, h: Handle) -> MLeader {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::MLeader(m) => m.clone(),
        other => panic!("not a multileader: {other:?}"),
    }
}

#[test]
fn properties_set_changes_dogleg_and_arrow_size() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    let hex = format!("{:X}", h.0);
    let r = s.execute("properties.set", &json!({"handles": [hex], "dogleg": 0.1, "arrowSize": 0.05})).unwrap();
    assert_eq!(r["changed"], json!(1));
    let m = get(&s, h);
    assert_eq!((m.dogleg, m.arrow_size), (0.1, 0.05));
    // Zero is allowed (no landing, no arrowhead); a negative or non-numeric value is an error
    // and changes nothing.
    s.execute("properties.set", &json!({"handles": [hex], "dogleg": 0.0, "arrowSize": 0.0})).unwrap();
    assert_eq!((get(&s, h).dogleg, get(&s, h).arrow_size), (0.0, 0.0));
    for bad in [json!({"dogleg": -1.0}), json!({"dogleg": "long"}), json!({"arrowSize": -1.0}), json!({"arrowSize": "big"})] {
        let mut p = bad.clone();
        p["handles"] = json!([hex]);
        p["height"] = json!(7.0);
        assert!(s.execute("properties.set", &p).is_err(), "{bad}");
    }
    let m = get(&s, h);
    assert_eq!((m.dogleg, m.arrow_size), (0.0, 0.0));
    assert_ne!(m.text.map(|t| t.height), Some(7.0));
}

#[test]
fn explode_turns_a_multileader_into_mtext_lines_and_a_solid() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    let m = get(&s, h);
    let hex = format!("{:X}", h.0);
    let r = s.execute("explode", &json!({"handles": [hex]})).unwrap();
    let new = r["handles"].as_array().unwrap();
    assert!(!new.is_empty(), "{r}");
    let d = s.doc().unwrap();
    assert!(d.entity(h).is_none(), "the multileader is replaced");
    let kinds: Vec<&EntityKind> = d.model.iter().map(|e| &e.kind).collect();
    assert!(!kinds.iter().any(|k| matches!(k, EntityKind::MLeader(_))));
    let text = kinds.iter().find_map(|k| if let EntityKind::MText(t) = k { Some(t) } else { None }).expect("MTEXT");
    assert_eq!(Some(&text.contents), m.text.as_ref().map(|t| &t.contents));
    // The leader line from the arrow tip to the landing, then the landing line.
    let lines: Vec<_> = kinds.iter().filter_map(|k| if let EntityKind::Line(l) = k { Some((l.a.xy(), l.b.xy())) } else { None }).collect();
    assert_eq!(lines.len(), 2, "{kinds:?}");
    assert!(lines.iter().any(|(a, b)| a.near(m.leaders[0][0].xy(), 1e-9) && b.near(m.landing.xy(), 1e-9)), "{lines:?}");
    assert!(lines.iter().any(|(a, b)| a.near(m.landing.xy(), 1e-9) && (b.dist(*a) - m.dogleg).abs() < 1e-9), "{lines:?}");
    // The arrowhead: a filled triangle with its tip at the first leader point.
    let solid = kinds.iter().find_map(|k| if let EntityKind::Solid(so) = k { Some(so) } else { None }).expect("SOLID");
    assert!(solid.corners[0].xy().near(m.leaders[0][0].xy(), 1e-9));
}

/// Raise the multileader `h` by `z`, then lift its first leader point by `lift` more.
fn raise(s: &mut Session, h: Handle, z: f64, lift: f64) {
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::MLeader(m) = &mut e.kind else { panic!("multileader") };
            m.leaders.iter_mut().flatten().for_each(|p| p.z += z);
            m.landing.z += z;
            m.text.iter_mut().for_each(|t| t.insert.z += z);
            m.leaders[0][0].z += lift;
        })
        .unwrap();
}

#[test]
fn explode_keeps_a_raised_multileader_at_its_elevation() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    raise(&mut s, h, 5.0, 0.0);
    let r = s.execute("explode", &json!({"handles": [format!("{:X}", h.0)]})).unwrap();
    let d = s.doc().unwrap();
    let zs: Vec<f64> = d
        .model
        .iter()
        .flat_map(|e| match &e.kind {
            EntityKind::Line(l) => vec![l.a.z, l.b.z],
            EntityKind::Solid(so) => so.corners.iter().map(|c| c.z).collect(),
            EntityKind::MText(t) => vec![t.insert.z],
            other => panic!("unexpected piece {other:?}"),
        })
        .collect();
    assert!(r["handles"].as_array().unwrap().len() > 1, "{r}");
    assert!(zs.iter().all(|z| (z - 5.0).abs() < 1e-9), "{zs:?}");
}

#[test]
fn explode_leaves_a_multileader_with_a_spatial_leader_whole() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    raise(&mut s, h, 5.0, 3.0);
    let before = get(&s, h);
    let r = s.execute("explode", &json!({"handles": [format!("{:X}", h.0)]})).unwrap();
    assert_eq!(r["handles"], json!([]));
    assert_eq!(get(&s, h), before, "not flattened");
}

#[test]
fn explode_leaves_an_empty_multileader_whole() {
    let mut s = Session::new();
    let h = Handle::parse_hex(s.execute("mleader", &json!({"points": [[5, 5]], "leaderType": "none"})).unwrap()["handle"].as_str().unwrap()).unwrap();
    let before = get(&s, h);
    let r = s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
    assert_eq!(r["handles"], json!([]));
    assert_eq!(s.doc().unwrap().model.len(), 1);
    assert_eq!(get(&s, h), before);

    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::MLeader(m) = &mut e.kind else { panic!("multileader") };
            m.leaders = vec![Vec::new()];
        })
        .unwrap();
    let before_empty_path = get(&s, h);
    let r = s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
    assert_eq!(r["handles"], json!([]));
    assert_eq!(s.doc().unwrap().model.len(), 1);
    assert_eq!(get(&s, h), before_empty_path);
}

#[test]
fn explode_says_a_spline_leader_becomes_a_polyline() {
    let mut s = Session::new();
    let h = s.execute("mleader", &json!({"points": [[0, 0], [5, 8], [10, 10]], "leaderType": "spline", "text": "A"})).unwrap()["handle"].clone();
    let mark = s.log_mark();
    s.execute("explode", &json!({"handles": [h]})).unwrap();
    assert!(s.log_since(mark).iter().any(|l| l.contains("polyline")), "{:?}", s.log_since(mark));
    // A straight leader is exploded exactly and says nothing.
    let h = mleader(&mut s);
    let mark = s.log_mark();
    s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
    assert!(s.log_since(mark).is_empty(), "{:?}", s.log_since(mark));
}

#[test]
fn properties_set_keeps_dogleg_when_the_text_cannot_move() {
    let mut s = Session::new();
    let h = mleader(&mut s);
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::MLeader(m) = &mut e.kind else { panic!("multileader") };
            m.text.as_mut().unwrap().insert.x = 1e308;
        })
        .unwrap();
    let before = get(&s, h);
    let r = s.execute("properties.set", &json!({"handles": [h.hex()], "dogleg": 1e308})).unwrap();
    assert!(r["ignored"].as_array().unwrap().contains(&json!("dogleg")), "{r}");
    assert_eq!(get(&s, h), before, "the landing and its text stay together");
}

fn with_tag_block() -> Session {
    let mut s = Session::new();
    let sq = s.execute("pline", &json!({"vertices": [[-0.2, -1], [0.4, -1], [0.4, 1], [-0.2, 1]], "closed": true})).unwrap()["handle"].clone();
    s.execute("block", &json!({"name": "TAG", "base": [0, 0], "handles": [sq], "keep": "delete"})).unwrap();
    s
}

#[test]
fn explode_keeps_leader_and_landing_paths_continuous() {
    let mut s = with_tag_block();
    s.doc_mut().unwrap().linetypes.push(Linetype::simple("DASHED", "", &[0.5, -0.25]));
    s.execute("layer", &json!({"new": "DashedLayer", "linetype": "DASHED"})).unwrap();

    // Straight text multileader with direct DASHED linetype: leader and landing lines become Continuous.
    let h1 = s.execute("mleader", &json!({"points": [[0, 0], [10, 10]], "text": "LABEL"})).unwrap()["handle"].clone();
    s.execute("properties.set", &json!({"handles": [&h1], "linetype": "DASHED"})).unwrap();
    let r1 = s.execute("explode", &json!({"handles": [&h1]})).unwrap();
    let h1_parts: Vec<Handle> = r1["handles"].as_array().unwrap().iter().map(|v| Handle::parse_hex(v.as_str().unwrap()).unwrap()).collect();
    let d = s.doc().unwrap();
    let line_ltypes: Vec<&str> =
        h1_parts.iter().filter_map(|h| d.entity(*h)).filter(|e| matches!(e.kind, EntityKind::Line(_))).map(|e| e.common.linetype.as_str()).collect();
    assert_eq!(line_ltypes, vec!["Continuous", "Continuous"]);

    // Spline block multileader on a dashed layer (ByLayer): leader polyline and landing line become Continuous,
    // while the attached block keeps ByLayer on DashedLayer.
    let h2 = s
        .execute("mleader", &json!({"points": [[0, 0], [5, 8], [10, 10]], "leaderType": "spline", "block": "TAG", "blockAttach": "insertion"}))
        .unwrap()["handle"]
        .clone();
    s.execute("properties.set", &json!({"handles": [&h2], "layer": "DashedLayer"})).unwrap();
    let r2 = s.execute("explode", &json!({"handles": [&h2]})).unwrap();
    let h2_parts: Vec<Handle> = r2["handles"].as_array().unwrap().iter().map(|v| Handle::parse_hex(v.as_str().unwrap()).unwrap()).collect();
    let d = s.doc().unwrap();
    let spline_lt =
        h2_parts.iter().filter_map(|h| d.entity(*h)).find(|e| matches!(e.kind, EntityKind::LwPolyline(_))).unwrap().common.linetype.as_str();
    let land_lt = h2_parts.iter().filter_map(|h| d.entity(*h)).find(|e| matches!(e.kind, EntityKind::Line(_))).unwrap().common.linetype.as_str();
    let ins_e = h2_parts.iter().filter_map(|h| d.entity(*h)).find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap();
    assert_eq!((spline_lt, land_lt), ("Continuous", "Continuous"));
    assert_eq!((ins_e.common.layer.as_str(), ins_e.common.linetype.as_str()), ("DashedLayer", "ByLayer"));

    // Block multileader with direct DASHED linetype: paths become Continuous, attached block keeps DASHED.
    let h3 = s.execute("mleader", &json!({"points": [[20, 0], [30, 10]], "block": "TAG", "blockAttach": "insertion"})).unwrap()["handle"].clone();
    s.execute("properties.set", &json!({"handles": [&h3], "linetype": "DASHED"})).unwrap();
    let r3 = s.execute("explode", &json!({"handles": [&h3]})).unwrap();
    let h3_parts: Vec<Handle> = r3["handles"].as_array().unwrap().iter().map(|v| Handle::parse_hex(v.as_str().unwrap()).unwrap()).collect();
    let d = s.doc().unwrap();
    let h3_lines: Vec<&str> =
        h3_parts.iter().filter_map(|h| d.entity(*h)).filter(|e| matches!(e.kind, EntityKind::Line(_))).map(|e| e.common.linetype.as_str()).collect();
    let h3_ins = h3_parts.iter().filter_map(|h| d.entity(*h)).find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap();
    assert_eq!(h3_lines, vec!["Continuous", "Continuous"]);
    assert_eq!(h3_ins.common.linetype, "DASHED");
}

#[test]
fn properties_set_dogleg_moves_attached_content() {
    let mut s = with_tag_block();

    // Right-side text multileader: gap from landing end to text stays constant across dogleg edits.
    let h_right = mleader(&mut s);
    let m0 = get(&s, h_right);
    let t0 = m0.text.as_ref().unwrap().insert;
    let gap = t0.x - (m0.landing.x + m0.dogleg);
    assert!(gap > 0.0);
    for d in [0.1, 2.0, 0.0] {
        s.execute("properties.set", &json!({"handles": [h_right.hex()], "dogleg": d})).unwrap();
        let m = get(&s, h_right);
        let t = m.text.as_ref().unwrap().insert;
        assert!((t.x - (m.landing.x + d + gap)).abs() < 1e-9, "dogleg={d}: t.x={}", t.x);
        assert!((t.y - t0.y).abs() < 1e-12 && (t.z - t0.z).abs() < 1e-12);
    }

    // Left-side text multileader: text sits to the left and moves left when dogleg grows.
    s.execute("mleader", &json!({"points": [[20, 0], [10, 10]], "text": "LEFT"})).unwrap();
    let h_left = s.doc().unwrap().model.last().unwrap().handle;
    let ml0 = get(&s, h_left);
    let left_gap = (ml0.landing.x - ml0.dogleg) - ml0.text.as_ref().unwrap().insert.x;
    assert!(left_gap > 0.0);
    for d in [0.1, 2.0] {
        s.execute("properties.set", &json!({"handles": [h_left.hex()], "dogleg": d})).unwrap();
        let m = get(&s, h_left);
        let tx = m.text.as_ref().unwrap().insert.x;
        assert!((tx - (m.landing.x - d - left_gap)).abs() < 1e-9, "dogleg={d}: tx={tx}");
    }

    // Left-side block multileader with insertion attachment and an attribute: shrinking dogleg to 0
    // puts block.insert.x at landing.x, and growing back to 0.5 moves it left again via leader dir.
    let hb_left = Handle::parse_hex(
        s.execute("mleader", &json!({"points": [[20, 0], [10, 10]], "block": "TAG", "blockAttach": "insertion"})).unwrap()["handle"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(hb_left, |e| {
            let EntityKind::MLeader(m) = &mut e.kind else { panic!("multileader") };
            let bx = m.block.as_ref().unwrap().insert.x;
            let text = Text {
                insert: Vec3::new(bx + 0.25, 10.0, 0.0),
                align_pt: None,
                height: 1.0,
                value: "A1".into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: Default::default(),
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            };
            m.block.as_mut().unwrap().attribs.push(Attrib {
                tag: "A".into(),
                text,
                invisible: false,
                constant: false,
                prompt: String::new(),
                props: Default::default(),
                multiline: None,
                modes: Default::default(),
            });
        })
        .unwrap();
    s.execute("properties.set", &json!({"handles": [hb_left.hex()], "dogleg": 0.0})).unwrap();
    let b0 = get(&s, hb_left).block.unwrap();
    assert!((b0.insert.x - 10.0).abs() < 1e-9 && (b0.attribs[0].text.insert.x - 10.25).abs() < 1e-9);
    s.execute("properties.set", &json!({"handles": [hb_left.hex()], "dogleg": 0.5})).unwrap();
    let b1 = get(&s, hb_left).block.unwrap();
    assert!((b1.insert.x - 9.5).abs() < 1e-9 && (b1.attribs[0].text.insert.x - 9.75).abs() < 1e-9);

    // Right-side block multileader with center attachment preserves existing offset from landing end,
    // even after shrinking dogleg to 0 puts insert.x left of landing.x.
    let hb_right = Handle::parse_hex(
        s.execute("mleader", &json!({"points": [[0, 0], [10, 10]], "block": "TAG", "blockAttach": "center"})).unwrap()["handle"].as_str().unwrap(),
    )
    .unwrap();
    let br0 = get(&s, hb_right);
    let offset = br0.block.as_ref().unwrap().insert.x - (br0.landing.x + br0.dogleg);
    assert!(offset < 0.0);
    for d in [0.0, 1.5] {
        s.execute("properties.set", &json!({"handles": [hb_right.hex()], "dogleg": d})).unwrap();
        let br = get(&s, hb_right);
        assert!((br.block.as_ref().unwrap().insert.x - (br.landing.x + d + offset)).abs() < 1e-9, "dogleg={d}");
    }

    // Leaderless block multileader: dogleg does not shift the block.
    let hb_none = Handle::parse_hex(
        s.execute("mleader", &json!({"points": [[10, 10]], "leaderType": "none", "block": "TAG", "blockAttach": "insertion"})).unwrap()["handle"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let bn0 = get(&s, hb_none).block.unwrap().insert;
    s.execute("properties.set", &json!({"handles": [hb_none.hex()], "dogleg": 1.0})).unwrap();
    assert!(get(&s, hb_none).block.unwrap().insert.xy().near(bn0.xy(), 1e-12));
}

/// A multileader's drawn parts, apart from its style's name.
fn layout_of(m: &MLeader) -> [f64; 6] {
    let content = m.text.as_ref().map(|t| t.insert).or(m.block.as_ref().map(|b| b.insert)).unwrap();
    let text = m.text.as_ref();
    [m.arrow_size, m.dogleg, content.x, content.y, text.map_or(0.0, |t| t.height), text.map_or(0.0, |t| f64::from(t.attach))]
}

#[track_caller]
fn assert_same_layout(a: &MLeader, b: &MLeader) {
    assert_eq!(a.style, b.style);
    assert_eq!(a.text.as_ref().map(|t| &t.style), b.text.as_ref().map(|t| &t.style));
    let (x, y) = (layout_of(a), layout_of(b));
    assert!(x.iter().zip(&y).all(|(p, q)| (p - q).abs() < 1e-9), "{x:?} / {y:?}");
}

/// #3276: a multileader made in one style can be given another, and then looks as a new one of
/// that style does, on either side of its leader and with text or a block.
#[test]
fn a_multileader_given_a_style_looks_as_a_new_one_of_it() {
    let mut s = with_tag_block();
    s.execute("style", &json!({"name": "Notes", "current": false})).unwrap();
    s.execute(
        "mleaderstyle",
        &json!({"name": "Sheet", "textHeight": 4, "arrowSize": 3, "landingGap": 1.5, "dogleg": 6, "textStyle": "Notes", "annotative": true, "current": false}),
    )
    .unwrap();
    let made = [
        json!({"points": [[0, 0], [10, 10]], "text": "RIGHT"}),
        json!({"points": [[20, 0], [10, 10]], "text": "LEFT"}),
        json!({"points": [[10, 10]], "leaderType": "none", "text": "ALONE"}),
        json!({"points": [[0, 0], [10, 10]], "block": "TAG", "blockAttach": "center"}),
        json!({"points": [[20, 0], [10, 10]], "block": "TAG", "blockAttach": "insertion"}),
    ];
    let make = |s: &mut Session| -> Vec<Handle> {
        made.iter().map(|p| Handle::parse_hex(s.execute("mleader", p).unwrap()["handle"].as_str().unwrap()).unwrap()).collect()
    };
    let old = make(&mut s);
    let before: Vec<MLeader> = old.iter().map(|h| get(&s, *h)).collect();
    let ids: Vec<String> = old.iter().map(|h| h.hex()).collect();

    let r = s.execute("properties.set", &json!({"handles": ids, "mleaderStyle": "sheet"})).unwrap();
    assert_eq!((&r["changed"], &r["ignored"]), (&json!(made.len()), &json!([])), "{r}");
    s.execute("mleaderstyle", &json!({"name": "Sheet", "current": true})).unwrap();
    for (o, n) in old.iter().zip(make(&mut s)) {
        assert_same_layout(&get(&s, *o), &get(&s, n));
        let annotative = |h: Handle| cadcraft_engine::doc::is_annotative(s.doc().unwrap().entity(h).unwrap());
        assert_eq!(annotative(*o), annotative(n));
    }

    // And back: as it was.
    s.execute("properties.set", &json!({"handles": ids, "mleaderStyle": "Standard"})).unwrap();
    for (h, was) in old.iter().zip(&before) {
        assert_same_layout(&get(&s, *h), was);
    }

    // What else the call sets comes on top of the style; a style that isn't there changes nothing.
    s.execute("properties.set", &json!({"handles": [ids[0]], "mleaderStyle": "Sheet", "height": 7, "dogleg": 1})).unwrap();
    let m = get(&s, old[0]);
    let t = m.text.as_ref().unwrap();
    assert_eq!((t.height, m.dogleg, m.arrow_size), (7.0, 1.0, 3.0));
    assert!((t.insert.x - (m.landing.x + 1.0 + 1.5)).abs() < 1e-9);
    assert!(s.execute("properties.set", &json!({"handles": [ids[0]], "mleaderStyle": "Nowhere", "height": 9})).is_err());
    assert_eq!(get(&s, old[0]), m);
}

/// Another program can place the text left of a leader by its left side: taller text then has to
/// grow away from the landing, not across it.
#[test]
fn text_placed_by_its_far_side_keeps_off_the_landing_in_a_new_style() {
    let mut s = Session::new();
    s.execute("mleaderstyle", &json!({"name": "Large", "textHeight": 1, "landingGap": 0.5, "dogleg": 0.36, "current": false})).unwrap();
    s.execute("mleader", &json!({"points": [[20, 0], [10, 10]], "text": "A LONG NOTE"})).unwrap();
    let h = s.doc().unwrap().model.last().unwrap().handle;
    let edge = |s: &Session| {
        let b = cadcraft_engine::render::layout_mtext_entity(s.doc().unwrap(), get(s, h).text.as_ref().unwrap()).bounds;
        (b.min.x, b.max.x)
    };
    let (left, right) = edge(&s);
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::MLeader(m) = &mut e.kind else { panic!("multileader") };
            let t = m.text.as_mut().unwrap();
            (t.attach, t.insert.x) = (4, left);
        })
        .unwrap();
    // The gap it was made with counts for nothing, nor what its style says by now.
    s.execute("mleaderstyle", &json!({"name": "Standard", "landingGap": 2})).unwrap();
    s.execute("properties.set", &json!({"handles": [h.hex()], "mleaderStyle": "Large"})).unwrap();
    let (l, r) = edge(&s);
    assert!(l < left && r < right, "the text grows away from the landing: {l}..{r}, was {left}..{right}");
    let end = get(&s, h).landing.x - get(&s, h).dogleg;
    assert!((end - 0.5 - r).abs() < 0.1, "the style's gap: {end} {r}");

    // A height, a text style and contents given with the style count for the room the text takes.
    s.execute("style", &json!({"name": "Wide", "widthFactor": 2, "current": false})).unwrap();
    s.execute("properties.set", &json!({"handles": [h.hex()], "mleaderStyle": "Large", "height": 10, "style": "Wide", "text": "A NOTE MUCH LONGER"}))
        .unwrap();
    let (now, r) = (get(&s, h), edge(&s).1);
    let t = now.text.as_ref().unwrap();
    assert_eq!((t.height, t.style.as_str(), t.contents.as_str()), (10.0, "Wide", "A NOTE MUCH LONGER"));
    assert!((end - 0.5 - r).abs() < 0.1, "the gap of the larger text: {end} {r}");
}

/// A block centred on its landing can have its insertion point on the other side of the leader: the
/// landing still runs to its centre, as drawn, exploded and saved.
#[test]
fn a_shorter_landing_still_meets_a_block_set_by_its_centre() {
    let mut s = Session::new();
    let line = s.execute("line", &json!({"points": [[9, 0], [11, 0]]})).unwrap()["handles"][0].clone();
    s.execute("block", &json!({"name": "FAR", "base": [0, 0], "handles": [line], "keep": "delete"})).unwrap();
    s.execute("mleaderstyle", &json!({"name": "Long", "dogleg": 20, "current": true})).unwrap();
    s.execute("mleaderstyle", &json!({"name": "Short", "dogleg": 3, "current": false})).unwrap();
    let id = s.execute("mleader", &json!({"points": [[0, 0], [10, 10]], "block": "FAR", "blockAttach": "center"})).unwrap()["handle"].clone();
    let h = Handle::parse_hex(id.as_str().unwrap()).unwrap();
    s.execute("properties.set", &json!({"handles": [id], "mleaderStyle": "Short"})).unwrap();
    assert!(get(&s, h).block.unwrap().insert.x < 10.0, "the block's insertion point is left of the landing");

    let write = |s: &Session, version| {
        let opts = cadcraft_io::SaveOptions { version: Some(version), binary: false };
        cadcraft_io::write_with(s.doc().unwrap(), "a.dxf", &opts).unwrap()
    };
    let to_x = |d: &cadcraft_engine::doc::Drawing| {
        let mut ends = d.model.iter().filter_map(|e| match &e.kind {
            EntityKind::Line(l) if l.a.y == 10.0 && l.b.y == 10.0 => Some(l.b.x),
            EntityKind::Leader(l) => l.vertices.last().map(|v| v.x),
            _ => None,
        });
        ends.next().expect("a landing")
    };
    let list = cadcraft_render::build(s.doc().unwrap(), &cadcraft_engine::doc::Space::Model, &cadcraft_render::Options::default());
    let drawn: Vec<f64> = list.prims.iter().flat_map(|p| list.points(p).to_vec()).filter(|p| p.y == 10.0).map(|p| p.x).collect();
    assert!(drawn.contains(&13.0) && !drawn.contains(&7.0), "{drawn:?}");
    // The landing's end, the first point of a multileader's context data.
    let new = String::from_utf8(write(&s, cadcraft_io::Version::R2010)).unwrap();
    let context: Vec<&str> = new.split("CONTEXT_DATA{").nth(1).unwrap().lines().map(str::trim).skip(1).collect();
    let end = context.chunks(2).find(|c| c[0] == "10").unwrap()[1];
    assert_eq!(end.parse::<f64>().unwrap(), 13.0);
    // A 2004 file has no multileaders: a leader ends with the landing there.
    assert_eq!(to_x(&cadcraft_io::read(&write(&s, cadcraft_io::Version::R2004), "a.dxf").unwrap()), 13.0);
    s.execute("explode", &json!({"handles": [h.hex()]})).unwrap();
    assert_eq!(to_x(s.doc().unwrap()), 13.0);
}

/// Hiding the layer of a part of a multileader's block leaves its landing on the side it was, also
/// for a multileader made while the part is hidden.
#[test]
fn hiding_a_layer_of_the_block_leaves_the_landing_on_its_side() {
    for hide in ["off", "frozen"] {
        for hidden_first in [false, true] {
            let mut s = Session::new();
            s.execute("layer.new", &json!({"name": "Far", "current": false})).unwrap();
            s.execute("mleaderstyle", &json!({"name": "Two", "dogleg": 2, "current": true})).unwrap();
            // The centre is 8 right of the insertion point, and 4 with the part on layer Far
            // hidden: then the insertion point or that centre meets the landing's other end.
            let mut parts = Vec::new();
            for (x0, x1, layer) in [(3.5, 4.5, "0"), (11.5, 12.5, "Far")] {
                let r = s.execute("line", &json!({"points": [[x0, 0], [x1, 1]]})).unwrap();
                let h = r["handles"][0].as_str().or(r["handle"].as_str()).unwrap().to_string();
                s.execute("properties.set", &json!({"handles": [h], "layer": layer})).unwrap();
                parts.push(h);
            }
            s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": parts})).unwrap();
            let set = |s: &mut Session, on: bool| {
                let p = if hide == "off" { json!({"name": "Far", "on": on}) } else { json!({"name": "Far", "frozen": !on}) };
                s.execute("layer.set", &p).unwrap();
            };
            set(&mut s, !hidden_first);
            let r = s.execute("mleader", &json!({"points": [[0, 0], [10, 10]], "block": "B", "blockAttach": "center"})).unwrap();
            let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
            for on in [true, false] {
                set(&mut s, on);
                let m = get(&s, h);
                let dir = m.block_dogleg_dir(s.doc().unwrap(), m.block.as_ref().unwrap());
                assert_eq!(dir, 1.0, "{hide}, made hidden: {hidden_first}, shown: {on}");
            }
        }
    }
}
