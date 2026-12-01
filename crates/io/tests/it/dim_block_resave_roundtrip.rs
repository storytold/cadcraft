//! Reopening and saving a drawing keeps one anonymous `*D` block per dimension and the same
//! handles: the block read with a dimension is regenerated under its own name instead of being
//! kept next to a fresh copy, `*D` blocks nothing references are dropped, and table records and
//! objects keep their handles because CADCraft's own next handle is saved with the drawing
//! (issue #495, gaps FF7).

use std::sync::Arc;

use cadcraft_doc::{
    Attrib, Block, Common, DimKind, Dimension, Drawing, Entity, EntityKind, HANDLE_LIMIT, Handle, Insert, Line, Polyline3d, Space, Table, TableCell,
    Text,
};
use cadcraft_geom::Vec3;

fn linear(a: [f64; 2], b: [f64; 2], at: [f64; 2]) -> Dimension {
    Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(at[0], at[1], 0.0),
        text_mid: Vec3::ZERO,
        p13: Vec3::new(a[0], a[1], 0.0),
        p14: Vec3::new(b[0], b[1], 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    }
}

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

/// (code, value) pairs of an ASCII DXF.
fn pairs(dxf: &str) -> Vec<(i32, String)> {
    let lines: Vec<&str> = dxf.lines().collect();
    lines.chunks(2).filter_map(|c| Some((c.first()?.trim().parse().ok()?, c.get(1)?.trim().to_string()))).collect()
}

/// Names of the BLOCK definitions and of the blocks DIMENSIONs and INSERTs reference.
fn blocks_and_refs(dxf: &str) -> (Vec<String>, Vec<String>) {
    let p = pairs(dxf);
    let (mut blocks, mut refs) = (Vec::new(), Vec::new());
    let mut kind = String::new();
    for (code, v) in p {
        if code == 0 {
            kind = v;
        } else if code == 2 && kind == "BLOCK" {
            blocks.push(v);
        } else if code == 2 && (kind == "DIMENSION" || kind == "INSERT") {
            refs.push(v);
        }
    }
    (blocks, refs)
}

fn dim_blocks(dxf: &str) -> Vec<String> {
    let mut v: Vec<String> = blocks_and_refs(dxf).0.into_iter().filter(|n| n.starts_with("*D")).collect();
    v.sort();
    v
}

fn resave(dxf: &str) -> String {
    cadcraft_io::write_dxf(&cadcraft_io::read_dxf(dxf.as_bytes()).unwrap())
}

fn check_cycles(d: &Drawing, dims: usize) {
    let d0 = cadcraft_io::write_dxf(d);
    let d1 = resave(&d0);
    let d2 = resave(&d1);
    let d3 = resave(&d2);
    for (i, f) in [&d0, &d1, &d2, &d3].into_iter().enumerate() {
        let (_, refs) = blocks_and_refs(f);
        let blocks = dim_blocks(f);
        assert_eq!(blocks.len(), dims, "cycle {i}: {blocks:?}");
        assert!(blocks.iter().all(|b| refs.contains(b)), "cycle {i}: unreferenced {blocks:?} / {refs:?}");
        let back = cadcraft_io::read_dxf(f.as_bytes()).unwrap();
        let n = back.model.iter().filter(|e| matches!(e.kind, EntityKind::Dimension(_))).count();
        assert_eq!(n, dims, "cycle {i}");
    }
    // Same names, same handles, same bytes once the drawing has been through one save.
    assert_eq!(dim_blocks(&d1), dim_blocks(&d0));
    assert_eq!(d2, d1, "second reopen-and-save changed the file");
    assert_eq!(d3, d2, "third reopen-and-save changed the file");
}

#[test]
fn one_dimension_keeps_one_block_over_three_cycles() {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(linear([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]))).unwrap();
    check_cycles(&d, 1);
}

#[test]
fn two_dimensions_and_a_user_block_keep_their_blocks() {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(linear([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]))).unwrap();
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(linear([0.0, 5.0], [20.0, 5.0], [10.0, 9.0]))).unwrap();
    let mut b = Block::new("Mark");
    let h = d.new_handle();
    b.entities.push(Entity::new(h, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 1.0, 0.0) })));
    d.blocks.insert("Mark".into(), Arc::new(b));
    let unused = Block::new("Spare");
    d.blocks.insert("Spare".into(), Arc::new(unused));
    let ins = insert("Mark");
    d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
    check_cycles(&d, 2);
    let back = cadcraft_io::read_dxf(resave(&cadcraft_io::write_dxf(&d)).as_bytes()).unwrap();
    assert!(back.block("Mark").is_some_and(|b| b.entities.len() == 1));
    assert!(back.block("Spare").is_some(), "an unused user block is not purged");
}

