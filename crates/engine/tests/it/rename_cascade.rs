//! RENAME follows every reference a text style or a dimension style has: table cell styles, the
//! text of complex linetypes, multiline attributes and the block content of a multileader.

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::doc::{
    Attrib, Block, CellStyle, Common, DashElement, DimStyle, Drawing, Entity, EntityKind, HAlign, Insert, Linetype, MLeader, MText, MultilineAttrib,
    Space, TableStyle, Text, TextStyle, Tolerance, VAlign,
};
use cadcraft_engine::geom::Vec3;
use serde_json::json;

fn text(style: &str) -> Text {
    Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 2.5,
        value: "Sample".into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: style.into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    }
}

fn mtext(style: &str) -> MText {
    MText {
        insert: Vec3::ZERO,
        height: 2.5,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: style.into(),
        contents: "Sample".into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    }
}

fn attrib(style: &str) -> Attrib {
    Attrib {
        tag: "TAG".into(),
        text: text(style),
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: Some(MultilineAttrib { mtext: mtext(style), read_as: "Sample".into() }),
        modes: Default::default(),
    }
}

fn session() -> Session {
    let mut d = Drawing::new_metric();
    d.text_styles.push(TextStyle { name: "Notes".into(), ..Default::default() });
    let element = DashElement { style: Some("Notes".into()), ..DashElement::dash(2.0) };
    d.linetypes.push(Linetype { name: "GAS".into(), description: "Gas line".into(), pattern: vec![element] });
    d.table_styles.push(TableStyle {
        name: "Schedule".into(),
        cell_styles: vec![CellStyle { text_style: "Notes".into(), ..Default::default() }],
        ..Default::default()
    });
    let mut block = Block::new("Part");
    block.entities.push(Entity { handle: d.new_handle(), common: Common::default(), kind: EntityKind::AttDef(attrib("Notes")) });
    d.blocks.insert("Part".into(), Arc::new(block));
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::Insert(Insert { block: "Part".into(), attribs: vec![attrib("Notes")], ..Default::default() }),
    )
    .unwrap();
    d.add(
        &Space::Model,
        Common::default(),
        EntityKind::MLeader(MLeader {
            leaders: Vec::new(),
            landing: Vec3::ZERO,
            dogleg: 0.0,
            text: None,
            style: "Standard".into(),
            arrow_size: 1.0,
            spline: false,
            block: Some(Insert { block: "Part".into(), attribs: vec![attrib("Notes")], ..Default::default() }),
        }),
    )
    .unwrap();
    let mut s = Session::empty();
    s.open_drawing(d, "styles.dxf", None);
    s
}

#[test]
fn a_text_style_rename_follows_table_linetype_and_multiline_references() {
    let mut s = session();
    s.execute("rename", &json!({ "table": "style", "from": "Notes", "to": "Comments" })).unwrap();
    let d = s.doc().unwrap();
    let schedule = d.table_styles.iter().find(|t| t.name == "Schedule").unwrap();
    assert_eq!(schedule.cell_styles[0].text_style, "Comments", "a table's cell style names the text style");
    assert_eq!(
        d.linetypes.iter().find(|l| l.name == "GAS").unwrap().pattern[0].style.as_deref(),
        Some("Comments"),
        "a complex linetype's text names the text style"
    );
    let block = d.block("Part").unwrap();
    let def = block.entities.iter().find_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a) } else { None }).unwrap();
    assert_eq!(
        (def.text.style.as_str(), def.multiline.as_ref().unwrap().mtext.style.as_str()),
        ("Comments", "Comments"),
        "an attribute definition's text and its multiline text follow"
    );
    let insert = d.model.iter().find_map(|e| if let EntityKind::Insert(i) = &e.kind { Some(i) } else { None }).unwrap();
    assert_eq!(insert.attribs[0].multiline.as_ref().unwrap().mtext.style, "Comments", "a reference's multiline attribute follows");
    let mleader = d.model.iter().find_map(|e| if let EntityKind::MLeader(m) = &e.kind { Some(m) } else { None }).unwrap();
    assert_eq!(
        mleader.block.as_ref().unwrap().attribs[0].multiline.as_ref().unwrap().mtext.style,
        "Comments",
        "a multileader's block content follows"
    );
}

#[test]
fn a_text_style_rename_repoints_the_header_dimtextstyle_variable() {
    let mut s = session();
    {
        let d = s.doc_mut().unwrap();
        if let Some(st) = d.dim_styles.iter_mut().find(|st| st.name.eq_ignore_ascii_case("ISO-25")) {
            st.text_style = "Notes".into();
        }
        d.header.set_str("DIMTXSTY", "Notes");
    }
    assert_eq!(s.doc().unwrap().dim_overrides().get("textStyle"), None, "the header matches the current style");
    s.execute("rename", &json!({ "table": "style", "from": "Notes", "to": "Comments" })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.header.str("DIMTXSTY", ""), "Comments", "the header's DIMTXSTY names the renamed text style");
    assert_eq!(d.dim_overrides().get("textStyle"), None, "no dangling textStyle override is reported");
}

#[test]
fn a_dimension_style_rename_follows_a_tolerance_in_a_block() {
    let mut s = session();
    {
        let d = s.doc_mut().unwrap();
        d.dim_styles.push(DimStyle { name: "Inspection".into(), ..Default::default() });
        let frame = Entity {
            handle: d.new_handle(),
            common: Common::default(),
            kind: EntityKind::Tolerance(Tolerance {
                insert: Vec3::ZERO,
                dir: Vec3::new(1.0, 0.0, 0.0),
                style: "Inspection".into(),
                text: "|0.1|A".into(),
            }),
        };
        let mut block = Block::new("Frame");
        block.entities.push(frame);
        d.blocks.insert("Frame".into(), Arc::new(block));
    }
    s.execute("rename", &json!({ "table": "dimstyle", "from": "Inspection", "to": "Checks" })).unwrap();
    let d = s.doc().unwrap();
    let tolerance =
        d.block("Frame").unwrap().entities.iter().find_map(|e| if let EntityKind::Tolerance(t) = &e.kind { Some(t) } else { None }).unwrap();
    assert_eq!(tolerance.style, "Checks", "a tolerance inside a block definition follows the renamed dimension style");
}
