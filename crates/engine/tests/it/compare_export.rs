//! COMPAREEXPORT: the comparison as a new drawing, with this drawing's objects in one group and
//! the other drawing's differing objects in another, in the comparison colors. A compared file's
//! relative xref paths, which need the file-reading hook, are tested in `tests/compare.rs`.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::color::{Color, Rgb};
use cadcraft_engine::doc::geom::Vec3;
use cadcraft_engine::doc::{Block, CellStyle, Circle, Common, Drawing, Entity, EntityKind, Handle, Insert, Layer, MLeader, RawTag, Space, xdata_of};
use serde_json::json;

fn insert(block: &str) -> Insert {
    Insert {
        block: block.into(),
        insert: Vec3::ZERO,
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    }
}

fn line(x: f64) -> EntityKind {
    EntityKind::Line(cadcraft_engine::doc::Line { a: Vec3::ZERO, b: Vec3::new(x, 0.0, 0.0) })
}

/// A dimension drawn by `block`.
fn dim(block: &str) -> EntityKind {
    use cadcraft_engine::doc::{DimKind, Dimension};
    EntityKind::Dimension(Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(15.0, 5.0, 0.0),
        text_mid: Vec3::new(7.0, 5.0, 0.0),
        p13: Vec3::ZERO,
        p14: Vec3::new(30.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 30.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some(block.into()),
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    })
}

fn handle_of(s: &Session, ty: &str) -> String {
    s.doc().unwrap().model.iter().find(|e| e.kind.type_name() == ty).unwrap().handle.hex()
}

/// "Drawing1" holds a line, a circle and a text; "B" is a copy where the circle moved, the text
/// is gone and an arc was added. The comparison runs in "B" against "Drawing1".
fn compared() -> Session {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    s.execute("circle", &json!({"center": [5, 5], "radius": 2})).unwrap();
    s.execute("text", &json!({"at": [0, 10], "height": 1, "text": "Note"})).unwrap();
    let d: Drawing = s.doc().unwrap().clone();
    s.open_drawing(d, "B.dxf", None);
    let circle = handle_of(&s, "Circle");
    let text = handle_of(&s, "Text");
    s.execute("move", &json!({"handles": [circle], "from": [0, 0], "to": [3, 0]})).unwrap();
    s.execute("erase", &json!({"handles": [text]})).unwrap();
    s.execute("arc", &json!({"center": [20, 0], "radius": 1, "start": 0, "end": 90})).unwrap();
    s.execute("compare", &json!({"document": "Drawing1"})).unwrap();
    s
}

/// The objects of a group of the active drawing, in group order.
fn members(s: &Session, group: &str) -> Vec<Arc<Entity>> {
    let d = s.doc().unwrap();
    let g = d.groups.iter().find(|g| g.name == group).unwrap_or_else(|| panic!("no group {group}"));
    g.members.iter().map(|h| d.entity(*h).unwrap().clone()).collect()
}

/// The (type, color) of each object in a group of the active drawing, sorted.
fn contents(s: &Session, group: &str) -> Vec<(String, Color)> {
    let mut v: Vec<(String, Color)> = members(s, group).iter().map(|e| (e.kind.type_name().to_string(), e.common.color)).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// The x of each line's end in a block of the active drawing.
fn ends(s: &Session, block: &str) -> Vec<f64> {
    let d = s.doc().unwrap();
    d.block(block)
        .unwrap()
        .entities
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some(l.b.x),
            _ => None,
        })
        .collect()
}

const GREEN: Color = Color::True(Rgb(0x4c, 0xd9, 0x7b));
const RED: Color = Color::True(Rgb(0xff, 0x5c, 0x5c));
const GRAY: Color = Color::Index(8);

/// XDATA group 1003 names a layer. A damaged drawing can name one it lacks: the export makes that
/// layer, unless no layer can have the name.
#[test]
fn a_layer_is_made_for_an_xdata_reference_only_when_a_layer_can_have_the_name() {
    let mut s = compared();
    let line = s.doc().unwrap().model.iter().find(|e| e.kind.type_name() == "Line").unwrap().handle;
    s.doc_mut().unwrap().ensure_layer("Étage");
    let xdata = [(1001, "DEMOAPP"), (1003, "a/b"), (1003, "Edge "), (1003, "Missing"), (1003, "étage")];
    let xdata: Vec<RawTag> = xdata.iter().map(|(code, value)| RawTag { code: *code, value: (*value).into() }).collect();
    s.doc_mut().unwrap().modify_entity(line, |e| e.common.xdata = xdata).unwrap();
    s.execute("compareexport", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert!(d.layer("Missing").is_some());
    assert!(d.layer("a/b").is_none() && d.layer("Edge ").is_none(), "{:?}", d.layers.iter().map(|l| &l.name).collect::<Vec<_>>());
    assert!(d.layer("Étage").is_some() && d.layer("étage").is_none(), "no second spelling of one name");
    let named = |value: &str| d.model.iter().flat_map(|e| &e.common.xdata).filter(|t| t.code == 1003 && t.value == value).count();
    assert!(named("Étage") > 0 && named("étage") == 0, "the copies name the layer as it is spelled");
}

#[test]
fn exports_both_drawings_as_colored_groups_in_a_new_drawing() {
    let mut s = compared();
    let before = s.docs.len();
    let before_epoch = s.doc_epoch;
    let source = s.doc().unwrap().clone();
    let r = s.execute("compareexport", &json!({})).unwrap();
    assert!(s.doc_epoch > before_epoch, "opening the exported drawing invalidates queued captures");
    assert_eq!(s.docs.len(), before + 1, "{r}");
    assert_eq!(r["title"], "compare_B vs Drawing1.dwg", "{r}");
    assert_eq!(s.state().unwrap().title, "compare_B vs Drawing1.dwg");
    assert_eq!(s.state().unwrap().path, None, "the snapshot is untitled");
    assert!(s.state().unwrap().is_dirty(), "closing the snapshot asks to save it");
    assert_eq!((r["counts"]["current"].as_u64(), r["counts"]["compared"].as_u64()), (Some(3), Some(2)), "{r}");
    assert_eq!(r["truncated"], false);
    let (cur, other) = (r["current"].as_str().unwrap(), r["compared"].as_str().unwrap());
    assert_eq!((cur, other), ("COMPARE_CURRENT", "COMPARE_COMPARED"));
    // This drawing: the moved circle and the new arc in green, the unchanged line in gray.
    assert_eq!(contents(&s, cur), vec![("Arc".into(), GREEN), ("Circle".into(), GREEN), ("Line".into(), GRAY)]);
    // The other drawing: the circle where it was and the erased text, in red, in its draw order.
    assert_eq!(contents(&s, other), vec![("Circle".into(), RED), ("Text".into(), RED)]);
    let order: Vec<&str> = members(&s, other).iter().map(|e| e.kind.type_name()).collect();
    assert_eq!(order, ["Circle", "Text"]);
    let circle_there = members(&s, other).iter().find_map(|e| match &e.kind {
        EntityKind::Circle(c) => Some(c.center),
        _ => None,
    });
    assert_eq!(circle_there.map(|c| (c.x, c.y)), Some((5.0, 5.0)));
    // Model space holds the other drawing's objects first, then this drawing's.
    let d = s.doc().unwrap();
    let order: Vec<Handle> = d.model.iter().map(|e| e.handle).collect();
    let groups: Vec<Handle> = members(&s, other).iter().chain(members(&s, cur).iter()).map(|e| e.handle).collect();
    assert_eq!(order, groups);
    // Every handle is new and unique.
    let mut seen = std::collections::HashSet::new();
    for e in d.model.iter().chain(d.blocks.values().flat_map(|b| b.entities.iter())) {
        assert!(seen.insert(e.handle), "handle {} repeats", e.handle.hex());
    }
    // The drawing COMPARE ran in is unchanged, and the comparison stays on it.
    let back = s.docs.iter().position(|d| d.title == "B.dxf").unwrap();
    assert!(*s.docs[back].doc == source);
    assert!(s.compare.is_some());
}

#[test]
fn takes_the_other_drawings_layers_and_blocks_it_needs() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    // The other drawing holds a reference to a block this one lacks, on a layer this one lacks.
    let mut other = s.doc().unwrap().clone();
    other.handseed = 0x9000;
    let mut part = Block::new("PART");
    part.entities.push(Entity::new(Handle(0x8000), EntityKind::Insert(insert("BOLT"))));
    let mut bolt = Block::new("BOLT");
    bolt.entities.push(Entity::new(Handle(0x8001), line(1.0)));
    other.blocks.insert("PART".into(), Arc::new(part));
    other.blocks.insert("BOLT".into(), Arc::new(bolt));
    other.layers.push(Layer::new("Parts"));
    other.add(&Space::Model, Common { layer: "Parts".into(), ..Common::default() }, EntityKind::Insert(insert("PART"))).unwrap();
    // A group of this drawing's name does not carry over, so the snapshot takes the first name.
    s.execute("group", &json!({"name": "COMPARE_CURRENT", "handles": [handle_of(&s, "Line")]})).unwrap();
    s.open_drawing(other, "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    assert_eq!(r["current"], "COMPARE_CURRENT", "{r}");
    let d = s.doc().unwrap();
    assert_eq!(d.groups.len(), 2);
    assert!(d.layer("Parts").is_some());
    assert!(d.block("PART").is_some() && d.block("BOLT").is_some(), "nested blocks are copied");
    assert_eq!(ends(&s, "COMPARE_COMPARED_BOLT"), vec![1.0], "and shown through red copies");
    assert!(d.blocks.values().flat_map(|b| b.entities.iter()).all(|e| e.handle.0 < 0x8000 || e.handle.0 >= 0x9000));
    let refs: Vec<String> = members(&s, "COMPARE_COMPARED")
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(format!("{} on {}", i.block, e.common.layer)),
            _ => None,
        })
        .collect();
    assert_eq!(refs, vec!["COMPARE_COMPARED_PART on Parts".to_string()]);
}