#[test]
fn stale_dimension_blocks_are_dropped_and_referenced_ones_kept() {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(linear([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]))).unwrap();
    // What older versions left behind: copies nothing references, and one an INSERT uses.
    for name in ["*D7", "*D8"] {
        let mut b = Block::new(name);
        let h = d.new_handle();
        b.entities.push(Entity::new(h, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(2.0, 0.0, 0.0) })));
        d.blocks.insert(name.into(), Arc::new(b));
    }
    d.add(&Space::Model, Common::default(), EntityKind::Insert(insert("*D8"))).unwrap();
    let out = cadcraft_io::write_dxf(&d);
    let blocks = dim_blocks(&out);
    assert!(!blocks.contains(&"*D7".to_string()), "{blocks:?}");
    assert!(blocks.contains(&"*D8".to_string()), "{blocks:?}");
    assert_eq!(blocks.len(), 2, "{blocks:?}");
}

#[test]
fn reopened_dimension_reuses_its_block_name_and_handles() {
    let mut d = Drawing::new_metric();
    let h = d.add(&Space::Model, Common::default(), EntityKind::Dimension(linear([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]))).unwrap();
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let Some(EntityKind::Dimension(dm)) = back.entity(h).map(|e| &e.kind) else { panic!("dimension lost") };
    let name = dm.block.clone().unwrap();
    let before: Vec<Handle> = back.block(&name).unwrap().entities.iter().map(|e| e.handle).collect();
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&back).as_bytes()).unwrap();
    let Some(EntityKind::Dimension(dm2)) = again.entity(h).map(|e| &e.kind) else { panic!("dimension lost") };
    assert_eq!(dm2.block.as_deref(), Some(name.as_str()));
    let after: Vec<Handle> = again.block(&name).unwrap().entities.iter().map(|e| e.handle).collect();
    assert_eq!(after, before);
    assert_eq!(again.handseed, back.handseed);
}

#[test]
fn a_moved_dimension_keeps_its_group_12_offset() {
    let mut d = Drawing::new_metric();
    // What an older AutoCAD left: the block contents where the dimension was measured, the
    // move kept in group 12 (insertion point), as #2634's drawing has it.
    let mut b = Block::new("*D3");
    let h = d.new_handle();
    b.entities.push(Entity::new(h, EntityKind::Line(Line { a: Vec3::new(150.0, 80.0, 0.0), b: Vec3::new(160.0, 80.0, 0.0) })));
    d.blocks.insert("*D3".into(), Arc::new(b));
    let mut dm = linear([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]);
    dm.block = Some("*D3".into());
    dm.insertion_point = Vec3::new(-150.0, -80.0, 0.0);
    let h = d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();

    // The block is written as read and the offset round-trips as group 12.
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let Some(EntityKind::Dimension(dm)) = back.entity(h).map(|e| &e.kind) else { panic!("dimension lost") };
    assert_eq!(dm.insertion_point, Vec3::new(-150.0, -80.0, 0.0));
    assert_eq!(dm.block.as_deref(), Some("*D3"));
    let p = pairs(&cadcraft_io::write_dxf(&d));
    let at = p.iter().position(|(c, v)| *c == 0 && v == "DIMENSION").unwrap();
    let own = &p[at..p[at + 1..].iter().position(|(c, _)| *c == 0).map(|k| at + 1 + k).unwrap()];
    assert!(own.iter().any(|(c, v)| *c == 12 && v.parse::<f64>() == Ok(-150.0)), "no group 12 x");
    assert!(own.iter().any(|(c, v)| *c == 22 && v.parse::<f64>() == Ok(-80.0)), "no group 12 y");

    // Edited (edits drop the block link): geometry regenerated from the definition points,
    // so the save writes no offset.
    let mut edited = back.clone();
    edited
        .modify_entity(h, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.block = None;
            }
        })
        .unwrap();
    let q = pairs(&cadcraft_io::write_dxf(&edited));
    let at = q.iter().position(|(c, v)| *c == 0 && v == "DIMENSION").unwrap();
    let own = &q[at..q[at + 1..].iter().position(|(c, _)| *c == 0).map(|k| at + 1 + k).unwrap()];
    assert!(!own.iter().any(|(c, _)| *c == 12), "regenerated geometry keeps a stale offset");
}

