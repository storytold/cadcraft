//! Annotative scaling survives DXF (#468): the scale list (ACAD_SCALELIST of SCALE objects), the
//! multileader style's annotative flag (group 296), and CADCraft's own record of CANNOSCALE,
//! ANNOALLVISIBLE, annotative blocks and each object's scales.

use std::sync::Arc;

use cadcraft_doc::{AnnoScale, Block, Common, Drawing, EntityKind, Insert, MLeaderStyle, Space, Text};
use cadcraft_geom::Vec3;
use cadcraft_io::{read_dxf, write_dxf};

fn text(value: &str) -> EntityKind {
    EntityKind::Text(Text {
        insert: Vec3::ZERO,
        align_pt: None,
        height: 2.5,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    })
}

fn drawing() -> Drawing {
    let mut d = Drawing::new_metric();
    d.scales.push(AnnoScale::new("Site plan", 1.0, 250.0));
    d.header.set_str("CANNOSCALE", "1:50");
    d.header.set_i64("ANNOALLVISIBLE", 0);
    let anno = Common { anno_scales: vec![AnnoScale::new("1:50", 1.0, 50.0), AnnoScale::new("Site plan", 1.0, 250.0)], ..Default::default() };
    d.add(&Space::Model, anno, text("ROOM")).unwrap();
    d.add(&Space::Model, Common::default(), text("PLAIN")).unwrap();
    let mut b = Block::new("TAG");
    b.annotative = true;
    b.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(0x9000), text("T")));
    d.blocks.insert("TAG".into(), Arc::new(b));
    let ins = Insert {
        block: "TAG".into(),
        insert: Vec3::new(10.0, 0.0, 0.0),
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    let on_paper = Common { anno_scales: vec![AnnoScale::unit()], ..Default::default() };
    d.add(&Space::Paper("Layout1".into()), on_paper, EntityKind::Insert(ins)).unwrap();
    d.mleader_styles.push(MLeaderStyle { name: "Callout".into(), annotative: true, ..Default::default() });
    d
}

fn scales_of(d: &Drawing, value: &str) -> Vec<String> {
    let e = d.model.iter().find(|e| matches!(&e.kind, EntityKind::Text(t) if t.value == value)).unwrap();
    e.common.anno_scales.iter().map(|s| s.name.clone()).collect()
}

#[test]
fn annotative_scaling_round_trips() {
    let d = drawing();
    let text = write_dxf(&d);
    assert!(text.contains("ACAD_SCALELIST") && text.contains("AcDbScale") && text.contains("CADCRAFT_ANNOTATION"));
    let r = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(r.scales, d.scales);
    assert_eq!(r.header.str("CANNOSCALE", ""), "1:50");
    assert_eq!(r.header.i64("ANNOALLVISIBLE", 1), 0);
    assert_eq!(scales_of(&r, "ROOM"), ["1:50", "Site plan"]);
    assert!(scales_of(&r, "PLAIN").is_empty());
    assert!(r.block("TAG").unwrap().annotative);
    let ins = r.layouts.iter().flat_map(|l| l.entities.iter()).find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap();
    assert_eq!(ins.common.anno_scales, [AnnoScale::unit()]);
    assert!(r.mleader_styles.iter().find(|s| s.name == "Callout").unwrap().annotative);
    assert!(!r.mleader_styles.iter().find(|s| s.name == "Standard").unwrap().annotative);
}

/// An annotative LEADER keeps its scales through DXF and DWG: its context objects
/// (ACDB_LEADEROBJECTCONTEXTDATA_CLASS) are read and written like a text's.
#[test]
fn annotative_leader_scales_round_trip() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    d.header.set_i64("ANNOALLVISIBLE", 0);
    let anno = Common { anno_scales: vec![AnnoScale::new("1:50", 1.0, 50.0)], ..Default::default() };
    let leader = EntityKind::Leader(cadcraft_doc::Leader {
        vertices: vec![Vec3::ZERO, Vec3::new(10.0, 10.0, 0.0)],
        arrow: true,
        spline: false,
        style: "Standard".into(),
        overrides: Default::default(),
    });
    d.add(&Space::Model, anno, leader).unwrap();
    let names = |d: &Drawing| -> Vec<String> {
        d.model
            .iter()
            .find_map(|e| match &e.kind {
                EntityKind::Leader(_) => Some(e.common.anno_scales.iter().map(|s| s.name.clone()).collect()),
                _ => None,
            })
            .expect("the leader")
    };
    let text = write_dxf(&d);
    assert_eq!(names(&read_dxf(text.as_bytes()).unwrap()), ["1:50"], "DXF round trip");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    assert_eq!(names(&cadcraft_io::read(&dwg, "x.dwg").unwrap()), ["1:50"], "DWG round trip");
}