#[test]
fn anonymous_blocks_of_the_other_drawing_keep_their_own_definition() {
    let mut s = Session::new();
    let mut mine = Block::new("*U1");
    mine.entities.push(Entity::new(Handle(0x700), line(1.0)));
    s.doc_mut().unwrap().blocks.insert("*U1".into(), Arc::new(mine));
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Insert(insert("*U1"))).unwrap();
    // The other drawing uses the same anonymous name for other geometry.
    let mut other = Drawing::new_imperial();
    other.handseed = 0x9000;
    let mut theirs = Block::new("*U1");
    theirs.entities.push(Entity::new(Handle(0x8000), line(5.0)));
    other.blocks.insert("*U1".into(), Arc::new(theirs));
    other.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { insert: Vec3::new(9.0, 9.0, 0.0), ..insert("*U1") })).unwrap();
    s.open_drawing(other, "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    assert_eq!(ends(&s, "*U1"), vec![1.0], "this drawing's definition is kept");
    let referenced: Vec<String> = members(&s, r["compared"].as_str().unwrap())
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i.block.clone()),
            _ => None,
        })
        .collect();
    // The other drawing's `*U1` is copied as `*U2`, and the reference shows it through a red copy.
    assert_eq!(ends(&s, "*U2"), vec![5.0]);
    assert_eq!(referenced, vec!["COMPARE_COMPARED_U2".to_string()], "{r}");
    assert_eq!(ends(&s, "COMPARE_COMPARED_U2"), vec![5.0]);
    assert_eq!(ends(&s, "COMPARE_CURRENT_U1"), vec![1.0]);
}

#[test]
fn a_named_block_defined_differently_in_the_other_drawing_shows_the_other_definition() {
    // PART holds a line, a reference to SUB, which holds a line of length 2, and a multileader
    // whose content is SYMBOL, which holds one line.
    let blocks = |part_end: f64, part_base: f64, sub_base: f64, symbol_end: f64, first: u64| {
        let mut part = Block::new("PART");
        part.base = Vec3::new(part_base, 0.0, 0.0);
        part.entities.push(Entity::new(Handle(first), line(part_end)));
        part.entities.push(Entity::new(Handle(first + 1), EntityKind::Insert(insert("SUB"))));
        let leader = MLeader {
            leaders: Vec::new(),
            landing: Vec3::ZERO,
            dogleg: 0.0,
            text: None,
            style: "Standard".into(),
            arrow_size: 1.0,
            spline: false,
            block: Some(insert("SYMBOL")),
            underline: None,
        };
        part.entities.push(Entity::new(Handle(first + 2), EntityKind::MLeader(leader)));
        let mut sub = Block::new("SUB");
        sub.base = Vec3::new(sub_base, 0.0, 0.0);
        sub.entities.push(Entity::new(Handle(first + 3), line(2.0)));
        let mut symbol = Block::new("SYMBOL");
        symbol.entities.push(Entity::new(Handle(first + 4), line(symbol_end)));
        [part, sub, symbol]
    };
    let run = |theirs_end: f64, theirs_base: f64, theirs_sub_base: f64, theirs_symbol_end: f64| {
        let mut s = Session::new();
        for b in blocks(1.0, 0.0, 0.0, 3.0, 0x700) {
            s.doc_mut().unwrap().blocks.insert(b.name.clone(), Arc::new(b));
        }
        s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Insert(insert("PART"))).unwrap();
        let mut other = Drawing::new_imperial();
        other.handseed = 0x9000;
        for b in blocks(theirs_end, theirs_base, theirs_sub_base, theirs_symbol_end, 0x8000) {
            other.blocks.insert(b.name.clone(), Arc::new(b));
        }
        // A second reference, so the other drawing has one that differs even when PART does not.
        other.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { insert: Vec3::new(9.0, 9.0, 0.0), ..insert("PART") })).unwrap();
        s.open_drawing(other, "Other", None);
        s.execute("document.switch", &json!({"index": 0})).unwrap();
        s.execute("compare", &json!({"document": "Other"})).unwrap();
        let r = s.execute("compareexport", &json!({})).unwrap();
        let referenced: Vec<String> = members(&s, r["compared"].as_str().unwrap())
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Insert(i) => Some(i.block.clone()),
                _ => None,
            })
            .collect();
        (s, referenced)
    };
    // The other drawing's PART draws a longer line: it is copied as PART_2 and shown in red.
    let (s, referenced) = run(5.0, 0.0, 0.0, 3.0);
    assert_eq!(ends(&s, "PART"), vec![1.0], "this drawing's definition is kept");
    assert_eq!(ends(&s, "PART_2"), vec![5.0]);
    assert_eq!(referenced, vec!["COMPARE_COMPARED_PART_2".to_string()]);
    assert_eq!(ends(&s, "COMPARE_COMPARED_PART_2"), vec![5.0]);
    let d = s.doc().unwrap();
    assert!(d.block("SUB_2").is_none() && d.block("SYMBOL_2").is_none(), "SUB and SYMBOL are the same in both drawings");
    // The blocks a copy of PART refers to.
    let refers = |s: &Session| -> Vec<String> {
        s.doc()
            .unwrap()
            .block("PART_2")
            .unwrap()
            .entities
            .iter()
            .flat_map(|e| match &e.kind {
                EntityKind::Insert(i) => vec![i.block.clone()],
                EntityKind::MLeader(m) => m.block.iter().map(|b| b.block.clone()).collect(),
                _ => Vec::new(),
            })
            .collect()
    };
    // Another base point on PART, another base point on the SUB inside it, or another SYMBOL
    // in its multileader: PART is copied too, with the blocks that differ.
    let (s, referenced) = run(1.0, 3.0, 0.0, 3.0);
    assert_eq!(s.doc().unwrap().block("PART_2").map(|b| b.base.x), Some(3.0));
    assert_eq!(referenced, vec!["COMPARE_COMPARED_PART_2".to_string()]);
    assert_eq!(refers(&s), ["SUB", "SYMBOL"]);
    let (s, _) = run(1.0, 0.0, 4.0, 3.0);
    assert_eq!(s.doc().unwrap().block("SUB_2").map(|b| b.base.x), Some(4.0));
    assert_eq!(refers(&s), ["SUB_2", "SYMBOL"]);
    let (s, _) = run(1.0, 0.0, 0.0, 6.0);
    assert_eq!(ends(&s, "SYMBOL_2"), vec![6.0]);
    assert_eq!(refers(&s), ["SUB", "SYMBOL_2"]);
    // The same definitions in both drawings: the red reference uses this drawing's PART.
    let (s, referenced) = run(1.0, 0.0, 0.0, 3.0);
    assert!(s.doc().unwrap().block("PART_2").is_none());
    assert_eq!(referenced, vec!["COMPARE_COMPARED_PART".to_string()]);
    assert_eq!(ends(&s, "COMPARE_COMPARED_PART"), vec![1.0]);
}