#[test]
fn hostile_handle_seed_does_not_panic() {
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(linear([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]))).unwrap();
    let p = pairs(&cadcraft_io::write_dxf(&d));
    // The dictionary entry names the XRECORD; its group 1 holds the seed.
    let key = p.iter().position(|(c, v)| *c == 3 && v == "CADCRAFT_HANDSEED").unwrap();
    let h = p[key + 1].1.clone();
    let rec = p.iter().position(|(c, v)| *c == 5 && *v == h).unwrap();
    let at = rec + p[rec..].iter().position(|(c, _)| *c == 1).unwrap();
    assert_eq!(p[at].1, format!("{:X}", d.handseed));
    for bad in ["FFFFFFFFFFFFFFFF", "FFFFFFFF00000005", "1", "not-hex", "", "-1"] {
        let mut q = p.clone();
        q[at].1 = bad.to_string();
        let text: String = q.iter().map(|(c, v)| format!("{c}\r\n{v}\r\n")).collect();
        let mut back = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
        let again = cadcraft_io::write_dxf(&back);
        assert_eq!(dim_blocks(&again).len(), 1, "{bad}");
        // The seed is above every object's handle and does not follow one in the reserved band.
        let objects = back.model.iter().chain(back.blocks.values().flat_map(|b| b.entities.iter()));
        let highest = objects.map(|e| e.handle.0).max().unwrap();
        assert!(back.handseed > highest && back.handseed < HANDLE_LIMIT, "{bad}: {:X} / {highest:X}", back.handseed);
        assert!(back.new_handle().0 > highest, "{bad}");
    }
}

/// An object whose handle is in the reserved band keeps it, and the seed does not follow it there
/// (#913).
#[test]
fn an_object_in_the_reserved_band_does_not_move_the_seed() {
    let mut d = Drawing::new_metric();
    let high = Handle(HANDLE_LIMIT + 5);
    d.model.push(Entity::new(high, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 1.0, 0.0) })));
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert!(back.entity(high).is_some());
    assert_eq!(back.handseed, d.handseed);
}

fn table_2x2() -> Table {
    let cell = |t: &str| TableCell { text: t.into(), ..Default::default() };
    Table {
        insert: Vec3::ZERO,
        col_widths: vec![2.5, 2.5],
        row_heights: vec![0.6, 0.6],
        cells: vec![vec![cell("A1"), cell("B1")], vec![cell("A2"), cell("B2")]],
        ..Table::default()
    }
}

/// Saves and reopens `d` three times: the same bytes and the same next handle once the drawing has
/// been through one save. Returns the drawing read last.
fn check_seed(d: &Drawing) -> Drawing {
    let d1 = resave(&cadcraft_io::write_dxf(d));
    let d2 = resave(&d1);
    let d3 = resave(&d2);
    let read = |f: &str| cadcraft_io::read_dxf(f.as_bytes()).unwrap();
    let back = read(&d3);
    assert_eq!(back.handseed, read(&d1).handseed, "the next handle moved");
    assert!(d2 == d1, "second reopen-and-save changed the file");
    assert!(d3 == d2, "third reopen-and-save changed the file");
    back
}

/// Records numbered above the saved seed that are not objects of the drawing (the entities of a
/// table's `*T` block, ATTRIB, VERTEX and SEQEND records, a standard arrowhead block) are made
/// again on save: reading them does not raise the seed, which moved every handle on each save
/// (#1177).
#[test]
fn a_table_keeps_its_handles_and_the_seed() {
    let mut d = Drawing::new_metric();
    let h = d.add(&Space::Model, Common::default(), EntityKind::Table(table_2x2())).unwrap();
    let back = check_seed(&d);
    assert_eq!(back.handseed, d.handseed);
    assert!(matches!(back.entity(h).map(|e| &e.kind), Some(EntityKind::Table(t)) if *t == table_2x2()));
}

#[test]
fn a_reference_with_attributes_keeps_the_seed() {
    let mut d = Drawing::new_metric();
    let text: Text = serde_json::from_value(serde_json::json!({ "insert": [0, 0, 0], "height": 1.0, "value": "1" })).unwrap();
    let attrib = Attrib {
        tag: "A".into(),
        text,
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    };
    let mut b = Block::new("Mark");
    let h = d.new_handle();
    b.entities.push(Entity::new(h, EntityKind::AttDef(attrib.clone())));
    d.blocks.insert("Mark".into(), Arc::new(b));
    d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { attribs: vec![attrib], ..insert("Mark") })).unwrap();
    assert_eq!(check_seed(&d).handseed, d.handseed);
}

#[test]
fn a_polyline_with_vertex_records_keeps_the_seed() {
    let mut d = Drawing::new_metric();
    let points = (0..4).map(|i| Vec3::new(f64::from(i), 0.0, f64::from(i))).collect();
    d.add(&Space::Model, Common::default(), EntityKind::Polyline3d(Polyline3d { points, closed: false })).unwrap();
    assert_eq!(check_seed(&d).handseed, d.handseed);
}

