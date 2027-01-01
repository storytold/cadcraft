//! EXPLODE of a block reference whose X and Y scales differ leaves the references nested in its
//! block drawn as they were, not scaled evenly by the mean of the two scales.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Common, Drawing, EntityKind, Handle, RawTag, Space, Unknown};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

/// The strokes of the model, in an order that doesn't depend on the order of its objects.
fn strokes(d: &Drawing) -> Vec<Vec2> {
    let list = cadcraft_render::build(d, &Space::Model, &cadcraft_render::Options::default());
    let mut pts: Vec<Vec2> = list.prims.iter().flat_map(|p| list.points(p).to_vec()).collect();
    let key = |p: &Vec2| ((p.x * 1e4).round(), (p.y * 1e4).round());
    pts.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap());
    pts
}

fn assert_drawn_alike(got: &Drawing, expected: &[Vec2], case: &str) {
    let got = strokes(got);
    assert_eq!(got.len(), expected.len(), "{case}");
    for (g, e) in got.iter().zip(expected) {
        assert!(g.near(*e, 1e-3), "{case}: {g:?} is not {e:?}");
    }
}

fn define(s: &mut Session, name: &str, handles: &[Value]) {
    s.execute("block", &json!({"name": name, "base": [1, 2], "handles": handles, "keep": "delete"})).unwrap();
}

/// Block Door: a line, and Leaf (a lopsided outline) inserted at each of `angles`, two columns wide.
fn doors(angles: &[f64]) -> Session {
    let mut s = Session::new();
    let r = s.execute("pline", &json!({"vertices": [[0, 0], [4, 0], [3, 2], [0, 1]], "closed": true})).unwrap();
    define(&mut s, "Leaf", &[r["handle"].clone()]);
    s.execute("line", &json!({"points": [[0, 0], [10, 5]]})).unwrap();
    let mut held = vec![json!(s.doc().unwrap().model.iter().last().unwrap().handle.hex())];
    for angle in angles {
        let at = json!({"name": "Leaf", "at": [5, 5], "scale": [1, 1.5], "rotation": angle, "cols": 2, "colSpacing": 7});
        held.push(s.execute("insert", &at).unwrap()["handle"].clone());
    }
    define(&mut s, "Door", &held);
    s
}

fn place(s: &mut Session, scale: [f64; 2], explode: bool) -> Value {
    let at = json!({"name": "Door", "at": [100, 50], "scale": scale, "rotation": 20, "explode": explode});
    s.execute("insert", &at).unwrap()["handle"].clone()
}

fn model_blocks(s: &Session) -> Vec<String> {
    let of = |k: &EntityKind| if let EntityKind::Insert(i) = k { Some(i.block.clone()) } else { None };
    s.doc().unwrap().model.iter().filter_map(|e| of(&e.kind)).collect()
}

#[test]
fn exploding_a_stretched_reference_keeps_nested_references_as_drawn() {
    for scale in [[2.0, 1.0], [1.0, 3.0], [-2.0, 1.0], [2.0, -1.0]] {
        for angles in [&[0.0, 90.0, 180.0][..], &[35.0], &[0.0, 35.0, 60.0]] {
            for command in ["explode", "burst", "insert"] {
                let case = format!("{command}, scale {scale:?}, nested at {angles:?}");
                let mut s = doors(angles);
                let h = place(&mut s, scale, false);
                let expected = strokes(s.doc().unwrap());
                if command == "insert" {
                    s.execute("erase", &json!({"handles": [h]})).unwrap();
                    place(&mut s, scale, true);
                } else {
                    s.execute(command, &json!({"handles": [h]})).unwrap();
                }
                assert!(!model_blocks(&s).contains(&"Door".to_string()), "{case}");
                assert_drawn_alike(s.doc().unwrap(), &expected, &case);
            }
        }
    }
}

/// References to one block share the block of what they skew, which is saved with the drawing.
#[test]
fn skewed_nested_references_are_shared_and_saved() {
    let mut s = doors(&[35.0]);
    let hs = [place(&mut s, [2.0, 1.0], false), place(&mut s, [1.0, 3.0], false)];
    let expected = strokes(s.doc().unwrap());
    s.execute("explode", &json!({"handles": hs})).unwrap();
    let blocks = model_blocks(&s);
    assert!(blocks.len() == 2 && blocks[0] == blocks[1], "{blocks:?}");
    s.execute("purge", &json!({})).unwrap();
    let d = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    assert_drawn_alike(&d, &expected, "saved");
}