#[test]
fn a_named_block_whose_dimension_draws_another_block_shows_the_other_definition() {
    use cadcraft_engine::doc::{DimKind, Dimension};
    // PART holds a dimension with the same parameters in both drawings; the block it draws, `*D1`,
    // holds a line of another length in the other drawing.
    let dim = Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(15.0, 5.0, 0.0),
        text_mid: Vec3::new(7.0, 5.0, 0.0),
        p13: Vec3::ZERO,
        p14: Vec3::new(30.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 30.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("*D1".into()),
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    };
    let blocks = |dim_end: f64, first: u64| {
        let mut part = Block::new("PART");
        part.entities.push(Entity::new(Handle(first), EntityKind::Dimension(dim.clone())));
        let mut drawn = Block::new("*D1");
        drawn.entities.push(Entity::new(Handle(first + 1), line(dim_end)));
        [part, drawn]
    };
    let mut s = Session::new();
    for b in blocks(1.0, 0x700) {
        s.doc_mut().unwrap().blocks.insert(b.name.clone(), Arc::new(b));
    }
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Insert(insert("PART"))).unwrap();
    let mut other = Drawing::new_imperial();
    other.handseed = 0x9000;
    for b in blocks(5.0, 0x8000) {
        other.blocks.insert(b.name.clone(), Arc::new(b));
    }
    other.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { insert: Vec3::new(9.0, 9.0, 0.0), ..insert("PART") })).unwrap();
    s.open_drawing(other, "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    s.execute("compareexport", &json!({})).unwrap();
    assert_eq!(ends(&s, "*D1"), vec![1.0], "this drawing's dimension block is kept");
    let d = s.doc().unwrap();
    let drawn: Vec<Option<String>> = d
        .block("PART_2")
        .map(|b| {
            b.entities
                .iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::Dimension(dm) => Some(dm.block.clone()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(drawn, [Some("*D2".to_string())], "the other drawing's PART is copied with its dimension block");
    assert_eq!(ends(&s, "*D2"), vec![5.0]);
    // The colored copies of PART refer to colored copies of the dimension block, which are
    // anonymous `*D` blocks of their own, not the originals.
    let d = s.doc().unwrap();
    let copies: Vec<String> = d
        .blocks
        .values()
        .filter(|b| b.name.starts_with("COMPARE_"))
        .flat_map(|b| {
            b.entities
                .iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::Dimension(dm) => Some(dm.block.clone().unwrap_or_default()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(!copies.is_empty(), "PART has colored copies");
    for n in &copies {
        assert!(n.starts_with("*D") && !["*D1", "*D2"].contains(&n.as_str()), "{n} in {copies:?}");
        assert!(d.block(n).is_some_and(|b| b.anonymous), "{n} is an anonymous block");
    }
}

#[test]
fn a_named_block_whose_dimension_block_has_another_generated_name_keeps_this_drawings_definition() {
    // PART holds the same dimension in both drawings; the block it draws holds the same line but
    // is named `*D1` here and `*D3` in the other drawing.
    let blocks = |drawn_name: &str, first: u64| {
        let mut part = Block::new("PART");
        part.entities.push(Entity::new(Handle(first), dim(drawn_name)));
        let mut drawn = Block::new(drawn_name);
        drawn.entities.push(Entity::new(Handle(first + 1), line(1.0)));
        [part, drawn]
    };
    let mut s = Session::new();
    for b in blocks("*D1", 0x700) {
        s.doc_mut().unwrap().blocks.insert(b.name.clone(), Arc::new(b));
    }
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Insert(insert("PART"))).unwrap();
    let mut other = Drawing::new_imperial();
    other.handseed = 0x9000;
    for b in blocks("*D3", 0x8000) {
        other.blocks.insert(b.name.clone(), Arc::new(b));
    }
    other.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { insert: Vec3::new(9.0, 9.0, 0.0), ..insert("PART") })).unwrap();
    s.open_drawing(other, "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    s.execute("compareexport", &json!({})).unwrap();
    assert!(s.doc().unwrap().block("PART_2").is_none(), "PART draws the same thing in both drawings");
}

#[test]
fn a_named_block_whose_line_is_hidden_or_thicker_in_the_other_drawing_shows_the_other_definition() {
    let run = |theirs: Common| {
        let part = |common: Common, first: u64| {
            let mut part = Block::new("PART");
            let mut e = Entity::new(Handle(first), line(1.0));
            e.common = common;
            part.entities.push(e);
            part
        };
        let mut s = Session::new();
        s.doc_mut().unwrap().blocks.insert("PART".into(), Arc::new(part(Common::default(), 0x700)));
        s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Insert(insert("PART"))).unwrap();
        let mut other = Drawing::new_imperial();
        other.handseed = 0x9000;
        other.blocks.insert("PART".into(), Arc::new(part(theirs, 0x8000)));
        other.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { insert: Vec3::new(9.0, 9.0, 0.0), ..insert("PART") })).unwrap();
        s.open_drawing(other, "Other", None);
        s.execute("document.switch", &json!({"index": 0})).unwrap();
        s.execute("compare", &json!({"document": "Other"})).unwrap();
        s.execute("compareexport", &json!({})).unwrap();
        s.doc().unwrap().block("PART_2").is_some()
    };
    assert!(run(Common { visible: false, ..Common::default() }), "a hidden line");
    assert!(run(Common { thickness: 2.0, ..Common::default() }), "a line with thickness");
    assert!(!run(Common::default()), "the same line");
}

#[test]
fn a_named_block_with_the_same_relative_image_path_from_another_folder_shows_the_other_definition() {
    // PART holds an image at `a.png` in both drawings; this drawing is unsaved, the other one is
    // a file in another folder, so its `a.png` is another file.
    let part = |first: u64| {
        let at = serde_json::to_value(Vec3::ZERO).unwrap();
        let image = serde_json::from_value(json!({"insert": at, "u": at, "v": at, "size": [1.0, 1.0], "path": "a.png"})).unwrap();
        let mut part = Block::new("PART");
        part.entities.push(Entity::new(Handle(first), EntityKind::Image(image)));
        part
    };
    let dir = std::env::temp_dir().join("compareexport-image-folder");
    let mut s = Session::new();
    s.doc_mut().unwrap().blocks.insert("PART".into(), Arc::new(part(0x700)));
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Insert(insert("PART"))).unwrap();
    let mut other = Drawing::new_imperial();
    other.handseed = 0x9000;
    other.blocks.insert("PART".into(), Arc::new(part(0x8000)));
    other.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { insert: Vec3::new(9.0, 9.0, 0.0), ..insert("PART") })).unwrap();
    s.open_drawing(other, "Other", Some(dir.join("other.dxf").to_string_lossy().to_string()));
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    s.execute("compareexport", &json!({})).unwrap();
    let d = s.doc().unwrap();
    let paths: Vec<String> = d
        .block("PART_2")
        .map(|b| {
            b.entities
                .iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::Image(i) => Some(i.path.clone()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(paths.len(), 1, "the other drawing's PART is copied");
    assert_eq!(std::path::Path::new(&paths[0]).parent(), Some(std::path::absolute(&dir).unwrap().as_path()));
}

#[test]
fn a_dimension_block_copy_keeps_its_geometry_when_the_snapshot_is_saved() {
    use cadcraft_engine::doc::{DimKind, Dimension};
    // The dimension's block holds a line its parameters would not draw: a block read from a file.
    let dim = Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(15.0, 5.0, 0.0),
        text_mid: Vec3::new(7.0, 5.0, 0.0),
        p13: Vec3::ZERO,
        p14: Vec3::new(30.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 30.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("*D1".into()),
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    };
    let mut s = Session::new();
    let mut drawn = Block::new("*D1");
    drawn.entities.push(Entity::new(Handle(0x701), line(123.0)));
    s.doc_mut().unwrap().blocks.insert("*D1".into(), Arc::new(drawn));
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Dimension(dim)).unwrap();
    s.open_drawing(Drawing::new_imperial(), "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    s.execute("compareexport", &json!({})).unwrap();
    let read = cadcraft_io::read_dxf(cadcraft_io::write_dxf(s.doc().unwrap()).as_bytes()).unwrap();
    let block = read
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => dm.block.clone(),
            _ => None,
        })
        .unwrap();
    let ends: Vec<f64> = read
        .block(&block)
        .unwrap()
        .entities
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Line(l) => Some(l.b.x),
            _ => None,
        })
        .collect();
    assert_eq!(ends, [123.0], "the saved dimension block is the copy's");
}

#[test]
fn block_contents_take_the_comparison_color() {
    let mut s = Session::new();
    let mut part = Block::new("PART");
    part.entities.push(Entity { handle: Handle(0x700), common: Common { color: Color::Index(1), ..Common::default() }, kind: line(1.0) });
    part.entities.push(Entity::new(Handle(0x701), EntityKind::Insert(insert("PART"))));
    s.doc_mut().unwrap().blocks.insert("PART".into(), Arc::new(part));
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Insert(insert("PART"))).unwrap();
    let mut other = s.doc().unwrap().clone();
    other.model = Default::default();
    s.open_drawing(other, "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let objs = members(&s, r["current"].as_str().unwrap());
    let EntityKind::Insert(i) = &objs[0].kind else { panic!("{r}") };
    assert_eq!(i.block, "COMPARE_CURRENT_PART");
    let d = s.doc().unwrap();
    let copy = d.block("COMPARE_CURRENT_PART").unwrap();
    assert!(copy.entities.iter().all(|e| e.common.color == GREEN), "the line inside is green too");
    // The block that refers to itself refers to its own copy, which ends the copying.
    assert!(copy.entities.iter().any(|e| matches!(&e.kind, EntityKind::Insert(n) if n.block == "COMPARE_CURRENT_PART")));
    // This drawing's definition is left as it was.
    assert_eq!(d.block("PART").unwrap().entities.iter().next().unwrap().common.color, Color::Index(1));
}