#[test]
fn a_standard_arrow_block_keeps_the_seed() {
    let mut d = Drawing::new_metric();
    d.dim_styles.by_name_mut("Standard").unwrap().arrow_block = "_DOT".into();
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(linear([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]))).unwrap();
    assert!(blocks_and_refs(&cadcraft_io::write_dxf(&d)).0.iter().any(|b| b.eq_ignore_ascii_case("_DOT")), "no arrow block written");
    // The dimension's own `*D` block is kept: the first reopen puts the seed above it, once.
    check_seed(&d);
}

#[test]
fn dwg_reopen_and_save_with_a_table_keeps_the_file() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Table(table_2x2())).unwrap();
    let mut bytes = cadcraft_io::write(&d, "a.dwg").unwrap();
    let mut saves = Vec::new();
    for _ in 0..3 {
        let back = cadcraft_io::read(&bytes, "a.dwg").unwrap();
        assert_eq!(back.handseed, d.handseed);
        bytes = cadcraft_io::write(&back, "a.dwg").unwrap();
        saves.push(bytes.clone());
    }
    assert!(saves.windows(2).all(|w| w[0] == w[1]), "DWG reopen-and-save with a table changed the file");
}

#[test]
fn dwg_reopen_and_save_keeps_one_block_per_dimension() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(linear([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]))).unwrap();
    let mut bytes = cadcraft_io::write(&d, "a.dwg").unwrap();
    let mut saves = Vec::new();
    for _ in 0..3 {
        let back = cadcraft_io::read(&bytes, "a.dwg").unwrap();
        let dims: Vec<String> = back.blocks.keys().filter(|n| n.starts_with("*D")).cloned().collect();
        assert_eq!(dims.len(), 1, "{dims:?}");
        bytes = cadcraft_io::write(&back, "a.dwg").unwrap();
        saves.push(bytes.clone());
    }
    assert!(saves.windows(2).all(|w| w[0] == w[1]), "DWG reopen-and-save changed the file");
}

#[test]
fn an_unedited_dimension_keeps_the_block_it_was_read_with() {
    use cadcraft_doc::{Circle, Point};
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    // The block another program drew: geometry CADCraft never generates (a circle) and the
    // definition point on Defpoints.
    let mut b = Block::new("*D3");
    for kind in [
        EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) }),
        EntityKind::Circle(Circle { center: Vec3::new(5.0, 3.0, 0.0), radius: 0.25 }),
        EntityKind::Point(Point { p: Vec3::new(0.0, 0.0, 0.0), angle: 0.0 }),
    ] {
        let h = d.new_handle();
        b.entities.push(Entity::new(h, kind));
    }
    let kept: Vec<Handle> = b.entities.iter().map(|e| e.handle).collect();
    d.blocks.insert("*D3".into(), Arc::new(b));
    let mut dm = linear([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]);
    dm.block = Some("*D3".into());
    let h = d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();

    // Saved untouched: the same block, entity for entity, over a DXF and a DWG round trip.
    let circles = |d: &Drawing| {
        let Some(EntityKind::Dimension(dm)) = d.entity(h).map(|e| &e.kind) else { panic!("dimension lost") };
        let blk = d.block(dm.block.as_deref().unwrap()).unwrap();
        (blk.entities.iter().filter(|e| matches!(e.kind, EntityKind::Circle(_))).count(), blk.entities.iter().map(|e| e.handle).collect::<Vec<_>>())
    };
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    assert_eq!(circles(&back), (1, kept.clone()));
    let dwg = cadcraft_io::read(&cadcraft_io::write(&d, "a.dwg").unwrap(), "a.dwg").unwrap();
    assert_eq!(circles(&dwg).0, 1);

    // Edited (edits drop the link): regenerated from the dimension, so no circle.
    let mut edited = back.clone();
    edited
        .modify_entity(h, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.block = None;
            }
        })
        .unwrap();
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&edited).as_bytes()).unwrap();
    assert_eq!(circles(&again).0, 0);
}