/// With nothing else in the block there is nothing to take apart: the reference stays.
#[test]
fn a_reference_with_only_skewed_references_is_left_whole() {
    let mut s = doors(&[35.0]);
    let inner = s.doc().unwrap().block("Door").unwrap().entities.iter().last().unwrap().clone();
    let h = s.add_entity(inner.kind.clone()).unwrap();
    define(&mut s, "Only", &[json!(h.hex())]);
    let at = json!({"name": "Only", "at": [0, 0], "scale": [2, 1]});
    let h = s.execute("insert", &at).unwrap()["handle"].clone();
    let expected = strokes(s.doc().unwrap());
    s.execute("explode", &json!({"handles": [h]})).unwrap();
    assert!(s.doc().unwrap().entity(Handle::parse_hex(h.as_str().unwrap()).unwrap()).is_some());
    s.execute("erase", &json!({"handles": [h]})).unwrap();
    s.execute("insert", &json!({"name": "Only", "at": [0, 0], "scale": [2, 1], "explode": true})).unwrap();
    assert_drawn_alike(s.doc().unwrap(), &expected, "INSERT, exploded");
}

/// An associative array under an uneven scale: its items turn against the scale, and so do
/// references among its source objects.
#[test]
fn exploding_a_stretched_array_keeps_its_items_as_drawn() {
    for (command, params) in [
        ("arraypolar", json!({"center": [0, 0], "count": 8, "rotate": true, "associative": true})),
        ("arrayrect", json!({"rows": 1, "cols": 2, "colSpacing": 20, "rowSpacing": 20, "base": [0, 0], "associative": true})),
    ] {
        let mut s = doors(&[45.0]);
        let mut held = vec![s.execute("insert", &json!({"name": "Leaf", "at": [3, 0], "rotation": 45})).unwrap()["handle"].clone()];
        s.execute("line", &json!({"points": [[1, 0], [4, 2]]})).unwrap();
        held.push(json!(s.doc().unwrap().model.iter().last().unwrap().handle.hex()));
        let mut p = params.clone();
        p["handles"] = json!(held);
        s.execute(command, &p).unwrap();
        let h = json!(s.doc().unwrap().model.iter().last().unwrap().handle.hex());
        s.execute("scale", &json!({"handles": [h], "x": 2, "y": 1, "base": [0, 0]})).unwrap();
        let expected = strokes(s.doc().unwrap());
        s.execute("explode", &json!({"handles": [h]})).unwrap();
        assert!(s.doc().unwrap().model.len() > 1, "{command}: exploded");
        assert_drawn_alike(s.doc().unwrap(), &expected, command);
    }
}