#[test]
fn colors_carried_apart_from_the_object_color_are_replaced() {
    let mut s = Session::new();
    s.execute("mtext", &json!({"at": [0, 0], "height": 1, "width": 20, "text": "a{\\C1;red} \\c16711680;b \\\\C"})).unwrap();
    s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [10, 0], "at": [5, 3]})).unwrap();
    s.execute("table", &json!({"at": [0, 20], "rows": 1, "cols": 1, "cells": [["\\C1;x"]]})).unwrap();
    s.execute("tolerance", &json!({"at": [0, 30], "symbol": "flatness", "tol1": "0.1"})).unwrap();
    s.execute("mline", &json!({"points": [[0, 40], [10, 40]]})).unwrap();
    let d = s.doc_mut().unwrap();
    d.dim_styles[0].dim_line_color = Color::Index(1);
    d.dim_styles[0].text_color = Color::Index(5);
    let mut data = d.table_styles[0].cell_style(CellStyle::DATA);
    (data.text_color, data.fill, data.borders.top.color) = (Color::Index(1), Some(Color::Index(2)), Color::Index(3));
    d.table_styles[0].cell_styles.push(data);
    let mline = d.model.iter().find(|e| matches!(e.kind, EntityKind::MLine(_))).unwrap().handle;
    d.modify_entity(mline, |e| {
        if let EntityKind::MLine(m) = &mut e.kind {
            m.def.elements.iter_mut().for_each(|el| el.color = Color::Index(3));
            m.def.fill = Some(Color::Index(4));
        }
    })
    .unwrap();
    let other = Drawing::new_imperial();
    s.open_drawing(other, "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let mut kinds = Vec::new();
    let d = s.doc().unwrap();
    for e in members(&s, r["current"].as_str().unwrap()) {
        match &e.kind {
            EntityKind::MText(t) => assert_eq!(t.contents, "a{red} b \\\\C", "inline colors are taken out"),
            EntityKind::Dimension(dm) => {
                let st = d.dim_style(&dm.style).unwrap().with_overrides(&dm.overrides);
                assert_eq!((st.dim_line_color, st.ext_line_color, st.text_color), (Color::ByBlock, Color::ByBlock, Color::ByBlock));
            }
            EntityKind::Table(t) => {
                assert_eq!(t.style, "COMPARE_CURRENT_Standard");
                assert_eq!(t.cells.iter().flatten().find(|c| !c.text.is_empty()).map(|c| c.text.as_str()), Some("x"));
                let st = d.table_styles.iter().find(|s| s.name == t.style).unwrap();
                let data = st.cell_style(CellStyle::DATA);
                assert_eq!((data.text_color, data.fill, data.borders.top.color), (Color::ByBlock, None, Color::ByBlock));
            }
            EntityKind::Tolerance(t) => {
                assert_eq!(t.style, "COMPARE_CURRENT_Standard");
                let st = d.dim_style(&t.style).unwrap();
                assert_eq!((st.dim_line_color, st.text_color), (Color::ByBlock, Color::ByBlock));
            }
            EntityKind::MLine(m) => {
                assert!(m.def.elements.iter().all(|el| el.color == Color::ByBlock));
                assert_eq!(m.def.fill, None);
            }
            _ => continue,
        }
        kinds.push(e.kind.type_name());
    }
    assert_eq!(kinds.len(), 5, "{kinds:?}");
    // This drawing's styles are left as they were.
    assert_eq!(d.table_styles[0].cell_style(CellStyle::DATA).text_color, Color::Index(1));
    assert_eq!(d.dim_style("Standard").unwrap().dim_line_color, Color::Index(1));
}

#[test]
fn inline_colors_of_multiline_attributes_are_replaced() {
    use cadcraft_engine::doc::Attrib;
    let attrib = |contents: &str| -> Attrib {
        let at = serde_json::to_value(Vec3::ZERO).unwrap();
        serde_json::from_value(json!({
            "tag": "T",
            "text": {"insert": at, "height": 1.0, "value": "x"},
            "multiline": {"mtext": {"insert": at, "height": 1.0, "contents": contents}, "readAs": "x"},
        }))
        .unwrap()
    };
    let mut s = Session::new();
    let mut part = Block::new("PART");
    part.entities.push(Entity::new(Handle(0x700), EntityKind::AttDef(attrib("\\C1;x"))));
    s.doc_mut().unwrap().blocks.insert("PART".into(), Arc::new(part));
    let reference = Insert { attribs: vec![attrib("\\C3;x")], ..insert("PART") };
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::Insert(reference)).unwrap();
    s.open_drawing(Drawing::new_imperial(), "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let multiline = |a: &Attrib| a.multiline.as_ref().map(|m| m.mtext.contents.clone());
    let mut blocks = Vec::new();
    for e in members(&s, r["current"].as_str().unwrap()) {
        if let EntityKind::Insert(i) = &e.kind {
            assert_eq!(i.attribs.iter().map(multiline).collect::<Vec<_>>(), [Some("x".to_string())], "the reference's attribute");
            blocks.push(i.block.clone());
        }
    }
    assert_eq!(blocks.len(), 1);
    let d = s.doc().unwrap();
    let defs: Vec<Option<String>> = d
        .block(&blocks[0])
        .unwrap()
        .entities
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::AttDef(a) => Some(multiline(a)),
            _ => None,
        })
        .collect();
    assert_eq!(defs, [Some("x".to_string())], "the attribute definition in the recolored block");
}

#[test]
fn edits_after_compare_count_and_objects_keep_their_layers() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let copy: Drawing = s.doc().unwrap().clone();
    s.open_drawing(copy, "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    // A line drawn after COMPARE ran is only in this drawing.
    s.execute("line", &json!({"points": [[0, 5], [10, 5]]})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let mut got = contents(&s, r["current"].as_str().unwrap());
    got.sort_by_key(|(_, c)| *c == GRAY);
    assert_eq!(got, vec![("Line".into(), GREEN), ("Line".into(), GRAY)], "{r}");
    // The copies sit in model space on their own layer, not inside a block.
    let d = s.doc().unwrap();
    assert!(d.model.iter().all(|e| e.common.layer == "0" && matches!(e.kind, EntityKind::Line(_))));
}

#[test]
fn copies_drop_associations_to_the_source_objects() {
    let mut s = Session::new();
    s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
    let l = handle_of(&s, "Line");
    s.execute("dimlinear", &json!({"object": l, "at": [5, 3]})).unwrap();
    let assoc = |d: &Drawing| d.model.iter().find_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm.assoc.len()) } else { None });
    assert!(assoc(s.doc().unwrap()).is_some_and(|n| n > 0), "the dimension follows the line");
    s.open_drawing(Drawing::new_imperial(), "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    s.execute("compareexport", &json!({})).unwrap();
    assert_eq!(assoc(s.doc().unwrap()), Some(0));
}

/// The exported drawing is a drawing of its own: the handles its copies take leave the compared
/// drawing's next handle where it was (#4010).
#[test]
fn the_export_takes_no_handle_from_the_compared_drawing() {
    let mut s = compared();
    let here = s.active;
    let next = s.doc().unwrap().next_handle();
    s.execute("compareexport", &json!({})).unwrap();
    assert_ne!(s.active, here);
    assert_eq!(s.docs[here].drawing().next_handle(), next);
}