/// An annotative object with no default representation (no context marked
/// default, as corpus toh_CIV-05088's leaders) keeps it that way: forcing a
/// default on save would draw it at unsupported scales where AutoCAD hides it.
#[test]
fn an_object_without_a_default_representation_keeps_none() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    d.header.set_i64("ANNOALLVISIBLE", 0);
    let anno = Common { anno_scales: vec![AnnoScale::new("1:50", 1.0, 50.0)], ..Default::default() };
    let leader = EntityKind::Leader(cadcraft_doc::Leader {
        vertices: vec![Vec3::ZERO, Vec3::new(10.0, 10.0, 0.0)],
        arrow: true,
        spline: false,
        style: "Standard".into(),
        overrides: Default::default(),
    });
    d.add(&Space::Model, anno, leader).unwrap();
    let flags = |d: &Drawing| -> Vec<(String, bool)> {
        d.model
            .iter()
            .find_map(|e| match &e.kind {
                EntityKind::Leader(_) => Some(e.common.anno_scales.iter().map(|s| (s.name.clone(), s.default)).collect()),
                _ => None,
            })
            .expect("the leader")
    };
    assert_eq!(flags(&read_dxf(write_dxf(&d).as_bytes()).unwrap()), [("1:50".into(), false)], "DXF round trip");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    assert_eq!(flags(&cadcraft_io::read(&dwg, "x.dwg").unwrap()), [("1:50".into(), false)], "DWG round trip");
}

/// The scale an annotative object's contexts mark as its default (DXF 290) survives a DXF
/// round trip, and is the representation it draws at in a view of another scale even with
/// ANNOALLVISIBLE 0.
#[test]
fn the_default_representation_survives_dxf_and_draws_at_other_scales() {
    let mut d = Drawing::new_metric();
    d.scales.push(AnnoScale::new("Site plan", 1.0, 250.0));
    d.header.set_i64("ANNOALLVISIBLE", 0);
    let mut site = AnnoScale::new("Site plan", 1.0, 250.0);
    site.default = true;
    let anno = Common { anno_scales: vec![AnnoScale::new("1:50", 1.0, 50.0), site], ..Default::default() };
    d.add(&Space::Model, anno, text("ROOM")).unwrap();
    let r = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    let e = r.model.iter().find(|e| matches!(&e.kind, EntityKind::Text(t) if t.value == "ROOM")).unwrap();
    let flags: Vec<(String, bool)> = e.common.anno_scales.iter().map(|s| (s.name.clone(), s.default)).collect();
    assert_eq!(flags, [("1:50".into(), false), ("Site plan".into(), true)]);
    assert_eq!(
        cadcraft_doc::anno_draw(e, 1.0, r.anno_all_visible()),
        cadcraft_doc::AnnoDraw::Scaled { factor: 250.0, by: cadcraft_geom::Vec2::ZERO },
        "the default representation shows at 1:1 with ANNOALLVISIBLE off"
    );
}

/// A DWG carries ANNOALLVISIBLE in its binary layout records, which the bridge DXF cannot
/// express: a drawing read from DWG without the variable hides annotative objects that support
/// neither the current scale nor a default representation, while the same drawing through DXF
/// (where the variable defaults on) shows them.
#[test]
fn a_dwg_without_annoallvisible_hides_objects_without_a_default() {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut d = Drawing::new_metric();
    d.scales.push(AnnoScale::new("1:48", 0.25, 12.0));
    d.header.vars.remove("ANNOALLVISIBLE");
    let anno = Common { anno_scales: vec![AnnoScale::new("1:48", 0.25, 12.0)], ..Default::default() };
    d.add(&Space::Model, anno, text("ROOM")).unwrap();
    let via_dxf = read_dxf(write_dxf(&d).as_bytes()).unwrap();
    assert!(via_dxf.anno_all_visible(), "DXF keeps the on default");
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let via_dwg = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    assert!(!via_dwg.anno_all_visible(), "DWG without the variable reads as off");
}

#[test]
fn plain_drawings_write_no_annotation_record_and_keep_their_default_list() {
    let d = Drawing::new_metric();
    let text = write_dxf(&d);
    assert!(!text.contains("CADCRAFT_ANNOTATION"));
    let r = read_dxf(text.as_bytes()).unwrap();
    assert_eq!(r.scales, cadcraft_doc::metric_scales());
    assert_eq!(read_dxf(write_dxf(&Drawing::new_imperial()).as_bytes()).unwrap().scales, cadcraft_doc::imperial_scales());
}

#[test]
fn hostile_scales_and_records_are_ignored() {
    let text = write_dxf(&drawing());
    // A SCALE with zero paper units, and a broken annotation record.
    let bad = text.replacen("Site plan\r\n140\r\n1.0\r\n", "Site plan\r\n140\r\n0.0\r\n", 1);
    assert_ne!(bad, text, "the scale was written as expected");
    let r = read_dxf(bad.as_bytes()).unwrap();
    assert!(r.anno_scale("Site plan").is_none() && r.anno_scale("1:50").is_some());
    let start = text.find("{\"version\":1,\"cannoscale\"").unwrap();
    for junk in [
        "{\"version\":2}",
        "{\"version\":1,\"objects\":[{\"handle\":\"ZZ\",\"scales\":[{\"name\":\"x\",\"paperUnits\":-1,\"drawingUnits\":1}]}]}",
        "[[[[",
    ] {
        let end = start + text[start..].find("\r\n").unwrap();
        let t = format!("{}{}{}", &text[..start], junk, &text[end..]);
        let r = read_dxf(t.as_bytes()).unwrap();
        assert!(scales_of(&r, "ROOM").is_empty(), "{junk}");
    }
}