#[test]
fn circles_of_a_stretched_array_become_ellipses() {
    let mut s = Session::new();
    s.execute("circle", &json!({"center": [5, 0], "radius": 1})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
    s.execute("arraypolar", &json!({"handles": [h], "center": [0, 0], "count": 4, "associative": true})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
    s.execute("scale", &json!({"handles": [h], "x": 2, "y": 1, "base": [0, 0]})).unwrap();
    s.execute("explode", &json!({"handles": [h]})).unwrap();
    let kinds: Vec<_> = s.doc().unwrap().model.iter().map(|e| matches!(e.kind, EntityKind::Ellipse(_))).collect();
    assert_eq!(kinds, [true; 4]);
}

/// The limit on what one array explodes into counts the pieces its arcs break into: past it, the
/// items stay block references.
#[test]
fn a_stretched_array_with_too_many_pieces_explodes_into_its_items() {
    let mut s = Session::new();
    let points: Vec<Value> = (0..4000).map(|i| json!({"p": [i, 0], "bulge": 1})).collect();
    s.execute("pline", &json!({"points": points})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
    let array = json!({"handles": [h], "rows": 300, "cols": 1, "colSpacing": 20, "rowSpacing": 20, "base": [0, 0], "associative": true});
    s.execute("arrayrect", &array).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
    s.execute("scale", &json!({"handles": [h], "x": 2, "y": 1, "base": [0, 0]})).unwrap();
    s.execute("explode", &json!({"handles": [h]})).unwrap();
    assert_eq!(s.doc().unwrap().model.len(), 300);
}

/// Skewed references on both sides of a wipeout stay behind and in front of it.
#[test]
fn skewed_references_keep_their_draw_order() {
    let mut s = doors(&[35.0]);
    let leaf = json!({"name": "Leaf", "at": [5, 5], "rotation": 35});
    let mut held = vec![s.execute("insert", &leaf).unwrap()["handle"].clone()];
    s.execute("wipeout", &json!({"points": [[-20, -20], [20, -20], [20, 20], [-20, 20]]})).unwrap();
    held.push(json!(s.doc().unwrap().model.iter().last().unwrap().handle.hex()));
    held.push(s.execute("insert", &leaf).unwrap()["handle"].clone());
    define(&mut s, "Covered", &held);
    let h = s.execute("insert", &json!({"name": "Covered", "at": [0, 0], "scale": [2, 1]})).unwrap()["handle"].clone();
    s.execute("explode", &json!({"handles": [h]})).unwrap();
    let kinds: Vec<bool> = s.doc().unwrap().model.iter().map(|e| matches!(e.kind, EntityKind::Insert(_))).collect();
    assert_eq!(kinds, [true, false, true]);
}

/// Two references to one array, the first out of plan: only the second has its rows' heights, so
/// they can't share what they keep.
#[test]
fn arrays_in_and_out_of_plan_keep_their_own_heights() {
    let heights = |both: bool| {
        let mut s = doors(&[45.0]);
        let mut held = vec![s.execute("insert", &json!({"name": "Leaf", "at": [3, 0], "rotation": 45})).unwrap()["handle"].clone()];
        s.execute("line", &json!({"points": [[1, 0], [4, 2]]})).unwrap();
        held.push(json!(s.doc().unwrap().model.iter().last().unwrap().handle.hex()));
        let array = json!({"handles": held, "rows": 2, "cols": 1, "rowSpacing": 20, "colSpacing": 20, "rowElevation": 10, "base": [0, 0], "associative": true});
        s.execute("arrayrect", &array).unwrap();
        let h = s.doc().unwrap().model.iter().last().unwrap().handle;
        s.execute("scale", &json!({"handles": [h.hex()], "x": 2, "y": 1, "base": [0, 0]})).unwrap();
        let mut hs = vec![json!(h.hex())];
        if both {
            let kind = s.doc().unwrap().entity(h).unwrap().kind.clone();
            let down = s.add_entity(kind).unwrap();
            s.doc_mut().unwrap().modify_entity(down, |e| e.common.extrusion.z = -1.0).unwrap();
            hs.insert(0, json!(down.hex()));
        }
        let r = s.execute("explode", &json!({"handles": hs})).unwrap();
        let made = r["handles"].as_array().unwrap();
        let d = s.doc().unwrap();
        let mut z = Vec::new();
        for h in &made[made.len() - 4..] {
            if let EntityKind::Insert(i) = &d.entity(Handle::parse_hex(h.as_str().unwrap()).unwrap()).unwrap().kind {
                z.extend(
                    d.block(&i.block)
                        .unwrap()
                        .entities
                        .iter()
                        .filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i.insert.z) } else { None }),
                );
            }
        }
        z
    };
    let alone = heights(false);
    assert!(alone.len() == 2 && alone[0] != alone[1], "{alone:?}");
    assert_eq!(heights(true), alone);
}