#[test]
fn relative_xref_paths_become_paths_from_the_source_folder() {
    let folder = std::env::temp_dir().join("cadcraft-compareexport");
    let host = folder.join("host.dxf");
    let mut d = Drawing::new_imperial();
    let mut x = Block::new("X");
    x.xref_path = Some("parts/x.dwg".into());
    d.blocks.insert("X".into(), Arc::new(x));
    d.add(&Space::Model, Common::default(), EntityKind::Insert(insert("X"))).unwrap();
    let image = cadcraft_engine::doc::Image { path: "img/a.png".into(), ..Default::default() };
    d.add(&Space::Model, Common::default(), EntityKind::Image(image.clone())).unwrap();
    let mut b = Block::new("PIC");
    b.entities.push(Entity::new(Handle(0x900), EntityKind::Image(image)));
    d.blocks.insert("PIC".into(), Arc::new(b));
    let mut s = Session::new();
    s.open_drawing(d, "host.dxf", Some(host.to_string_lossy().to_string()));
    s.open_drawing(Drawing::new_imperial(), "Other", None);
    s.execute("document.switch", &json!({"index": 1})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    s.execute("compareexport", &json!({})).unwrap();
    let d = s.doc().unwrap();
    let got = d.block("X").unwrap().xref_path.clone().unwrap();
    assert_eq!(std::path::Path::new(&got), folder.join("parts").join("x.dwg"));
    // Images in model space and in blocks too.
    let want = folder.join("img").join("a.png");
    let images = d.model.iter().chain(d.block("PIC").unwrap().entities.iter()).filter_map(|e| match &e.kind {
        EntityKind::Image(i) => Some(i.path.clone()),
        _ => None,
    });
    let images: Vec<String> = images.collect();
    assert_eq!(images.len(), 2);
    assert!(images.iter().all(|p| std::path::Path::new(p) == want), "{images:?}");
}

#[test]
fn says_when_blocks_of_the_other_drawing_were_left_out() {
    let mut other = Drawing::new_imperial();
    for i in 0..10_001 {
        let name = format!("B{i}");
        let mut b = Block::new(&name);
        b.entities.push(Entity::new(Handle(0x10_0000 + i), line(1.0)));
        other.blocks.insert(name.clone(), Arc::new(b));
        other.add(&Space::Model, Common::default(), EntityKind::Insert(insert(&name))).unwrap();
    }
    other.handseed = other.handseed.max(0x20_0000);
    let mut s = Session::new();
    s.open_drawing(other, "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    assert_eq!(r["truncated"], true, "{}", r["message"]);
    assert!(r["message"].as_str().unwrap().contains("some blocks of the other drawing were too many or too large to copy"), "{}", r["message"]);
    // The same blocks in this drawing, compared with an empty one: past the limit of recolored
    // copies some references keep their blocks' own colors.
    let ours = s.docs[1].doc.as_ref().clone();
    let mut s = Session::new();
    s.open_drawing(ours, "Ours", None);
    s.execute("compare", &json!({"document": 0})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    assert_eq!(r["truncated"], true, "{}", r["message"]);
    assert!(r["message"].as_str().unwrap().contains("some blocks keep their own colors"), "{}", r["message"]);
}

#[test]
fn says_when_blocks_both_drawings_define_differently_were_left_out() {
    // Both drawings define B0 to B10000, each with a line of another length, so past the block
    // limit the blocks left are ones this drawing defines differently.
    let blocks = |end: f64, first: u64, d: &mut Drawing| {
        for i in 0..10_001 {
            let name = format!("B{i}");
            let mut b = Block::new(&name);
            b.entities.push(Entity::new(Handle(first + i), line(end)));
            d.blocks.insert(name, Arc::new(b));
        }
    };
    let mut other = Drawing::new_imperial();
    blocks(1.0, 0x10_0000, &mut other);
    for i in 0..10_001 {
        other.add(&Space::Model, Common::default(), EntityKind::Insert(insert(&format!("B{i}")))).unwrap();
    }
    other.handseed = other.handseed.max(0x20_0000);
    let mut s = Session::new();
    let mut mine = s.doc().unwrap().clone();
    blocks(2.0, 0x30_0000, &mut mine);
    mine.handseed = mine.handseed.max(0x40_0000);
    s.open_drawing(mine, "Mine", None);
    s.open_drawing(other, "Other", None);
    s.execute("document.switch", &json!({"index": 1})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    assert!(r["message"].as_str().unwrap().contains("some blocks of the other drawing were too many or too large to copy"), "{}", r["message"]);
}

#[test]
fn a_dimension_whose_block_is_past_the_nesting_limit_is_drawn_again() {
    use cadcraft_engine::doc::{DimKind, Dimension, MAX_BLOCK_DEPTH};
    // B1 holds B2, …, and the innermost block holds a dimension: its `*D1` copy would be past
    // the nesting limit.
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    let mut drawn = Block::new("*D1");
    drawn.entities.push(Entity::new(Handle(0x600), line(30.0)));
    d.blocks.insert("*D1".into(), Arc::new(drawn));
    let dim = Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(15.0, 5.0, 0.0),
        text_mid: Vec3::new(7.0, 5.0, 0.0),
        p13: Vec3::ZERO,
        p14: Vec3::new(30.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 30.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: Some("*D1".into()),
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    };
    for k in 1..=MAX_BLOCK_DEPTH {
        let mut b = Block::new(&format!("B{k}"));
        let kind = if k == MAX_BLOCK_DEPTH { EntityKind::Dimension(dim.clone()) } else { EntityKind::Insert(insert(&format!("B{}", k + 1))) };
        b.entities.push(Entity::new(Handle(0x700 + k as u64), kind));
        d.blocks.insert(b.name.clone(), Arc::new(b));
    }
    d.add(&Space::Model, Common::default(), EntityKind::Insert(insert("B1"))).unwrap();
    s.open_drawing(Drawing::new_imperial(), "Other", None);
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("compare", &json!({"document": "Other"})).unwrap();
    s.execute("compareexport", &json!({})).unwrap();
    let d = s.doc().unwrap();
    let dims: Vec<Option<String>> = d
        .blocks
        .values()
        .filter(|b| b.name.starts_with("COMPARE_"))
        .flat_map(|b| {
            b.entities
                .iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::Dimension(dm) => Some(dm.block.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .collect();
    // The colored copy keeps no block, so it is drawn in the comparison color, not with `*D1`'s.
    assert_eq!(dims, [None], "{:?}", d.blocks.keys().collect::<Vec<_>>());
}

#[test]
fn needs_a_comparison_of_the_current_drawing() {
    let mut s = Session::new();
    assert!(s.execute("compareexport", &json!({})).is_err(), "no comparison yet");
    let mut s = compared();
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    assert!(s.execute("compareexport", &json!({})).is_err(), "the comparison belongs to the other drawing");
    s.execute("document.switch", &json!({"index": 1})).unwrap();
    s.execute("compareclose", &json!({})).unwrap();
    assert!(s.execute("compareexport", &json!({})).is_err(), "closed");
    // Typed at the command line it runs too.
    let mut s = compared();
    let before = s.docs.len();
    s.cmdline("compareexport").unwrap();
    assert_eq!(s.docs.len(), before + 1);
}

#[test]
fn export_reads_live_other_open_drawing_and_falls_back_when_closed() {
    let mut s = compared();
    // Edit the other open drawing ("Drawing1", index 0) AFTER COMPARE ran.
    s.execute("document.switch", &json!({"index": 0})).unwrap();
    s.execute("point", &json!({"at": [40, 0]})).unwrap();

    // Switch back to "B.dxf" (index 1) and export: the edit to the live open drawing is included.
    s.execute("document.switch", &json!({"index": 1})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let other_group = r["compared"].as_str().unwrap().to_string();
    assert!(
        members(&s, &other_group).iter().any(|e| e.kind.type_name() == "Point"),
        "expected post-COMPARE point from live open drawing in {other_group}: {:?}",
        contents(&s, &other_group)
    );

    // Close the exported snapshot and the other open drawing ("Drawing1"); exporting again falls
    // back to the kept copy from COMPARE time (without the post-COMPARE point).
    s.execute("close", &json!({})).unwrap();
    s.execute("close", &json!({"index": 0})).unwrap();
    let r2 = s.execute("compareexport", &json!({})).unwrap();
    assert!(r2["message"].as_str().unwrap().contains("closed"), "the result says the copy is an old one: {r2}");
    let other_group2 = r2["compared"].as_str().unwrap().to_string();
    assert!(
        !members(&s, &other_group2).iter().any(|e| e.kind.type_name() == "Point"),
        "closed other drawing should fall back to kept COMPARE copy: {:?}",
        contents(&s, &other_group2)
    );
    assert!(members(&s, &other_group2).iter().any(|e| e.kind.type_name() == "Text"), "kept copy still exports original differences");
}

fn xdata_handles(e: &Entity, app: &str) -> Vec<Handle> {
    xdata_of(&e.common.xdata, app)
        .unwrap_or(&[])
        .iter()
        .filter(|t| t.code == 1005)
        .map(|t| Handle::parse_hex(t.value.trim()).expect("valid hex 1005 handle"))
        .collect()
}

fn app_xdata(app: &str, note: &str, handles: &[Handle]) -> Vec<RawTag> {
    let mut tags = vec![RawTag { code: 1001, value: app.into() }, RawTag { code: 1000, value: note.into() }];
    tags.extend(handles.iter().map(|h| RawTag { code: 1005, value: h.hex() }));
    tags
}

#[test]
fn export_renumbers_xdata_1005_handles_across_model_and_blocks_and_clears_dangling() {
    let mut s = Session::new();
    let circle_kind = |x: f64| EntityKind::Circle(Circle { center: Vec3::new(x, 0.0, 0.0), radius: 1.0 });

    // Current drawing (doc 0): shared line + current-only circle + current block CB + unexported Layout1 line.
    let mut cur = Drawing::new_metric();
    cur.add(&Space::Model, Common::default(), line(5.0)).unwrap();
    let cur_only_line = cur.add(&Space::Model, Common::default(), line(10.0)).unwrap();
    let layout_only = cur.add(&Space::Paper("Layout1".into()), Common::default(), line(2.0)).unwrap();
    let mut cb = Block::new("CB");
    let cb_a_h = cur.new_handle();
    let cb_b_h = cur.new_handle();
    cb.entities.push(Entity::new(cb_a_h, line(3.0)));
    cb.entities.push(Entity {
        handle: cb_b_h,
        common: Common { xdata: app_xdata("APP", "cb-block", &[cb_a_h, cur_only_line, layout_only]), ..Common::default() },
        kind: circle_kind(1.0),
    });
    cur.blocks.insert("CB".into(), Arc::new(cb));
    // A definition nothing inserts: the new drawing keeps it, with the handles it has.
    let mut kept = Block::new("KEPT");
    let kept_a = cur.new_handle();
    let kept_b = cur.new_handle();
    kept.entities.push(Entity::new(kept_a, line(6.0)));
    kept.entities.push(Entity {
        handle: kept_b,
        common: Common { xdata: app_xdata("APP", "kept-block", &[kept_a, cur_only_line, layout_only]), ..Common::default() },
        kind: circle_kind(3.0),
    });
    cur.blocks.insert("KEPT".into(), Arc::new(kept));
    cur.add(
        &Space::Model,
        Common { xdata: app_xdata("APP", "cur-model", &[cur_only_line, cb_a_h, kept_a, layout_only]), ..Common::default() },
        circle_kind(20.0),
    )
    .unwrap();
    cur.add(&Space::Model, Common::default(), EntityKind::Insert(insert("CB"))).unwrap();

    // Other drawing (doc 1): same shared line (unchanged, NOT exported into COMPARE_COMPARED) +
    // other-only line + other block OB + other-only circle referencing all three.
    let mut other = Drawing::new_metric();
    let shared_line_other = other.add(&Space::Model, Common::default(), line(5.0)).unwrap();
    let other_only_line = other.add(&Space::Model, Common::default(), line(15.0)).unwrap();
    let mut ob = Block::new("OB");
    let ob_a_h = other.new_handle();
    let ob_b_h = other.new_handle();
    ob.entities.push(Entity::new(ob_a_h, line(4.0)));
    ob.entities.push(Entity {
        handle: ob_b_h,
        common: Common { xdata: app_xdata("APP", "ob-block", &[ob_a_h, other_only_line, shared_line_other]), ..Common::default() },
        kind: circle_kind(2.0),
    });
    other.blocks.insert("OB".into(), Arc::new(ob));
    other
        .add(
            &Space::Model,
            Common { xdata: app_xdata("APP", "other-model", &[other_only_line, ob_a_h, shared_line_other]), ..Common::default() },
            circle_kind(30.0),
        )
        .unwrap();
    other.add(&Space::Model, Common::default(), EntityKind::Insert(insert("OB"))).unwrap();

    s.open_drawing(cur, "Cur.dxf", None);
    s.open_drawing(other, "Other.dxf", None);
    s.execute("document.switch", &json!({"index": 1})).unwrap();
    s.execute("compare", &json!({"document": "Other.dxf"})).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let cur_g = r["current"].as_str().unwrap().to_string();
    let cmp_g = r["compared"].as_str().unwrap().to_string();

    let d = s.doc().unwrap();
    let cur_members = members(&s, &cur_g);
    let cmp_members = members(&s, &cmp_g);

    // Current drawing model copies.
    let new_cur_line =
        cur_members.iter().find(|e| matches!(&e.kind, EntityKind::Line(l) if (l.b.x - 10.0).abs() < 1e-9)).expect("current-only line").handle;
    let new_cur_circle = cur_members.iter().find(|e| matches!(&e.kind, EntityKind::Circle(_))).expect("current circle");
    let cur_insert = cur_members
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i.block.clone()),
            _ => None,
        })
        .expect("current block insert");
    let tinted_cb = d.block(&cur_insert).expect("tinted CB block");
    let tinted_cb_a = tinted_cb.entities.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).expect("cb_a").handle;
    let tinted_cb_b = tinted_cb.entities.iter().find(|e| matches!(&e.kind, EntityKind::Circle(_))).expect("cb_b");

    assert_eq!(xdata_handles(new_cur_circle, "APP"), [new_cur_line, tinted_cb_a, kept_a, Handle(0)], "current model 1005 handles");
    let kept_circle = d.block("KEPT").unwrap().entities.get(kept_b).unwrap();
    assert_eq!(xdata_handles(kept_circle, "APP"), [kept_a, new_cur_line, Handle(0)], "a kept definition's 1005 handles");
    assert_eq!(xdata_handles(tinted_cb_b, "APP"), [tinted_cb_a, new_cur_line, Handle(0)], "tinted CB block 1005 handles");

    // Other drawing model copies, copied block OB, and tinted block COMPARE_COMPARED_OB.
    let new_other_line =
        cmp_members.iter().find(|e| matches!(&e.kind, EntityKind::Line(l) if (l.b.x - 15.0).abs() < 1e-9)).expect("other-only line").handle;
    let new_other_circle = cmp_members.iter().find(|e| matches!(&e.kind, EntityKind::Circle(_))).expect("other circle");
    let other_insert = cmp_members
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Insert(i) => Some(i.block.clone()),
            _ => None,
        })
        .expect("other block insert");
    let tinted_ob = d.block(&other_insert).expect("tinted OB block");
    let tinted_ob_a = tinted_ob.entities.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).expect("tinted ob_a").handle;
    let tinted_ob_b = tinted_ob.entities.iter().find(|e| matches!(&e.kind, EntityKind::Circle(_))).expect("tinted ob_b");
    let copied_ob = d.block("OB").expect("copied OB block");
    let copied_ob_a = copied_ob.entities.iter().find(|e| matches!(&e.kind, EntityKind::Line(_))).expect("copied ob_a").handle;
    let copied_ob_b = copied_ob.entities.iter().find(|e| matches!(&e.kind, EntityKind::Circle(_))).expect("copied ob_b");

    assert_eq!(xdata_handles(new_other_circle, "APP"), [new_other_line, tinted_ob_a, Handle(0)], "other model 1005 handles");
    assert_eq!(xdata_handles(tinted_ob_b, "APP"), [tinted_ob_a, new_other_line, Handle(0)], "tinted OB block 1005 handles");
    assert_eq!(xdata_handles(copied_ob_b, "APP"), [copied_ob_a, new_other_line, Handle(0)], "copied OB block 1005 handles");

    // Non-1005 xdata groups survive intact.
    let note = xdata_of(&new_other_circle.common.xdata, "APP").unwrap().iter().find(|t| t.code == 1000).map(|t| t.value.as_str());
    assert_eq!(note, Some("other-model"));
}

/// The Block Editor open on the other drawing: COMPARE and the export take that drawing, not the
/// block being edited.
#[test]
fn the_other_drawing_is_compared_whole_while_its_block_editor_is_open() {
    let mut other = Drawing::new_metric();
    let l = other.add(&Space::Model, Common::default(), line(10.0)).unwrap();
    let mut door = Block::new("DOOR");
    let circle = EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 1.0 });
    door.entities.push(Entity::new(other.new_handle(), circle));
    other.blocks.insert("DOOR".into(), Arc::new(door));
    let mut s = Session::empty();
    s.open_drawing(other, "Other.dxf", None);
    s.execute("bedit", &json!({ "name": "DOOR" })).unwrap();
    s.open_drawing(Drawing::new_metric(), "Cur.dxf", None);
    let r = s.execute("compare", &json!({ "document": 0 })).unwrap();
    assert_eq!(s.compare.as_ref().unwrap().removed, [l], "{r}");
    let r = s.execute("compareexport", &json!({})).unwrap();
    assert_eq!(contents(&s, r["compared"].as_str().unwrap()), [("Line".to_string(), RED)]);
}

