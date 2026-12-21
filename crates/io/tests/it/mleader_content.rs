//! A multileader's spline leader and block content (#408) survive save and reopen: they are
//! written as a native MULTILEADER (#459). A balloon's block attribute index counts the block's
//! definitions from 1, as AutoCAD writes it.

use cadcraft_doc::{Attrib, Block, Common, Drawing, Entity, EntityKind, HAlign, Handle, Insert, Line, MLeader, Space, Text, VAlign};
use cadcraft_geom::Vec3;

#[test]
fn spline_leader_and_block_content_are_written() {
    let mut d = Drawing::new_metric();
    let mut blk = Block::new("TAG");
    blk.entities.push(Entity::new(Handle(0x100), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(1.0, 1.0, 0.0) })));
    d.blocks.insert(blk.name.clone(), std::sync::Arc::new(blk));
    let m = MLeader {
        leaders: vec![vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 5.0, 0.0)]],
        leader_ends: Vec::new(),
        landing: Vec3::new(10.0, 0.0, 0.0),
        dogleg: 1.0,
        text: None,
        style: "Standard".into(),
        arrow_size: 1.0,
        spline: true,
        block: Some(Insert {
            block: "TAG".into(),
            insert: Vec3::new(11.0, 0.0, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        }),
    };
    d.add(&Space::Model, Common::default(), EntityKind::MLeader(m)).unwrap();
    let bytes = cadcraft_io::write(&d, "a.dxf").unwrap();
    let back = cadcraft_io::read(&bytes, "a.dxf").unwrap();
    assert!(back.model.iter().any(|e| matches!(&e.kind, EntityKind::MLeader(m) if m.spline
        && m.leaders.first().is_some_and(|l| l.len() == 2)
        && m.block.as_ref().is_some_and(|i| i.block == "TAG" && i.insert == Vec3::new(11.0, 0.0, 0.0)))));
}

fn attrib(tag: &str, value: &str) -> Attrib {
    let text = Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 1.0,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    Attrib {
        tag: tag.into(),
        text,
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    }
}

/// AutoCAD writes a balloon's block attribute index (177) as the ATTDEF's place in its block from 1,
/// and reads a DWG balloon whose index is 0 as having no value: it shows the definition's default
/// text (TAGNUMBER) in place of the item number.
#[test]
fn balloon_attribute_index_counts_the_definitions_from_one() {
    let mut d = Drawing::new_metric();
    let mut blk = Block::new("_TagCircle");
    for tag in ["TAGNUMBER", "SUFFIX"] {
        let h = d.new_handle();
        blk.entities.push(Entity::new(h, EntityKind::AttDef(attrib(tag, tag))));
    }
    d.blocks.insert(blk.name.clone(), std::sync::Arc::new(blk));
    let m = MLeader {
        leaders: vec![vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 5.0, 0.0)]],
        leader_ends: Vec::new(),
        landing: Vec3::new(10.0, 0.0, 0.0),
        dogleg: 1.0,
        text: None,
        style: "Standard".into(),
        arrow_size: 1.0,
        spline: false,
        block: Some(Insert {
            block: "_TagCircle".into(),
            insert: Vec3::new(11.0, 0.0, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            // Out of block order: the index follows the definition, not this list.
            attribs: vec![attrib("SUFFIX", "A"), attrib("TAGNUMBER", "27")],
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        }),
    };
    d.add(&Space::Model, Common::default(), EntityKind::MLeader(m)).unwrap();
    let dxf = String::from_utf8(cadcraft_io::write(&d, "a.dxf").unwrap()).unwrap();
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    // Each block attribute is 330 handle, 177 index, 44 width, 302 value.
    let mut got: Vec<(&str, &str)> =
        lines.windows(8).filter(|w| w[0] == "330" && w[2] == "177" && w[4] == "44" && w[6] == "302").map(|w| (w[3], w[7])).collect();
    got.sort();
    assert_eq!(got, [("1", "27"), ("2", "A")]);
}