/// Blocks BOX and box, which differ only by case, hold a turned Leaf and a turned Disc. A reference to
/// each, stretched: exploded together or one by one, each keeps its own drawing, and a reference to
/// a block the drawing does not have, by a name EXPLODE could give, stays without one. So does a dimension kept as read.
#[test]
fn skewed_references_of_two_blocks_are_not_mixed_up() {
    for order in [[0, 1], [1, 0]] {
        for together in [true, false] {
            let mut s = doors(&[]);
            s.execute("circle", &json!({"center": [0, 0], "radius": 3})).unwrap();
            let h = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
            define(&mut s, "Disc", &[json!(h)]);
            let mut hs = Vec::new();
            for (name, held, x) in [("BOX", "Leaf", 0.0), ("box", "Disc", 40.0)] {
                s.execute("line", &json!({"points": [[0, 0], [0, -3]]})).unwrap();
                let line = s.doc().unwrap().model.iter().last().unwrap().handle.hex();
                let nested = s.execute("insert", &json!({"name": held, "at": [0, 0], "rotation": 45})).unwrap()["handle"].clone();
                define(&mut s, "Made", &[json!(line), nested]);
                let d = s.doc_mut().unwrap();
                let mut blk = (*d.blocks.remove("Made").unwrap()).clone();
                blk.name = name.into();
                d.blocks.insert(name.into(), blk.into());
                hs.push(s.execute("insert", &json!({"name": name, "at": [x, 0], "scale": [2, 1]})).unwrap()["handle"].clone());
            }
            let missing = s.execute("insert", &json!({"name": "Disc", "at": [80, 0]})).unwrap()["handle"].clone();
            let missing = Handle::parse_hex(missing.as_str().unwrap()).unwrap();
            let named = |e: &mut cadcraft_engine::doc::Entity| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    i.block = "*e1".into();
                }
            };
            let d = s.doc_mut().unwrap();
            d.modify_entity(missing, named).unwrap();
            let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
            let kept = Unknown { dxf_type: "ARC_DIMENSION".into(), tags: vec![tag(100, "AcDbDimension"), tag(2, "*E2")], graphics: Vec::new() };
            d.add(&Space::Model, Common::default(), EntityKind::Unknown(kept)).unwrap();
            let expected = strokes(s.doc().unwrap());
            let hs = order.map(|i| hs[i].clone());
            if together {
                s.execute("explode", &json!({"handles": hs})).unwrap();
            } else {
                hs.iter().for_each(|h| drop(s.execute("explode", &json!({"handles": [h]})).unwrap()));
            }
            let case = format!("order {order:?}, together: {together}");
            assert!(!model_blocks(&s).iter().any(|b| b.eq_ignore_ascii_case("box")), "{case}");
            for name in ["*E1", "*E2"] {
                assert!(s.doc().unwrap().block(name).is_none(), "{case}: {name} is still missing");
            }
            assert_drawn_alike(s.doc().unwrap(), &expected, &case);
        }
    }
}

/// A name that only a dimension style gives an arrowhead is not given to a block of EXPLODE either,
/// in any of the style's four arrowhead fields.
#[test]
fn a_name_of_a_dimension_style_arrowhead_is_not_given_to_a_new_block() {
    for field in 0..4 {
        let mut s = doors(&[35.0]);
        let mut style = cadcraft_engine::doc::DimStyle { name: "Arrows".into(), ..Default::default() };
        let arrow = match field {
            0 => &mut style.arrow_block,
            1 => &mut style.arrow_block1,
            2 => &mut style.arrow_block2,
            _ => &mut style.leader_arrow_block,
        };
        *arrow = " *e1 ".into();
        s.doc_mut().unwrap().dim_styles.push(style);
        let h = place(&mut s, [2.0, 1.0], false);
        s.execute("explode", &json!({"handles": [h]})).unwrap();
        let blocks = model_blocks(&s);
        assert!(blocks.len() == 1 && blocks[0] == "*E2", "field {field}: {blocks:?}");
        assert!(s.doc().unwrap().block("*E1").is_none(), "field {field}");
    }
}

/// A name that only an associative array keeps, as its source or as a replacement outside its item
/// grid (which comes back when the array grows), is not given to a new block either.
#[test]
fn a_name_kept_by_an_array_is_not_given_to_a_new_block() {
    use cadcraft_engine::doc::{ArrayKind, ArrayParams, Block, RectArray, ReplacedItem};
    for (source, outside) in [("*e1", "Leaf"), ("Leaf", "*e1")] {
        let mut s = doors(&[35.0]);
        let kind = ArrayKind::Rect(RectArray { cols: 1, rows: 1, col_spacing: 1.0, row_spacing: 1.0, axis_angle: 0.0, row_elevation: 0.0 });
        let replaced = vec![ReplacedItem { i: 1, j: 0, level: 0, block: outside.into() }];
        let array = ArrayParams { source: source.into(), kind, levels: 1, level_spacing: 0.0, replaced, editing: None };
        let holder = Block { array: Some(array), ..Block::new("Holder") };
        s.doc_mut().unwrap().blocks.insert("Holder".into(), holder.into());
        let h = place(&mut s, [2.0, 1.0], false);
        s.execute("explode", &json!({"handles": [h]})).unwrap();
        let blocks = model_blocks(&s);
        assert!(blocks.len() == 1 && blocks[0] == "*E2", "{source}, {outside}: {blocks:?}");
        assert!(s.doc().unwrap().block("*E1").is_none(), "{source}, {outside}");
    }
}