/// A block both drawings have alike is drawn from one definition. The links into and out of it are
/// still those of the drawing each reference came from.
#[test]
fn links_through_a_block_both_drawings_share_stay_in_their_own_drawing() {
    let circle = |x: f64| EntityKind::Circle(Circle { center: Vec3::new(x, 0.0, 0.0), radius: 1.0 });
    let mut cur = Drawing::new_metric();
    let post = cur.add(&Space::Model, Common::default(), line(10.0)).unwrap();
    let inner = cur.new_handle();
    let mut part = Block::new("PART");
    let xdata = app_xdata("APP", "part", &[post]);
    part.entities.push(Entity { handle: inner, common: Common { xdata, ..Common::default() }, kind: line(3.0) });
    cur.blocks.insert("PART".into(), Arc::new(part));
    let mut other = cur.clone();
    let to_inner = || Common { xdata: app_xdata("APP", "to-part", &[inner]), ..Common::default() };
    // Only the other drawing inserts the block and still has the post it is linked to.
    cur.remove_entity(post);
    cur.add(&Space::Model, to_inner(), circle(20.0)).unwrap();
    other.add(&Space::Model, Common::default(), EntityKind::Insert(insert("PART"))).unwrap();
    other.add(&Space::Model, to_inner(), circle(30.0)).unwrap();
    let mut s = Session::empty();
    s.open_drawing(other, "Other.dxf", None);
    s.open_drawing(cur, "Cur.dxf", None);
    s.execute("compare", &json!({ "document": 0 })).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let theirs = members(&s, r["compared"].as_str().unwrap());
    let ours = members(&s, r["current"].as_str().unwrap());
    let of = |all: &[Arc<Entity>], ty: &str| all.iter().find(|e| e.kind.type_name() == ty).unwrap().clone();
    let EntityKind::Insert(i) = &of(&theirs, "Block Reference").kind else { unreachable!() };
    let copy = s.doc().unwrap().block(&i.block).unwrap().entities.iter().next().unwrap().clone();
    assert_ne!(copy.handle, inner);
    assert_eq!(xdata_handles(&of(&theirs, "Circle"), "APP"), [copy.handle], "into the other drawing's block");
    assert_eq!(xdata_handles(&copy, "APP"), [of(&theirs, "Line").handle], "out of it");
    assert_eq!(xdata_handles(&of(&ours, "Circle"), "APP"), [inner], "into this drawing's own definition");
}

/// The other drawing's object can name one in a block both drawings have alike that nothing exported
/// from there inserts: the export keeps this drawing's definition, and the handle names its object.
#[test]
fn a_link_into_a_shared_block_that_is_not_inserted_names_the_kept_definitions_object() {
    let part = |inner: Handle| {
        let mut part = Block::new("PART");
        part.entities.push(Entity { handle: inner, common: Common::default(), kind: line(3.0) });
        Arc::new(part)
    };
    let mut cur = Drawing::new_metric();
    let mut other = cur.clone();
    let here = cur.new_handle();
    cur.blocks.insert("PART".into(), part(here));
    let there = std::iter::repeat_with(|| other.new_handle()).find(|h| *h != here).unwrap();
    other.blocks.insert("PART".into(), part(there));
    let xdata = app_xdata("APP", "to-part", &[there]);
    other.add(&Space::Model, Common { xdata, ..Common::default() }, line(30.0)).unwrap();
    let mut s = Session::empty();
    s.open_drawing(other, "Other.dxf", None);
    s.open_drawing(cur, "Cur.dxf", None);
    s.execute("compare", &json!({ "document": 0 })).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let theirs = members(&s, r["compared"].as_str().unwrap());
    assert_eq!(xdata_handles(&theirs[0], "APP"), [here]);
    assert!(s.doc().unwrap().block("PART").unwrap().entities.contains(here));
}

/// With this drawing's Block Editor open, COMPARE compares the block being edited, and the export
/// shows what was compared.
#[test]
fn the_export_from_the_block_editor_shows_the_block_being_edited() {
    let mut cur = Drawing::new_metric();
    cur.add(&Space::Model, Common::default(), line(10.0)).unwrap();
    let mut door = Block::new("DOOR");
    door.entities.push(Entity::new(cur.new_handle(), EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 1.0 })));
    cur.blocks.insert("DOOR".into(), Arc::new(door));
    let mut s = Session::empty();
    s.open_drawing(Drawing::new_metric(), "Other.dxf", None);
    s.open_drawing(cur, "Cur.dxf", None);
    s.execute("bedit", &json!({ "name": "DOOR" })).unwrap();
    s.execute("compare", &json!({ "document": 0 })).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let kinds: Vec<_> = members(&s, r["current"].as_str().unwrap()).iter().map(|e| e.kind.type_name()).collect();
    assert_eq!(kinds, ["Circle"]);
}