/// Other programs name a dimension's picture block as they like (DXF group 2 may name any
/// block; some exporters write `DIMBLOCK1-<view>`). An unedited dimension keeps that block as
/// read, under its own name, as a `*D` one does; no `*D` copy is made next to it (#3299).
#[test]
fn an_unedited_dimension_keeps_a_block_with_any_name() {
    cadcraft_io::dwg_worker::allow_in_process();
    use cadcraft_doc::{Circle, Text};
    const NAME: &str = "DIMBLOCK1-PLAN";
    let mut d = Drawing::new_metric();
    // The picture as the other program drew it: its own text format and a circle CADCraft never
    // generates for a linear dimension.
    let mut b = Block::new(NAME);
    for kind in [
        EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) }),
        EntityKind::Circle(Circle { center: Vec3::new(5.0, 3.0, 0.0), radius: 0.25 }),
        EntityKind::Text(Text {
            insert: Vec3::new(5.0, 3.5, 0.0),
            align_pt: None,
            height: 2.5,
            value: "10,00".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        }),
    ] {
        let h = d.new_handle();
        b.entities.push(Entity::new(h, kind));
    }
    b.base = Vec3::new(1.0, 2.0, 0.0);
    d.blocks.insert(NAME.into(), Arc::new(b));
    let mut dm = linear([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]);
    dm.block = Some(NAME.into());
    let h = d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();

    // (block the dimension names, anonymous, base point, its circles, its texts)
    let picture = |d: &Drawing| {
        let Some(EntityKind::Dimension(dm)) = d.entity(h).map(|e| &e.kind) else { panic!("dimension lost") };
        let name = dm.block.clone().unwrap_or_default();
        let blk = d.block(&name).unwrap();
        let circles = blk.entities.iter().filter(|e| matches!(e.kind, EntityKind::Circle(_))).count();
        let texts: Vec<String> =
            blk.entities.iter().filter_map(|e| if let EntityKind::Text(t) = &e.kind { Some(t.value.clone()) } else { None }).collect();
        (name, blk.anonymous, blk.base, circles, texts)
    };
    let kept = (NAME.to_string(), false, Vec3::new(1.0, 2.0, 0.0), 1, vec!["10,00".to_string()]);
    let dxf = cadcraft_io::write_dxf(&d);
    assert_eq!(picture(&cadcraft_io::read_dxf(dxf.as_bytes()).unwrap()), kept, "DXF save");
    assert!(dim_blocks(&dxf).is_empty(), "no *D copy is written: {:?}", dim_blocks(&dxf));
    let dwg = cadcraft_io::read(&cadcraft_io::write(&d, "a.dwg").unwrap(), "a.dwg").unwrap();
    assert_eq!(picture(&dwg), kept, "DWG save");

    // Edited (edits drop the link): regenerated from the dimension, as before.
    let mut edited = d.clone();
    edited
        .modify_entity(h, |e| {
            if let EntityKind::Dimension(dm) = &mut e.kind {
                dm.block = None;
            }
        })
        .unwrap();
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&edited).as_bytes()).unwrap();
    let (name, _, _, circles, texts) = picture(&again);
    assert!(name.starts_with("*D") && circles == 0 && !texts.contains(&"10,00".to_string()), "edited: {name} {circles} {texts:?}");
}

/// A block with another name that a dimension names keeps its record's properties and its
/// description through a save; when it is empty the picture is regenerated in world coordinates,
/// so the block is written at the origin, not at the read base point, which would shift it.
#[test]
fn a_kept_dimension_block_with_another_name_keeps_its_properties_and_an_empty_one_is_at_the_origin() {
    const NAME: &str = "DIMBLOCK2-PLAN";
    let build = |with_picture: bool| {
        let mut d = Drawing::new_metric();
        let mut b = Block::new(NAME);
        if with_picture {
            let h = d.new_handle();
            b.entities.push(Entity::new(h, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(10.0, 0.0, 0.0) })));
        }
        b.base = Vec3::new(1.0, 2.0, 0.0);
        b.description = "picture of a plan dimension".into();
        b.units = 4;
        b.explodable = false;
        d.blocks.insert(NAME.into(), Arc::new(b));
        let mut dm = linear([0.0, 0.0], [10.0, 0.0], [5.0, 3.0]);
        dm.block = Some(NAME.into());
        d.add(&Space::Model, Common::default(), EntityKind::Dimension(dm)).unwrap();
        d
    };
    let back = |d: &Drawing| {
        let read = cadcraft_io::read_dxf(cadcraft_io::write_dxf(d).as_bytes()).unwrap();
        let b = read.block(NAME).expect("the named block is written").as_ref().clone();
        (b.base, b.description, b.units, b.explodable, b.entities.is_empty())
    };
    let props = |base: Vec3| (base, "picture of a plan dimension".to_string(), 4u8, false, false);
    assert_eq!(back(&build(true)), props(Vec3::new(1.0, 2.0, 0.0)), "kept picture");
    assert_eq!(back(&build(false)), props(Vec3::ZERO), "regenerated picture");
}