/// Blocks nested too deep to be compared can differ in the two drawings: a handle into one becomes
/// 0, not the object at the same place in this drawing's definition.
#[test]
fn a_link_into_a_block_too_deep_to_compare_names_no_other_object() {
    let (mut cur, mut other) = (Drawing::new_metric(), Drawing::new_metric());
    deep_chain(&mut cur, line(1.0));
    let last = deep_chain(&mut other, EntityKind::Circle(Circle { center: Vec3::ZERO, radius: 1.0 }));
    let deep = other.block(&last).unwrap().entities.iter().next().unwrap().handle;
    other.add(&Space::Model, Common::default(), EntityKind::Insert(insert("B0"))).unwrap();
    let xdata = app_xdata("APP", "deep", &[deep]);
    other.add(&Space::Model, Common { xdata, ..Common::default() }, line(30.0)).unwrap();
    let mut s = Session::empty();
    s.open_drawing(other, "Other.dxf", None);
    s.open_drawing(cur, "Cur.dxf", None);
    s.execute("compare", &json!({ "document": 0 })).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let theirs = members(&s, r["compared"].as_str().unwrap());
    let l = theirs.iter().find(|e| e.kind.type_name() == "Line").unwrap();
    assert_eq!(xdata_handles(l, "APP"), [Handle(0)]);
}

/// A chain of blocks as deep as COMPARE reads, `B0` to the last, which holds `last`. Returns the
/// last block's name.
fn deep_chain(d: &mut Drawing, last: EntityKind) -> String {
    use cadcraft_engine::doc::MAX_BLOCK_DEPTH;
    for k in 0..=MAX_BLOCK_DEPTH {
        let kind = if k == MAX_BLOCK_DEPTH { last.clone() } else { EntityKind::Insert(insert(&format!("B{}", k + 1))) };
        let mut b = Block::new(&format!("B{k}"));
        b.entities.push(Entity::new(d.new_handle(), kind));
        d.blocks.insert(b.name.clone(), Arc::new(b));
    }
    format!("B{MAX_BLOCK_DEPTH}")
}

/// A block first met too deep in a chain to be read is still read where it is inserted directly.
#[test]
fn a_block_met_too_deep_first_is_compared_where_it_is_inserted_directly() {
    let drawing = |end: f64| {
        let mut d = Drawing::new_metric();
        let last = deep_chain(&mut d, line(end));
        d.add(&Space::Model, Common::default(), EntityKind::Insert(insert("B0"))).unwrap();
        d.add(&Space::Model, Common::default(), EntityKind::Insert(insert(&last))).unwrap();
        (d, last)
    };
    let ((cur, _), (other, last)) = (drawing(1.0), drawing(2.0));
    let mut s = Session::empty();
    s.open_drawing(other, "Other.dxf", None);
    s.open_drawing(cur, "Cur.dxf", None);
    let r = s.execute("compare", &json!({ "document": 0 })).unwrap();
    assert_eq!(r["counts"]["changed"], 1, "{r}");
    let r = s.execute("compareexport", &json!({})).unwrap();
    let theirs = members(&s, r["compared"].as_str().unwrap());
    let EntityKind::Insert(i) = &theirs[0].kind else { unreachable!() };
    assert_eq!(ends(&s, &i.block), [2.0], "the other drawing's {last}");
}

/// What COMPARE finds does not depend on which of two references comes first in the drawing.
#[test]
fn the_order_of_references_to_a_deep_chain_makes_no_difference() {
    let drawing = |names: [&str; 2]| {
        let mut d = Drawing::new_metric();
        deep_chain(&mut d, line(1.0));
        for n in names {
            d.add(&Space::Model, Common::default(), EntityKind::Insert(insert(n))).unwrap();
        }
        d
    };
    let mut s = Session::empty();
    s.open_drawing(drawing(["B0", "B9"]), "Other.dxf", None);
    s.open_drawing(drawing(["B9", "B0"]), "Cur.dxf", None);
    let r = s.execute("compare", &json!({ "document": 0 })).unwrap();
    assert_eq!(r["counts"]["common"], 2, "{r}");
}

/// A large block reached at many depths is read once, so it leaves enough of the comparison's limit
/// for the blocks after it.
#[test]
fn a_large_block_at_many_depths_leaves_the_next_block_to_be_compared() {
    use cadcraft_engine::doc::MAX_BLOCK_DEPTH;
    let drawing = |end: f64| {
        let mut d = Drawing::new_metric();
        deep_chain(&mut d, line(1.0));
        let mut big = Block::new("W0");
        for x in 0..70_000 {
            big.entities.push(Entity::new(d.new_handle(), line(f64::from(x))));
        }
        big.entities.push(Entity::new(d.new_handle(), EntityKind::Insert(insert("B0"))));
        d.blocks.insert("W0".into(), Arc::new(big));
        for k in 0..MAX_BLOCK_DEPTH {
            let mut w = Block::new(&format!("W{}", k + 1));
            w.entities.push(Entity::new(d.new_handle(), EntityKind::Insert(insert(&format!("W{k}")))));
            d.blocks.insert(w.name.clone(), Arc::new(w));
        }
        let mut z = Block::new("Z");
        z.entities.push(Entity::new(d.new_handle(), line(end)));
        d.blocks.insert("Z".into(), Arc::new(z));
        for n in (0..=MAX_BLOCK_DEPTH).map(|k| format!("W{k}")).chain(["Z".into()]) {
            d.add(&Space::Model, Common::default(), EntityKind::Insert(insert(&n))).unwrap();
        }
        d
    };
    let (cur, other) = (drawing(1.0), drawing(2.0));
    let mut s = Session::empty();
    s.open_drawing(other, "Other.dxf", None);
    s.open_drawing(cur, "Cur.dxf", None);
    let r = s.execute("compare", &json!({ "document": 0 })).unwrap();
    assert_eq!(r["counts"]["changed"], 1, "{r}");
}

/// Two blocks can have names that differ only in upper and lower case.
#[test]
fn a_change_in_one_of_two_blocks_named_alike_but_for_case_is_found() {
    let drawing = |end: f64| {
        let mut d = Drawing::new_metric();
        for (name, x) in [("DOOR", 1.0), ("Door", end)] {
            let mut b = Block::new(name);
            b.entities.push(Entity::new(d.new_handle(), line(x)));
            d.blocks.insert(name.into(), Arc::new(b));
            d.add(&Space::Model, Common::default(), EntityKind::Insert(insert(name))).unwrap();
        }
        d
    };
    let mut s = Session::empty();
    s.open_drawing(drawing(3.0), "Other.dxf", None);
    s.open_drawing(drawing(2.0), "Cur.dxf", None);
    let r = s.execute("compare", &json!({ "document": 0 })).unwrap();
    assert_eq!(r["counts"]["changed"], 1, "{r}");
}

/// Two objects of a shared block that look alike, in another draw order there: a link names the
/// one with its handle, not the one at its place.
#[test]
fn a_link_to_one_of_two_objects_alike_names_the_same_one_when_their_order_differs() {
    let mut cur = Drawing::new_metric();
    let (first, second) = (cur.new_handle(), cur.new_handle());
    let part = |order: [Handle; 2]| {
        let mut b = Block::new("PART");
        order.into_iter().for_each(|h| b.entities.push(Entity::new(h, line(3.0))));
        Arc::new(b)
    };
    cur.blocks.insert("PART".into(), part([first, second]));
    let mut other = cur.clone();
    other.blocks.insert("PART".into(), part([second, first]));
    let xdata = app_xdata("APP", "to-second", &[second]);
    other.add(&Space::Model, Common { xdata, ..Common::default() }, line(30.0)).unwrap();
    let mut s = Session::empty();
    s.open_drawing(other, "Other.dxf", None);
    s.open_drawing(cur, "Cur.dxf", None);
    s.execute("compare", &json!({ "document": 0 })).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let theirs = members(&s, r["compared"].as_str().unwrap());
    assert_eq!(xdata_handles(&theirs[0], "APP"), [second]);
}

/// Two dimensions of a block can share one generated block here and have one each in the other
/// drawing: a link into either names the copy of the shared one.
#[test]
fn links_into_two_generated_blocks_that_are_one_here_both_name_its_object() {
    let drawing = |generated: [&str; 2]| {
        let mut d = Drawing::new_metric();
        let mut part = Block::new("PART");
        let mut drawn = Vec::new();
        for n in generated {
            part.entities.push(Entity::new(d.new_handle(), dim(n)));
            if !d.blocks.contains_key(n) {
                let mut b = Block::new(n);
                drawn.push(d.new_handle());
                b.entities.push(Entity::new(drawn[drawn.len() - 1], line(1.0)));
                d.blocks.insert(n.into(), Arc::new(b));
            }
        }
        d.blocks.insert("PART".into(), Arc::new(part));
        (d, drawn)
    };
    let (cur, _) = drawing(["*D1", "*D1"]);
    let (mut other, drawn) = drawing(["*D2", "*D3"]);
    other.add(&Space::Model, Common::default(), EntityKind::Insert(insert("PART"))).unwrap();
    let xdata = app_xdata("APP", "to-both", &drawn);
    other.add(&Space::Model, Common { xdata, ..Common::default() }, line(30.0)).unwrap();
    let mut s = Session::empty();
    s.open_drawing(other, "Other.dxf", None);
    s.open_drawing(cur, "Cur.dxf", None);
    s.execute("compare", &json!({ "document": 0 })).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let theirs = members(&s, r["compared"].as_str().unwrap());
    let of = |ty: &str| theirs.iter().find(|e| e.kind.type_name() == ty).unwrap();
    let d = s.doc().unwrap();
    let EntityKind::Insert(i) = &of("Block Reference").kind else { unreachable!() };
    let first = d.block(&i.block).unwrap().entities.iter().next().unwrap().clone();
    let EntityKind::Dimension(dm) = &first.kind else { unreachable!() };
    let copy = d.block(dm.block.as_deref().unwrap()).unwrap().entities.iter().next().unwrap().handle;
    assert_eq!(xdata_handles(of("Line"), "APP"), [copy, copy]);
}

/// The layout compared can be renamed in the other open drawing before the export: the kept copy
/// still has it, and the message says so.
#[test]
fn a_compared_layout_renamed_in_the_other_drawing_is_shown_as_it_was() {
    let layout = Space::Paper("Layout1".into());
    let mut cur = Drawing::new_metric();
    let mut other = cur.clone();
    cur.add(&layout, Common::default(), line(1.0)).unwrap();
    other.add(&layout, Common::default(), line(2.0)).unwrap();
    let mut s = Session::empty();
    s.open_drawing(other, "Other.dxf", None);
    s.open_drawing(cur, "Cur.dxf", None);
    s.execute("layout.set", &json!({ "name": "Layout1" })).unwrap();
    s.execute("compare", &json!({ "document": 0 })).unwrap();
    s.execute("document.switch", &json!({ "index": 0 })).unwrap();
    s.execute("layout.rename", &json!({ "from": "Layout1", "to": "Plan" })).unwrap();
    s.execute("document.switch", &json!({ "index": 1 })).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    assert_eq!(r["counts"]["compared"], 1, "{r}");
    assert!(r["message"].as_str().unwrap().contains("layout"), "{r}");
}

#[test]
fn links_into_shared_blocks_distinguish_names_that_differ_only_in_case() {
    let mut cur = Drawing::new_metric();
    let targets = ["DOOR", "Door"].map(|name| {
        let mut b = Block::new(name);
        let h = cur.new_handle();
        b.entities.push(Entity::new(h, line(3.0)));
        cur.blocks.insert(name.into(), Arc::new(b));
        h
    });
    let mut other = cur.clone();
    let xdata = app_xdata("APP", "doors", &targets);
    other.add(&Space::Model, Common { xdata, ..Common::default() }, line(30.0)).unwrap();
    let mut s = Session::empty();
    s.open_drawing(other, "Other.dxf", None);
    s.open_drawing(cur, "Cur.dxf", None);
    s.execute("compare", &json!({ "document": 0 })).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    let theirs = members(&s, r["compared"].as_str().unwrap());
    assert_eq!(xdata_handles(&theirs[0], "APP"), targets);
}

/// A block left out at the copy limit has no copy in the snapshot, and its reference draws
/// nothing: the spelling it had must not find another block there, with or without regard to
/// case.
#[test]
fn a_reference_to_a_block_left_out_keeps_its_spelling() {
    let mut cur = Drawing::new_metric();
    for (name, x) in [("S", 7.0), ("s", 8.0)] {
        let mut b = Block::new(name);
        b.entities.push(Entity::new(cur.new_handle(), line(x)));
        cur.blocks.insert(name.into(), Arc::new(b));
    }
    let mut other = Drawing::new_metric();
    // The first two references are the ones left out, past the limit of copied blocks. `DOOR`,
    // referred to last, is copied and could be found for `Door` without regard to case.
    for (name, x) in [("S", 1.0), ("Door", 1.0), ("DOOR", 5.0)] {
        let mut b = Block::new(name);
        b.entities.push(Entity::new(other.new_handle(), line(x)));
        other.blocks.insert(name.into(), Arc::new(b));
    }
    other.add(&Space::Model, Common::default(), EntityKind::Insert(insert("s"))).unwrap();
    other.add(&Space::Model, Common::default(), EntityKind::Insert(insert("Door"))).unwrap();
    for i in 0..9_999 {
        let name = format!("B{i}");
        let mut b = Block::new(&name);
        b.entities.push(Entity::new(other.new_handle(), line(2.0)));
        other.blocks.insert(name.clone(), Arc::new(b));
        other.add(&Space::Model, Common::default(), EntityKind::Insert(insert(&name))).unwrap();
    }
    other.add(&Space::Model, Common::default(), EntityKind::Insert(insert("DOOR"))).unwrap();
    let mut s = Session::empty();
    s.open_drawing(other, "Other.dxf", None);
    s.open_drawing(cur, "Cur.dxf", None);
    s.execute("compare", &json!({ "document": 0 })).unwrap();
    let r = s.execute("compareexport", &json!({})).unwrap();
    assert_eq!(r["truncated"], true, "{}", r["message"]);
    let theirs = members(&s, r["compared"].as_str().unwrap());
    let drawn = |e: &Entity| {
        let EntityKind::Insert(i) = &e.kind else { panic!("expected an insert") };
        ends(&s, &i.block)
    };
    assert_eq!(drawn(&theirs[0]), Vec::<f64>::new());
    assert_eq!(drawn(&theirs[1]), Vec::<f64>::new());
    assert_eq!(drawn(theirs.last().unwrap()), [5.0]);
}

/// Each reference links to the line it displays, whether the snapshot shares the definition
/// with this drawing or copies it under a free name.
#[test]
fn links_into_inserted_blocks_follow_the_exact_definition() {
    for shared in [true, false] {
        let mut cur = Drawing::new_metric();
        let mut other = Drawing::new_metric();
        // In the other drawing "door" resolves to DOOR. Here it would find the empty block.
        cur.blocks.insert("door".into(), Arc::new(Block::new("door")));
        let parts = [("DOOR", "door", 3.0), ("Door", "Door", 4.0)];
        for (name, reference, x) in parts {
            let mut here = Block::new(name);
            here.entities.push(Entity::new(cur.new_handle(), line(if shared { x } else { x + 1.0 })));
            cur.blocks.insert(name.into(), Arc::new(here));
            let mut there = Block::new(name);
            let h = other.new_handle();
            there.entities.push(Entity::new(h, line(x)));
            other.blocks.insert(name.into(), Arc::new(there));
            let xdata = app_xdata("APP", "line", &[h]);
            other.add(&Space::Model, Common { xdata, ..Common::default() }, EntityKind::Insert(insert(reference))).unwrap();
        }
        let mut s = Session::empty();
        s.open_drawing(other, "Other.dxf", None);
        s.open_drawing(cur, "Cur.dxf", None);
        s.execute("compare", &json!({ "document": 0 })).unwrap();
        let r = s.execute("compareexport", &json!({})).unwrap();
        let theirs = members(&s, r["compared"].as_str().unwrap());
        assert_eq!(theirs.len(), parts.len());
        for (e, (_, _, x)) in theirs.iter().zip(parts) {
            let EntityKind::Insert(i) = &e.kind else { panic!("expected an insert") };
            let b = s.doc().unwrap().block(&i.block).unwrap();
            assert_eq!(ends(&s, &i.block), [x]);
            assert_eq!(xdata_handles(e, "APP"), [b.entities.iter().next().unwrap().handle]);
        }
    }
}

/// A block's member can name a layer that neither drawing has: the copy of the block keeps the
/// name, so the export makes the layer, and none beside one that spells it in other letters.
#[test]
fn a_layer_is_made_for_an_xdata_reference_in_a_copied_block() {
    let mut s = Session::new();
    let mut cur = Drawing::new_metric();
    cur.ensure_layer("Étage");
    let mut cb = Block::new("CB");
    let h = cur.new_handle();
    let xdata = [(1001, "DEMOAPP"), (1003, "Missing"), (1003, "étage"), (1003, "a/b")];
    let xdata: Vec<RawTag> = xdata.iter().map(|(code, value)| RawTag { code: *code, value: (*value).into() }).collect();
    cb.entities.push(Entity { handle: h, common: Common { xdata, ..Common::default() }, kind: line(3.0) });
    cur.blocks.insert("CB".into(), Arc::new(cb));
    cur.add(&Space::Model, Common::default(), EntityKind::Insert(insert("CB"))).unwrap();
    s.open_drawing(cur, "Cur.dxf", None);
    s.open_drawing(Drawing::new_metric(), "Other.dxf", None);
    s.execute("document.switch", &json!({"index": 1})).unwrap();
    s.execute("compare", &json!({"document": "Other.dxf"})).unwrap();
    s.execute("compareexport", &json!({})).unwrap();
    let d = s.doc().unwrap();
    let names: Vec<&String> = d.layers.iter().map(|l| &l.name).collect();
    assert!(d.layer("Missing").is_some(), "{names:?}");
    assert!(d.layer("a/b").is_none(), "{names:?}");
    assert!(d.layer("Étage").is_some() && d.layers.iter().filter(|l| l.name.to_lowercase() == "étage").count() == 1, "{names:?}");
    let in_blocks: Vec<&str> = d
        .blocks
        .values()
        .flat_map(|b| b.entities.iter())
        .flat_map(|e| e.common.xdata.iter())
        .filter(|t| t.code == 1003)
        .map(|t| t.value.as_str())
        .collect();
    assert!(in_blocks.contains(&"Missing") && in_blocks.contains(&"Étage") && !in_blocks.contains(&"étage"), "{in_blocks:?}");
}
