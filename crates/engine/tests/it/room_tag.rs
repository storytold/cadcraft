//! ROOMTAG: a reference of the user's own block on a closed outline, whose area attribute follows
//! the outline through everyday edits, or shows `####` with a reason. Rooms are 5 m by 4 m unless a test says
//! otherwise, so 20 m² (215.28 ft²).

use std::sync::Arc;

use cadcraft_engine::Session;
use cadcraft_engine::cmd::clipboard;
use cadcraft_engine::doc::{
    Attrib, Block, Drawing, Entity, EntityKind, Handle, Insert, LwPolyline, MText, MultilineAttrib, RawTag, Space, Text, set_annotative,
};
use cadcraft_engine::geom::{PolyVertex, Vec2, Vec3};
use serde_json::{Value, json};

use crate::temp_dir::TempDir;

const UNKNOWN: &str = "####";
const APP: &str = "CADCRAFT_ROOMTAG";

// ---------------- drawings ----------------

fn text(y: f64, value: &str) -> Text {
    Text {
        insert: Vec3::new(0.0, y, 0.0),
        align_pt: None,
        height: 200.0,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    }
}

fn mtext(contents: &str) -> MText {
    MText {
        insert: Vec3::new(900.0, 0.0, 0.0),
        height: 200.0,
        width: 0.0,
        attach: 1,
        rotation: 0.0,
        style: "Standard".into(),
        contents: contents.into(),
        line_spacing: 1.0,
        line_spacing_exact: false,
        columns: None,
        background: None,
    }
}

fn attdef(y: f64, tag: &str, sample: &str) -> Attrib {
    Attrib {
        tag: tag.into(),
        text: text(y, sample),
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    }
}

/// A block of attribute definitions (tag, sample) and other objects.
fn add_block(d: &mut Drawing, name: &str, fields: &[(&str, &str)], fixed: Vec<EntityKind>) {
    let mut b = Block::new(name);
    let defs = fields.iter().enumerate().map(|(i, (tag, sample))| EntityKind::AttDef(attdef(i as f64 * -300.0, tag, sample)));
    for kind in defs.chain(fixed) {
        b.entities.push(Entity::new(d.new_handle(), kind));
    }
    d.blocks.insert(name.into(), Arc::new(b));
}

fn fixed(value: &str) -> EntityKind {
    EntityKind::Text(text(600.0, value))
}

/// A metric drawing in `insunits` whose block TAG has these fields and fixed objects.
fn studio(insunits: i64, fields: &[(&str, &str)], other: Vec<EntityKind>) -> Drawing {
    let mut d = Drawing::new_metric();
    d.header.set_i64("INSUNITS", insunits);
    add_block(&mut d, "TAG", fields, other);
    d
}

/// Millimetres, and a block TAG with NAME and AREA (`0.00 m²`).
fn plain() -> Drawing {
    studio(4, &[("NAME", "ROOM"), ("AREA", "0.00 m²")], Vec::new())
}

fn outline(d: &mut Drawing, points: &[(f64, f64, f64)], closed: bool) -> Handle {
    let vertices = points.iter().map(|&(x, y, bulge)| PolyVertex { p: Vec2::new(x, y), bulge, ..Default::default() }).collect();
    let h = d.new_handle();
    d.model.push(Entity::new(h, EntityKind::LwPolyline(LwPolyline { vertices, closed, const_width: 0.0, elevation: 0.0, plinegen: false })));
    h
}

fn rect(d: &mut Drawing, x: f64, y: f64, w: f64, h: f64) -> Handle {
    outline(d, &[(x, y, 0.0), (x + w, y, 0.0), (x + w, y + h, 0.0), (x, y + h, 0.0)], true)
}

fn room(d: &mut Drawing, x: f64, y: f64) -> Handle {
    rect(d, x, y, 5000.0, 4000.0)
}

fn open(d: Drawing) -> Session {
    crate::refedit_xref::hooks();
    cadcraft_io::dwg_worker::allow_in_process();
    let mut s = Session::empty();
    s.open_drawing(d, "plan", None);
    s
}

/// One tagged room at the origin.
fn tagged() -> (Session, Handle, Handle) {
    let mut d = plain();
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    (s, o, t)
}

// ---------------- doing and reading ----------------

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn refusal(s: &mut Session, p: Value) -> String {
    let (before, revision) = (s.state().unwrap().doc.clone(), s.state().unwrap().revision);
    let e = s.execute("roomtag", &p).expect_err("refused").to_string();
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "a refusal leaves nothing behind: {p}");
    assert_eq!(s.state().unwrap().revision, revision, "nor an undo step: {p}");
    e
}

fn handle(v: &Value) -> Handle {
    Handle::parse_hex(v["handle"].as_str().or(v["handles"][0].as_str()).unwrap()).unwrap()
}

fn tag(s: &mut Session, outline: Handle) -> Handle {
    handle(&run(s, "roomtag", json!({ "block": "TAG", "outline": outline.hex() })))
}

fn reference(s: &Session, h: Handle) -> &Insert {
    match &s.doc().unwrap().entity(h).unwrap_or_else(|| panic!("no {h:?}")).kind {
        EntityKind::Insert(i) => i,
        k => panic!("not a reference: {k:?}"),
    }
}

fn field(s: &Session, h: Handle, tag: &str) -> String {
    reference(s, h).attribs.iter().find(|a| a.tag == tag).unwrap_or_else(|| panic!("no field {tag}")).text.value.clone()
}

/// After a command that did its work, refreshing the room labels for output leaves the same drawing.
fn settled(s: &Session) {
    let held = s.state().unwrap().drawing();
    let (written, _) = cadcraft_engine::cmd::file::drawing_for_output(s).unwrap();
    assert!(Arc::ptr_eq(held, &written), "a command left an area behind");
}

/// The AREA of one label.
fn area(s: &mut Session, h: Handle) -> String {
    settled(s);
    field(s, h, "AREA")
}

/// The labels of model space in draw order.
fn labels(s: &Session) -> Vec<Handle> {
    s.doc().unwrap().model.iter().filter(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block.starts_with("TAG"))).map(|e| e.handle).collect()
}

/// The AREA of every label of model space, in draw order.
fn areas(s: &mut Session) -> Vec<String> {
    settled(s);
    labels(s).into_iter().map(|h| field(s, h, "AREA")).collect()
}

fn polylines(s: &Session) -> Vec<Handle> {
    s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::LwPolyline(_))).map(|e| e.handle).collect()
}

/// The right wall of the room whose corner is at (x, y) moves 1 m out: 24 m².
fn widen(s: &mut Session, x: f64, y: f64) {
    run(s, "stretch", json!({ "window": [[x + 4500.0, y - 500.0], [x + 5500.0, y + 4500.0]], "delta": [1000, 0] }));
}

fn erase(s: &mut Session, h: Handle) {
    run(s, "erase", json!({ "handles": [h.hex()] }));
}

/// `h` scaled by 2 about the origin: four times its area.
fn double(s: &mut Session, h: Handle) {
    run(s, "scale", json!({ "handles": [h.hex()], "base": [0, 0], "factor": 2 }));
}

fn undo(s: &mut Session) {
    run(s, "undo", json!({}));
}

fn said(s: &Session, words: &str) -> bool {
    s.log.iter().any(|l| l.contains(words))
}

// ---------------- placing ----------------

#[test]
fn the_area_is_written_as_the_sample_is() {
    for (sample, shown) in [
        ("0.00", "20.00"),
        ("0.00 m²", "20.00 m²"),
        ("0,00 m²", "20,00 m²"),
        ("AREA M2: 0.0", "AREA M2: 20.0"),
        ("A: 0.0 sqm", "A: 20.0 sqm"),
        ("0", "20"),
        ("", "20.00"),
        ("0.000 m²", "20.000 m²"),
        ("%%u0.00%%u m²", "%%u20.00%%u m²"),
    ] {
        let mut d = studio(4, &[("NAME", "ROOM"), ("AREA", sample)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(area(&mut s, t), shown, "sample {sample:?}");
    }
}

#[test]
fn every_drawing_unit_gives_true_areas() {
    // (INSUNITS, millimetres in one unit): mm, cm, m, inches, feet, yards, decimetres, survey feet.
    for (units, mm) in [(4, 1.0), (5, 10.0), (6, 1000.0), (1, 25.4), (2, 304.8), (10, 914.4), (14, 100.0), (21, 1_200_000.0 / 3937.0)] {
        for (sample, shown) in [("0.00 m²", "20.00 m²"), ("0.00 ft²", "215.28 ft²")] {
            let mut d = studio(units, &[("NAME", "ROOM"), ("AREA", sample)], Vec::new());
            let o = rect(&mut d, 0.0, 0.0, 5000.0 / mm, 4000.0 / mm);
            let mut s = open(d);
            let t = tag(&mut s, o);
            assert_eq!(area(&mut s, t), shown, "INSUNITS {units}");
        }
    }
    // No unit named: the drawing's own system. No unit at all: square drawing units.
    for (units, w, h, shown) in [(6, 5.0, 4.0, "20.00"), (2, 20.0, 10.0, "200.00"), (1, 240.0, 120.0, "200.00"), (0, 5.0, 4.0, "20.00")] {
        let mut d = studio(units, &[("AREA", "0.00")], Vec::new());
        let o = rect(&mut d, 0.0, 0.0, w, h);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(area(&mut s, t), shown, "INSUNITS {units}");
    }
}

#[test]
fn l_shapes_curved_walls_and_rotated_plans() {
    let mut d = plain();
    let corners = [(0.0, 0.0), (5000.0, 0.0), (5000.0, 3000.0), (3000.0, 3000.0), (3000.0, 4000.0), (0.0, 4000.0)];
    let l = outline(&mut d, &corners.map(|(x, y)| (x, y, 0.0)), true);
    // The right wall is a half circle of radius 2 m, outwards: 20 + 2π.
    let bay = outline(&mut d, &[(10_000.0, 0.0, 0.0), (15_000.0, 0.0, 1.0), (15_000.0, 4000.0, 0.0), (10_000.0, 4000.0, 0.0)], true);
    let mut s = open(d);
    let (a, b) = (tag(&mut s, l), tag(&mut s, bay));
    assert_eq!(areas(&mut s), ["18.00 m²", "26.28 m²"]);
    run(&mut s, "rotate", json!({ "handles": [l.hex(), a.hex(), bay.hex(), b.hex()], "base": [0, 0], "angle": 33 }));
    assert_eq!(areas(&mut s), ["18.00 m²", "26.28 m²"]);
}

#[test]
fn each_label_has_its_own_outline() {
    let mut d = plain();
    let a = room(&mut d, 0.0, 0.0);
    let next_door = rect(&mut d, 5000.0, 0.0, 3000.0, 4000.0);
    let inside = rect(&mut d, 1000.0, 1000.0, 1000.0, 2000.0);
    let mut s = open(d);
    [a, a, next_door, inside].into_iter().for_each(|o| _ = tag(&mut s, o));
    assert_eq!(areas(&mut s), ["20.00 m²", "20.00 m²", "12.00 m²", "2.00 m²"]);
    // The shared wall moves: the rooms on both sides change, the one inside does not.
    widen(&mut s, 0.0, 0.0);
    assert_eq!(areas(&mut s), ["24.00 m²", "24.00 m²", "8.00 m²", "2.00 m²"]);
}

#[test]
fn a_wrong_pick_is_refused_with_the_reason() {
    let mut d = plain();
    add_block(&mut d, "DOOR", &[], vec![fixed("D1")]);
    add_block(&mut d, "HIDDEN", &[], vec![EntityKind::AttDef(Attrib { invisible: true, ..attdef(0.0, "AREA", "0.00") })]);
    add_block(&mut d, "TWICE", &[("AREA", "0.00"), ("area", "0.00")], Vec::new());
    let good = room(&mut d, 0.0, 0.0);
    let gap = outline(&mut d, &[(0.0, 0.0, 0.0), (5000.0, 0.0, 0.0), (5000.0, 4000.0, 0.0)], false);
    let bow = outline(&mut d, &[(0.0, 0.0, 0.0), (5000.0, 4000.0, 0.0), (5000.0, 0.0, 0.0), (0.0, 4000.0, 0.0)], true);
    let words = d.new_handle();
    d.model.push(Entity::new(words, fixed("ROOM")));
    let mut s = open(d);
    let circle = handle(&run(&mut s, "circle", json!({ "center": [0, 0], "radius": 1000 })));
    run(&mut s, "layout.set", json!({ "name": "Layout1" }));
    let e = refusal(&mut s, json!({ "block": "TAG", "outline": good.hex(), "at": [0, 0] }));
    assert!(e.contains("space"), "the outline is in model space, the label would be on the layout: {e}");
    run(&mut s, "layout.set", json!({ "name": "Model" }));
    for (p, reason) in [
        (json!({ "block": "TAG", "outline": gap.hex() }), "not closed"),
        (json!({ "block": "TAG", "outline": bow.hex() }), "crosses itself"),
        (json!({ "block": "TAG", "outline": words.hex() }), "polyline"),
        (json!({ "block": "TAG", "outline": circle.hex() }), "polyline"),
        (json!({ "block": "TAG", "outline": "FFFFF" }), "outline"),
        (json!({ "block": "TAG" }), "outline"),
        (json!({ "outline": good.hex() }), "block"),
        (json!({ "block": "NOPE", "outline": good.hex() }), "NOPE"),
        (json!({ "block": "DOOR", "outline": good.hex() }), "attribute"),
        (json!({ "block": "HIDDEN", "outline": good.hex() }), "visible"),
        (json!({ "block": "TWICE", "outline": good.hex() }), "only"),
        (json!({ "block": "TAG", "outline": good.hex(), "areaTag": "SIZE" }), "SIZE"),
        (json!({ "block": "TAG", "outline": good.hex(), "unit": "acres" }), "unit"),
        (json!({ "block": "TAG", "outline": good.hex(), "unit": "ft2" }), "m²"),
        (json!({ "block": "TAG", "outline": good.hex(), "scale": 0 }), "scale"),
        (json!({ "block": "TAG", "outline": good.hex(), "at": "here" }), "at"),
    ] {
        let e = refusal(&mut s, p.clone());
        assert!(e.contains(reason), "{p}: {e}");
    }
    // Inside the Block Editor and while a block is edited in place.
    let t = tag(&mut s, good);
    run(&mut s, "bedit", json!({ "name": "DOOR" }));
    assert!(s.execute("roomtag", &json!({ "block": "TAG", "outline": good.hex() })).unwrap_err().to_string().contains("Block Editor"));
    run(&mut s, "bclose", json!({}));
    run(&mut s, "refedit", json!({ "handle": t.hex() }));
    assert!(s.execute("roomtag", &json!({ "block": "TAG", "outline": good.hex() })).unwrap_err().to_string().contains("in place"));
    run(&mut s, "refclose", json!({ "option": "discard" }));
    assert_eq!(area(&mut s, t), "20.00 m²");
}

#[test]
fn samples_that_are_refused_and_samples_that_work() {
    for sample in ["1,250 SF", "1,250.00 SF", "1.250,00 m²", "0.00 / 0.00", "1.250 m²", ".00 m²"] {
        let mut d = studio(4, &[("AREA", sample)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        refusal(&mut s, json!({ "block": "TAG", "outline": o.hex() }));
        let e = refusal(&mut s, json!({ "block": "TAG", "outline": o.hex(), "areaTag": "AREA" }));
        assert!(e.contains("0 or 0.00"), "{sample:?}: {e}");
    }
    for (sample, shown) in [
        ("0.00m²", "20.00m²"),
        ("0.00 m%%178", "20.00 m²"),
        ("XX.XX m²", "20.00 m²"),
        ("XX.XX SF", "215.28 SF"),
        ("AREA", "20.00"),
        ("A1 0.0 m2", "A1 20.0 m2"),
        ("AREA....0.00", "AREA....20.00"),
    ] {
        let mut d = studio(4, &[("AREA", sample)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(area(&mut s, t), shown, "sample {sample:?}");
    }
}

#[test]
fn the_number_is_in_the_unit_printed_beside_it() {
    // In a millimetre drawing.
    for label in
        ["SQ.FT", "SFT", "SQ FOOT", "SQ FEET", "SQUARE FEET", "SQUARE FOOT", "ft^2", "ft2", "ft²", "S.F.", "AREA.....SF", "(sqft)", "ft%%178"]
    {
        let mut d = studio(4, &[("AREA", "0.00")], vec![fixed(label)]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(area(&mut s, t), "215.28", "{label:?}");
    }
    // In a drawing in feet.
    let stacked = |contents: &str| EntityKind::MText(mtext(contents));
    for label in [
        fixed("square metres"),
        fixed("SQ.M."),
        fixed("sqm"),
        fixed("m^2"),
        fixed("m%%178"),
        stacked("m\\S2^ ;"),
        stacked("{\\fArial;m\\H0.7x;\\S2^ ;}"),
        stacked("AREA\\Psq m"),
    ] {
        let mut d = studio(2, &[("AREA", "0.00")], vec![label.clone()]);
        let o = rect(&mut d, 0.0, 0.0, 5000.0 / 304.8, 4000.0 / 304.8);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(area(&mut s, t), "20.00", "{label:?}");
    }
}

#[test]
fn a_label_naming_both_units_needs_an_answer_and_units_can_be_corrected() {
    let mut d = studio(4, &[("AREA", "0.00")], vec![fixed("m² / SQ.FT")]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let e = refusal(&mut s, json!({ "block": "TAG", "outline": o.hex() }));
    assert!(e.contains("both m² and ft²") && e.contains("`unit`"), "{e}");
    let t = handle(&run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "unit": "ft2" })));
    assert_eq!(area(&mut s, t), "215.28");
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "258.33", "the answer is kept");
    // The drawing was in centimetres all along.
    run(&mut s, "units", json!({ "insunits": 5 }));
    assert_eq!(area(&mut s, t), "25833.39");
    // A label whose unit becomes unclear later.
    let (mut s, _, t) = tagged();
    run(&mut s, "battman", json!({ "name": "TAG", "action": "edit", "tag": "AREA", "default": "0.00 m² ft²" }));
    assert_eq!(area(&mut s, t), UNKNOWN);
    assert!(said(&s, "both m² and ft²"), "{:?}", s.log);
}

#[test]
fn a_named_unit_needs_the_drawings_unit() {
    let mut d = studio(0, &[("AREA", "0.00 m²")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let e = refusal(&mut s, json!({ "block": "TAG", "outline": o.hex() }));
    assert!(e.contains("UNITS"), "{e}");
    run(&mut s, "units", json!({ "insunits": 4 }));
    let t = tag(&mut s, o);
    assert_eq!(area(&mut s, t), "20.00 m²");
    run(&mut s, "units", json!({ "insunits": 0 }));
    assert_eq!(area(&mut s, t), UNKNOWN);
    assert!(said(&s, "UNITS"), "{:?}", s.log);
    run(&mut s, "units", json!({ "insunits": 4 }));
    assert_eq!(area(&mut s, t), "20.00 m²");
}

#[test]
fn an_outline_closed_by_clicking_its_first_corner() {
    for closed in [false, true] {
        let mut d = plain();
        let corners = [(0.0, 0.0), (5000.0, 0.0), (5000.0, 4000.0), (0.0, 4000.0), (0.0, 0.0)];
        let o = outline(&mut d, &corners.map(|(x, y)| (x, y, 0.0)), closed);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(area(&mut s, t), "20.00 m²", "closed: {closed}");
        if !closed {
            run(&mut s, "grip.stretch", json!({ "handle": o.hex(), "index": 8, "to": [0, 500] }));
            assert_eq!(area(&mut s, t), UNKNOWN, "the ends are apart");
            assert!(said(&s, "not closed"), "{:?}", s.log);
        }
    }
}

#[test]
fn outlines_whose_area_cannot_be_trusted() {
    let mut d = plain();
    // The right wall bulges in so far that it dips through the bottom wall beside it.
    let dips = outline(&mut d, &[(0.0, 0.0, 0.0), (5000.0, 0.0, -1.2), (5000.0, 4000.0, 0.0), (0.0, 4000.0, 0.0)], true);
    let flat = outline(&mut d, &[(0.0, 0.0, 0.0), (5000.0, 0.0, 0.0), (9000.0, 0.0, 0.0)], true);
    let ring: Vec<(f64, f64, f64)> =
        (0..4001).map(|i| f64::from(i) * std::f64::consts::TAU / 4001.0).map(|a| (1e5 * a.cos(), 1e5 * a.sin(), 0.0)).collect();
    let dense = outline(&mut d, &ring, true);
    let o = room(&mut d, 500_000.0, 0.0);
    let mut s = open(d);
    for (o, reason) in [(dips, "crosses itself"), (flat, "no area"), (dense, "4,000")] {
        let e = refusal(&mut s, json!({ "block": "TAG", "outline": o.hex(), "at": [0, 0] }));
        assert!(e.contains(reason), "{e}");
    }
    let t = tag(&mut s, o);
    run(&mut s, "stretch", json!({ "window": [[499_000, 3500], [506_000, 4500]], "delta": [0, -4000] }));
    assert_eq!(area(&mut s, t), UNKNOWN, "flattened to a line");
    assert!(said(&s, "no area"), "{:?}", s.log);
}

#[test]
fn the_named_field_is_used_and_the_other_reported() {
    let mut d = studio(4, &[("NET_AREA", "0.00 m²"), ("GROSS_AREA", "0.00 m²")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let e = refusal(&mut s, json!({ "block": "TAG", "outline": o.hex() }));
    assert!(e.contains("areaTag") && e.contains("NET_AREA") && e.contains("GROSS_AREA"), "{e}");
    let r = run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "areaTag": "net_area", "attribs": { "GROSS_AREA": "22.50 m²" } }));
    let t = handle(&r);
    assert_eq!(r["area"], "20.00 m²");
    widen(&mut s, 0.0, 0.0);
    assert_eq!((field(&s, t, "NET_AREA"), field(&s, t, "GROSS_AREA")), ("24.00 m²".into(), "22.50 m²".into()));
    assert!(said(&s, "GROSS_AREA"), "{:?}", s.log);
}

#[test]
fn a_round_room_of_two_arcs() {
    let mut d = plain();
    let o = outline(&mut d, &[(0.0, 0.0, 1.0), (2000.0, 0.0, 1.0)], true);
    let mut s = open(d);
    let t = tag(&mut s, o);
    assert_eq!(area(&mut s, t), "3.14 m²");
}

#[test]
fn the_unit_in_a_field_of_its_own_or_in_a_heading() {
    for (other, default, value) in [("UNIT", "SF", "m²"), ("UNIT", "S.F.", "M2"), ("HEADING", "NET AREA (SF)", "NET AREA (m²)")] {
        let mut d = studio(4, &[(other, default), ("AREA", "0.00")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(area(&mut s, t), "215.28");
        run(&mut s, "attedit", json!({ "handle": t.hex(), "values": { other: value } }));
        assert_eq!(area(&mut s, t), "20.00", "the number follows the printed unit");
    }
    // A unit field that is blank in the block, then renamed with its references.
    let mut d = studio(4, &[("UNIT", ""), ("AREA", "0.00")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let r = run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "attribs": { "UNIT": "SQ FT" } }));
    assert_eq!(r["area"], "215.28", "the answer is the area as placed");
    let t = handle(&r);
    run(&mut s, "battman", json!({ "name": "TAG", "action": "edit", "tag": "UNIT", "newTag": "UOM" }));
    assert_eq!((area(&mut s, t), field(&s, t, "UOM")), ("215.28".into(), "SQ FT".into()));
    undo(&mut s);
    assert_eq!((area(&mut s, t), field(&s, t, "UNIT")), ("215.28".into(), "SQ FT".into()));
    // Short codes are units under a tag for units.
    for (insunits, mm, code, shown) in [(4, 1.0, "FT2", "215.28"), (4, 1.0, "SF", "215.28"), (1, 25.4, "M2", "20.00")] {
        let mut d = studio(insunits, &[("UOM", ""), ("AREA", "0.00")], Vec::new());
        let o = rect(&mut d, 0.0, 0.0, 5000.0 / mm, 4000.0 / mm);
        let mut s = open(d);
        let r = run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "attribs": { "UOM": code } }));
        assert_eq!(r["area"], shown, "{code}");
    }
    // A heading typed on one label only, over a default that names no unit.
    for typed in ["Net area SF", "NET (SF)", "NET1 (SF)", "NET%%u (ft%%178)"] {
        let mut d = studio(4, &[("HEADING", "NET"), ("AREA", "0.00")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "attribs": { "HEADING": typed } })));
        assert_eq!(area(&mut s, t), "215.28", "{typed:?}");
    }
}

#[test]
fn a_room_numbered_m2_or_a_floor_named_sf_is_not_a_unit() {
    for (tag, default, value) in [("LEVEL", "GF", "SF"), ("LEVEL", "GF", "S.F."), ("FINISH", "", "FT2"), ("FINISH", "FT1", "FT2")] {
        let mut d = studio(4, &[(tag, default), ("AREA", "0.00")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let r = run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "attribs": { tag: value } }));
        assert_eq!(r["area"], "20.00", "{tag} {value}");
    }
    for (insunits, mm, other) in [(1, 25.4, None), (1, 25.4, Some("ft²")), (4, 1.0, Some("SQ.FT"))] {
        let mut d = studio(insunits, &[("NUMBER", "0"), ("AREA", "0.00")], other.map(fixed).into_iter().collect());
        let o = rect(&mut d, 0.0, 0.0, 5000.0 / mm, 4000.0 / mm);
        let mut s = open(d);
        for number in ["M1", "M2", "M3"] {
            let t = handle(&run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "attribs": { "NUMBER": number } })));
            assert_eq!((area(&mut s, t), field(&s, t, "NUMBER")), ("215.28".into(), number.into()));
        }
    }
}

#[test]
fn a_zone_name_in_area_is_not_overwritten_unasked() {
    for zone in ["ZONE A", "ZONE 1"] {
        let mut d = studio(4, &[("AREA", zone), ("SQM", "0.00")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let e = refusal(&mut s, json!({ "block": "TAG", "outline": o.hex() }));
        assert!(e.contains("areaTag") && e.contains("SQM"), "{e}");
        let t = handle(&run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "areaTag": "SQM" })));
        widen(&mut s, 0.0, 0.0);
        assert_eq!((field(&s, t, "AREA"), field(&s, t, "SQM")), (zone.into(), "24.00".into()));
    }
    // Asked whenever another field could be the area; the one chosen keeps its own unit.
    for (sample, other, default, chosen, shown) in [
        ("0.00", "AREA_SF", "0.00 SF", "AREA", "20.00"),
        ("0.00", "AREA_SF", "0.00 SF", "AREA_SF", "215.28 SF"),
        ("0.00", "ALT", "(0.00 SF)", "AREA", "20.00"),
        ("ZONE A", "SQM", "XX.XX m²", "SQM", "20.00 m²"),
        ("", "SQM", "XX.XX m²", "SQM", "20.00 m²"),
    ] {
        let mut d = studio(4, &[("AREA", sample), (other, default)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let e = refusal(&mut s, json!({ "block": "TAG", "outline": o.hex() }));
        assert!(e.contains("areaTag") && e.contains(other), "{e}");
        let r = run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "areaTag": chosen }));
        assert_eq!(r["area"], shown, "{chosen} of {sample:?} and {default:?}");
        let (kept, was) = if chosen == "AREA" { (other, default) } else { ("AREA", sample) };
        assert_eq!(field(&s, handle(&r), kept), was);
    }
    // A room number is no area.
    let mut d = studio(4, &[("AREA", "XX.XX m²"), ("NUMBER", "101")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    assert_eq!((area(&mut s, t), field(&s, t, "NUMBER")), ("20.00 m²".into(), "101".into()));
}

#[test]
fn the_reference_is_placed_as_insert_places_it() {
    let mut d = plain();
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let r = run(
        &mut s,
        "roomtag",
        json!({ "block": "tag", "outline": o.hex(), "at": [100, 200], "scale": 2, "rotation": 90, "attribs": { "NAME": "غرفة نوم", "SIZE": "x" } }),
    );
    assert_eq!((&r["area"], &r["unknownTags"]), (&json!("20.00 m²"), &json!(["SIZE"])));
    let h = handle(&r);
    let i = reference(&s, h);
    assert_eq!((i.insert, i.scale.x, i.block.as_str()), (Vec3::new(100.0, 200.0, 0.0), 2.0, "TAG"));
    assert!((i.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert_eq!(field(&s, h, "NAME"), "غرفة نوم");
    // Without a point it goes to the middle of the room.
    let h = tag(&mut s, o);
    assert!(reference(&s, h).insert.xy().dist(Vec2::new(2500.0, 2000.0)) < 1e-6);
}

#[test]
fn roomtag_warns_only_for_line_breaks_left_in_the_label() {
    let mut d = plain();
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let r = run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "attribs": { "area": "old\narea", "NAME": "West\nhall" } }));
    assert_eq!(field(&s, handle(&r), "AREA"), r["area"]);
    assert_eq!(field(&s, handle(&r), "NAME"), "West\nhall");
    assert!(r["warnings"][0].as_str().is_some_and(|w| w.ends_with(": NAME")), "{r}");
}

#[test]
fn a_line_break_in_the_area_default_keeps_both_warnings() {
    for sep in ["\n", "\r"] {
        let mut d = studio(4, &[("AREA", &format!("0.00{sep}m²"))], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let placed = run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "attribs": { "AREA": "old\narea" } }));
        let h = handle(&placed);
        let edit = || json!({ "handle": h.hex(), "values": { "area": "old\narea" } });
        let edited = run(&mut s, "attedit", edit());
        assert_eq!(field(&s, h, "AREA"), format!("20.00{sep}m²"));
        erase(&mut s, o);
        let missing = run(&mut s, "attedit", edit());
        assert_eq!(field(&s, h, "AREA"), UNKNOWN);
        for r in [&placed, &edited, &missing] {
            assert!(r["warnings"][0].as_str().is_some_and(|w| w.ends_with(": AREA")), "{placed} {edited} {missing}");
        }
    }
}

// ---------------- editing the outline ----------------

#[test]
fn outline_and_label_edited_together_in_one_undo_step() {
    let edits: [(&str, Value, &str); 5] = [
        ("stretch", json!({ "window": [[4500, -500], [5500, 4500]], "delta": [1000, 0] }), "24.00 m²"),
        ("move", json!({ "delta": [7000, 3000] }), "20.00 m²"),
        ("rotate", json!({ "base": [0, 0], "angle": 90 }), "20.00 m²"),
        ("mirror", json!({ "p1": [6000, 0], "p2": [6000, 1000], "erase": true }), "20.00 m²"),
        ("scale", json!({ "base": [0, 0], "factor": 2 }), "80.00 m²"),
    ];
    for (cmd, mut p, shown) in edits {
        let (mut s, o, t) = tagged();
        if cmd != "stretch" {
            p["handles"] = json!([o.hex(), t.hex()]);
        }
        let before = s.doc().unwrap().clone();
        run(&mut s, cmd, p);
        assert_eq!(areas(&mut s), [shown], "{cmd}");
        let after = s.doc().unwrap().clone();
        undo(&mut s);
        assert!(s.doc().unwrap() == &before, "one undo takes back {cmd} and the area");
        assert_eq!(areas(&mut s), ["20.00 m²"]);
        run(&mut s, "redo", json!({}));
        assert!(s.doc().unwrap() == &after, "{cmd}");
        assert_eq!(areas(&mut s), [shown], "{cmd}");
        undo(&mut s);
        undo(&mut s);
        assert!(labels(&s).is_empty(), "and the next one the label");
    }
}

#[test]
fn one_corner_moved_added_or_removed() {
    let (mut s, o, t) = tagged();
    // Corners and edge middles take turns: the third corner is grip 4.
    run(&mut s, "grip.stretch", json!({ "handle": o.hex(), "index": 4, "to": [5000, 6000] }));
    assert_eq!(area(&mut s, t), "25.00 m²");
    undo(&mut s);
    run(&mut s, "grip.option", json!({ "handle": o.hex(), "index": 4, "option": "removeVertex" }));
    assert_eq!(area(&mut s, t), "10.00 m²");
    undo(&mut s);
    assert_eq!(area(&mut s, t), "20.00 m²");
    run(&mut s, "pedit", json!({ "handle": o.hex(), "option": "vertex", "action": "insert", "index": 1, "to": [6000, 2000] }));
    assert_eq!(area(&mut s, t), "22.00 m²");
}

#[test]
fn a_label_moved_out_of_its_room_still_measures_it() {
    let mut d = plain();
    let o = room(&mut d, 0.0, 0.0);
    room(&mut d, 20_000.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    run(&mut s, "move", json!({ "handles": [t.hex()], "delta": [20_000, 0] }));
    assert_eq!(area(&mut s, t), "20.00 m²");
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24.00 m²");
    widen(&mut s, 20_000.0, 0.0);
    assert_eq!(area(&mut s, t), "24.00 m²", "the room it sits in is not its room");
}

#[test]
fn an_outline_that_is_gone_or_open() {
    for (cmd, mut p, reason) in [
        ("erase", json!({}), "run ROOMTAG again"),
        ("explode", json!({}), "run ROOMTAG again"),
        ("pedit", json!({ "option": "open" }), "not closed"),
        ("break", json!({ "p1": [1000, 0], "p2": [2000, 0] }), "not closed"),
    ] {
        let (mut s, o, t) = tagged();
        if matches!(cmd, "erase" | "explode") {
            p["handles"] = json!([o.hex()]);
        } else {
            p["handle"] = json!(o.hex());
        }
        run(&mut s, cmd, p);
        assert_eq!(area(&mut s, t), UNKNOWN, "{cmd}");
        assert!(said(&s, reason), "{cmd}: {:?}", s.log);
        let lines = s.log.len();
        run(&mut s, "line", json!({ "points": [[0, 0], [1, 1]] }));
        assert!(!s.log.iter().skip(lines).any(|l| l.contains("room label")), "said once, not after every command");
        undo(&mut s);
        undo(&mut s);
        assert_eq!(area(&mut s, t), "20.00 m²", "{cmd} undone");
    }
}

#[test]
fn undo_and_oops_bring_the_area_back_and_a_new_outline_does_not() {
    let (mut s, o, t) = tagged();
    erase(&mut s, o);
    undo(&mut s);
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24.00 m²");
    erase(&mut s, o);
    run(&mut s, "oops", json!({}));
    assert_eq!(area(&mut s, t), "24.00 m²");
    erase(&mut s, o);
    run(&mut s, "rectang", json!({ "p1": [0, 0], "p2": [5000, 4000] }));
    assert_eq!(area(&mut s, t), UNKNOWN, "an outline drawn again is another outline");
    assert!(said(&s, "run ROOMTAG again"), "{:?}", s.log);
}

#[test]
fn fillet_trim_and_pedit() {
    let (mut s, o, t) = tagged();
    run(&mut s, "fillet", json!({ "handle": o.hex(), "polyline": true, "radius": 500 }));
    // Four corners lose (4 - π) r² between them.
    assert_eq!(area(&mut s, t), "19.79 m²");
    run(&mut s, "pedit", json!({ "handle": o.hex(), "option": "width", "width": 100 }));
    assert_eq!(area(&mut s, t), "19.79 m²", "the width changes nothing");

    let (mut s, o, t) = tagged();
    run(&mut s, "line", json!({ "points": [[1000, -500], [1000, 500]] }));
    run(&mut s, "line", json!({ "points": [[2000, -500], [2000, 500]] }));
    run(&mut s, "trim", json!({ "handle": o.hex(), "pick": [1500, 0] }));
    assert_eq!(area(&mut s, t), UNKNOWN, "trimmed open");
    let gap = handle(&run(&mut s, "pline", json!({ "vertices": [[1000, 0], [2000, 0]] })));
    run(&mut s, "pedit", json!({ "handle": o.hex(), "option": "join", "handles2": [gap.hex()] }));
    assert_eq!(area(&mut s, t), "20.00 m²", "joined up again");
}

#[test]
fn attedit_does_not_warn_about_a_line_break_the_linked_area_replaces() {
    let (mut s, _, t) = tagged();
    let before = field(&s, t, "AREA");
    let r = run(&mut s, "attedit", json!({ "handle": t.hex(), "values": { "area": "old\narea" } }));
    assert_eq!(field(&s, t, "AREA"), before);
    assert!(r["warnings"].is_null(), "{r}");
}

#[test]
fn a_typed_area_is_put_back_and_other_fields_are_kept() {
    let (mut s, _, t) = tagged();
    run(&mut s, "attedit", json!({ "handle": t.hex(), "values": { "AREA": "99 m²", "NAME": "KITCHEN" } }));
    assert_eq!((area(&mut s, t), field(&s, t, "NAME")), ("20.00 m²".into(), "KITCHEN".into()));
}

#[test]
fn a_tag_renamed_without_sync_keeps_the_value_on_a_locked_label() {
    let mut d = plain();
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "attribs": { "NAME": "Kitchen" } })));
    run(&mut s, "layer.new", json!({ "name": "KEEP" }));
    run(&mut s, "properties.set", json!({ "handles": [t.hex()], "layer": "KEEP" }));
    run(&mut s, "layer.set", json!({ "name": "KEEP", "locked": true }));
    run(&mut s, "battman", json!({ "name": "TAG", "action": "edit", "tag": "NAME", "newTag": "TITLE", "sync": false }));
    run(&mut s, "layer.set", json!({ "name": "KEEP", "locked": false }));
    run(&mut s, "attsync", json!({ "name": "TAG" }));
    assert_eq!(field(&s, t, "TITLE"), "Kitchen");
}

#[test]
fn layers_do_not_stop_the_area() {
    for state in [json!({ "locked": true }), json!({ "frozen": true }), json!({ "on": false }), json!({ "plot": false })] {
        for layered in ["outline", "label"] {
            let (mut s, o, t) = tagged();
            run(&mut s, "layer.new", json!({ "name": "WALLS" }));
            let h = if layered == "outline" { o } else { t };
            run(&mut s, "properties.set", json!({ "handles": [h.hex()], "layer": "WALLS" }));
            let mut p = state.clone();
            p["name"] = json!("WALLS");
            run(&mut s, "layer.set", p);
            run(&mut s, "units", json!({ "insunits": 5 }));
            assert_eq!(area(&mut s, t), "2000.00 m²", "{layered} on a layer {state}");
            if layered == "label" {
                run(&mut s, "grip.stretch", json!({ "handle": o.hex(), "index": 4, "to": [5000, 6000] }));
                assert_eq!(area(&mut s, t), "2500.00 m²", "{layered} on a layer {state}");
            }
        }
    }
}

// ---------------- copies ----------------

/// Each copy of room and label measures its own outline: the first room is scaled, then the last.
fn each_its_own(s: &mut Session, n: usize) {
    let rooms = polylines(s);
    assert_eq!((rooms.len(), areas(s)), (n, vec!["20.00 m²".to_string(); n]));
    for i in [0, n - 1] {
        double(s, rooms[i]);
        let mut want = vec!["20.00 m²"; n];
        want[i] = "80.00 m²";
        assert_eq!(areas(s), want);
        undo(s);
    }
}

#[test]
fn copies_of_a_room_with_its_label() {
    for (cmd, mut p, n) in [
        ("copy", json!({ "delta": [0, 9000] }), 2),
        ("copy", json!({ "delta": [0, 9000], "count": 3 }), 4),
        ("copy", json!({ "delta": [100, 100] }), 2),
        ("mirror", json!({ "p1": [6000, 0], "p2": [6000, 1000] }), 2),
        ("arrayrect", json!({ "rows": 2, "cols": 2, "rowSpacing": 9000, "colSpacing": 9000, "associative": false }), 4),
        ("rotate", json!({ "base": [0, 0], "angle": 90, "copy": true }), 2),
    ] {
        let (mut s, o, t) = tagged();
        // The label first: the order objects are picked in does not matter.
        p["handles"] = json!([t.hex(), o.hex()]);
        run(&mut s, cmd, p);
        each_its_own(&mut s, n);
    }
}

#[test]
fn a_label_copied_alone() {
    for grip in [false, true] {
        let (mut s, _, t) = tagged();
        if grip {
            run(
                &mut s,
                "grip.move",
                json!({ "handles": [t.hex()], "index": 0, "baseHandle": t.hex(), "to": [2000, 9000], "mode": "move", "copy": true }),
            );
        } else {
            run(&mut s, "copy", json!({ "handles": [t.hex()], "delta": [0, 9000] }));
        }
        assert_eq!(areas(&mut s), ["20.00 m²", UNKNOWN]);
        assert!(said(&s, "copied without its outline"), "{:?}", s.log);
        widen(&mut s, 0.0, 0.0);
        assert_eq!(areas(&mut s), ["24.00 m²", UNKNOWN]);
    }
}

fn distinct_label_definitions() -> (Session, Handle, Handle) {
    let mut d = studio(4, &[("AREA", "0.00")], vec![]);
    add_block(&mut d, "tag", &[("AREA", "0.00"), ("NOTE", "DESC")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"tag","outline":o.hex(),"areaTag":"AREA","attribs":{"NOTE":"VIP"}})));
    assert_eq!(field(&s, t, "NOTE"), "VIP");
    (s, o, t)
}

#[test]
fn mixed_case_replace_purges_only_the_replaced_definition() {
    let (mut s, _, t) = distinct_label_definitions();
    add_block(s.doc_mut().unwrap(), "NEW", &[("AREA", "0.00"), ("NOTE", "DESC")], vec![]);
    let result = run(&mut s, "blockreplace", json!({"block":"tag","with":"NEW","purge":true}));
    assert_eq!(result["purged"], true);
    assert_eq!(result["block"], "tag");
    let blocks = &s.doc().unwrap().blocks;
    assert!(blocks.contains_key("TAG") && !blocks.contains_key("tag"));
    assert_eq!(field(&s, t, "NOTE"), "VIP");
    assert_eq!(field(&s, t, "AREA"), "20.00");
}

#[test]
fn blockreplace_keeps_a_definition_named_by_a_case_variant() {
    let (mut s, _, _) = distinct_label_definitions();
    add_block(s.doc_mut().unwrap(), "NEW", &[("AREA", "0.00"), ("NOTE", "DESC")], vec![]);
    run(&mut s, "bedit", json!({"name":"TAG"}));
    run(&mut s, "mleader", json!({"points":[[0,0],[10,5]],"block":"tag"}));
    run(&mut s, "bclose", json!({}));
    let result = run(&mut s, "blockreplace", json!({"block":"tag","with":"NEW","purge":true}));
    assert_eq!(result["replaced"], 1);
    assert_eq!(result["purged"], false);
    assert!(s.doc().unwrap().blocks.contains_key("tag"));
}

#[test]
fn recovery_keeps_edits_that_block_save_refuses() {
    let (mut s, _, t) = distinct_label_definitions();
    run(&mut s, "bedit", json!({"name":"tag"}));
    let note = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "NOTE")).unwrap().handle;
    run(&mut s, "erase", json!({"handles":[note.hex()]}));
    let before = s.state().unwrap().doc.clone();
    let host = s.state().unwrap().drawing().clone();
    for cmd in ["bsave", "bclose"] {
        let err = s.execute(cmd, &json!({})).unwrap_err();
        assert!(err.to_string().contains("NOTE"), "{cmd}: {err}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        assert!(Arc::ptr_eq(&host, s.state().unwrap().drawing()));
    }
    let recovered = s.state().unwrap().recovery_drawing().unwrap();
    assert!(recovered.block("tag").unwrap().entities.get(note).is_none());
    assert!(host.block("tag").unwrap().entities.get(note).is_some());
    run(&mut s, "bclose", json!({"save":false}));
    assert_eq!(field(&s, t, "NOTE"), "VIP");
}

#[test]
fn battman_checks_the_host_label_only_for_its_own_table_entry() {
    let mut d = studio(4, &[("AREA", "0.00"), ("AUX", "")], vec![]);
    add_block(&mut d, "tag", &[("AREA", "0.00"), ("NOTE", "")], vec![]);
    add_block(&mut d, "OTHER", &[], vec![]);
    Arc::make_mut(d.blocks.get_mut("TAG").unwrap()).name = "tag".into();
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let label = handle(&run(&mut s, "roomtag", json!({"block":"tag","outline":o.hex(),"attribs":{"NOTE":"VIP"}})));
    run(&mut s, "bedit", json!({"name":"OTHER"}));
    run(&mut s, "battman", json!({"name":"TAG","action":"remove","tag":"AUX"}));
    assert!(s.execute("battman", &json!({"name":"tag","action":"remove","tag":"NOTE"})).is_err());
    run(&mut s, "bclose", json!({"save":true}));
    assert_eq!(field(&s, label, "NOTE"), "VIP");
}

#[test]
fn battman_protects_a_host_note_after_a_case_only_block_rename() {
    let mut d = studio(4, &[("AREA", "0.00"), ("NOTE", "DESC")], vec![]);
    add_block(&mut d, "OTHER", &[], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let label = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"NOTE":"VIP"}})));
    run(&mut s, "bedit", json!({"name":"OTHER"}));
    run(&mut s, "rename", json!({"table":"block","from":"TAG","to":"Tag"}));
    let before = s.state().unwrap().doc.clone();
    let err = s.execute("battman", &json!({"name":"Tag","action":"remove","tag":"NOTE"})).unwrap_err();
    assert!(err.to_string().contains("NOTE"), "{err}");
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    run(&mut s, "bsave", json!({}));
    run(&mut s, "bclose", json!({}));
    assert_eq!(field(&s, label, "NOTE"), "VIP");
}

#[test]
fn bsave_checks_the_resolved_definition_and_recovery_keeps_the_edit() {
    let mut d = studio(4, &[("AREA", "0.00"), ("NOTE", "DESC")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let label = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"NOTE":"VIP"}})));
    run(&mut s, "bedit", json!({"name":"TAG"}));
    run(&mut s, "rename", json!({"table":"block","from":"TAG","to":"Tag"}));
    let note = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "NOTE")).unwrap().handle;
    run(&mut s, "erase", json!({"handles":[note.hex()]}));
    let err = s.execute("bsave", &json!({})).unwrap_err();
    assert!(err.to_string().contains("NOTE"), "{err}");
    let recovered = s.state().unwrap().recovery_drawing().unwrap();
    assert!(!recovered.blocks.contains_key("TAG"));
    assert!(recovered.block("Tag").unwrap().entities.get(note).is_none());
    run(&mut s, "bclose", json!({"save":false}));
    assert_eq!(field(&s, label, "NOTE"), "VIP");
}

#[test]
fn mixed_case_distinct_definitions_keep_note_during_sync() {
    let (mut s, _, t) = distinct_label_definitions();
    for name in ["TAG", "tag"] {
        run(&mut s, "attsync", json!({"name":name}));
        assert_eq!(field(&s, t, "NOTE"), "VIP");
    }
}

#[test]
fn mixed_case_battman_changes_only_the_selected_definition() {
    let (mut s, _, t) = distinct_label_definitions();
    run(&mut s, "battman", json!({"name":"tag","action":"edit","tag":"NOTE","newTag":"COMMENT"}));
    assert_eq!(field(&s, t, "COMMENT"), "VIP");
    assert_eq!(s.doc().unwrap().block("TAG").unwrap().entities.len(), 1);
}

#[test]
fn mixed_case_battman_resolves_a_selected_reference() {
    let mut d = plain();
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"NAME":"VIP"}})));
    s.doc_mut()
        .unwrap()
        .modify_entity(t, |e| {
            if let EntityKind::Insert(ins) = &mut e.kind {
                ins.block = "tag".into();
            }
        })
        .unwrap();
    run(&mut s, "select", json!({"handles":[t.hex()]}));
    let entered = field(&s, t, "NAME");
    assert_ne!(entered, "ROOM");
    for input in ["BATTMAN", "Edit", "NAME", "Tag", "TITLE"] {
        s.cmdline(input).unwrap();
    }
    assert_eq!(field(&s, t, "TITLE"), entered);
}

#[test]
fn mixed_case_hidden_area_and_displaced_wrapper_are_refused_before_cut() {
    for nested in [false, true] {
        let (mut s, _, t) = distinct_label_definitions();
        let selected = if nested {
            run(&mut s, "block", json!({"name":"outer","handles":[t.hex()],"keep":"delete"}));
            let h = handle(&run(&mut s, "insert", json!({"name":"outer","at":[0,9000]})));
            add_block(s.doc_mut().unwrap(), "OUTER", &[], vec![fixed("other")]);
            h
        } else {
            let mut hidden = attdef(0.0, "AREA", "0.00");
            hidden.invisible = true;
            add_block(s.doc_mut().unwrap(), "TAG", &[("NOTE", "DESC")], vec![EntityKind::AttDef(hidden)]);
            t
        };
        let before = s.state().unwrap().doc.clone();
        assert!(s.execute("cutclip", &json!({"handles":[selected.hex()]})).is_err(), "nested={nested}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    }
}

#[test]
fn mixed_case_independent_definition_can_be_constant() {
    let (mut s, _, t) = distinct_label_definitions();
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","constant":true}));
    assert_eq!(field(&s, t, "NOTE"), "VIP");
    assert_eq!(field(&s, t, "AREA"), "20.00");
}

fn assert_room_label_wrapper_cut_refused(upper_first: bool) {
    let (mut s, outline, label) = tagged();
    run(&mut s, "block", json!({"name":"MID","handles":[label.hex()],"keep":"delete"}));
    let mid = handle(&run(&mut s, "insert", json!({"name":"MID","at":[0,9000]})));
    run(&mut s, "block", json!({"name":"outer","handles":[mid.hex()],"keep":"delete"}));
    add_block(s.doc_mut().unwrap(), "OUTER", &[], vec![fixed("other")]);
    let lower = handle(&run(&mut s, "insert", json!({"name":"outer","at":[0,9000]})));
    let upper = handle(&run(&mut s, "insert", json!({"name":"OUTER","at":[0,12000]})));
    run(&mut s, "copyclip", json!({"handles":[outline.hex()]}));
    let previous = clipboard::system_text(&s).unwrap();
    let before = s.state().unwrap().doc.clone();
    let handles = if upper_first { [upper, lower] } else { [lower, upper] }.map(Handle::hex);
    let err = s.execute("cutclip", &json!({"handles":handles})).unwrap_err();
    assert!(err.to_string().contains("differing only by case"), "{err}");
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    assert_eq!(clipboard::system_text(&s).as_deref(), Some(previous.as_str()));
}

#[test]
fn cut_checks_the_nested_label_when_lower_wrapper_is_selected_first() {
    assert_room_label_wrapper_cut_refused(false);
}

#[test]
fn cut_checks_the_nested_label_when_upper_wrapper_is_selected_first() {
    assert_room_label_wrapper_cut_refused(true);
}

fn case_only_redefinition() -> (Session, Handle) {
    let mut d = plain();
    add_block(&mut d, "tag", &[], vec![fixed("other")]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let label = tag(&mut s, o);
    (s, label)
}

fn assert_independent_redefinition(s: &mut Session, label: Handle, protected: &Arc<Block>) {
    let d = s.doc().unwrap();
    assert!(Arc::ptr_eq(protected, d.block("TAG").unwrap()), "the protected definition changed");
    assert!(d.block("tag").unwrap().entities.iter().any(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "AREA" && a.constant)));
    assert_eq!(area(s, label), "20.00 m²");
}

#[test]
fn block_redefines_only_the_exact_case_target() {
    let (mut s, label) = case_only_redefinition();
    let protected = s.doc().unwrap().block("TAG").unwrap().clone();
    let source = draw_constant_area(&mut s);
    run(&mut s, "block", json!({"name":"tag","handles":[source.hex()],"keep":"retain","annotative":true}));
    assert_independent_redefinition(&mut s, label, &protected);
    assert!(s.doc().unwrap().block("tag").unwrap().annotative);
}

#[test]
fn refclose_redefines_only_the_exact_case_target() {
    let (mut s, label) = case_only_redefinition();
    let protected = s.doc().unwrap().block("TAG").unwrap().clone();
    let source = draw_constant_area(&mut s);
    let reference = handle(&run(&mut s, "insert", json!({"name":"tag","at":[0,9000]})));
    run(&mut s, "refedit", json!({"handle":reference.hex()}));
    run(&mut s, "refset", json!({"add":[source.hex()]}));
    run(&mut s, "refclose", json!({}));
    assert_independent_redefinition(&mut s, label, &protected);
}

#[test]
fn bsave_redefines_only_the_exact_case_target() {
    let (mut s, label) = case_only_redefinition();
    let protected = s.doc().unwrap().block("TAG").unwrap().clone();
    run(&mut s, "bedit", json!({"name":"tag"}));
    draw_constant_area(&mut s);
    run(&mut s, "bsave", json!({}));
    run(&mut s, "bclose", json!({"save":false}));
    assert_independent_redefinition(&mut s, label, &protected);
}

#[test]
fn file_insert_redefines_only_the_exact_case_target() {
    let (mut s, label) = case_only_redefinition();
    let protected = s.doc().unwrap().block("TAG").unwrap().clone();
    let temp = TempDir::new("case-only-file-insert");
    let mut file = open(Drawing::default());
    draw_constant_area(&mut file);
    let path = file_of(&mut file, &temp, "constant.dxf");
    run(&mut s, "insert", json!({"name":"tag","file":path,"at":[0,9000]}));
    assert_independent_redefinition(&mut s, label, &protected);
}

#[test]
fn entmake_redefines_only_the_exact_case_target() {
    use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec};

    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    let (mut s, label) = case_only_redefinition();
    let protected = s.doc().unwrap().block("TAG").unwrap().clone();
    s.cmdline(
        r#"(progn (entmake '((0 . "BLOCK") (2 . "tag") (70 . 0) (10 0.0 0.0 0.0)))
                  (entmake '((0 . "ATTDEF") (10 0.0 0.0 0.0) (40 . 150.0) (1 . "18.35") (2 . "AREA") (70 . 2)))
                  (entmake '((0 . "ENDBLK"))))"#,
    )
    .unwrap();
    assert_independent_redefinition(&mut s, label, &protected);
}

#[test]
fn mixed_case_distinct_definitions_cannot_drop_entered_text_on_clipboard() {
    let (mut s, o, t) = distinct_label_definitions();
    for cmd in ["copyclip", "cutclip"] {
        let err = s.execute(cmd, &json!({"handles":[o.hex(),t.hex()]})).unwrap_err();
        assert!(err.to_string().contains("differing only by case"), "{err}");
        assert_eq!(field(&s, t, "NOTE"), "VIP");
    }
    assert!(clipboard::system_text(&s).is_none());
}

#[test]
fn mixed_case_block_rename_recovers_clipboard_and_preserves_the_room_label() {
    let (mut s, o, t) = distinct_label_definitions();
    let other = handle(&run(&mut s, "insert", json!({"name":"TAG","at":[6000,0]})));
    s.doc_mut().unwrap().header.set_str("INSNAME", "TaG");
    let selection = json!({"handles":[o.hex(),t.hex()]});
    let err = s.execute("copyclip", &selection).unwrap_err();
    assert!(err.to_string().contains("rename block \"tag\" first"), "{err}");

    run(&mut s, "rename", json!({"table":"block","from":"tag","to":"RoomLabel"}));
    assert_eq!(reference(&s, other).block, "TAG");
    assert_eq!(reference(&s, t).block, "RoomLabel");
    assert_eq!(s.doc().unwrap().header.str("INSNAME", ""), "TaG");
    assert!(!s.doc().unwrap().blocks.contains_key("tag"));
    run(&mut s, "copyclip", selection);
    assert!(clipboard::system_text(&s).is_some());
    assert_eq!(field(&s, t, "NOTE"), "VIP");
    assert_eq!(area(&mut s, t), "20.00");
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24.00");

    s.doc_mut().unwrap().header.set_str("INSNAME", "roomlabel");
    run(&mut s, "rename", json!({"table":"block","from":"roomlabel","to":"ROOMLABEL"}));
    assert_eq!(reference(&s, t).block, "ROOMLABEL");
    assert_eq!(s.doc().unwrap().header.str("INSNAME", ""), "ROOMLABEL");
    assert_eq!(field(&s, t, "NOTE"), "VIP");
}

#[test]
fn mixed_case_block_rename_rejects_collisions_without_changes() {
    let (mut s, _, t) = distinct_label_definitions();
    let before = s.state().unwrap().doc.clone();
    let undo = s.state().unwrap().undo.len();
    for (from, to) in [("tag", "TAG"), ("TAG", "tag"), ("TAG", "Tag"), ("tag", "Tag")] {
        let err = s.execute("rename", &json!({"table":"block","from":from,"to":to})).unwrap_err();
        assert!(err.to_string().contains("already exists"), "{err}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        assert_eq!(s.state().unwrap().undo.len(), undo);
        assert_eq!(field(&s, t, "NOTE"), "VIP");
    }
    s.script("-RENAME B tag TAG\n").unwrap();
    assert!(s.running.is_none());
    assert!(said(&s, "A block named \"TAG\" already exists."));
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
}

#[test]
fn mixed_case_distinct_definitions_cannot_drop_entered_text_on_import() {
    let (mut s, _, _) = distinct_label_definitions();
    let temp = TempDir::new("case-only-definitions");
    let path = file_of(&mut s, &temp, "labels.dxf");
    // Both definitions come along: the label keeps its own, and with it the text.
    s.open_drawing(Drawing::new_metric(), "host", None);
    run(&mut s, "import", json!({"path":path}));
    let d = s.doc().unwrap();
    let label = d.model.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
    let block = d.block(&reference(&s, label).block).unwrap();
    assert!(block.entities.iter().any(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "NOTE")));
    assert_eq!(field(&s, label, "NOTE"), "VIP");
    // A drawing with a block of that name keeps its own definition, which has no such field.
    let mut host = Drawing::new_metric();
    add_block(&mut host, "TAG", &[("AREA", "0.00")], vec![]);
    s.open_drawing(host, "host", None);
    let before = s.state().unwrap().doc.clone();
    let err = s.execute("import", &json!({"path":path})).unwrap_err();
    assert!(err.to_string().contains("NOTE"), "{err}");
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
}

#[test]
fn mixed_case_anonymous_label_follows_its_renamed_definition() {
    let (mut s, o, t) = tagged();
    let d = s.doc_mut().unwrap();
    let mut block = d.blocks.remove("TAG").unwrap();
    Arc::make_mut(&mut block).name = "*U1".into();
    Arc::make_mut(&mut block).anonymous = true;
    d.blocks.insert("*U1".into(), block);
    d.modify_entity(t, |e| {
        if let EntityKind::Insert(ins) = &mut e.kind {
            ins.block = "*u1".into();
        }
    })
    .unwrap();
    let temp = TempDir::new("mixed-case-label");
    let path = file_of(&mut s, &temp, "labels.dxf");
    run(&mut s, "copyclip", json!({"handles":[o.hex(),t.hex()]}));
    for (cmd, args) in [("pasteclip", json!({"at":[0,9000]})), ("import", json!({"path":path}))] {
        let mut host = Drawing::new_metric();
        add_block(&mut host, "*U1", &[("ZONE", "A")], vec![]);
        s.open_drawing(host, "host", None);
        run(&mut s, cmd, args);
        let d = s.doc().unwrap();
        let label = d
            .model
            .iter()
            .find_map(|e| match &e.kind {
                EntityKind::Insert(ins) => Some(ins),
                _ => None,
            })
            .unwrap();
        assert_eq!(label.block, "*U2", "{cmd}");
        assert!(d.block("*U2").is_some());
    }
}

#[test]
fn paste_after_purge_recognizes_the_copied_definition_with_mixed_case() {
    let (mut s, o, t) = tagged();
    s.doc_mut()
        .unwrap()
        .modify_entity(t, |e| {
            if let EntityKind::Insert(ins) = &mut e.kind {
                ins.block.make_ascii_lowercase();
            }
        })
        .unwrap();
    run(&mut s, "cutclip", json!({ "handles": [o.hex(), t.hex()] }));
    run(&mut s, "purge", json!({}));
    assert!(s.doc().unwrap().block("TAG").is_none());
    run(&mut s, "pasteclip", json!({ "at": [0, 9000] }));
    each_its_own(&mut s, 1);
}

#[test]
fn cut_copy_and_paste_in_one_drawing() {
    let (mut s, o, t) = tagged();
    run(&mut s, "copyclip", json!({ "handles": [t.hex(), o.hex()] }));
    run(&mut s, "pasteclip", json!({ "at": [0, 9000] }));
    run(&mut s, "pasteclip", json!({ "at": [0, 18_000] }));
    each_its_own(&mut s, 3);

    let (mut s, o, t) = tagged();
    run(&mut s, "cutclip", json!({ "handles": [o.hex(), t.hex()] }));
    run(&mut s, "pasteclip", json!({ "at": [0, 9000] }));
    each_its_own(&mut s, 1);

    let (mut s, _, t) = tagged();
    run(&mut s, "copyclip", json!({ "handles": [t.hex()] }));
    run(&mut s, "pasteclip", json!({ "at": [0, 9000] }));
    assert_eq!(areas(&mut s), ["20.00 m²", UNKNOWN]);
}

/// A drawing made by the same steps as [`tagged`], so the handle numbers repeat, with a room of
/// 2 m² where that one has 20 m².
fn twin(outline: Handle, label: Handle) -> Drawing {
    let mut d = plain();
    let o = rect(&mut d, 0.0, 50_000.0, 1000.0, 2000.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    assert_eq!((o, t), (outline, label), "the numbers repeat");
    s.doc().unwrap().clone()
}

#[test]
fn paste_into_another_drawing_where_handle_numbers_repeat() {
    for through_system in [false, true] {
        for with_room in [false, true] {
            let (mut s, o, t) = tagged();
            let other = twin(o, t);
            let picked = if with_room { json!([t.hex(), o.hex()]) } else { json!([t.hex()]) };
            run(&mut s, "copyclip", json!({ "handles": picked }));
            if through_system {
                let words = clipboard::system_text(&s).expect("DXF text");
                s = open(other);
                assert!(clipboard::load_system_text(&mut s, &words));
            } else {
                s.open_drawing(other, "other", None);
            }
            run(&mut s, "pasteclip", json!({ "at": [0, 0] }));
            let own = if with_room { "20.00 m²" } else { UNKNOWN };
            assert_eq!(areas(&mut s), ["2.00 m²", own], "system clipboard: {through_system}");
            let rooms = polylines(&s);
            if let Some(pasted) = rooms.get(1) {
                double(&mut s, *pasted);
                assert_eq!(areas(&mut s), ["2.00 m²", "80.00 m²"]);
            }
            double(&mut s, rooms[0]);
            assert_eq!(areas(&mut s)[0], "8.00 m²");
        }
    }
}

#[test]
fn wblock_writes_a_room_with_its_label_a_label_alone_and_a_label_with_another_room() {
    let temp = TempDir::new("roomtag-wblock");
    for ext in ["dxf", "dwg"] {
        let mut d = plain();
        let a = room(&mut d, 0.0, 0.0);
        let b = rect(&mut d, 10_000.0, 0.0, 1000.0, 2000.0);
        let mut s = open(d);
        let (ta, tb) = (tag(&mut s, a), tag(&mut s, b));
        let picks = [(vec![ta, b, a, tb], vec!["20.00 m²", "2.00 m²"]), (vec![ta], vec![UNKNOWN]), (vec![ta, b], vec![UNKNOWN])];
        for (i, (picked, shown)) in picks.into_iter().enumerate() {
            let path = temp.path_str(&format!("w{i}.{ext}"));
            run(&mut s, "wblock", json!({ "path": path, "handles": picked.iter().map(|h| h.hex()).collect::<Vec<_>>() }));
            let mut w = reopen(&path);
            assert!(!w.state().unwrap().is_dirty(), "the file was right as written");
            assert_eq!(areas(&mut w), shown, "{ext} {i}");
            if i == 0 {
                widen(&mut w, 0.0, 0.0);
                assert_eq!(areas(&mut w), ["24.00 m²", "2.00 m²"], "{ext}");
            }
        }
        assert_eq!(areas(&mut s), ["20.00 m²", "2.00 m²"], "the drawing itself is as it was");
    }
}

/// A floor of `n` labelled rooms along x, 4 m deep and (2 + i / 4) m wide.
fn floor(n: u32) -> Session {
    let mut d = plain();
    let rooms: Vec<Handle> = (0..n).map(|i| rect(&mut d, f64::from(i) * 9000.0, 0.0, 2000.0 + 250.0 * f64::from(i), 4000.0)).collect();
    let mut s = open(d);
    rooms.into_iter().for_each(|r| _ = tag(&mut s, r));
    s
}

fn floor_areas(n: u32, depth: f64) -> Vec<String> {
    (0..n).map(|i| format!("{:.2} m²", (2.0 + 0.25 * f64::from(i)) * depth)).collect()
}

/// Every wall at 4 m moves to 5 m.
fn deepen(s: &mut Session) {
    run(s, "stretch", json!({ "window": [[-1e5, 3500], [1e6, 4500]], "delta": [0, 1000] }));
}

fn file_of(s: &mut Session, temp: &TempDir, name: &str) -> String {
    let path = temp.path_str(name);
    run(s, "saveas", json!({ "path": path }));
    path
}

/// A drawing with a block TAG and 40 outlines of its own, whose numbers repeat those in `src`.
fn busy(src: &Session) -> Session {
    let mut d = plain();
    (0..40).for_each(|i| _ = rect(&mut d, f64::from(i) * 9000.0, 90_000.0, 1000.0, 1000.0));
    let s = open(d);
    let taken = |h: &Handle| s.doc().unwrap().entity(*h).is_some_and(|e| matches!(e.kind, EntityKind::LwPolyline(_)));
    assert!(polylines(src).iter().all(taken), "the numbers repeat");
    s
}

#[test]
fn import_of_twelve_rooms_with_repeating_handle_numbers() {
    let temp = TempDir::new("roomtag-import");
    let mut src = floor(12);
    for ext in ["dxf", "dwg"] {
        let path = file_of(&mut src, &temp, &format!("floor.{ext}"));
        for mut s in [open(Drawing::new_metric()), busy(&src)] {
            run(&mut s, "import", json!({ "path": path }));
            assert_eq!(areas(&mut s), floor_areas(12, 4.0), "{ext}");
            deepen(&mut s);
            assert_eq!(areas(&mut s), floor_areas(12, 5.0), "{ext}");
        }
    }
}

#[test]
fn a_drawing_inserted_exploded() {
    let temp = TempDir::new("roomtag-insert");
    let mut src = floor(4);
    let path = file_of(&mut src, &temp, "floor.dxf");
    for p in [json!({ "name": "*floor", "file": path, "at": [0, 0] }), json!({ "name": "F", "file": path, "at": [0, 0], "explode": true })] {
        let mut s = busy(&src);
        run(&mut s, "insert", p);
        assert_eq!(areas(&mut s), floor_areas(4, 4.0));
        deepen(&mut s);
        assert_eq!(areas(&mut s), floor_areas(4, 5.0));
    }
    // Typed, as a person inserts it.
    let mut s = busy(&src);
    for answer in ["-insert", &format!("*floor={path}"), "0,0", "1", "0"] {
        s.cmdline(answer).unwrap_or_else(|e| panic!("{answer}: {e}"));
    }
    assert!(s.running.is_none(), "{}", s.prompt_text());
    assert_eq!(areas(&mut s), floor_areas(4, 4.0));
    deepen(&mut s);
    assert_eq!(areas(&mut s), floor_areas(4, 5.0));
}

#[test]
fn a_label_whose_link_died_before_stays_dead_in_another_drawing() {
    let temp = TempDir::new("roomtag-dead");
    let mut d = plain();
    let (a, b) = (room(&mut d, 0.0, 0.0), rect(&mut d, 10_000.0, 0.0, 1000.0, 2000.0));
    let mut s = open(d);
    let t = tag(&mut s, a);
    // WBLOCK of the label with another room.
    let other_room = temp.path_str("other.dxf");
    run(&mut s, "wblock", json!({ "path": other_room, "handles": [t.hex(), b.hex()] }));
    // A link marked as dead, beside the outline it names.
    let mut d = s.doc().unwrap().clone();
    d.modify_entity(t, |e| {
        let own = e.common.xdata.iter_mut().find(|x| x.code == 1000).unwrap();
        assert_eq!(own.value, t.hex());
        own.value.insert(0, '-');
    })
    .unwrap();
    let marked = temp.file("marked.dxf", cadcraft_io::write(&d, "marked.dxf").unwrap());
    for path in [other_room, marked] {
        let src = reopen(&path);
        for (cmd, p) in [("insert", json!({ "name": "*f", "file": path, "at": [0, 0] })), ("import", json!({ "path": path }))] {
            let mut s = busy(&src);
            run(&mut s, cmd, p);
            assert_eq!(areas(&mut s), [UNKNOWN], "{cmd} {path}");
            deepen(&mut s);
            assert_eq!(areas(&mut s), [UNKNOWN], "{cmd} {path}");
        }
    }
}

// ---------------- blocks ----------------

/// The AREA values of the labels inside block `name`.
fn inside(s: &Session, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for e in s.doc().unwrap().block(name).unwrap().entities.iter() {
        if let EntityKind::Insert(i) = &e.kind {
            out.extend(i.attribs.iter().filter(|a| a.tag == "AREA").map(|a| a.text.value.clone()));
        }
    }
    out
}

#[test]
fn labels_inside_blocks_and_arrays_show_no_area() {
    let (mut s, o, t) = tagged();
    run(&mut s, "block", json!({ "name": "TYPICAL", "base": [0, 0], "handles": [o.hex(), t.hex()] }));
    assert_eq!(inside(&s, "TYPICAL"), [UNKNOWN]);
    assert!(said(&s, "inside a block"), "{:?}", s.log);
    let h = s.doc().unwrap().model.iter().next().unwrap().handle;
    run(&mut s, "explode", json!({ "handles": [h.hex()] }));
    assert_eq!(areas(&mut s), [UNKNOWN], "and stay without one when the block is exploded");
    undo(&mut s);
    undo(&mut s);
    assert_eq!(areas(&mut s), ["20.00 m²"]);

    let (mut s, o, t) = tagged();
    let r = run(&mut s, "arrayrect", json!({ "handles": [o.hex(), t.hex()], "rows": 1, "cols": 3, "rowSpacing": 0, "colSpacing": 9000 }));
    let array = reference(&s, handle(&r)).block.clone();
    assert!(said(&s, "inside a block"), "an associative array is a block: {:?}", s.log);
    assert!(inside(&s, &array).iter().all(|a| a == UNKNOWN));

    let (mut s, o, t) = tagged();
    run(&mut s, "copyclip", json!({ "handles": [o.hex(), t.hex()] }));
    let b = handle(&run(&mut s, "pasteblock", json!({ "at": [0, 9000] })));
    let pasted = reference(&s, b).block.clone();
    assert_eq!((inside(&s, &pasted), areas(&mut s)), (vec![UNKNOWN.to_string()], vec!["20.00 m²".to_string()]));

    let temp = TempDir::new("roomtag-block");
    let path = file_of(&mut floor(2), &temp, "floor.dxf");
    let mut s = open(plain());
    run(&mut s, "insert", json!({ "name": "F", "file": path, "at": [0, 0] }));
    assert_eq!(inside(&s, "F"), [UNKNOWN; 2]);
}

#[test]
fn an_exploded_label_is_plain_objects() {
    for cmd in ["explode", "burst"] {
        let (mut s, _, t) = tagged();
        run(&mut s, cmd, json!({ "handles": [t.hex()] }));
        assert!(labels(&s).is_empty());
        widen(&mut s, 0.0, 0.0);
        settled(&s);
        let mut pieces: Vec<String> = Vec::new();
        for e in s.doc().unwrap().model.iter() {
            assert!(!e.common.xdata.iter().any(|x| x.value == APP), "no link is left");
            if let EntityKind::Text(x) = &e.kind {
                pieces.push(x.value.clone());
            }
        }
        assert_eq!(cmd == "burst", pieces.contains(&"20.00 m²".to_string()), "{pieces:?}");
    }
}

#[test]
fn a_new_look_or_sample_is_taken_and_the_link_stays() {
    let (mut s, o, t) = tagged();
    run(&mut s, "battman", json!({ "name": "TAG", "action": "edit", "tag": "AREA", "height": 350 }));
    run(&mut s, "attsync", json!({ "name": "TAG" }));
    assert_eq!(reference(&s, t).attribs.iter().find(|a| a.tag == "AREA").unwrap().text.height, 350.0);
    assert_eq!(area(&mut s, t), "20.00 m²");

    // The sample edited in the Block Editor: shown as soon as the editor closes.
    run(&mut s, "bedit", json!({ "name": "TAG" }));
    let sample = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "AREA")).unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(sample, |e| {
            if let EntityKind::AttDef(a) = &mut e.kind {
                a.text.value = "0,0 SQ.FT".into();
            }
        })
        .unwrap();
    run(&mut s, "bclose", json!({}));
    assert_eq!(field(&s, t, "AREA"), "215,3 SQ.FT", "before any other command");
    double(&mut s, o);
    assert_eq!(area(&mut s, t), "861,1 SQ.FT");
}

/// A label's block can get a new name in the Block Editor: the label follows, and its link stays.
#[test]
fn a_block_renamed_in_the_editor_keeps_its_labels() {
    let (mut s, o, t) = tagged();
    run(&mut s, "bedit", json!({ "name": "TAG" }));
    run(&mut s, "rename", json!({ "table": "block", "from": "TAG", "to": "MARK" }));
    let newtag = json!({ "name": "MARK", "action": "edit", "tag": "AREA", "newTag": "SIZE" });
    assert!(s.execute("battman", &newtag).is_err(), "a label outside the editor shows this field");
    let kept = s.state().unwrap().recovery_drawing().unwrap();
    run(&mut s, "bclose", json!({ "save": true }));
    assert_eq!(reference(&s, t).block, "MARK");
    assert_eq!(kept.entity(t), s.doc().unwrap().entity(t));
    double(&mut s, o);
    assert_eq!(area(&mut s, t), "80.00 m²");
}

#[test]
fn the_area_field_renamed_or_removed() {
    let rename = |sync: bool| json!({ "name": "TAG", "action": "edit", "tag": "AREA", "newTag": "SIZE", "sync": sync });
    let (mut s, _, t) = tagged();
    run(&mut s, "battman", rename(false));
    assert_eq!(area(&mut s, t), UNKNOWN);
    assert!(said(&s, "attribute"), "{:?}", s.log);
    run(&mut s, "attsync", json!({ "name": "TAG" }));
    undo(&mut s);
    undo(&mut s);
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24.00 m²", "undo brings the link back too");

    // Renamed with the references: the area follows under the new name.
    let (mut s, _, t) = tagged();
    run(&mut s, "battman", rename(true));
    assert_eq!(field(&s, t, "SIZE"), "20.00 m²");
    widen(&mut s, 0.0, 0.0);
    assert_eq!(field(&s, t, "SIZE"), "24.00 m²");
    undo(&mut s);
    undo(&mut s);
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24.00 m²", "and under the old one when that is undone");

    let (mut s, _, t) = tagged();
    run(&mut s, "battman", json!({ "name": "TAG", "action": "remove", "tag": "AREA" }));
    assert!(reference(&s, t).attribs.iter().all(|a| !a.text.value.contains("20.00")));
    assert!(said(&s, "attribute"), "{:?}", s.log);
}

#[test]
fn a_multiline_and_an_annotative_label() {
    let mut d = plain();
    let multi = Attrib {
        multiline: Some(MultilineAttrib { mtext: mtext("Area\\P0.00 m²"), read_as: "Area\n0.00 m²".into() }),
        ..attdef(0.0, "AREA", "Area\n0.00 m²")
    };
    add_block(&mut d, "TAG", &[], vec![EntityKind::AttDef(multi)]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "Area\n24.00 m²");
    let temp = TempDir::new("roomtag-multiline");
    let mut s = reopen(&file_of(&mut s, &temp, "multi.dxf"));
    assert!(!s.state().unwrap().is_dirty(), "written and read as it was");
    assert_eq!(areas(&mut s), ["Area\n24.00 m²"]);

    let (mut s, o, t) = tagged();
    let d = s.doc_mut().unwrap();
    let scale = d.current_anno_scale();
    d.blocks.values_mut().for_each(|b| Arc::make_mut(b).annotative = true);
    d.modify_entity(t, |e| set_annotative(e, true, &scale)).unwrap();
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24.00 m²");
    run(&mut s, "copy", json!({ "handles": [o.hex(), t.hex()], "delta": [0, 9000] }));
    assert_eq!(areas(&mut s), ["24.00 m²"; 2]);
}

fn dynamic_door() -> Drawing {
    let text: String = include_str!("../../../io/tests/data/dynblock_door.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| l.split_once(' ').unwrap_or((l, "")))
        .map(|(code, value)| format!("{code}\n{value}\n"))
        .collect();
    cadcraft_io::read_dxf(text.as_bytes()).unwrap()
}

#[test]
fn a_dynamic_label_takes_its_sample_from_the_block_it_came_from() {
    let mut d = dynamic_door();
    d.header.set_i64("INSUNITS", 4);
    let h = d.new_handle();
    let door = d.blocks.values_mut().find(|b| b.name == "Door").unwrap();
    Arc::make_mut(door).entities.push(Entity::new(h, EntityKind::AttDef(attdef(0.0, "AREA", "0,0 m²"))));
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({ "block": "Door", "outline": o.hex() })));
    run(&mut s, "blocks.reference.set", json!({ "handle": t.hex(), "name": "Width", "value": 30 }));
    assert!(reference(&s, t).block.starts_with('*'), "the reference has a block of its own now");
    assert_eq!(area(&mut s, t), "20,0 m²");
    for sync in [true, false] {
        let before = s.doc().unwrap().clone();
        let rename = json!({"name":"Door","action":"edit","tag":"AREA","newTag":"SIZE","sync":sync});
        let err = s.execute("battman", &rename).unwrap_err();
        assert!(err.to_string().contains("dynamic room label"), "{err}");
        assert_eq!(*s.doc().unwrap(), before);
    }
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24,0 m²");
}

#[test]
fn a_copied_layout_and_a_replaced_block() {
    let mut d = plain();
    add_block(&mut d, "OTHER", &[("AREA", "AREA: 0.0 m²")], Vec::new());
    add_block(&mut d, "LOGO", &[("FIRM", "X")], Vec::new());
    let mut s = open(d);
    run(&mut s, "layout.set", json!({ "name": "Layout1" }));
    let o = handle(&run(&mut s, "rectang", json!({ "p1": [0, 0], "p2": [5000, 4000] })));
    let t = tag(&mut s, o);
    assert_eq!(s.doc().unwrap().space_of(t), Some(Space::Paper("Layout1".into())));
    assert_eq!(area(&mut s, t), "20.00 m²");
    run(&mut s, "layout.copy", json!({ "from": "Layout1", "to": "Second" }));
    let second = s.doc().unwrap().layout("Second").unwrap();
    let copy = second.entities.iter().find(|e| matches!(e.kind, EntityKind::Insert(_))).unwrap().handle;
    assert_eq!((area(&mut s, copy), area(&mut s, t)), ("20.00 m²".into(), "20.00 m²".into()));
    // The copy follows the copy of its outline, not the outline on the source layout.
    let copy_outline =
        s.doc().unwrap().layout("Second").unwrap().entities.iter().find(|e| matches!(e.kind, EntityKind::LwPolyline(_))).unwrap().handle;
    double(&mut s, copy_outline);
    assert_eq!((area(&mut s, copy), area(&mut s, t)), ("80.00 m²".into(), "20.00 m²".into()));

    run(&mut s, "blockreplace", json!({ "block": "TAG", "with": "OTHER" }));
    assert_eq!(area(&mut s, t), "AREA: 20.0 m²");
    run(&mut s, "blockreplace", json!({ "block": "OTHER", "with": "LOGO" }));
    assert!(said(&s, "attribute"), "{:?}", s.log);
    assert!(reference(&s, t).attribs.iter().all(|a| !a.text.value.contains("20.0")));
}

// ---------------- files ----------------

fn reopen(path: &str) -> Session {
    let mut s = Session::empty();
    run(&mut s, "open", json!({ "path": path }));
    s
}

fn written(path: &str) -> Drawing {
    cadcraft_io::read(&std::fs::read(path).unwrap(), path).unwrap()
}

#[test]
fn saved_reopened_and_stretched() {
    let temp = TempDir::new("roomtag-save");
    for ext in ["dxf", "dwg"] {
        let (mut s, _, _) = tagged();
        let path = file_of(&mut s, &temp, &format!("plan.{ext}"));
        let mut s = reopen(&path);
        assert!(!s.state().unwrap().is_dirty(), "{ext}: nothing to correct");
        widen(&mut s, 0.0, 0.0);
        assert_eq!(areas(&mut s), ["24.00 m²"], "{ext}");
        // A second round trip, then a routine that erases the outline and saves at once.
        run(&mut s, "qsave", json!({}));
        let mut s = reopen(&path);
        assert_eq!(areas(&mut s), ["24.00 m²"], "{ext}");
        let o = polylines(&s)[0];
        s.cmdline(&format!("(progn (entdel (handent \"{}\")) (command \"_.QSAVE\") (princ))", o.hex())).unwrap();
        let file = written(&path);
        let shown = file.model.iter().find_map(|e| match &e.kind {
            EntityKind::Insert(i) => i.attribs.iter().find(|a| a.tag == "AREA").map(|a| a.text.value.as_str()),
            _ => None,
        });
        assert_eq!(shown, Some(UNKNOWN), "{ext}");
        assert_eq!(areas(&mut s), [UNKNOWN], "{ext}");
    }
}

#[test]
fn a_routine_that_changes_the_outline_itself_is_followed_in_its_own_undo_step() {
    let (mut s, o, t) = tagged();
    s.cmdline(&format!("(entdel (handent \"{}\"))", o.hex())).unwrap();
    assert_eq!(field(&s, t, "AREA"), UNKNOWN);
    assert!(said(&s, "run ROOMTAG again"), "{:?}", s.log);
    undo(&mut s);
    assert!(s.doc().unwrap().entity(o).is_some());
    assert_eq!(area(&mut s, t), "20.00 m²");
}

#[test]
fn a_file_edited_elsewhere_is_corrected_on_opening() {
    let (s, o, _) = tagged();
    let mut d = s.doc().unwrap().clone();
    d.modify_entity(o, |e| {
        if let EntityKind::LwPolyline(p) = &mut e.kind {
            p.vertices[1].p.x = 6000.0;
            p.vertices[2].p.x = 6000.0;
        }
    })
    .unwrap();
    let temp = TempDir::new("roomtag-elsewhere");
    let mut host = d.clone();
    let mut site = Block::new("site");
    site.xref_path = Some("missing.dxf".into());
    host.blocks.insert("site".into(), Arc::new(site));
    // An xref in the drawing does not hide that it was corrected.
    for (name, d) in [("plan.dxf", d), ("host.dxf", host)] {
        let mut s = reopen(&temp.file(name, cadcraft_io::write(&d, name).unwrap()));
        assert!(said(&s, "room label"), "{name}: {:?}", s.log);
        assert!(s.state().unwrap().is_dirty(), "{name}: the file still holds the old area");
        assert_eq!(areas(&mut s), ["24.00 m²"], "{name}");
    }
}

#[test]
fn a_copy_made_by_another_program_never_shows_another_rooms_area() {
    // The link copied as it was, or with its object handles translated to the copy, as DXF allows.
    for translated in [false, true] {
        let mut d = studio(4, &[("AREA", "18.35 m²")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
        let mut d = s.doc().unwrap().clone();
        let mut wall = (**d.entity(o).unwrap()).clone();
        let mut copy = (**d.entity(t).unwrap()).clone();
        (wall.handle, copy.handle) = (d.new_handle(), d.new_handle());
        let (new_o, new_t) = (wall.handle, copy.handle);
        if let Some(x) = copy.common.xdata.iter_mut().find(|x| translated && x.code == 1005) {
            assert_eq!(x.value, o.hex());
            x.value = new_o.hex();
        }
        d.model.push(wall);
        d.model.push(copy);
        let temp = TempDir::new("roomtag-translated");
        let path = temp.file("copied.dxf", cadcraft_io::write(&d, "copied.dxf").unwrap());
        let mut s = open(d);
        assert_eq!(areas(&mut s), ["20.00 m²", UNKNOWN], "translated: {translated}");
        run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","newTag":"SIZE","sync":false,"default":"18.35 m²"}));
        run(&mut s, "attsync", json!({"name":"TAG"}));
        run(&mut s, "copy", json!({"handles":[new_o.hex(),new_t.hex()],"delta":[0,9000]}));
        run(&mut s, "attsync", json!({"name":"TAG"}));
        widen(&mut s, 0.0, 9000.0);
        let fields: Vec<_> = labels(&s).into_iter().map(|h| field(&s, h, "SIZE")).collect();
        assert_eq!(fields, ["20.00 m²", UNKNOWN, UNKNOWN]);
        // The same file brought in by IMPORT, as the other program left it.
        let mut s = open(plain());
        run(&mut s, "import", json!({ "path": path }));
        assert_eq!(areas(&mut s), ["20.00 m²", UNKNOWN], "imported, translated: {translated}");
    }
    let (s, _, t) = tagged();
    // Links no program of ours writes.
    let raw = |code: i32, value: &str| RawTag { code, value: value.into() };
    for broken in [
        vec![raw(1001, APP)],
        vec![raw(1001, APP), raw(1005, "zz"), raw(1005, "FFFFFFFFFFFFFFFFFF"), raw(1070, "x")],
        vec![raw(1001, APP), raw(1005, "10"), raw(1000, &t.hex())],
    ] {
        let mut d = s.doc().unwrap().clone();
        d.modify_entity(t, |e| e.common.xdata = broken).unwrap();
        let s = open(d);
        settled(&s);
        assert!(s.doc().unwrap().entity(t).unwrap().common.xdata.is_empty());
    }
}

#[test]
fn audit_and_recover_keep_the_link() {
    let (mut s, _, t) = tagged();
    run(&mut s, "audit", json!({ "fix": true }));
    assert_eq!(areas(&mut s), ["20.00 m²"]);
    let temp = TempDir::new("roomtag-recover");
    let path = file_of(&mut s, &temp, "plan.dxf");
    let mut old = s.doc().unwrap().clone();
    run(&mut s, "recover", json!({ "path": path }));
    assert!(!s.state().unwrap().is_dirty());
    widen(&mut s, 0.0, 0.0);
    assert_eq!(areas(&mut s), ["24.00 m²"]);
    // One whose area is out of date is corrected, as on opening.
    old.modify_entity(t, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs.iter_mut().for_each(|a| a.text.value = "1.00 m²".into());
        }
    })
    .unwrap();
    let path = temp.file("old.dxf", cadcraft_io::write(&old, "old.dxf").unwrap());
    run(&mut s, "recover", json!({ "path": path }));
    assert!(s.state().unwrap().is_dirty());
    assert_eq!(areas(&mut s), ["20.00 m²"]);
}

/// host.dxf with plan.dxf (two labelled rooms and a chair) attached, plan.dxf's path, and the
/// reference.
fn with_xref(temp: &TempDir) -> (Session, String, String) {
    let mut d = plain();
    let rooms = [room(&mut d, 0.0, 0.0), rect(&mut d, 10_000.0, 0.0, 1000.0, 2000.0)];
    let mut s = open(d);
    rooms.iter().for_each(|r| _ = tag(&mut s, *r));
    run(&mut s, "circle", json!({ "center": [1000, 1000], "radius": 250 }));
    let path = file_of(&mut s, temp, "plan.dxf");
    let host = file_of(&mut open(plain()), temp, "host.dxf");
    let mut s = reopen(&host);
    let r = run(&mut s, "xattach", json!({ "path": "plan.dxf", "at": [0, 0] }));
    (s, path, r["handle"].as_str().unwrap().to_string())
}

#[test]
fn a_tagged_xref_edited_in_place_keeps_its_links() {
    let temp = TempDir::new("roomtag-xref");
    let (mut s, path, reference) = with_xref(&temp);
    assert_eq!(inside(&s, "plan"), ["20.00 m²", "2.00 m²"], "an attached drawing is shown as it was saved");
    run(&mut s, "refedit", json!({ "handle": reference }));
    let chair = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Circle(_))).unwrap().handle;
    run(&mut s, "move", json!({ "handles": [chair.hex()], "delta": [500, 0] }));
    run(&mut s, "refclose", json!({}));
    let mut src = reopen(&path);
    assert!(!src.state().unwrap().is_dirty());
    assert_eq!(areas(&mut src), ["20.00 m²", "2.00 m²"]);

    run(&mut s, "refedit", json!({ "handle": reference }));
    widen(&mut s, 0.0, 0.0);
    run(&mut s, "refclose", json!({}));
    assert_eq!(inside(&s, "plan"), ["24.00 m²", "2.00 m²"], "the file was right when it was loaded again");
    let mut src = reopen(&path);
    assert!(!src.state().unwrap().is_dirty());
    assert_eq!(areas(&mut src), ["24.00 m²", "2.00 m²"]);
    let first = polylines(&src)[0];
    double(&mut src, first);
    assert_eq!(areas(&mut src), ["96.00 m²", "2.00 m²"], "and its links live on");
}

#[test]
fn a_host_label_added_to_a_tagged_xref() {
    let temp = TempDir::new("roomtag-refset");
    let (mut s, path, reference) = with_xref(&temp);
    // Objects of the host until its next numbers are those of the xref's own rooms and labels.
    let theirs = written(&path).model.iter().map(|e| e.handle.0).max().unwrap();
    let mut hosts = Vec::new();
    while s.doc().unwrap().next_handle().0 <= theirs || hosts.is_empty() {
        let o = handle(&run(&mut s, "rectang", json!({ "p1": [0, 50_000], "p2": [3000, 51_000] })));
        hosts.push(tag(&mut s, o));
    }
    run(&mut s, "refedit", json!({ "handle": reference }));
    run(&mut s, "refset", json!({ "add": hosts.iter().map(|h| h.hex()).collect::<Vec<_>>() }));
    run(&mut s, "refclose", json!({}));
    let mut src = reopen(&path);
    assert!(!src.state().unwrap().is_dirty());
    let shown = areas(&mut src);
    assert_eq!(shown[..2], ["20.00 m²", "2.00 m²"]);
    assert!(shown.len() == 2 + hosts.len() && shown[2..].iter().all(|a| a == UNKNOWN), "{shown:?}");
}

#[test]
fn a_label_moved_into_a_block_edited_in_place_stops_following() {
    let mut d = plain();
    add_block(&mut d, "CHAIR", &[], vec![fixed("CHAIR")]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    let chair = run(&mut s, "insert", json!({ "name": "CHAIR", "at": [0, 9000] }))["handle"].clone();
    run(&mut s, "refedit", json!({ "handle": chair }));
    run(&mut s, "refset", json!({ "add": [t.hex()] }));
    run(&mut s, "refclose", json!({}));
    assert_eq!(inside(&s, "CHAIR"), [UNKNOWN]);
    undo(&mut s);
    run(&mut s, "refclose", json!({ "option": "discard" }));
    assert_eq!(area(&mut s, t), "20.00 m²");
}

#[test]
fn a_room_spoilt_while_a_block_is_edited_in_place_shows_no_area_after_it() {
    let mut d = plain();
    add_block(&mut d, "CHAIR", &[], vec![fixed("CHAIR")]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    let chair = run(&mut s, "insert", json!({ "name": "CHAIR", "at": [0, 9000] }))["handle"].clone();
    run(&mut s, "refedit", json!({ "handle": chair }));
    run(&mut s, "refset", json!({ "add": [t.hex()] }));
    run(&mut s, "refset", json!({ "add": [o.hex()] }));
    run(&mut s, "grip.stretch", json!({ "handle": o.hex(), "index": 4, "to": [-2000, 2000] }));
    run(&mut s, "refset", json!({ "remove": [t.hex(), o.hex()] }));
    assert_eq!(area(&mut s, t), UNKNOWN);
    assert!(said(&s, "crosses itself"), "{:?}", s.log);
}

/// A corner that stops short of the wall across the room by less than the drawing can tell
/// touches it; one that clearly stops short does not.
#[test]
fn a_corner_that_touches_the_opposite_wall_is_refused() {
    for (origin, gap, touches) in [(0.0, 0.0, true), (1e6, 0.0, true), (0.0, 1e-6, true), (0.0, 1.0, false), (1e6, 1.0, false)] {
        let mut d = plain();
        let corners = [(0.0, 0.0), (5000.0, 0.0), (5000.0, 4000.0), (3000.0, 4000.0), (2500.0, gap), (2000.0, 4000.0), (0.0, 4000.0)];
        let o = outline(&mut d, &corners.map(|(x, y)| (origin + x, origin + y, 0.0)), true);
        let mut s = open(d);
        if touches {
            assert!(refusal(&mut s, json!({"block":"TAG","outline":o.hex()})).contains("crosses itself"), "{origin} {gap}");
        } else {
            tag(&mut s, o);
        }
    }
}

#[test]
fn nearly_parallel_walls_with_a_gap_do_not_cross() {
    let mut d = plain();
    let gap = 2.0_f64.powi(-10);
    let rise = 2.0_f64.powi(-45);
    let corners = [(0.0, 0.0), (1.0, 1.0), (1.0 + gap, 1.0 + gap), (2.0 + gap, 2.0 + gap + rise), (0.0, 2.0)];
    let o = outline(&mut d, &corners.map(|(x, y)| (x, y, 0.0)), true);
    tag(&mut open(d), o);
}

/// Work elsewhere leaves a label as it is, and each thing its area depends on still changes it.
#[test]
fn a_label_follows_each_change_after_unrelated_commands() {
    let (mut s, o, t) = tagged();
    let other = handle(&run(&mut s, "rectang", json!({"p1":[20_000,0],"p2":[25_000,4000]})));
    let label = s.doc().unwrap().entity(t).unwrap().clone();
    run(&mut s, "move", json!({"handles":[other.hex()],"delta":[0,9000]}));
    assert!(Arc::ptr_eq(&label, s.doc().unwrap().entity(t).unwrap()));
    run(&mut s, "setvar", json!({"name":"INSUNITS","value":5}));
    assert_eq!(field(&s, t, "AREA"), "2000.00 m²", "centimetres");
    run(&mut s, "setvar", json!({"name":"INSUNITS","value":4}));
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","default":"0.0 m²"}));
    assert_eq!(field(&s, t, "AREA"), "20.0 m²");
    run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"AREA":"TBC"}}));
    assert_eq!(field(&s, t, "AREA"), "20.0 m²");
    erase(&mut s, o);
    assert_eq!(field(&s, t, "AREA"), UNKNOWN);
    undo(&mut s);
    assert_eq!(field(&s, t, "AREA"), "20.0 m²");
}

// ---------------- many rooms ----------------

#[test]
fn an_edit_on_a_large_floor_touches_only_its_own_label() {
    let mut s = floor(500);
    let model = |s: &Session| s.doc().unwrap().model.iter().cloned().collect::<Vec<Arc<Entity>>>();
    let before = model(&s);
    let blocks = s.doc().unwrap().blocks.clone();
    run(&mut s, "circle", json!({ "center": [0, 9000], "radius": 10 }));
    assert!(before.iter().zip(&model(&s)).all(|(a, b)| Arc::ptr_eq(a, b)), "a circle elsewhere changes no label");
    assert!(blocks.values().zip(s.doc().unwrap().blocks.values()).all(|(a, b)| Arc::ptr_eq(a, b)));
    double(&mut s, before[7].handle);
    let changed = before.iter().zip(&model(&s)).filter(|(a, b)| !Arc::ptr_eq(a, b)).count();
    assert_eq!(changed, 2, "the outline and its label");
    settled(&s);
}

#[test]
fn measurements_are_not_unit_headings() {
    for typed in ["22.50 (SF)", "22.50 SF", "GROSS AREA 22.50 SF"] {
        let mut d = studio(4, &[("GROSS", ""), ("AREA", "0.00")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let label = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"GROSS":typed}})));
        assert_eq!(field(&s, label, "AREA"), "20.00", "{typed}");
    }
}

#[test]
fn plot_inside_lisp_uses_current_area() {
    let temp = TempDir::new("roomtag-plot");
    let (mut s, o, _) = tagged();
    let path = temp.path_str("room.pdf").replace('\\', "/");
    let lisp = format!(r#"(progn (entdel (handent "{}")) (command "_.-PLOT" "_No" "" "" "CADCraft PDF" "{}" "_No" "_Yes"))"#, o.hex(), path);
    s.cmdline(&lisp).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{e}: {:?}", s.log)), UNKNOWN);
}

#[test]
fn xref_bind_and_explode_cannot_use_hosts_area() {
    let temp = TempDir::new("roomtag-bind");
    let (mut source, o, _) = tagged();
    let path = file_of(&mut source, &temp, "room.dxf");
    assert!(written(&path).model.get(o).is_some());
    for insert in [false, true] {
        let mut d = plain();
        let host = rect(&mut d, 0.0, 10_000.0, 1000.0, 1000.0);
        assert_eq!(host, o, "the outline handles overlap across files");
        let mut s = open(d);
        let x = handle(&run(&mut s, "xattach", json!({"path":path,"at":[0,0]})));
        run(&mut s, "-xref", json!({"option":"bind","names":"room","insert":insert}));
        assert!(s.doc().unwrap().block("room").unwrap().xref_path.is_none());
        run(&mut s, "explode", json!({"handles":[x.hex()]}));
        let values: Vec<&str> = s
            .doc()
            .unwrap()
            .model
            .iter()
            .flat_map(|e| match &e.kind {
                EntityKind::Insert(i) => i.attribs.as_slice(),
                _ => &[],
            })
            .filter(|a| a.tag == "AREA")
            .map(|a| a.text.value.as_str())
            .collect();
        assert_eq!(values.len(), 1);
        assert!(matches!(values[0], UNKNOWN | "20.00 m²"), "{values:?}");
    }
}

#[test]
fn script_lisp_and_json_place_the_same_label() {
    let mut d = plain();
    let mut name = attdef(0.0, "NAME", "ROOM");
    name.modes.verify = true;
    let block = Arc::make_mut(d.blocks.get_mut("TAG").unwrap());
    let h = block.entities.iter().next().unwrap().handle;
    block.entities.modify(h, |e| e.kind = EntityKind::AttDef(name));
    let o = room(&mut d, 0.0, 0.0);
    let mut script = open(d.clone());
    run(&mut script, "setvar", json!({"name":"ATTREQ","value":0}));
    script.script("ROOMTAG\nTAG\n0,2000\n2000,2000\nBedroom\n").unwrap();
    let mut lisp = open(d.clone());
    lisp.cmdline(&format!(r#"(command "_.ROOMTAG" "TAG" (handent "{}") '(2000 2000) "Bedroom")"#, o.hex())).unwrap();
    let mut agent = open(d);
    let expected = handle(&run(&mut agent, "roomtag", json!({"block":"TAG","outline":o.hex(),"at":[2000,2000],"attribs":{"NAME":"Bedroom"}})));
    for s in [&script, &lisp] {
        assert_eq!(field(s, expected, "NAME"), field(&agent, expected, "NAME"));
        assert_eq!(field(s, expected, "AREA"), field(&agent, expected, "AREA"));
        assert_eq!(reference(s, expected).insert, reference(&agent, expected).insert);
        assert!(s.current_prompt().is_none());
    }
}

#[test]
fn starter_height_number_and_drawing_units() {
    for (units, expected, unit) in [(0, "28800.00", "square drawing units"), (1, "200.00", "ft²")] {
        let mut d = Drawing::new_metric();
        d.header.set_i64("INSUNITS", units);
        d.header.set_f64("TEXTSIZE", 3.0);
        if units != 0 {
            add_block(&mut d, "DOOR", &[("NUMBER", "")], Vec::new());
            add_block(&mut d, "TITLE", &[("PROJECT", "")], Vec::new());
        }
        let o = rect(&mut d, 0.0, 0.0, 240.0, 120.0);
        let mut s = open(d);
        s.cmdline("ROOMTAG").unwrap();
        assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some("Starter"));
        s.input(cadcraft_engine::Input::Enter).unwrap();
        assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some("3"));
        s.script(&format!("\n{}\n20,30\nBedroom\nM2\n", o.hex())).unwrap();
        let block = s.doc().unwrap().block("Starter").unwrap();
        assert!(block.entities.iter().any(|e| matches!(&e.kind, EntityKind::Text(t) if t.value == unit && t.height == 3.0)));
        let t = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(_))).unwrap().handle;
        assert_eq!(field(&s, t, "AREA"), expected);
        assert_eq!(field(&s, t, "NUMBER"), "M2");
        run(&mut s, "setvar", json!({"name":"INSUNITS","value":1}));
        assert_eq!(area(&mut s, t), "200.00");
        assert!(s.doc().unwrap().block("Starter").unwrap().entities.iter().any(|e| matches!(&e.kind, EntityKind::Text(t) if t.value == "ft²")));
    }
}

#[test]
fn cancel_each_starter_prompt_without_creating_a_block() {
    let mut d = Drawing::new_metric();
    let o = room(&mut d, 0.0, 0.0);
    for input in
        ["", "\n", "\n\n", &format!("\n\n{}\n", o.hex()), &format!("\n\n{}\n20,30\n", o.hex()), &format!("\n\n{}\n20,30\nKitchen\n", o.hex())]
    {
        let mut s = open(d.clone());
        let before = s.state().unwrap().doc.clone();
        s.script(&format!("ROOMTAG\n{input}")).unwrap();
        assert!(s.current_prompt().is_some(), "{input:?}");
        s.cancel();
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "{input:?}");
        assert!(s.current_prompt().is_none());
    }
    let mut d = studio(4, &[("NET", "0.00"), ("GROSS", "0.00 m²")], vec![fixed("m² / ft²")]);
    room(&mut d, 0.0, 0.0);
    for (input, expected) in [("TAG\n", "Enter the area attribute tag"), ("TAG\nNET\n", "Choose the area unit")] {
        let mut s = open(d.clone());
        let before = s.state().unwrap().doc.clone();
        s.script(&format!("ROOMTAG\n{input}")).unwrap();
        assert_eq!(s.current_prompt().unwrap().message, expected);
        s.cancel();
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "{input:?}");
    }
}

#[test]
fn prompts_and_remembered_defaults() {
    let mut d = studio(4, &[("AREA", "ZONE 1"), ("SQM", "XX.XX m²"), ("GROSS_AREA", "0.00 SF")], Vec::new());
    add_block(&mut d, "EMPTY", &[], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let wrong = outline(&mut d, &[(0.0, 0.0, 0.0), (100.0, 0.0, 0.0), (100.0, 100.0, 0.0)], false);
    let mut s = open(d);
    let circle = handle(&run(&mut s, "circle", json!({"center":[0,10000],"radius":250})));
    s.script("ROOMTAG\nEMPTY\n").unwrap();
    assert!(said(&s, "no attribute"));
    s.script(&format!("TAG\nSQM\n{}\n{}\n", wrong.hex(), circle.hex())).unwrap();
    assert!(said(&s, "not closed") && said(&s, "closed polyline"));
    s.script(&format!("{}\n", o.hex())).unwrap();
    assert!(said(&s, "SQM will read: 20.00 m²"));
    s.script("Scale\n2\nRotate\n90\n2000,2000\nغرفة\n200 SF\n").unwrap();
    let t = labels(&s)[0];
    assert_eq!(field(&s, t, "SQM"), "20.00 m²");
    assert_eq!(field(&s, t, "AREA"), "غرفة");
    assert!(said(&s, "GROSS_AREA"));
    assert_eq!(reference(&s, t).scale.x, 2.0);
    assert!((reference(&s, t).rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    s.script("ROOMTAG\n\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some("SQM"));
    s.script(&format!("\n{}\nScale\n\n2000,2000\n\n\n", o.hex())).unwrap();
    assert_eq!(reference(&s, labels(&s)[1]).scale.x, 2.0);
}

#[test]
fn room_label_asks_for_units_only_when_needed() {
    let mut d = studio(4, &[("UNIT", "SF"), ("AREA", "0.00")], vec![fixed("m²")]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    s.script("ROOMTAG\nTAG\n").unwrap();
    assert!(s.prompt_text().contains("Choose the area unit"));
    assert!(s.current_prompt().unwrap().default.is_none());
    s.script(&format!("ft2\n{}\n10,20\nSF\n", o.hex())).unwrap();
    assert_eq!(areas(&mut s), ["215.28"]);
    s.script("ROOMTAG\n\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some("ft²"));
    s.script(&format!("\n{}\n10,20\nm²\n", o.hex())).unwrap();
    assert_eq!(areas(&mut s), ["215.28", "20.00"]);
    assert!(said(&s, "AREA reads 20.00, in m²"));
}

#[test]
fn roomtag_remembers_fields_and_units_for_each_resolved_block() {
    let fields = &[("AREA", "ZONE 1"), ("NET", ""), ("GROSS", ""), ("UNIT", "SF")];
    let mut d = studio(4, fields, vec![fixed("m²")]);
    add_block(&mut d, "tag", fields, vec![fixed("m²")]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    for (block, field, unit) in [("TAG", "NET", "m2"), ("tag", "GROSS", "ft2")] {
        run(&mut s, "roomtag", json!({"block":block,"outline":o.hex(),"areaTag":field,"unit":unit}));
    }
    for (block, field, unit) in [("TAG", "NET", "m²"), ("tag", "GROSS", "ft²")] {
        s.script(&format!("ROOMTAG\n{block}\n")).unwrap();
        assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some(field));
        s.script("\n").unwrap();
        assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some(unit));
        s.cancel();
    }
}

#[test]
fn roomtag_formats_the_whole_decimal_placeholder() {
    for (sample, shown) in [("XX.XXX m²", "20.000 m²"), ("AREA: XXX.XX SF", "AREA: 215.28 SF"), ("Étage: x,XXXm²", "Étage: 20,000m²")] {
        let mut d = studio(4, &[("AREA", sample)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(area(&mut s, t), shown, "sample {sample:?}");
    }
}

#[test]
fn roomtag_ignores_dimensions_and_room_codes_when_choosing_area() {
    for (tag_name, sample) in [("SIZE", "3.50x4.20"), ("NUMBER", "EX.01")] {
        let mut d = studio(4, &[("AREA", "0.00"), (tag_name, sample)], vec![]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(area(&mut s, t), "20.00");
        assert_eq!(field(&s, t, tag_name), sample);
    }
}

#[test]
fn roomtag_preserves_units_and_controls_in_a_decimal_placeholder() {
    for (sample, shown, underline) in [("AREA: XX.%%uXXX%%uft²", "AREA: 215.278ft²", true), ("Étage: XX.%%oXXX%%oft²", "Étage: 215.278ft²", false)]
    {
        let mut d = studio(4, &[("AREA", sample)], vec![]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        let value = area(&mut s, t);
        let controls = cadcraft_fonts::decode_controls(&value);
        assert_eq!(controls.iter().map(|(c, ..)| *c).collect::<String>(), shown);
        assert!(controls.iter().rev().take(3).all(|(_, under, over)| !under && !over), "{value}");
        assert!(controls.iter().rev().skip(3).take(3).all(|(_, under, over)| *under == underline && *over != underline), "{value}");
    }
}

#[test]
fn roomtag_refuses_ambiguous_decimal_placeholders() {
    for sample in ["XXX.X m² / X.XXX SF", "XX.XX.X m²", "X0.XX m²", "XX.X0 m²"] {
        let mut d = studio(4, &[("AREA", sample)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let err = refusal(&mut s, json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","unit":"m2"}));
        assert!(err.contains("0 or 0.00"), "{sample}: {err}");
    }
}

#[test]
fn starter_keeps_its_unit_after_save_and_reopen() {
    let temp = TempDir::new("roomtag-starter");
    let mut d = Drawing::new_metric();
    let o = rect(&mut d, 0.0, 0.0, 3048.0, 3048.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"Starter","height":200,"outline":o.hex()})));
    assert_eq!(area(&mut s, t), "9.29");
    let path = file_of(&mut s, &temp, "starter.dxf");
    let mut s = reopen(&path);
    run(&mut s, "setvar", json!({"name":"INSUNITS","value":1}));
    assert_eq!(area(&mut s, t), "64516.00");
    assert!(s.doc().unwrap().block("Starter").unwrap().entities.iter().any(|e| matches!(&e.kind, EntityKind::Text(t) if t.value == "ft²")));
}

#[test]
fn delayed_rename_never_restores_the_sample() {
    let mut d = studio(4, &[("AREA", "18.35 m²")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
    assert_eq!(area(&mut s, t), "20.00 m²");
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","newTag":"SIZE","sync":false}));
    assert_eq!(area(&mut s, t), UNKNOWN);
    run(&mut s, "attsync", json!({"name":"TAG"}));
    assert_eq!(field(&s, t, "SIZE"), "20.00 m²");
    widen(&mut s, 0.0, 0.0);
    assert_eq!(field(&s, t, "SIZE"), "24.00 m²");
    let temp = TempDir::new("roomtag-rename");
    let path = file_of(&mut s, &temp, "room.dxf");
    assert_eq!(field(&reopen(&path), t, "SIZE"), "24.00 m²");
}

#[test]
fn burst_inside_lisp_uses_current_area() {
    let (mut s, o, t) = tagged();
    s.cmdline(&format!(r#"(progn (entdel (handent "{}")) (command "_.BURST" (handent "{}") ""))"#, o.hex(), t.hex())).unwrap();
    assert!(labels(&s).is_empty(), "{:?}", s.log);
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(&e.kind, EntityKind::Text(t) if t.value == UNKNOWN)));
}

#[test]
fn dataextraction_inside_lisp_uses_current_area() {
    let (mut s, o, _) = tagged();
    let temp = TempDir::new("roomtag-extract");
    let file = temp.path_str("areas.csv").replace('\\', "/");
    s.cmdline(&format!(r#"(progn (entdel (handent "{}")) (command "_.DATAEXTRACTION" "TAG" "_No" "_Both" "50,50" "{}"))"#, o.hex(), file)).unwrap();
    let table = s
        .doc()
        .unwrap()
        .model
        .iter()
        .find_map(|e| if let EntityKind::Table(t) = &e.kind { Some(t) } else { None })
        .unwrap_or_else(|| panic!("{:?}", s.log));
    assert!(table.cells.iter().flatten().any(|c| c.text == UNKNOWN));
    assert!(std::fs::read_to_string(file).unwrap().contains(UNKNOWN));
}

#[test]
fn measurement_with_area_word_is_not_a_heading() {
    for (value, expected) in
        [("22.50 (SF) AREA", "20.00"), ("22.50 SF AREA", "20.00"), ("NET (SF)", "215.28"), ("NET AREA SF", "215.28"), ("AREA IN SQ. FT.", "215.28")]
    {
        let mut d = studio(4, &[("GROSS", ""), ("AREA", "0.00")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let r = run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"GROSS":value}}));
        assert_eq!(r["area"], expected, "{value}");
    }
}

#[test]
fn zone_zero_needs_a_field_choice() {
    let mut d = studio(4, &[("AREA", "ZONE 0"), ("SQM", "0")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    assert!(refusal(&mut s, json!({"block":"TAG","outline":o.hex()})).contains("areaTag"));
    s.script("ROOMTAG\nTAG\n").unwrap();
    assert!(s.prompt_text().contains("Enter the area attribute tag"));
    s.script(&format!("SQM\n{}\n10,20\nZONE 3\n", o.hex())).unwrap();
    let t = labels(&s)[0];
    assert_eq!(field(&s, t, "SQM"), "20");
    assert_eq!(field(&s, t, "AREA"), "ZONE 3");
}

#[test]
fn late_unit_choice_preserves_answers_and_point() {
    let mut d = studio(4, &[("NAME", ""), ("UNIT", ""), ("AREA", "0.00")], vec![fixed("m²")]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let answers = format!("ROOMTAG\nTAG\n{}\nScale\n2\nRotate\n90\n10,20\nKitchen\nSF\n", o.hex());
    s.script(&answers).unwrap();
    assert!(s.prompt_text().contains("Choose the area unit"), "{:?}", s.log);
    assert!(labels(&s).is_empty());
    s.cancel();
    assert!(labels(&s).is_empty());
    s.script(&answers).unwrap();
    s.script("m2\n").unwrap();
    let t = labels(&s)[0];
    assert_eq!(field(&s, t, "NAME"), "Kitchen");
    assert_eq!(field(&s, t, "UNIT"), "SF");
    assert_eq!(field(&s, t, "AREA"), "20.00");
    assert_eq!(reference(&s, t).insert.xy(), Vec2::new(10.0, 20.0));
    assert_eq!(reference(&s, t).scale.x, 2.0);
    assert!((reference(&s, t).rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24.00");
}

#[test]
fn exact_block_name_wins_over_starter() {
    let mut d = studio(4, &[("AREA", "0.00")], Vec::new());
    add_block(&mut d, "ST", &[("AREA", "0.00")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    s.script(&format!("ROOMTAG\nst\n{}\n10,20\n", o.hex())).unwrap();
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "ST")), "{:?}", s.log);
    s.script("ROOMTAG\nStarter\n").unwrap();
    assert!(s.prompt_text().contains("Specify text height"));
}

#[test]
fn placeholder_keeps_its_unit() {
    for (sample, expected) in [("XX.XXft²", "215.28ft²"), ("XX.XX(SF)", "215.28(SF)")] {
        let mut d = studio(4, &[("AREA", sample)], vec![fixed("m²")]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(area(&mut s, t), expected, "{sample}");
    }
}

fn deferred_area_rename() -> (Session, Handle, Handle) {
    let mut d = studio(4, &[("AREA", "18.35 m²")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
    assert_eq!(area(&mut s, t), "20.00 m²");
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","newTag":"SIZE","sync":false}));
    (s, o, t)
}

fn extracted_area(s: &mut Session, t: Handle, tag: &str, csv: Option<&str>) -> Value {
    let values = run(s, "dataextraction", json!({"handles":[t.hex()],"tags":tag,"file":csv,"at":[400,400]}));
    let column = values["columns"].as_array().unwrap().iter().position(|c| c == tag).unwrap();
    values["rows"][0][column].clone()
}

#[test]
fn pending_area_rejects_manual_text_after_reopening() {
    let (mut s, _, t) = deferred_area_rename();
    let temp = TempDir::new("roomtag-pending-edit");
    let path = file_of(&mut s, &temp, "pending.dxf");
    let mut s = reopen(&path);
    run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"AREA":"18.35 m²"}}));
    assert_eq!(field(&s, t, "AREA"), UNKNOWN);
    assert_eq!(extracted_area(&mut s, t, "AREA", None), UNKNOWN);
    run(&mut s, "attsync", json!({"name":"TAG"}));
    assert_eq!(field(&s, t, "SIZE"), "20.00 m²");
    settled(&s);
}

#[test]
fn disconnected_pending_copy_stays_unknown_after_sync() {
    let (mut s, _, t) = deferred_area_rename();
    let copy = handle(&run(&mut s, "copy", json!({"handles":[t.hex()],"delta":[0,9000]})));
    let temp = TempDir::new("roomtag-pending-copy");
    let path = file_of(&mut s, &temp, "pending.dxf");
    let mut s = reopen(&path);
    run(&mut s, "attsync", json!({"name":"TAG"}));
    widen(&mut s, 0.0, 0.0);
    assert_eq!(field(&s, t, "SIZE"), "24.00 m²");
    let csv = temp.path_str("areas.csv");
    assert_eq!(extracted_area(&mut s, copy, "SIZE", Some(&csv)), UNKNOWN);
    assert!(std::fs::read_to_string(csv).unwrap().contains(UNKNOWN));
    let path = file_of(&mut s, &temp, "synced.dxf");
    let saved = written(&path);
    assert!(
        matches!(&saved.entity(copy).unwrap().kind, EntityKind::Insert(i) if i.attribs.iter().any(|a| a.tag == "SIZE" && a.text.value == UNKNOWN))
    );
    assert_eq!(field(&reopen(&path), copy, "SIZE"), UNKNOWN);
}

#[test]
fn pending_paired_copy_follows_its_own_outline_after_sync() {
    let (mut s, o, t) = deferred_area_rename();
    run(&mut s, "copy", json!({"handles":[t.hex(),o.hex()],"delta":[0,9000]}));
    let copy = labels(&s).into_iter().find(|h| *h != t).unwrap();
    assert_eq!(field(&s, copy, "AREA"), UNKNOWN);
    run(&mut s, "attsync", json!({"name":"TAG"}));
    widen(&mut s, 0.0, 9000.0);
    assert_eq!(field(&s, t, "SIZE"), "20.00 m²");
    assert_eq!(field(&s, copy, "SIZE"), "24.00 m²");
}

#[test]
fn battman_refuses_to_make_the_linked_area_constant() {
    for sync in [true, false] {
        for new_tag in [None, Some("SIZE")] {
            let mut d = studio(4, &[("AREA", "18.35 m²"), ("NAME", "Office")], Vec::new());
            add_block(&mut d, "OTHER", &[("AREA", "18.35 m²")], Vec::new());
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
            widen(&mut s, 0.0, 0.0);
            let before = s.state().unwrap().doc.clone();
            let error = s
                .execute("battman", &json!({"name":"TAG","action":"edit","tag":"AREA","newTag":new_tag,"constant":true,"sync":sync}))
                .expect_err("the linked field must stay editable");
            assert!(error.to_string().contains("constant"), "{error}");
            assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
            run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"NAME","constant":true,"sync":sync}));
            run(&mut s, "battman", json!({"name":"OTHER","action":"edit","tag":"AREA","constant":true,"sync":sync}));
            assert_eq!(area(&mut s, t), "24.00 m²");
            assert_eq!(extracted_area(&mut s, t, "AREA", None), "24.00 m²");
        }
    }
}

#[test]
fn battman_protects_the_target_of_a_pending_rename() {
    let (mut s, _, t) = deferred_area_rename();
    let error = s
        .execute("battman", &json!({"name":"TAG","action":"edit","tag":"SIZE","newTag":"FINAL","constant":true,"sync":false}))
        .expect_err("the pending field will hold the linked area");
    assert!(error.to_string().contains("constant"), "{error}");
    run(&mut s, "attsync", json!({"name":"TAG"}));
    assert_eq!(field(&s, t, "SIZE"), "20.00 m²");
}

#[test]
fn multiple_placeholders_are_refused_even_with_a_unit_answer() {
    for sample in ["XX.XX m² / XX.XX ft²", "XX,XX m² / xx.xx ft²", "XX,XX m² / XX,XX ft²"] {
        let mut d = studio(4, &[("AREA", sample)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        assert!(refusal(&mut s, json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","unit":"ft2"})).contains("use 0 or 0.00"), "{sample}");
    }
}

#[test]
fn numeric_and_placeholder_samples_cannot_mix() {
    for sample in ["XX,XX m² / 0.00 ft²", "0.00 m² / XX.XX ft²"] {
        let mut d = studio(4, &[("AREA", sample)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        assert!(refusal(&mut s, json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})).contains("use 0 or 0.00"), "{sample}");
    }
}

#[test]
fn integer_zero_in_another_area_field_needs_a_choice() {
    for (other, sample, shown) in [("NET", "0", "20"), ("NET", "0.00", "20.00"), ("GROSS", "00", "20")] {
        let mut d = studio(4, &[("AREA", ""), (other, sample), ("NUMBER", "0")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let p = json!({"block":"TAG","outline":o.hex(),"attribs":{"AREA":"ZONE 3","NUMBER":"101"}});
        assert!(refusal(&mut s, p.clone()).contains("areaTag"), "{other} {sample}");
        s.script("ROOMTAG\nTAG\n").unwrap();
        assert!(s.prompt_text().contains("Enter the area attribute tag"));
        s.cancel();
        let mut p = p;
        p["areaTag"] = json!(other);
        let t = handle(&run(&mut s, "roomtag", p));
        assert_eq!(field(&s, t, "AREA"), "ZONE 3");
        assert_eq!(field(&s, t, other), shown);
        assert_eq!(field(&s, t, "NUMBER"), "101");
    }
}

#[test]
fn numberless_sample_keeps_compact_units_as_written() {
    for (sample, shown) in
        [("AREA(SF)", "215.28 SF"), ("NET AREA(SQ.FT.)", "215.28 SQ.FT."), ("NET AREA [sQ  fT]", "215.28 sQ  fT"), ("AREA", "20.00")]
    {
        let mut d = studio(4, &[("AREA", sample)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
        assert_eq!(field(&s, t, "AREA"), shown, "{sample}");
    }
}

#[test]
fn copy_and_deferred_rename_commute_through_sync_and_reopen() {
    for ext in ["dxf", "dwg"] {
        let mut d = studio(4, &[("AREA", "18.35 m²")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
        let disconnected = handle(&run(&mut s, "copy", json!({"handles":[t.hex()],"delta":[0,18000]})));
        run(&mut s, "copy", json!({"handles":[t.hex(),o.hex()],"delta":[0,9000]}));
        let paired = labels(&s).into_iter().find(|h| *h != t && *h != disconnected).unwrap();
        let ordinary = handle(&run(&mut s, "insert", json!({"name":"TAG","at":[0,30000],"attribs":{"AREA":UNKNOWN}})));
        run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","newTag":"SIZE","sync":false}));
        let temp = TempDir::new("roomtag-copy-before-rename");
        let path = file_of(&mut s, &temp, &format!("pending.{ext}"));
        let mut s = reopen(&path);
        for _ in 0..2 {
            run(&mut s, "attsync", json!({"name":"TAG"}));
        }
        widen(&mut s, 0.0, 0.0);
        assert_eq!(field(&s, t, "SIZE"), "24.00 m²");
        assert_eq!(field(&s, paired, "SIZE"), "20.00 m²");
        assert_eq!(extracted_area(&mut s, disconnected, "SIZE", None), UNKNOWN);
        assert_eq!(field(&s, ordinary, "SIZE"), "18.35 m²");
        let path = file_of(&mut s, &temp, &format!("synced.{ext}"));
        assert_eq!(field(&reopen(&path), disconnected, "SIZE"), UNKNOWN);
    }
}

#[test]
fn deferred_unit_rename_keeps_area_consistent_with_visible_units() {
    for (old, new, sample) in [("LABEL", "UNIT", "SF"), ("UNIT", "LABEL", "SF"), ("UNIT", "UOM", "")] {
        let mut d = studio(4, &[("AREA", "0.00"), (old, sample), ("LEVEL", "GF")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{(old):"SF","LEVEL":"M2"}})));
        assert_eq!(area(&mut s, t), "215.28");
        run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":old,"newTag":new,"sync":false}));
        assert!(matches!(area(&mut s, t).as_str(), "215.28" | UNKNOWN));
        assert_eq!(field(&s, t, old), "SF");
        let (final_tag, shown) = if sample.is_empty() {
            run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":new,"newTag":"UNITS","sync":false}));
            run(&mut s, "attedit", json!({"handle":t.hex(),"values":{(old):"FT2"}}));
            let temp = TempDir::new("roomtag-unit-rename");
            let path = file_of(&mut s, &temp, "pending.dxf");
            s = reopen(&path);
            assert_eq!(area(&mut s, t), "215.28");
            ("UNITS", "FT2")
        } else {
            (new, "SF")
        };
        run(&mut s, "attsync", json!({"name":"TAG"}));
        assert_eq!(field(&s, t, final_tag), shown);
        assert_eq!(area(&mut s, t), "215.28");
    }
}

#[test]
fn replacement_refuses_a_constant_protected_area() {
    for state in ["live", "disconnected", "pending"] {
        let mut d = studio(4, &[("AREA", "18.35 m²")], Vec::new());
        let mut constant = attdef(0.0, if state == "pending" { "SIZE" } else { "AREA" }, "18.35 m²");
        constant.constant = true;
        add_block(&mut d, "FIXED", &[], vec![EntityKind::AttDef(constant)]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let ordinary = handle(&run(&mut s, "insert", json!({"name":"TAG","at":[0,30000],"attribs":{"AREA":UNKNOWN}})));
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
        widen(&mut s, 0.0, 0.0);
        if state == "disconnected" {
            run(&mut s, "copy", json!({"handles":[t.hex()],"delta":[0,9000]}));
            run(&mut s, "erase", json!({"handles":[t.hex()]}));
        } else if state == "pending" {
            run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","newTag":"SIZE","sync":false}));
        }
        let before = s.state().unwrap().doc.clone();
        let err = s.execute("blockreplace", &json!({"block":"TAG","with":"FIXED","purge":true})).unwrap_err();
        assert!(err.to_string().contains("constant"));
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        let _ = s.script("-BLOCKREPLACE\nTAG\nFIXED\n");
        assert!(s.prompt_text().contains("replacement block"));
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        s.cancel();
        let protected: Vec<_> = labels(&s).into_iter().filter(|h| *h != ordinary).map(Handle::hex).collect();
        run(&mut s, "erase", json!({"handles":protected}));
        assert_eq!(run(&mut s, "blockreplace", json!({"block":"TAG","with":"FIXED"}))["replaced"], 1);
    }
}

#[test]
fn decorated_integer_zero_competes_without_overwriting_a_zone() {
    for (area_sample, net_sample) in [("", "NET: 0"), ("ZONE 0", "NET: 0.00"), ("ZONE 0", "")] {
        let mut d = studio(4, &[("AREA", area_sample), ("NET", net_sample), ("NUMBER", "0")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let mut p = json!({"block":"TAG","outline":o.hex(),"attribs":{"AREA":"ZONE 3"}});
        assert!(refusal(&mut s, p.clone()).contains("areaTag"));
        p["areaTag"] = json!("NET");
        let t = handle(&run(&mut s, "roomtag", p));
        assert_eq!(field(&s, t, "AREA"), "ZONE 3");
        if net_sample == "NET: 0" {
            assert_eq!(field(&s, t, "NET"), "NET: 20");
        }
    }
}

#[test]
fn dotted_heading_keeps_the_unit_it_names() {
    for (sample, wanted) in [("AREA.....SF", "215.28 SF"), ("AREA.....SQ.FT.", "215.28 SQ.FT."), ("AREA.....S.F.", "215.28 S.F.")] {
        let mut d = studio(4, &[("AREA", sample)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
        assert_eq!(field(&s, t, "AREA"), wanted, "{sample}");
    }
}

#[test]
fn prompt_rejects_unusable_blocks_and_retries_bad_fields() {
    let mut d = studio(4, &[("AREA", "1,250 SF"), ("NET", "0.00")], Vec::new());
    for (name, constant) in [("CONSTANT", true), ("HIDDEN", false)] {
        let mut a = attdef(0.0, "AREA", "0");
        a.constant = constant;
        a.invisible = !constant;
        add_block(&mut d, name, &[], vec![EntityKind::AttDef(a)]);
    }
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    s.script("ROOMTAG\n").unwrap();
    for name in ["CONSTANT", "HIDDEN"] {
        let _ = s.script(&format!("{name}\n"));
        assert!(s.prompt_text().contains("Choose a room label block"), "{name}");
    }
    s.script("TAG\n").unwrap();
    let _ = s.script("AREA\n");
    assert!(s.prompt_text().contains("Enter the area attribute tag"));
    assert!(said(&s, "use 0 or 0.00"));
    s.script(&format!("NET\n{}\n10,20\n\n", o.hex())).unwrap();
    assert_eq!(field(&s, labels(&s)[0], "NET"), "20.00");
}

#[test]
fn grip_copies_keep_only_their_own_area() {
    for (paired, rename_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut d = studio(4, &[("AREA", "18.35 m²")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
        let rename = json!({"name":"TAG","action":"edit","tag":"AREA","newTag":"SIZE","sync":false});
        if rename_first {
            run(&mut s, "battman", rename.clone());
        }
        let mut grips = vec![json!([t.hex(), 0])];
        if paired {
            grips.extend((0..8).step_by(2).map(|i| json!([o.hex(), i])));
        }
        let result = run(&mut s, "grip.stretch", json!({"grips":grips,"delta":[0,9000],"copy":true}));
        let copy = result["handles"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|h| Handle::parse_hex(h.as_str().unwrap()))
            .find(|h| labels(&s).contains(h))
            .unwrap();
        if !rename_first {
            run(&mut s, "battman", rename);
        }
        run(&mut s, "attsync", json!({"name":"TAG"}));
        widen(&mut s, 0.0, 0.0);
        assert_eq!(field(&s, t, "SIZE"), "24.00 m²");
        assert_eq!(field(&s, copy, "SIZE"), if paired { "20.00 m²" } else { UNKNOWN });
    }
}

#[test]
fn reused_names_preserve_other_attribute_values() {
    for reverse in [false, true] {
        for sync in [false, true] {
            let mut d = studio(4, &[("AREA", "18.35 m²"), ("SIZE", "Queen")], Vec::new());
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","attribs":{"SIZE":"KING"}})));
            let mut rename = |old, new, now| {
                run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":old,"newTag":new,"sync":now}));
            };
            let (target, other) = if reverse {
                rename("AREA", "NET", false);
                rename("SIZE", "AREA", sync);
                ("NET", "AREA")
            } else {
                rename("SIZE", "BED", false);
                rename("AREA", "SIZE", sync);
                ("SIZE", "BED")
            };
            if !sync {
                assert_eq!(field(&s, t, "SIZE"), "KING");
                assert_eq!(field(&s, t, "AREA"), UNKNOWN);
                let temp = TempDir::new("roomtag-copies");
                let path = file_of(&mut s, &temp, "copies.dwg");
                s = reopen(&path);
                assert_eq!(field(&s, t, "SIZE"), "KING");
                run(&mut s, "attsync", json!({"name":"TAG"}));
                assert_eq!(field(&s, t, other), "KING");
                undo(&mut s);
                assert_eq!(field(&s, t, "SIZE"), "KING");
                run(&mut s, "attsync", json!({"name":"TAG"}));
            }
            widen(&mut s, 0.0, 0.0);
            assert_eq!(field(&s, t, target), "24.00 m²");
            assert_eq!(field(&s, t, other), "KING");
        }
    }
}

#[test]
fn battman_trims_tag_input_for_protection_and_renaming() {
    let (mut s, _, t) = tagged();
    assert!(s.execute("battman", &json!({"name":"TAG","action":"edit","tag":"area ","constant":true})).is_err());
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":" area ","newTag":"SIZE"}));
    widen(&mut s, 0.0, 0.0);
    assert_eq!(field(&s, t, "SIZE"), "24.00 m²");
}

#[test]
fn parse_rejects_partial_decimals_and_two_units_in_the_sample() {
    for sample in ["AREA:.00 m²", "(.00 m²)", "AREA:,00 m²", "(,00 m²)", "0.00 m² / SF", "XX,XX m² / SF"] {
        let mut d = studio(4, &[("AREA", sample)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        refusal(&mut s, json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","unit":"ft2"}));
    }
}

#[test]
fn punctuation_outside_zero_does_not_make_it_an_area_sample() {
    let mut d = studio(4, &[("AREA", "ZONE NO. 0"), ("NET", "")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let mut p = json!({"block":"TAG","outline":o.hex(),"attribs":{"AREA":"ZONE 3"}});
    assert!(refusal(&mut s, p.clone()).contains("areaTag"));
    p["areaTag"] = json!("NET");
    let t = handle(&run(&mut s, "roomtag", p));
    assert_eq!(field(&s, t, "AREA"), "ZONE 3");
}

#[test]
fn constant_measurement_does_not_supply_the_area_unit() {
    for (sample, expected) in [("(0.00 SF)", "20.00"), ("(18.35 SF)", "20.00"), ("SF", "215.28"), ("LEVEL 1 NET AREA SF", "215.28")] {
        let mut d = studio(4, &[("AREA", "0.00"), ("ALT", sample)], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
        run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"ALT","constant":true}));
        assert_eq!(area(&mut s, t), expected);
    }
}

#[test]
fn definition_changes_refuse_ineligible_linked_fields() {
    for kind in ["constant", "invisible", "duplicate"] {
        let mut d = studio(4, &[("AREA", "18.35 m²"), ("SIZE", "Queen")], Vec::new());
        let mut other = attdef(0.0, "area", "18.35 m²");
        other.constant = kind == "constant";
        other.invisible = kind == "invisible";
        let fields: &[(&str, &str)] = if kind == "duplicate" { &[("AREA", "0.0 ft²")] } else { &[] };
        add_block(&mut d, "OTHER", fields, vec![EntityKind::AttDef(other)]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","attribs":{"SIZE":"KING"}})));
        assert!(s.execute("blockreplace", &json!({"block":"TAG","with":"OTHER"})).is_err(), "{kind}");
        run(&mut s, "bedit", json!({"name":"OTHER"}));
        assert!(s.execute("bsaveas", &json!({"name":"TAG","replace":true})).is_err(), "{kind}");
        run(&mut s, "bclose", json!({"save":false}));
        run(&mut s, "attsync", json!({"name":"TAG"}));
        assert_eq!(area(&mut s, t), "20.00 m²");
        assert_eq!(field(&s, t, "SIZE"), "KING");
    }
}

#[test]
fn block_editor_cannot_commit_a_constant_linked_field() {
    let (mut s, _, t) = tagged();
    run(&mut s, "bedit", json!({"name":"TAG"}));
    let handles: Vec<_> =
        s.doc().unwrap().model.iter().filter(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "AREA")).map(|e| e.handle.hex()).collect();
    run(&mut s, "erase", json!({"handles":handles}));
    draw_constant_area(&mut s);
    assert!(s.execute("bsave", &json!({})).is_err());
    assert!(s.execute("bclose", &json!({"save":true})).is_err());
    run(&mut s, "bclose", json!({"save":false}));
    assert_eq!(area(&mut s, t), "20.00 m²");
}

fn draw_constant_area(s: &mut Session) -> Handle {
    run(s, "setvar", json!({"name":"AFLAGS","value":18}));
    s.cmdline(r#"(command "_.-ATTDEF" "" "AREA" "18.35 m²" '(0.0 0.0) 150.0 0)"#).unwrap();
    s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "AREA" && a.constant)).unwrap().handle
}

#[test]
fn block_and_file_insert_check_the_candidate_before_redefining() {
    let (mut s, _, t) = tagged();
    let temp = TempDir::new("roomtag-redefinition");
    let mut d = Drawing::default();
    let mut constant = attdef(0.0, "AREA", "18.35 m²");
    constant.constant = true;
    let h = d.new_handle();
    d.model.push(Entity::new(h, EntityKind::AttDef(constant)));
    let path = file_of(&mut open(d), &temp, "constant.dxf");
    let insert = json!({"name":"TAG","file":path,"at":[0,8000]});
    assert!(s.execute("insert", &insert).is_err());
    run(&mut s, "insert", json!({"name":"FIXED","file":path,"at":[0,8000]}));
    let source = draw_constant_area(&mut s);
    assert!(s.execute("block", &json!({"name":"TAG","handles":[source.hex()],"keep":"retain"})).is_err());
    assert_eq!(area(&mut s, t), "20.00 m²");
    erase(&mut s, t);
    run(&mut s, "insert", insert);
}

fn constant_tag() -> Drawing {
    let mut fixed = attdef(0.0, "AREA", "18.35 m²");
    fixed.constant = true;
    studio(4, &[], vec![EntityKind::AttDef(fixed)])
}

fn rename_area(sync: bool) -> Value {
    json!({"name":"TAG","action":"edit","tag":"AREA","newTag":"SIZE","sync":sync})
}

#[test]
fn transfers_reject_incompatible_definitions_including_nested_labels() {
    for nested in [false, true] {
        let (mut s, o, t) = tagged();
        let objects = if nested {
            run(&mut s, "block", json!({"name":"OUTER","handles":[t.hex()],"keep":"delete"}));
            vec![handle(&run(&mut s, "insert", json!({"name":"OUTER","at":[0,9000]}))).hex()]
        } else {
            vec![o.hex(), t.hex()]
        };
        let temp = TempDir::new("roomtag-transfer");
        let path = file_of(&mut s, &temp, "labels.dxf");
        run(&mut s, "copyclip", json!({"handles":objects}));
        s.open_drawing(constant_tag(), "host", None);
        for (cmd, args) in [
            ("import", json!({"path":path})),
            ("pasteclip", json!({"at":[0,18000]})),
            ("pasteblock", json!({"at":[0,18000]})),
            ("insert", json!({"name":"TRANSFER","file":path,"at":[0,18000]})),
        ] {
            let before = s.state().unwrap().doc.clone();
            assert!(s.execute(cmd, &args).is_err(), "{cmd}, nested={nested}");
            assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        }
    }
    let mut s = open(plain());
    let t = handle(&run(&mut s, "insert", json!({"name":"TAG","at":[0,0]})));
    let temp = TempDir::new("roomtag-ordinary");
    let path = file_of(&mut s, &temp, "ordinary.dxf");
    run(&mut s, "copyclip", json!({"handles":[t.hex()]}));
    s.open_drawing(constant_tag(), "host", None);
    run(&mut s, "import", json!({"path":path}));
    run(&mut s, "pasteclip", json!({"at":[0,9000]}));
    assert_eq!(labels(&s).len(), 2);
}

#[test]
fn replacement_cannot_expose_the_pending_fields_sample() {
    let (mut s, _, t) = tagged();
    let fixed = constant_tag().block("TAG").unwrap().entities.iter().next().unwrap().kind.clone();
    add_block(s.doc_mut().unwrap(), "FIXED", &[], vec![fixed]);
    add_block(s.doc_mut().unwrap(), "EDITABLE", &[("AREA", "18.35 m²")], Vec::new());
    run(&mut s, "battman", rename_area(false));
    assert!(s.execute("blockreplace", &json!({"block":"TAG","with":"EDITABLE"})).is_err());
    run(&mut s, "bedit", json!({"name":"EDITABLE"}));
    assert!(s.execute("bsaveas", &json!({"name":"TAG","replace":true})).is_err());
    run(&mut s, "bclose", json!({"save":false}));
    assert!(s.execute("blockreplace", &json!({"block":"TAG","with":"FIXED"})).is_err());
    run(&mut s, "bedit", json!({"name":"FIXED"}));
    assert!(s.execute("bsaveas", &json!({"name":"TAG","replace":true})).is_err());
    run(&mut s, "bclose", json!({"save":false}));
    run(&mut s, "attsync", json!({"name":"TAG"}));
    widen(&mut s, 0.0, 0.0);
    assert_eq!(field(&s, t, "SIZE"), "24.00 m²");
    add_block(s.doc_mut().unwrap(), "COMPATIBLE", &[("NET", "0.00 m²"), ("SIZE", "Zone")], Vec::new());
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"SIZE","newTag":"NET","sync":false}));
    run(&mut s, "blockreplace", json!({"block":"TAG","with":"COMPATIBLE"}));
    assert_eq!(field(&s, t, "NET"), "24.00 m²");
    assert_eq!(field(&s, t, "SIZE"), "Zone");
}

#[test]
fn stale_clipboard_is_refused_before_paste() {
    for sync in [false, true] {
        let (mut s, o, t) = tagged();
        run(&mut s, "copyclip", json!({"handles":[o.hex(),t.hex()]}));
        run(&mut s, "battman", rename_area(sync));
        let before = s.state().unwrap().doc.clone();
        assert!(s.execute("pasteclip", &json!({"at":[0,9000]})).is_err(), "sync={sync}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        run(&mut s, "attsync", json!({"name":"TAG"}));
        run(&mut s, "copyclip", json!({"handles":[o.hex(),t.hex()]}));
        run(&mut s, "pasteclip", json!({"at":[0,9000]}));
        widen(&mut s, 0.0, 0.0);
        widen(&mut s, 0.0, 9000.0);
        for label in labels(&s) {
            assert_eq!(field(&s, label, "SIZE"), "24.00 m²");
        }
    }
}

#[test]
fn restoration_checks_the_definition_when_the_old_name_is_reused() {
    for cmd in ["pasteclip", "oops"] {
        let mut d = studio(4, &[("AREA", "18.35 m²"), ("BED", "KING")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
        if cmd == "oops" {
            erase(&mut s, t);
        } else {
            run(&mut s, "copyclip", json!({"handles":[o.hex(),t.hex()]}));
        }
        run(&mut s, "battman", rename_area(false));
        run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"BED","newTag":"AREA"}));
        let before = s.state().unwrap().doc.clone();
        assert!(s.execute(cmd, &json!({"at":[0,9000]})).is_err(), "{cmd}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    }
}

#[test]
fn oops_refuses_a_label_whose_area_definition_was_renamed() {
    for sync in [false, true] {
        let (mut s, _, t) = tagged();
        erase(&mut s, t);
        run(&mut s, "battman", rename_area(sync));
        let before = s.state().unwrap().doc.clone();
        assert!(s.execute("oops", &json!({})).is_err(), "sync={sync}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    }
    let (mut s, _, t) = tagged();
    erase(&mut s, t);
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","height":350}));
    assert_eq!(run(&mut s, "oops", json!({}))["restored"], 1);
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24.00 m²");

    let mut s = open(plain());
    let ordinary = handle(&run(&mut s, "insert", json!({"name":"TAG","at":[0,0]})));
    erase(&mut s, ordinary);
    run(&mut s, "battman", rename_area(false));
    assert_eq!(run(&mut s, "oops", json!({}))["restored"], 1);
}

#[test]
fn battman_cannot_strand_the_host_labels_from_inside_bedit() {
    for sync in [false, true] {
        let (mut s, _, t) = tagged();
        add_block(s.doc_mut().unwrap(), "OTHER", &[("AREA", "Zone")], Vec::new());
        run(&mut s, "bedit", json!({"name":"OTHER"}));
        let before = s.state().unwrap().doc.clone();
        assert!(s.execute("battman", &rename_area(sync)).is_err(), "sync={sync}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        run(&mut s, "battman", json!({"name":"OTHER","action":"edit","tag":"AREA","newTag":"ZONE","sync":sync}));
        run(&mut s, "bclose", json!({"save":false}));
        widen(&mut s, 0.0, 0.0);
        assert_eq!(area(&mut s, t), "24.00 m²");
    }
}

#[test]
fn independent_measurements_do_not_set_the_unit() {
    for (sample, expected) in [
        ("GROSS AREA (SF): 250", "20.00"),
        ("GROSS AREA SF 250", "20.00"),
        ("GROSS AREA 250 SF", "20.00"),
        ("GROSS AREA 22.50 SF", "20.00"),
        ("GROSS AREA (SF) .... 250", "20.00"),
        ("GROSS AREA (SF) . . . 250", "20.00"),
        ("GROSS AREA 250 . . . (SF)", "20.00"),
        ("GROSS AREA 250....(SF)", "20.00"),
        ("NET (SF)", "215.28"),
        ("NET (FT2)", "215.28"),
        ("NET AREA M2", "20.00"),
    ] {
        // Its own tag: a reference carrying GROSS draws that attribute instead of a constant GROSS.
        let mut constant = attdef(0.0, "HEADING", sample);
        constant.constant = true;
        for kind in [Some(EntityKind::AttDef(constant)), Some(fixed(sample)), Some(EntityKind::MText(mtext(sample))), None] {
            let entered = if kind.is_none() { sample } else { "" };
            let mut d = studio(4, &[("AREA", "0.00"), ("GROSS", "")], kind.into_iter().collect());
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"GROSS":entered}})));
            assert_eq!(area(&mut s, t), expected, "{sample}");
        }
    }
}

#[test]
fn fixed_mtext_measurements_only_use_numbers_on_the_same_line() {
    let contents = [r"FLOOR 2\P(SF)", r"ROOM 101\PSF", r"AREA (SF)\P101", "GROSS AREA (SF) 250"];
    let actual = contents.map(|value| {
        let mut d = studio(4, &[("AREA", "0.00")], vec![EntityKind::MText(mtext(value))]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let label = tag(&mut s, o);
        area(&mut s, label)
    });
    assert_eq!(actual, ["215.28", "215.28", "215.28", "20.00"], "{contents:?}");
}

#[test]
fn multiline_mtext_unit_hints_keep_split_units() {
    let contents = [r"SQ.\PFT.", r"AREA IN SQUARE\PFEET"];
    let actual = contents.map(|value| {
        let mut d = studio(4, &[("AREA", "0.00")], vec![EntityKind::MText(mtext(value))]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        area(&mut s, t)
    });
    assert_eq!(actual, ["215.28", "215.28"], "{contents:?}");
}

#[test]
fn multiline_attribute_unit_hints_only_use_same_line_numbers() {
    let contents = [r"FLOOR 2\P(SF)", "GROSS AREA (SF) 250"];
    let actual = [true, false].map(|constant| {
        contents.map(|contents| {
            let value = contents.replace(r"\P", "\n");
            let mut a = attdef(0.0, "GROSS", &value);
            a.constant = constant;
            a.multiline = Some(MultilineAttrib { mtext: mtext(contents), read_as: value });
            let mut d = studio(4, &[("AREA", "0.00")], vec![EntityKind::AttDef(a)]);
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            let t = tag(&mut s, o);
            area(&mut s, t)
        })
    });
    assert_eq!(actual, [["215.28", "20.00"]; 2], "constant and editable: {contents:?}");
}

#[test]
fn serialized_clipboard_and_import_check_reused_fields() {
    let mut d = studio(4, &[("AREA", "18.35 m²"), ("BED", "KING")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut source = open(d);
    let t = handle(&run(&mut source, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
    run(&mut source, "copyclip", json!({"handles":[o.hex(),t.hex()]}));
    let serialized = clipboard::system_text(&source).expect("DXF clipboard text");
    let temp = TempDir::new("roomtag-transfer");
    let path = file_of(&mut source, &temp, "labels.dxf");
    let mut target = open(source.doc().unwrap().clone());
    assert!(clipboard::load_system_text(&mut target, &serialized));
    assert!(!clipboard::from_active(&target));
    run(&mut target, "battman", rename_area(false));
    run(&mut target, "battman", json!({"name":"TAG","action":"edit","tag":"BED","newTag":"AREA"}));
    for (cmd, args) in [
        ("pasteclip", json!({"at":[0,9000]})),
        ("pasteblock", json!({"at":[0,9000]})),
        ("import", json!({"path":path})),
        ("insert", json!({"name":"TRANSFER","file":path,"at":[0,18000]})),
    ] {
        let before = target.state().unwrap().doc.clone();
        assert!(target.execute(cmd, &args).is_err(), "{cmd} accepted the former BED field");
        assert!(Arc::ptr_eq(&before, &target.state().unwrap().doc));
    }
    run(&mut target, "attsync", json!({"name":"TAG"}));
    assert_eq!(field(&target, t, "SIZE"), "20.00 m²");
    assert_eq!(area(&mut target, t), "KING");

    // Changing either default after renaming cannot make the missing BED field safe to drop.
    for (size, bed) in [("0.0 m²", "KING"), ("18.35 m²", "")] {
        let mut target = open(studio(4, &[("SIZE", size), ("AREA", bed)], Vec::new()));
        assert!(clipboard::load_system_text(&mut target, &serialized));
        let before = target.state().unwrap().doc.clone();
        assert!(target.execute("import", &json!({"path":path})).is_err());
        assert!(target.execute("pasteclip", &json!({"at":[0,9000]})).is_err());
        assert!(Arc::ptr_eq(&before, &target.state().unwrap().doc));
    }

    // Unrelated definitions can have different handles, order and presentation.
    let d = studio(4, &[("BED", "KING"), ("AREA", "0.00 m²")], Vec::new());
    let mut target = open(d);
    assert!(clipboard::load_system_text(&mut target, &serialized));
    run(&mut target, "pasteclip", json!({"at":[0,9000]}));
    run(&mut target, "import", json!({"path":path}));
    run(&mut target, "attsync", json!({"name":"TAG"}));
    assert_eq!(labels(&target).len(), 2);
    for t in labels(&target) {
        assert_eq!(area(&mut target, t), "20.00 m²");
        assert_eq!(field(&target, t, "BED"), "KING");
    }
}

#[test]
fn entdel_validates_a_room_label_before_restoring_it() {
    for rename in [false, true] {
        let (mut s, _, t) = tagged();
        s.cmdline(&format!(r#"(progn (setq label (handent "{}")) (entdel label))"#, t.hex())).unwrap();
        if rename {
            run(&mut s, "battman", rename_area(false));
        }
        let result = s.cmdline("(entdel label)");
        if rename {
            assert!(result.is_err() || s.log.iter().any(|e| e.contains("room label")));
            run(&mut s, "attsync", json!({"name":"TAG"}));
            assert!(s.doc().unwrap().entity(t).is_none());
        } else {
            result.unwrap();
            widen(&mut s, 0.0, 0.0);
            assert_eq!(area(&mut s, t), "24.00 m²");
        }
    }
}

#[test]
fn xref_bind_checks_host_fields_including_nested_labels() {
    let temp = TempDir::new("roomtag-bind");
    for nested in [false, true] {
        let (mut source, _, t) = tagged();
        if nested {
            run(&mut source, "block", json!({"name":"OUTER","handles":[t.hex()],"keep":"delete"}));
            run(&mut source, "insert", json!({"name":"OUTER","at":[0,9000]}));
        }
        let path = file_of(&mut source, &temp, "room.dxf");
        for compatible in [false, true] {
            let mut d = if compatible { plain() } else { constant_tag() };
            if !compatible {
                let name = Entity::new(d.new_handle(), EntityKind::AttDef(attdef(100.0, "NAME", "ROOM")));
                Arc::make_mut(d.blocks.get_mut("TAG").unwrap()).entities.push(name);
            }
            let mut s = open(d);
            run(&mut s, "xattach", json!({"path":path,"at":[0,0]}));
            let bind = json!({"option":"bind","names":"room","insert":true});
            if compatible {
                run(&mut s, "-xref", bind);
                assert!(s.doc().unwrap().block("room").unwrap().xref_path.is_none());
                assert!(s.doc().unwrap().block("room|TAG").is_none());
            } else {
                let before = s.state().unwrap().doc.clone();
                assert!(s.execute("-xref", &bind).is_err(), "nested={nested}");
                assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
            }
        }
    }
}

#[test]
fn redefinition_preserves_carried_values() {
    for cmd in ["blockreplace", "bsaveas"] {
        for (fields, compatible) in [
            ([("AREA", "ROOM"), ("SIZE", "18.35 m²")], false),
            ([("AREA", ""), ("SIZE", "0.0 m²")], false),
            ([("AREA", "ROOM"), ("NAME", "18.35 m²")], false),
            ([("AREA", "0.0 m²"), ("NAME", "OFFICE")], true),
        ] {
            let mut d = studio(4, &[("NAME", "ROOM"), ("AREA", "18.35 m²")], Vec::new());
            add_block(&mut d, "OTHER", &fields, Vec::new());
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","attribs":{"NAME":"LOBBY"}})));
            let args = if cmd == "bsaveas" {
                run(&mut s, "bedit", json!({"name":"OTHER"}));
                json!({"name":"TAG","replace":true})
            } else {
                json!({"block":"TAG","with":"OTHER"})
            };
            let before = s.state().unwrap().drawing().clone();
            if compatible {
                run(&mut s, cmd, args);
            } else {
                assert!(s.execute(cmd, &args).is_err(), "{cmd} accepted {fields:?}");
                assert!(Arc::ptr_eq(&before, s.state().unwrap().drawing()));
            }
            if cmd == "bsaveas" {
                run(&mut s, "bclose", json!({"save":false}));
            }
            let block = if compatible && cmd == "blockreplace" { "OTHER" } else { "TAG" };
            run(&mut s, "attsync", json!({"name":block}));
            widen(&mut s, 0.0, 0.0);
            assert_eq!(field(&s, t, "NAME"), "LOBBY");
            assert_eq!(area(&mut s, t), if compatible { "24.0 m²" } else { "24.00 m²" });
        }
    }
}

#[test]
fn xref_insert_bind_preserves_carried_values() {
    let temp = TempDir::new("roomtag-bind");
    for nested in [false, true] {
        let mut d = studio(4, &[("NAME", "ROOM"), ("AREA", "18.35 m²")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut source = open(d);
        let t = handle(&run(&mut source, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","attribs":{"NAME":"LOBBY"}})));
        if nested {
            run(&mut source, "block", json!({"name":"OUTER","handles":[t.hex()],"keep":"delete"}));
            run(&mut source, "insert", json!({"name":"OUTER","at":[0,0]}));
        }
        let path = file_of(&mut source, &temp, "floor.dxf");
        let mut s = open(studio(4, &[("AREA", "ROOM"), ("SIZE", "18.35 m²")], Vec::new()));
        let x = handle(&run(&mut s, "xattach", json!({"path":path,"at":[0,0]})));
        let before = s.state().unwrap().doc.clone();
        assert!(s.execute("-xref", &json!({"option":"bind","names":"floor","insert":true})).is_err(), "nested={nested}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        run(&mut s, "-xref", json!({"option":"bind","names":"floor","insert":false}));
        run(&mut s, "explode", json!({"handles":[x.hex()]}));
        if nested {
            let outer =
                s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "floor$0$OUTER")).unwrap().handle;
            run(&mut s, "explode", json!({"handles":[outer.hex()]}));
        }
        run(&mut s, "attsync", json!({"name":"floor$0$TAG"}));
        let label = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "floor$0$TAG")).unwrap().handle;
        assert_eq!(field(&s, label, "NAME"), "LOBBY");
    }
}

#[test]
fn signed_measurements_do_not_set_the_unit() {
    for (sample, initial, stretched) in [
        ("GROSS AREA (SF) ≈250", "20.00", "24.00"),
        ("GROSS AREA (SF) ~250", "20.00", "24.00"),
        ("GROSS AREA (SF) + / - 250", "20.00", "24.00"),
        ("GROSS AREA (SF) +/- 250", "20.00", "24.00"),
        ("GROSS AREA (SF) %%p250", "20.00", "24.00"),
        ("GROSS AREA (SF) ±250", "20.00", "24.00"),
        ("NET (SF)", "215.28", "258.33"),
        ("NET (SF) / 2A", "215.28", "258.33"),
        ("GROSS AREA (SF) 250ft²", "20.00", "24.00"),
    ] {
        // Its own tag: a reference carrying GROSS draws that attribute instead of a constant GROSS.
        let mut constant = attdef(0.0, "HEADING", sample);
        constant.constant = true;
        for kind in [None, Some(EntityKind::AttDef(constant)), Some(fixed(sample)), Some(EntityKind::MText(mtext(sample)))] {
            let entered = if kind.is_none() { sample } else { "" };
            let mut d = studio(4, &[("AREA", "0.00"), ("GROSS", "")], kind.into_iter().collect());
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"GROSS":entered}})));
            assert_eq!(area(&mut s, t), initial, "{sample}");
            widen(&mut s, 0.0, 0.0);
            assert_eq!(area(&mut s, t), stretched, "{sample}");
        }
    }
}

#[test]
fn nearby_crossings_are_distinct_from_shared_corners() {
    for scale in [0.001, 1.0, 1000.0] {
        for width in [5000.0, 25_000.0] {
            let (w, h) = (width * scale, 4000.0 * scale);
            let mut d = plain();
            let crossing = outline(&mut d, &[(0.0, 0.0, 0.0), (w, 0.0, -1.001), (w, h, 0.0), (0.0, h, 0.0)], true);
            let tangent = outline(&mut d, &[(0.0, 0.0, 0.0), (w, 0.0, -1.0), (w, h, 0.0), (0.0, h, 0.0)], true);
            let mut s = open(d);
            let e = refusal(&mut s, json!({"block":"TAG","outline":crossing.hex()}));
            assert!(e.contains("crosses itself"), "{e}");
            tag(&mut s, tangent);
        }
    }
}

#[test]
fn a_new_area_field_cannot_take_over_the_old_field() {
    assert_area_reassignment_refused("18.35 m²", "ZONE A", "18.35 m²");
    assert_area_reassignment_refused("18.35 m²", "ZONE A", "0.0 m²");
}

#[test]
fn a_linked_blank_sample_identifies_the_measured_field() {
    assert_area_reassignment_refused("", "ZONE A", "18.35 m²");
}

#[test]
fn a_zone_ending_in_zero_is_not_a_measurement_sample() {
    assert_area_reassignment_refused("18.35 m²", "ZONE 0", "18.35 m²");
}

fn assert_area_reassignment_refused(old_sample: &str, zone: &str, new_sample: &str) {
    let temp = TempDir::new("roomtag-moved-area");
    let fields = [("NAME", "ROOM"), ("AREA", zone), ("SQM", new_sample)];
    for cmd in ["blockreplace", "bsaveas", "import", "-xref"] {
        let mut d = studio(4, &[("NAME", "ROOM"), ("AREA", old_sample)], Vec::new());
        add_block(&mut d, "OTHER", &fields, Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","attribs":{"NAME":"LOBBY"}})));
        let args = match cmd {
            "blockreplace" => json!({"block":"TAG","with":"OTHER"}),
            "bsaveas" => {
                run(&mut s, "bedit", json!({"name":"OTHER"}));
                json!({"name":"TAG","replace":true})
            }
            _ => {
                let path = file_of(&mut s, &temp, "floor.dxf");
                s = open(studio(4, &fields, Vec::new()));
                if cmd == "import" {
                    json!({"path":path})
                } else {
                    run(&mut s, "xattach", json!({"path":path,"at":[0,0]}));
                    json!({"option":"bind","names":"floor","insert":true})
                }
            }
        };
        let before = s.state().unwrap().drawing().clone();
        let context = format!("{cmd}: AREA={old_sample:?} to AREA={zone}, SQM={new_sample}");
        let err = s.execute(cmd, &args).expect_err(&context).to_string();
        assert!(err.contains("AREA"), "{err}");
        assert!(Arc::ptr_eq(&before, s.state().unwrap().drawing()));
        if cmd == "bsaveas" {
            run(&mut s, "bclose", json!({"save":false}));
        }
        if matches!(cmd, "blockreplace" | "bsaveas") {
            assert_eq!(field(&s, t, "NAME"), "LOBBY");
            assert_eq!(area(&mut s, t), if old_sample.is_empty() { "20.00" } else { "20.00 m²" });
        }
    }
}

#[test]
fn replacement_keeps_valid_area_formats_and_existing_secondary_values() {
    for (had_secondary, new_format, expected) in [(false, "0,0 m²", "24,0 m²"), (false, "NET: 0", "NET: 24"), (true, "ZONE A", "24.00")] {
        let mut before = vec![("NAME", "ROOM"), ("AREA", "18.35 m²")];
        if had_secondary {
            before.push(("SQM", "0.0 m²"));
        }
        let mut d = studio(4, &before, Vec::new());
        add_block(&mut d, "OTHER", &[("NAME", "ROOM"), ("AREA", new_format), ("SQM", "0.0 m²")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","attribs":{"NAME":"LOBBY","SQM":"19.00"}})));
        run(&mut s, "blockreplace", json!({"block":"TAG","with":"OTHER"}));
        widen(&mut s, 0.0, 0.0);
        assert_eq!(area(&mut s, t), expected);
        assert_eq!(field(&s, t, "NAME"), "LOBBY");
        assert_eq!(field(&s, t, "SQM"), if had_secondary { "19.00" } else { "0.0 m²" });
    }
}

#[test]
fn duplicate_editable_tags_are_refused_before_roomtag_answers() {
    let mut d = studio(4, &[("AREA", "0.00 m²"), ("NOTE", "FIRST"), ("note", "SECOND")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let e = refusal(&mut s, json!({"block":"TAG","outline":o.hex(),"attribs":{"NOTE":"VIP"}}));
    assert!(e.to_ascii_uppercase().contains("NOTE"), "{e}");
    s.cmdline("ROOMTAG").unwrap();
    let _ = s.cmdline("TAG");
    assert!(said(&s, "rename one of the attributes"));
    assert!(s.prompt_text().contains("block"));
    assert!(labels(&s).is_empty());
}

#[test]
fn duplicate_editable_tags_are_refused_on_replace_and_import() {
    let temp = TempDir::new("roomtag-duplicate-transfer");
    let duplicates = [("AREA", "0.00 m²"), ("NOTE", "FIRST"), ("note", "SECOND")];
    let mut d = studio(4, &duplicates[..2], Vec::new());
    add_block(&mut d, "OTHER", &duplicates, Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut source = open(d);
    tag(&mut source, o);
    let path = file_of(&mut source, &temp, "labels.dxf");
    let mut target = open(studio(4, &duplicates, Vec::new()));
    for (s, cmd, args) in [(&mut source, "blockreplace", json!({"block":"TAG","with":"OTHER"})), (&mut target, "import", json!({"path":path}))] {
        let before = s.state().unwrap().doc.clone();
        let e = s.execute(cmd, &args).expect_err(cmd).to_string();
        assert!(e.to_ascii_uppercase().contains("NOTE"), "{e}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    }
}

#[test]
fn sync_cannot_collapse_individually_edited_legacy_room_attributes() {
    let mut d = studio(4, &[("AREA", "0.00 m²"), ("NOTE", "FIRST")], Vec::new());
    add_block(&mut d, "OTHER", &[], vec![fixed("ROOM")]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    let ordinary = handle(&run(&mut s, "insert", json!({"name":"TAG","at":[0,8000]})));
    let mut d = s.doc().unwrap().clone();
    let dup = Entity::new(d.new_handle(), EntityKind::AttDef(attdef(-700.0, "note", "SECOND")));
    Arc::make_mut(d.blocks.get_mut("TAG").unwrap()).entities.push(dup);
    d.model.modify(t, |e| {
        if let EntityKind::Insert(ins) = &mut e.kind {
            ins.attribs[1].text.value = "LOBBY".into();
            ins.attribs.push(attdef(-700.0, "note", "VIP"));
        }
    });
    let mut s = open(d);
    let before = s.state().unwrap().doc.clone();
    for (cmd, args) in [("attsync", json!({"name":"TAG"})), ("blockreplace", json!({"block":"TAG","with":"OTHER"}))] {
        let e = s.execute(cmd, &args).expect_err("duplicate room attributes").to_string();
        assert!(e.to_ascii_uppercase().contains("NOTE"), "{e}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    }
    assert_eq!(reference(&s, t).attribs[1].text.value, "LOBBY");
    assert_eq!(reference(&s, t).attribs[2].text.value, "VIP");
    erase(&mut s, t);
    run(&mut s, "attsync", json!({"name":"TAG"}));
    assert_eq!(reference(&s, ordinary).attribs.len(), 3);
}

#[test]
fn rotated_tangent_area_survives_a_large_move_and_reopen() {
    let temp = TempDir::new("roomtag-tangent");
    let mut d = plain();
    let o = outline(&mut d, &[(0.0, 0.0, 0.0), (5000.0, 0.0, -1.0), (5000.0, 4000.0, 0.0), (0.0, 4000.0, 0.0)], true);
    let crossing = outline(&mut d, &[(0.0, 0.0, 0.0), (5000.0, 0.0, -1.000_001), (5000.0, 4000.0, 0.0), (0.0, 4000.0, 0.0)], true);
    let mut s = open(d);
    let t = tag(&mut s, o);
    let handles = [o.hex(), t.hex(), crossing.hex()];
    run(&mut s, "rotate", json!({"handles":handles,"base":[0,0],"angle":45}));
    assert_eq!(area(&mut s, t), "13.72 m²");
    let delta = json!({"handles":handles,"delta":[435000000,2780000000_i64]});
    run(&mut s, "move", delta.clone());
    assert_eq!(area(&mut s, t), "13.72 m²");
    undo(&mut s);
    assert_eq!(area(&mut s, t), "13.72 m²");
    run(&mut s, "move", delta);
    let path = file_of(&mut s, &temp, "tangent.dxf");
    let mut reopened = reopen(&path);
    assert_eq!(area(&mut reopened, t), "13.72 m²");
    assert!(refusal(&mut reopened, json!({"block":"TAG","outline":crossing.hex()})).contains("crosses itself"));
}

fn constant_note_drawing() -> Drawing {
    let mut d = plain();
    let mut constant = attdef(0.0, "NOTE", "FIXED");
    constant.constant = true;
    let mut b = Block::new("TAG");
    for a in [constant, attdef(-300.0, "NOTE", "DESC"), attdef(-600.0, "AREA", "0.00 m²")] {
        b.entities.push(Entity::new(d.new_handle(), EntityKind::AttDef(a)));
    }
    d.blocks.insert("TAG".into(), Arc::new(b));
    d
}

fn constant_before_editable_note() -> (Session, Handle, Handle) {
    let mut d = constant_note_drawing();
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let label = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"NOTE":"VIP"}})));
    let ordinary = handle(&run(&mut s, "insert", json!({"name":"TAG","at":[0,8000],"attribs":{"NOTE":"OTHER"}})));
    (s, label, ordinary)
}

#[test]
fn renaming_a_constant_does_not_rename_an_editable_attribute() {
    for sync in [true, false] {
        let (mut s, label, ordinary) = constant_before_editable_note();
        let result = run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"NOTE","newTag":"LEGEND","sync":sync}));
        assert_eq!(result["attributes"][0]["tag"], "LEGEND");
        assert_eq!(result["attributes"][0]["default"], "FIXED");
        assert_eq!(result["attributes"][1]["tag"], "NOTE");
        for sync_later in [false, true] {
            if sync_later {
                run(&mut s, "attsync", json!({"name":"TAG"}));
            }
            assert_eq!(field(&s, label, "NOTE"), "VIP", "sync={sync}, sync_later={sync_later}");
            assert_eq!(field(&s, ordinary, "NOTE"), "OTHER");
            assert_eq!(area(&mut s, label), "20.00 m²");
        }
    }
}

#[test]
fn converting_a_constant_cannot_create_a_duplicate_editable_tag() {
    for sync in [true, false] {
        let (mut s, label, ordinary) = constant_before_editable_note();
        let before = s.state().unwrap().doc.clone();
        let args = json!({"name":"TAG","action":"edit","tag":"NOTE","constant":false,"sync":sync});
        let err = s.execute("battman", &args).expect_err("duplicate editable NOTE").to_string();
        assert!(err.contains("NOTE"), "{err}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "sync={sync}");
        assert_eq!(field(&s, label, "NOTE"), "VIP");
        assert_eq!(field(&s, ordinary, "NOTE"), "OTHER");
    }
    let (mut s, label, ordinary) = constant_before_editable_note();
    let before = s.state().unwrap().doc.clone();
    for input in ["BATTMAN", "TAG", "Edit", "NOTE", "Constant"] {
        s.cmdline(input).unwrap();
    }
    let _ = s.cmdline("No");
    assert!(said(&s, "only editable attribute"));
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    assert_eq!(field(&s, label, "NOTE"), "VIP");
    s.cancel();
    erase(&mut s, label);
    let result = run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"NOTE","constant":false}));
    assert_eq!(result["attributes"][0]["constant"], false);
    assert_eq!(reference(&s, ordinary).attribs.iter().filter(|a| a.tag == "NOTE").count(), 2);
}

#[test]
fn replacement_recognizes_formatted_integer_measurements() {
    for sample in ["NET AREA = 0", "NET: 0"] {
        moved_measurement("ZONE A", sample, Vec::new());
    }
}

#[test]
fn replacement_ignores_hidden_constant_secondary_measurement() {
    let mut fixed = attdef(-300.0, "SQM", "0.00 m²");
    fixed.constant = true;
    fixed.invisible = true;
    moved_measurement("ZONE 0", "18.35 m²", vec![EntityKind::AttDef(fixed)]);
}

fn moved_measurement(zone: &str, sample: &str, extras: Vec<EntityKind>) {
    let mut d = studio(4, &[("AREA", "18.35 m²")], extras);
    add_block(&mut d, "OTHER", &[("AREA", zone), ("SQM", sample)], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"}));
    let before = s.state().unwrap().doc.clone();
    let error = s.execute("blockreplace", &json!({"block":"TAG","with":"OTHER"})).expect_err(sample);
    assert!(error.to_string().contains("AREA"), "{error}");
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
}

#[test]
fn replacement_requires_a_trustworthy_retained_area_sample() {
    for sample in ["ZONE = 1", "ZONE: 1", "ZONE = 0", "ZONE: 0", "ZONE = 0.00", "LEVEL: 00", "SECTOR XX.XX"] {
        moved_measurement(sample, "18.35 m²", Vec::new());
    }
    for (sample, expected) in [("NET AREA = 0", "NET AREA = 24"), ("NET: 0", "NET: 24")] {
        let mut d = studio(4, &[("AREA", "18.35 m²")], Vec::new());
        add_block(&mut d, "OTHER", &[("AREA", sample), ("SQM", "18.35 m²")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
        run(&mut s, "blockreplace", json!({"block":"TAG","with":"OTHER"}));
        widen(&mut s, 0.0, 0.0);
        assert_eq!(area(&mut s, t), expected);
        assert_eq!(field(&s, t, "SQM"), "18.35 m²");
    }
}

#[test]
fn replacement_does_not_count_descriptive_text_as_an_existing_secondary_area() {
    for sample in ["ZONE: 1", "ZONE = 1", "ZONE: 0", "ZONE = 0.00", ""] {
        let mut d = studio(4, &[("AREA", "18.35 m²"), ("LABEL", sample)], Vec::new());
        add_block(&mut d, "OTHER", &[("AREA", "ZONE: 1"), ("LABEL", "0.00 m²")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"}));
        let before = s.state().unwrap().doc.clone();
        let error = s.execute("blockreplace", &json!({"block":"TAG","with":"OTHER"})).expect_err(sample);
        assert!(error.to_string().contains("AREA"), "{error}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    }
}

#[test]
fn replacement_distinguishes_new_area_samples_from_unchanged_notes() {
    for (sample, label, expected) in [
        ("ZONE: 0", "NET AREA 0", None),
        ("ZONE: 0", "NET AREA .... 0", None),
        ("ZONE: 0", "GROSS 0", None),
        ("NET AREA 0", "GROSS 0", Some("NET AREA 24")),
        ("NET AREA .... 0", "GROSS 0", Some("NET AREA .... 24")),
        ("GROSS 0", "NET AREA 0", Some("GROSS 24")),
        ("GROSS .... 0", "NET AREA 0", Some("GROSS .... 24")),
        ("XX.XXft²", "0.00 m²", Some("258.33ft²")),
        ("XX.XXm²", "0.00 m²", Some("24.00m²")),
        ("XX,XXsqm", "0.00 m²", Some("24,00sqm")),
        ("A: 0.00", "ZONE: 1", Some("A: 24.00")),
        ("A: 0.00", "LEVEL: 00", Some("A: 24.00")),
    ] {
        for cmd in ["blockreplace", "bsaveas"] {
            let previous = format!("{sample}.00");
            let original = if sample.starts_with("NET") || sample.starts_with("GROSS") { previous.as_str() } else { "18.35 m²" };
            let mut fields = vec![("AREA", original)];
            if sample == "A: 0.00" {
                fields.push(("LABEL", label));
            }
            let mut d = studio(4, &fields, Vec::new());
            add_block(&mut d, "OTHER", &[("AREA", sample), ("LABEL", label)], Vec::new());
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
            let args = if cmd == "bsaveas" {
                run(&mut s, "bedit", json!({"name":"OTHER"}));
                json!({"name":"TAG","replace":true})
            } else {
                json!({"block":"TAG","with":"OTHER"})
            };
            let Some(expected) = expected else {
                let before = s.state().unwrap().drawing().clone();
                let err = s.execute(cmd, &args).expect_err(label);
                assert!(err.to_string().contains("AREA"), "{err}");
                assert!(Arc::ptr_eq(&before, s.state().unwrap().drawing()));
                continue;
            };
            run(&mut s, cmd, args);
            if cmd == "bsaveas" {
                run(&mut s, "bclose", json!({"save":false}));
                run(&mut s, "attsync", json!({"name":"TAG"}));
            }
            widen(&mut s, 0.0, 0.0);
            assert_eq!(area(&mut s, t), expected);
            assert_eq!(field(&s, t, "LABEL"), label);
        }
    }
}

#[test]
fn deferred_area_removal_refuses_to_discard_pending_renames() {
    area_removal(false);
}

#[test]
fn bsaveas_refuses_to_discard_pending_renames() {
    area_removal(true);
}

fn area_removal(save_as: bool) {
    let mut d = studio(4, &[("AREA", "18.35 m²"), ("NOTE", "DESC")], Vec::new());
    add_block(&mut d, "OTHER", &[("LEGEND", "DESC")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","attribs":{"NOTE":"VIP"}})));
    run(&mut s, "battman", json!({"name":"TAG","tag":"NOTE","action":"edit","newTag":"LEGEND","sync":false}));
    let remove = |sync| json!({"name":"TAG","tag":"AREA","action":"remove","sync":sync});
    let (cmd, args) = if save_as {
        run(&mut s, "bedit", json!({"name":"OTHER"}));
        ("bsaveas", json!({"name":"TAG","replace":true}))
    } else {
        ("battman", remove(false))
    };
    let before = s.state().unwrap().doc.clone();
    let host_before = s.state().unwrap().drawing().clone();
    let error = s.execute(cmd, &args).expect_err("the pending rename must survive removal");
    assert!(error.to_string().contains("ATTSYNC"), "{error}");
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    assert!(Arc::ptr_eq(&host_before, s.state().unwrap().drawing()));
    if save_as {
        run(&mut s, "bclose", json!({"save":false}));
    }
    assert_eq!(field(&s, t, "NOTE"), "VIP");
    run(&mut s, "battman", remove(true));
    assert_eq!(field(&s, t, "LEGEND"), "VIP");
    assert!(reference(&s, t).attribs.iter().all(|a| a.tag != "AREA"));
    undo(&mut s);
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24.00 m²");
    assert_eq!(field(&s, t, "NOTE"), "VIP");
    run(&mut s, "attsync", json!({"name":"TAG"}));
    if save_as {
        run(&mut s, "bedit", json!({"name":"OTHER"}));
        run(&mut s, cmd, args);
        run(&mut s, "bclose", json!({"save":false}));
    } else {
        run(&mut s, "battman", remove(false));
    }
    assert_eq!(area(&mut s, t), UNKNOWN);
    run(&mut s, "attsync", json!({"name":"TAG"}));
    assert_eq!(field(&s, t, "LEGEND"), "VIP");
    assert!(reference(&s, t).attribs.iter().all(|a| a.tag != "AREA"));
}

#[test]
fn replacement_compares_to_the_editable_note_default() {
    for (entered, allowed) in [("FIXED", false), ("DESC", true)] {
        let mut d = constant_note_drawing();
        let o = room(&mut d, 0.0, 0.0);
        add_block(&mut d, "OTHER", &[("AREA", "0.00 m²")], Vec::new());
        let mut s = open(d);
        run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","attribs":{"NOTE":entered}}));
        let before = s.state().unwrap().doc.clone();
        let result = s.execute("blockreplace", &json!({"block":"TAG","with":"OTHER"}));
        if allowed {
            result.unwrap();
        } else {
            assert!(result.unwrap_err().to_string().contains("NOTE"));
            assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        }
    }
}

#[test]
fn restoration_preserves_note_after_constant_rename() {
    restore(false);
}

#[test]
fn restoration_rejects_editable_rename_after_reorder() {
    restore(true);
}

fn restore(rename_editable: bool) {
    for cmd in ["oops", "pasteclip"] {
        for sync in [false, true] {
            let (mut s, label, ordinary) = constant_before_editable_note();
            erase(&mut s, ordinary);
            if cmd == "oops" {
                erase(&mut s, label);
            } else {
                run(&mut s, "copyclip", json!({"handles":[label.hex()]}));
            }
            if rename_editable {
                run(&mut s, "battman", json!({"name":"TAG","action":"down","tag":"NOTE"}));
            }
            run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"NOTE","newTag":"LEGEND","sync":sync}));
            let before = s.state().unwrap().doc.clone();
            let result = s.execute(cmd, &json!({"at":[0,9000]}));
            if rename_editable {
                assert!(result.expect_err(cmd).to_string().contains("NOTE"));
                assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
            } else {
                result.unwrap();
                run(&mut s, "attsync", json!({"name":"TAG"}));
                let restored = labels(&s);
                assert_eq!(restored.len(), if cmd == "oops" { 1 } else { 2 });
                assert!(restored.into_iter().all(|h| field(&s, h, "NOTE") == "VIP"));
            }
        }
    }
}

#[test]
fn battman_checks_proposed_mapping_before_editing() {
    for mode in ["defer", "sync", "interactive"] {
        let (mut s, label, _) = constant_before_editable_note();
        for _ in 0..2 {
            run(&mut s, "battman", json!({"name":"TAG","action":"remove","tag":"NOTE","sync":false}));
        }
        let before = s.state().unwrap().doc.clone();
        if mode == "interactive" {
            for input in ["BATTMAN", "TAG", "Edit", "AREA", "Tag"] {
                s.cmdline(input).unwrap();
            }
            let _ = s.cmdline("NOTE");
            assert!(said(&s, "only editable attribute"));
        } else {
            let error =
                s.execute("battman", &json!({"name":"TAG","action":"edit","tag":"AREA","newTag":"NOTE","sync":mode == "sync"})).expect_err(mode);
            assert!(error.to_string().contains("NOTE"), "{error}");
        }
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "{mode}");
        assert_eq!(field(&s, label, "NOTE"), "VIP");
    }
}

#[test]
fn a_rotated_four_arc_circle_keeps_its_area() {
    let temp = TempDir::new("roomtag-circle");
    let mut d = plain();
    let b = 0.41421356237309503;
    let o = outline(&mut d, &[(2000.0, 0.0, b), (0.0, 2000.0, b), (-2000.0, 0.0, b), (0.0, -2000.0, b)], true);
    let overlap = outline(&mut d, &[(2000.0, 0.0, b), (0.0, 2000.0, -1.0), (0.0, -2000.0, 0.0)], true);
    let crossing = outline(&mut d, &[(2000.0, 2000.0, -1.0), (0.0, 0.0, -2.414213562373095), (0.0, -2000.0, 0.0)], true);
    let mut s = open(d);
    let t = tag(&mut s, o);
    assert_eq!(area(&mut s, t), "12.57 m²");
    let rotate = json!({"handles":[o.hex()],"base":[0,0],"angle":90});
    run(&mut s, "rotate", rotate.clone());
    assert_eq!(area(&mut s, t), "12.57 m²");
    undo(&mut s);
    assert_eq!(area(&mut s, t), "12.57 m²");
    run(&mut s, "rotate", rotate);
    let path = file_of(&mut s, &temp, "circle.dxf");
    let mut reopened = reopen(&path);
    assert_eq!(area(&mut reopened, t), "12.57 m²");
    assert!(refusal(&mut reopened, json!({"block":"TAG","outline":overlap.hex()})).contains("crosses itself"));
    assert!(refusal(&mut reopened, json!({"block":"TAG","outline":crossing.hex()})).contains("crosses itself"));
}

#[test]
fn roomtag_refuses_external_and_dependent_blocks() {
    let temp = TempDir::new("roomtag-dependent");
    let (mut source, _, t) = tagged();
    let path = file_of(&mut source, &temp, "room.dxf");
    let mut d = Drawing::new_metric();
    let o = room(&mut d, 0.0, 0.0);
    let mut prior = Drawing::new_metric();
    add_block(&mut prior, "room", &[("AREA", "0.00")], Vec::new());
    let previous_outline = room(&mut prior, 0.0, 0.0);
    let mut s = open(prior);
    run(&mut s, "roomtag", json!({"block":"room","outline":previous_outline.hex()}));
    s.open_drawing(d, "host", None);
    run(&mut s, "xattach", json!({"path":path,"at":[10000,0]}));
    for block in ["room", "room|TAG"] {
        assert!(refusal(&mut s, json!({"block":block,"outline":o.hex(),"areaTag":"AREA"})).contains("xref"));
    }
    s.cmdline("ROOMTAG").unwrap();
    assert!(s.prompt_text().contains("Starter"));
    s.cmdline("room|TAG").unwrap();
    assert!(s.prompt_text().contains("Starter"));

    // Simulate a host label saved by a version that allowed dependent blocks.
    let mut legacy_host = open(source.doc().unwrap().clone());
    run(&mut legacy_host, "xattach", json!({"path":path,"at":[10000,0]}));
    let mut old = legacy_host.doc().unwrap().clone();
    old.modify_entity(t, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.block = "room|TAG".into();
        }
    })
    .unwrap();
    let legacy = temp.file("legacy.dxf", cadcraft_io::write(&old, "legacy.dxf").unwrap());
    let mut reopened = reopen(&legacy);
    assert_eq!(area(&mut reopened, t), UNKNOWN);
}

#[test]
fn dynamic_parent_rename_keeps_the_selected_area_unit() {
    for dual in [true, false] {
        let mut d = dynamic_door();
        d.header.set_i64("INSUNITS", 4);
        let mut entities = vec![EntityKind::AttDef(attdef(0.0, "AREA", "0.00")), EntityKind::AttDef(attdef(1.0, "LABEL", "SF"))];
        if dual {
            entities.push(fixed("m2"));
        }
        for kind in entities {
            let h = d.new_handle();
            Arc::make_mut(d.blocks.get_mut("Door").unwrap()).entities.push(Entity::new(h, kind));
        }
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"Door","outline":o.hex(),"unit":"ft2"})));
        run(&mut s, "blocks.reference.set", json!({"handle":t.hex(),"name":"Width","value":30}));
        assert!(reference(&s, t).block.starts_with('*'));
        assert_eq!(field(&s, t, "AREA"), "215.28");
        for sync in [false, true] {
            let before = s.state().unwrap().doc.clone();
            let rename = json!({"name":"Door","action":"edit","tag":"LABEL","newTag":"HEADING","sync":sync});
            assert!(s.execute("battman", &rename).unwrap_err().to_string().contains("select the area unit"));
            assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
            assert_eq!(field(&s, t, "AREA"), "215.28");
        }
        run(&mut s, "setvar", json!({"name":"INSUNITS","value":0}));
        let rename = json!({"name":"Door","action":"edit","tag":"LABEL","newTag":"HEADING"});
        assert!(s.execute("battman", &rename).is_err());
        run(&mut s, "setvar", json!({"name":"INSUNITS","value":4}));
        assert_eq!(field(&s, t, "AREA"), "215.28");
        run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"LABEL":"m2"}}));
        assert_eq!(field(&s, t, "AREA"), "20.00");
    }
}

#[test]
fn nested_lisp_command_checks_the_edited_outline() {
    use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec, set_entity_sub_record};
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    set_entity_sub_record(cadcraft_io::entity_sub_record);
    for command in [r#""_.CIRCLE" '(20 20) 1"#, r#""_.REGENALL""#] {
        let mut d = studio(0, &[("AREA", "0.00")], Vec::new());
        let o = rect(&mut d, 0.0, 0.0, 5.0, 4.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        s.cmdline(&format!(
        r#"(progn (setq ed (entget (handent "{}"))) (entmod (subst '(10 -1.0 3.0) '(10 5.0 0.0) ed)) (command {command}) (princ (strcat "inner area: " (cdr (assoc 1 (entget (entnext (handent "{}"))))))))"#,
        o.hex(), t.hex()
    )).unwrap();
        assert!(said(&s, "inner area: ####"), "{:?}", s.log);
    }
}

#[test]
fn unitless_interactive_label_checks_the_entered_unit() {
    for (sample, fixed_text) in [("0.00 m\u{b2}", vec![]), ("0.00", vec![fixed("m2")])] {
        let mut d = studio(0, &[("NAME", ""), ("AREA", sample)], fixed_text);
        let o = rect(&mut d, 0.0, 0.0, 5.0, 4.0);
        let mut s = open(d);
        let _ = s.script(&format!("ROOMTAG\nTAG\n{}\n", o.hex()));
        assert!(said(&s, "the drawing has none"), "{:?}", s.log);
    }
    let mut d = studio(0, &[("UNIT", "SF"), ("AREA", "0.00")], Vec::new());
    let o = rect(&mut d, 0.0, 0.0, 5.0, 4.0);
    let mut s = open(d);
    s.script(&format!("ROOMTAG\nTAG\n{}\n10,20\n", o.hex())).unwrap();
    assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some("SF"), "{:?}", s.log);
    let _ = s.input(cadcraft_engine::Input::Enter);
    assert!(labels(&s).is_empty());
    assert!(said(&s, "the drawing has none"), "{:?}", s.log);
    s.script("10,20\ndrawing units\n").unwrap();
    assert_eq!(areas(&mut s), ["20.00"], "{:?}", s.log);
}

#[test]
fn burst_reads_the_active_drawing_inside_bedit() {
    let (mut s, o, t) = tagged();
    run(&mut s, "bedit", json!({"name":"<Current Drawing>"}));
    s.cmdline(&format!(r#"(progn (entdel (handent "{}")) (command "_.BURST" (handent "{}") ""))"#, o.hex(), t.hex())).unwrap();
    assert!(labels(&s).is_empty(), "{:?}", s.log);
    assert!(s.doc().unwrap().model.iter().any(|e| matches!(&e.kind, EntityKind::Text(t) if t.value == UNKNOWN)), "{:?}", s.log);
    let temp = TempDir::new("roomtag-editor-save");
    let path = file_of(&mut s, &temp, "host.dxf");
    let mut host = reopen(&path);
    assert!(host.doc().unwrap().entity(o).is_some());
    assert_eq!(area(&mut host, t), "20.00 m²");
}

#[test]
fn nested_xref_cannot_remove_an_entered_room_note() {
    let temp = TempDir::new("roomtag-xref-note");
    let mut d = studio(4, &[("AREA", "0.00"), ("NOTE", "")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut src = open(d);
    run(&mut src, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"NOTE":"VIP"}}));
    let path = file_of(&mut src, &temp, "plan.dxf");
    let before = std::fs::read(&path).unwrap();
    let host = file_of(&mut open(plain()), &temp, "host.dxf");
    let mut s = reopen(&host);
    let x = handle(&run(&mut s, "xattach", json!({"path":"plan.dxf","at":[0,0]})));
    run(&mut s, "refedit", json!({"handle":x.hex(),"nested":"plan|TAG"}));
    let note = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "NOTE")).unwrap().handle;
    erase(&mut s, note);
    let result = s.execute("refclose", &json!({}));
    assert!(std::fs::read(&path).unwrap() == before, "REFCLOSE changed the xref file");
    assert!(result.unwrap_err().to_string().contains("NOTE"));
    assert!(s.doc().unwrap().refedit.is_some());
}

#[test]
fn oops_restores_geometry_and_can_retry_the_skipped_label() {
    let (mut s, _, t) = tagged();
    let c = handle(&run(&mut s, "circle", json!({"center":[10000,0],"radius":250})));
    run(&mut s, "erase", json!({"handles":[t.hex(),c.hex()]}));
    run(&mut s, "battman", rename_area(false));
    let mixed = run(&mut s, "oops", json!({}));
    assert_eq!(mixed["restored"], 1);
    assert!(!mixed["warnings"][0].as_str().unwrap().contains("invalid parameters"));
    assert!(mixed["warnings"][0].as_str().unwrap().contains("Skipped room label"));
    assert!(s.doc().unwrap().entity(t).is_none());
    assert!(s.doc().unwrap().entity(c).is_some());
    assert!(said(&s, "Skipped room label"));
    assert!(s.execute("oops", &json!({})).is_err());
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"SIZE","newTag":"AREA","sync":false}));
    assert_eq!(run(&mut s, "oops", json!({}))["restored"], 1);
    assert_eq!(field(&s, t, "AREA"), "20.00 m²");
}

#[test]
fn reused_dynamic_tag_cannot_add_a_conflicting_unit() {
    let mut d = dynamic_door();
    d.header.set_i64("INSUNITS", 4);
    for (tag, value) in [("AREA", "0.00"), ("UNIT", "SF"), ("OLD", "Room"), ("Y", "Other")] {
        let h = d.new_handle();
        Arc::make_mut(d.blocks.get_mut("Door").unwrap()).entities.push(Entity::new(h, EntityKind::AttDef(attdef(0.0, tag, value))));
    }
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"Door","outline":o.hex()})));
    run(&mut s, "blocks.reference.set", json!({"handle":t.hex(),"name":"Width","value":30}));
    run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"OLD":"m2"}}));
    run(&mut s, "battman", json!({"name":"Door","action":"edit","tag":"OLD","newTag":"X"}));
    assert_eq!(field(&s, t, "AREA"), "215.28");
    for sync in [true, false] {
        let before = s.state().unwrap().doc.clone();
        let rename = json!({"name":"Door","action":"edit","tag":"Y","newTag":"OLD","default":"m2","sync":sync});
        let result = s.execute("battman", &rename);
        assert!(result.is_err(), "area after rename: {}", field(&s, t, "AREA"));
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    }
    widen(&mut s, 0.0, 0.0);
    assert_eq!(field(&s, t, "AREA"), "258.33");
}

#[test]
fn oops_restores_each_compatible_label_independently() {
    let mut d = studio(4, &[("AREA", "0.00")], vec![]);
    add_block(&mut d, "OTHER", &[("AREA", "0.00")], vec![]);
    let first = room(&mut d, 0.0, 0.0);
    let second = room(&mut d, 10000.0, 0.0);
    let mut s = open(d);
    let stale = tag(&mut s, first);
    let good = handle(&run(&mut s, "roomtag", json!({"block":"OTHER","outline":second.hex()})));
    run(&mut s, "erase", json!({"handles":[stale.hex(),good.hex()]}));
    run(&mut s, "battman", rename_area(false));
    assert_eq!(run(&mut s, "oops", json!({}))["restored"], 1);
    assert!(said(&s, "Skipped room label"));
    assert!(s.doc().unwrap().entity(stale).is_none());
    widen(&mut s, 10000.0, 0.0);
    assert_eq!(field(&s, good, "AREA"), "24.00");
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"SIZE","newTag":"AREA","sync":false}));
    assert_eq!(run(&mut s, "oops", json!({}))["restored"], 1);
    assert_eq!(field(&s, stale, "AREA"), "20.00");
}

fn short_unit_label(dual: bool) -> (Session, Handle, Handle) {
    let fixed_text = if dual { vec![fixed("m2")] } else { vec![] };
    let mut d = studio(4, &[("AREA", "0.00"), ("LABEL", "SF")], fixed_text);
    let outline = rect(&mut d, 0.0, 0.0, 6200.0, 3500.0);
    let mut s = open(d);
    let label = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":outline.hex(),"unit":"ft2"})));
    assert_eq!(field(&s, label, "AREA"), "233.58");
    (s, outline, label)
}

#[test]
fn transfer_cannot_strip_the_meaning_of_a_visible_unit_code() {
    for dual in [false, true] {
        let (mut source, o, t) = short_unit_label(dual);
        let temp = TempDir::new("roomtag-short-unit-transfer");
        let path = file_of(&mut source, &temp, "plan.dxf");
        let fixed_text = if dual { vec![fixed("m2")] } else { vec![] };
        let mut target = open(studio(4, &[("AREA", "0.00"), ("LABEL", "")], fixed_text));
        for cmd in ["copyclip", "cutclip"] {
            run(&mut source, cmd, json!({"handles":[o.hex(),t.hex()]}));
            assert!(clipboard::load_system_text(&mut target, &clipboard::system_text(&source).unwrap()));
            let before = target.state().unwrap().doc.clone();
            let result = target.execute("pasteclip", &json!({"at":[0,9000]}));
            assert!(result.expect_err(cmd).to_string().contains("LABEL"));
            assert!(Arc::ptr_eq(&before, &target.state().unwrap().doc));
        }
        let before = target.state().unwrap().doc.clone();
        let result = target.execute("import", &json!({"path":path}));
        assert!(result.expect_err("import accepted the lost unit hint").to_string().contains("LABEL"));
        assert!(Arc::ptr_eq(&before, &target.state().unwrap().doc));
    }
}

#[test]
fn xref_cannot_drop_the_default_of_a_visible_unit_code() {
    let (mut src, _, _) = short_unit_label(true);
    let temp = TempDir::new("roomtag-xref-unit");
    let path = file_of(&mut src, &temp, "plan.dxf");
    let before = std::fs::read(&path).unwrap();
    let host = file_of(&mut open(plain()), &temp, "host.dxf");
    let mut s = reopen(&host);
    let x = handle(&run(&mut s, "xattach", json!({"path":"plan.dxf","at":[0,0]})));
    run(&mut s, "refedit", json!({"handle":x.hex(),"nested":"plan|TAG"}));
    let label = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "LABEL")).unwrap().handle;
    erase(&mut s, label);
    let result = s.execute("refclose", &json!({}));
    assert!(result.expect_err("REFCLOSE dropped the visible unit's default").to_string().contains("LABEL"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(s.doc().unwrap().refedit.is_some());
}

#[test]
fn battman_cannot_strip_the_meaning_of_a_visible_unit_code() {
    for dual in [false, true] {
        let (mut s, _, t) = short_unit_label(dual);
        for args in [
            json!({"name":"TAG","action":"remove","tag":"LABEL","sync":false}),
            json!({"name":"TAG","action":"edit","tag":"LABEL","default":"","sync":false}),
            json!({"name":"TAG","action":"edit","tag":"LABEL","default":"","sync":true}),
        ] {
            let before = s.state().unwrap().doc.clone();
            let result = s.execute("battman", &args);
            assert!(result.expect_err("BATTMAN dropped the visible unit's meaning").to_string().contains("LABEL"));
            assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
            assert_eq!(field(&s, t, "AREA"), "233.58");
        }
        run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"LABEL":"m2"}}));
        assert_eq!(field(&s, t, "AREA"), "21.70");
        run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","default":"0.00 ft2"}));
        assert_eq!(field(&s, t, "AREA"), "233.58 ft2");
    }
}

#[test]
fn explicit_sample_units_and_synchronized_unit_removal_still_work() {
    let (mut s, _, t) = short_unit_label(false);
    run(&mut s, "battman", json!({"name":"TAG","action":"remove","tag":"LABEL","sync":true}));
    assert!(reference(&s, t).attribs.iter().all(|a| a.tag != "LABEL"));
    assert_eq!(field(&s, t, "AREA"), "21.70");

    let (mut s, _, t) = short_unit_label(true);
    add_block(s.doc_mut().unwrap(), "OTHER", &[("AREA", "XX.XXm2"), ("LABEL", "")], vec![]);
    run(&mut s, "blockreplace", json!({"block":"TAG","with":"OTHER"}));
    assert_eq!(field(&s, t, "AREA"), "21.70m2");
}

#[test]
fn oops_rechecks_the_default_of_a_visible_unit_code() {
    for dual in [false, true] {
        let (mut s, _, t) = short_unit_label(dual);
        erase(&mut s, t);
        run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"LABEL","default":"","sync":false}));
        let result = s.execute("oops", &json!({}));
        assert!(result.expect_err("OOPS restored a label with the wrong unit").to_string().contains("LABEL"));
        assert!(s.doc().unwrap().entity(t).is_none());
        run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"LABEL","default":"SF","sync":false}));
        assert_eq!(run(&mut s, "oops", json!({}))["restored"], 1);
        assert_eq!(field(&s, t, "AREA"), "233.58");
    }
}

#[test]
fn preset_unit_in_a_unitless_drawing_is_refused_at_the_outline() {
    let mut unit = attdef(-300.0, "UNIT", "SF");
    unit.modes.preset = true;
    let mut d = studio(0, &[("AREA", "0.00"), ("NOTE", "")], vec![EntityKind::AttDef(unit)]);
    let o = rect(&mut d, 0.0, 0.0, 5.0, 4.0);
    let mut s = open(d);
    let _ = s.script(&format!("ROOMTAG\nTAG\n{}\n", o.hex()));
    assert!(said(&s, "the drawing has none"), "{:?}", s.log);
    assert!(labels(&s).is_empty());
}

#[test]
fn blank_unit_field_cannot_lose_the_meaning_of_entered_sf_on_rename() {
    for sync in [false, true] {
        let mut d = studio(4, &[("AREA", "0.00"), ("UNIT", "")], vec![]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"UNIT":"SF"}})));
        assert_eq!(field(&s, t, "AREA"), "215.28");
        let before = s.state().unwrap().doc.clone();
        let result = s.execute("battman", &json!({"name":"TAG","action":"edit","tag":"UNIT","newTag":"LABEL","sync":sync}));
        assert!(result.expect_err("rename lost the meaning of SF").to_string().contains("UNIT"));
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"UNIT","newTag":"UOM","sync":sync}));
        assert_eq!(field(&s, t, "AREA"), "215.28");
        run(&mut s, "attsync", json!({"name":"TAG"}));
        assert_eq!(field(&s, t, "UOM"), "SF");
        widen(&mut s, 0.0, 0.0);
        assert_eq!(field(&s, t, "AREA"), "258.33");
    }

    let mut d = studio(4, &[("AREA", "0.00"), ("UNIT", "SF")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"UNIT","newTag":"LABEL","sync":false}));
    // Simulate a drawing saved with an unsafe pending rename by an older version.
    let block = Arc::make_mut(s.doc_mut().unwrap().blocks.get_mut("TAG").unwrap());
    let label = block.entities.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "LABEL")).unwrap().handle;
    block.entities.modify(label, |e| {
        if let EntityKind::AttDef(a) = &mut e.kind {
            a.text.value.clear();
        }
    });
    let before = s.state().unwrap().doc.clone();
    let result = s.execute("attsync", &json!({"name":"TAG"}));
    assert!(result.expect_err("ATTSYNC lost the meaning of SF").to_string().contains("UNIT"));
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    assert_eq!(field(&s, t, "UNIT"), "SF");
    assert_eq!(field(&s, t, "AREA"), "215.28");
}

#[test]
fn nonzero_area_sample_requires_a_choice_before_replacing_a_zone() {
    let mut d = studio(4, &[("AREA", ""), ("NET", "18.35 m\u{b2}")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let mut args = json!({"block":"TAG","outline":o.hex(),"attribs":{"AREA":"ZONE 3"}});
    assert!(refusal(&mut s, args.clone()).contains("areaTag"));
    s.script("ROOMTAG\nTAG\n").unwrap();
    assert!(s.prompt_text().contains("Enter the area attribute tag"));
    s.cancel();
    args["areaTag"] = json!("NET");
    let t = handle(&run(&mut s, "roomtag", args));
    assert_eq!(field(&s, t, "AREA"), "ZONE 3");
    assert_eq!(field(&s, t, "NET"), "20.00 m\u{b2}");

    for (tag_name, default, value, shown) in
        [("NUMBER", "M1", "M2", "20.00"), ("FINISH", "FT1", "FT2", "20.00"), ("HEADING", "NET (SF)", "NET (SF)", "215.28")]
    {
        let mut d = studio(4, &[("AREA", ""), (tag_name, default)], vec![]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{(tag_name):value}})));
        assert_eq!(field(&s, t, tag_name), value);
        assert_eq!(field(&s, t, "AREA"), shown);
    }
}

#[test]
fn dynamic_placement_checks_the_area_field_on_the_anonymous_block() {
    let mut d = dynamic_door();
    d.header.set_i64("INSUNITS", 4);
    let h = d.new_handle();
    Arc::make_mut(d.blocks.get_mut("Door").unwrap()).entities.push(Entity::new(h, EntityKind::AttDef(attdef(0.0, "AREA", "0.00"))));
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "insert", json!({"name":"Door","at":[10000,0]})));
    run(&mut s, "blocks.reference.set", json!({"handle":t.hex(),"name":"Width","value":30}));
    let anonymous = reference(&s, t).block.clone();
    assert!(anonymous.starts_with('*'));
    let args = json!({"block":anonymous,"outline":o.hex(),"areaTag":"AREA"});
    let placed = handle(&run(&mut s, "roomtag", args.clone()));
    assert_eq!(field(&s, placed, "AREA"), "20.00");
    let original = s.doc().unwrap().block(&anonymous).unwrap().clone();
    let field_handle = original.entities.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "AREA")).unwrap().handle;
    for issue in ["missing", "invisible", "constant", "hidden", "visibility state"] {
        let mut block = original.as_ref().clone();
        if issue == "missing" {
            block.entities.remove(field_handle);
        } else {
            block.entities.modify(field_handle, |e| {
                e.common.visible = issue != "hidden";
                if let EntityKind::AttDef(a) = &mut e.kind {
                    a.invisible = issue == "invisible";
                    a.constant = issue == "constant";
                    a.modes.hidden = issue == "visibility state";
                }
            });
        }
        s.doc_mut().unwrap().blocks.insert(anonymous.clone(), Arc::new(block));
        assert!(refusal(&mut s, args.clone()).contains("AREA"), "{issue}");
    }
}

#[test]
fn negative_area_samples_are_refused_and_heading_separators_still_work() {
    for sample in ["-0.00 m\u{b2}", "\u{2212}0.00 m\u{b2}", "NET: -0.00 m\u{b2}"] {
        let mut d = studio(4, &[("AREA", sample)], vec![]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        assert!(refusal(&mut s, json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})).contains("plain number"));
    }
    for (sample, shown) in [("NET-0.00 m\u{b2}", "NET-20.00 m\u{b2}"), ("NET - 0.00 m\u{b2}", "NET - 20.00 m\u{b2}")] {
        let mut d = studio(4, &[("AREA", sample)], vec![]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(field(&s, t, "AREA"), shown);
    }
}

#[test]
fn retrying_unitless_placement_requires_a_new_point_after_scale() {
    let mut d = studio(0, &[("AREA", "0.00"), ("UNIT", "SF")], vec![]);
    let o = rect(&mut d, 0.0, 0.0, 5.0, 4.0);
    let mut s = open(d);
    s.script(&format!("ROOMTAG\nTAG\n{}\n10,20\n", o.hex())).unwrap();
    let _ = s.input(cadcraft_engine::Input::Enter);
    assert!(said(&s, "the drawing has none"), "{:?}", s.log);
    assert!(labels(&s).is_empty());
    s.script("Scale\n2\n").unwrap();
    assert!(s.prompt_text().contains("Specify insertion point"), "{}", s.prompt_text());
    s.script("30,40\ndrawing units\n").unwrap();
    let [t] = labels(&s)[..] else { panic!("expected one label") };
    assert_eq!(field(&s, t, "AREA"), "20.00");
    let insert = reference(&s, t);
    assert_eq!(insert.insert.xy(), Vec2::new(30.0, 40.0));
    assert_eq!(insert.scale, Vec3::new(2.0, 2.0, 2.0));
}

#[test]
fn metric_area_aliases_keep_the_correct_value_in_an_inch_drawing() {
    for unit in ["SQ.MT", "SQMT", "SQ.MTR", "Sq.Mts", "\u{645}\u{b2}", "m\u{b2}", "SQM"] {
        let sample = format!("0.00 {unit}");
        let mut d = studio(1, &[("AREA", &sample)], vec![]);
        let o = rect(&mut d, 0.0, 0.0, 120.0, 120.0);
        let mut s = open(d);
        let t = tag(&mut s, o);
        assert_eq!(field(&s, t, "AREA"), format!("9.29 {unit}"));
    }
    let mut d = studio(1, &[("AREA", "0.00"), ("UNIT", "SQ.MTR")], vec![]);
    let o = rect(&mut d, 0.0, 0.0, 120.0, 120.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    assert_eq!(field(&s, t, "AREA"), "9.29");
}

#[test]
fn unsupported_area_units_are_refused_before_placement() {
    for unit in ["mm\u{b2}", "cm\u{b2}", "sq in", "sq yd", "ha", "mm^2", "square yards"] {
        let sample = format!("0.00 {unit}");
        for (fields, printed) in [
            (vec![("AREA", sample.as_str())], vec![]),
            (vec![("AREA", unit)], vec![]),
            (vec![("AREA", "0.00")], vec![fixed(unit)]),
            (vec![("AREA", "0.00"), ("UNIT", unit)], vec![]),
        ] {
            let mut d = studio(4, &fields, printed);
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            assert!(refusal(&mut s, json!({"block":"TAG","outline":o.hex()})).contains("unsupported area unit"), "{unit}");
        }
    }
    let mut unit = attdef(0.0, "UNIT", "mm\u{b2}");
    unit.constant = true;
    for kind in [EntityKind::MText(mtext("NET AREA (mm\u{b2})")), EntityKind::AttDef(unit)] {
        let mut d = studio(4, &[("AREA", "0.00 m\u{b2}")], vec![kind]);
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        assert!(refusal(&mut s, json!({"block":"TAG","outline":o.hex()})).contains("unsupported area unit"));
    }

    let mut d = studio(4, &[("AREA", "0.00"), ("UNIT", "mm\u{b2}")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    s.script(&format!("ROOMTAG\nTAG\n{}\n10,20\nm2\n", o.hex())).unwrap();
    assert_eq!(areas(&mut s), ["20.00"], "{:?}", s.log);
}

#[test]
fn unsupported_unit_edit_marks_the_area_unknown_until_corrected() {
    let mut d = studio(4, &[("AREA", "0.00"), ("UNIT", "SF"), ("LEVEL", "GF"), ("NOTE", "Courtyard 1.25 ha")], vec![fixed("PLOT: 8.00 ha")]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"LEVEL":"HA"}})));
    assert_eq!(field(&s, t, "AREA"), "215.28");
    assert_eq!(field(&s, t, "LEVEL"), "HA");
    assert_eq!(field(&s, t, "NOTE"), "Courtyard 1.25 ha");
    run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"UNIT":"ha"}}));
    assert_eq!(field(&s, t, "AREA"), UNKNOWN);
    assert!(said(&s, "unsupported area unit"), "{:?}", s.log);
    run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"UNIT":"m2"}}));
    assert_eq!(field(&s, t, "AREA"), "20.00");
}

#[test]
fn anonymous_rename_checks_the_parent_unit_default() {
    let mut d = dynamic_door();
    d.header.set_i64("INSUNITS", 4);
    for (tag, value) in [("AREA", "0.00"), ("LABEL", "SF")] {
        let h = d.new_handle();
        Arc::make_mut(d.blocks.get_mut("Door").unwrap()).entities.push(Entity::new(h, EntityKind::AttDef(attdef(0.0, tag, value))));
    }
    let o = rect(&mut d, 0.0, 0.0, 6200.0, 3500.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"Door","outline":o.hex()})));
    run(&mut s, "blocks.reference.set", json!({"handle":t.hex(),"name":"Width","value":30}));
    let anonymous = reference(&s, t).block.clone();
    assert!(anonymous.starts_with('*'));
    assert_eq!(field(&s, t, "AREA"), "233.58");
    for sync in [true, false] {
        let before = s.state().unwrap().doc.clone();
        let result = s.execute("battman", &json!({"name":anonymous,"action":"edit","tag":"LABEL","newTag":"NOTE2","sync":sync}));
        assert!(result.expect_err("anonymous rename lost the parent's unit default").to_string().contains("LABEL"));
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        let result = s.execute("battman", &json!({"name":anonymous,"action":"edit","tag":"AREA","newTag":"SIZE","sync":sync}));
        assert!(result.expect_err("anonymous rename changed a linked parent field").to_string().contains("dynamic room label"));
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        assert_eq!(field(&s, t, "AREA"), "233.58");
    }
    run(&mut s, "battman", json!({"name":anonymous,"action":"edit","tag":"LABEL","newTag":"UNIT","sync":true}));
    assert_eq!(field(&s, t, "UNIT"), "SF");
    assert_eq!(field(&s, t, "AREA"), "233.58");
}

#[test]
fn anonymous_printed_unit_covers_a_redundant_rename() {
    let mut d = dynamic_door();
    d.header.set_i64("INSUNITS", 4);
    for (tag, value) in [("AREA", "0.00"), ("LABEL", "SF")] {
        let h = d.new_handle();
        Arc::make_mut(d.blocks.get_mut("Door").unwrap()).entities.push(Entity::new(h, EntityKind::AttDef(attdef(0.0, tag, value))));
    }
    let o = rect(&mut d, 0.0, 0.0, 6200.0, 3500.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"Door","outline":o.hex()})));
    run(&mut s, "blocks.reference.set", json!({"handle":t.hex(),"name":"Width","value":30}));
    let anonymous = reference(&s, t).block.clone();
    assert!(anonymous.starts_with('*'));
    let mut d = s.doc().unwrap().clone();
    let h = d.new_handle();
    Arc::make_mut(d.blocks.get_mut(&anonymous).unwrap()).entities.push(Entity::new(h, fixed("ft²")));
    for block in [anonymous.as_str(), "Door"] {
        for sync in [true, false] {
            let mut s = open(d.clone());
            assert_eq!(field(&s, t, "AREA"), "233.58");
            run(&mut s, "battman", json!({"name":block,"action":"edit","tag":"LABEL","newTag":"NOTE2","sync":sync}));
            assert_eq!(field(&s, t, "AREA"), "233.58");
            run(&mut s, "attsync", json!({"name":block}));
            let tag = if block == "Door" { "LABEL" } else { "NOTE2" };
            assert_eq!(field(&s, t, tag), "SF");
            assert_eq!(field(&s, t, "AREA"), "233.58");
        }
    }
}

#[test]
fn import_cannot_drop_both_explicit_and_attribute_units() {
    let mut d = studio(4, &[("AREA", "0.00 ft²"), ("LABEL", "SF")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut src = open(d);
    let t = tag(&mut src, o);
    assert_eq!(field(&src, t, "AREA"), "215.28 ft²");
    let temp = TempDir::new("roomtag-explicit-unit-transfer");
    let path = file_of(&mut src, &temp, "source.dxf");

    for (sample, unit_default, expected) in [("0.00", "", None), ("0.00", "SF", Some("215.28")), ("0.00 ft²", "", Some("215.28 ft²"))] {
        let mut target = open(studio(4, &[("AREA", sample), ("LABEL", unit_default)], vec![]));
        let before = target.state().unwrap().doc.clone();
        let result = target.execute("import", &json!({"path":path}));
        if let Some(expected) = expected {
            result.unwrap();
            assert_eq!(areas(&mut target), [expected]);
        } else {
            assert!(result.expect_err("import lost both sources of the unit").to_string().contains("LABEL"));
            assert!(Arc::ptr_eq(&before, &target.state().unwrap().doc));
        }
    }
}

#[test]
fn unsupported_unit_on_a_custom_unit_attribute_recovers_after_attedit() {
    let mut d = studio(4, &[("AREA", "0.00"), ("AREA_UNIT", "SF")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    assert_eq!(field(&s, t, "AREA"), "215.28");
    run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"AREA_UNIT":"mm²"}}));
    assert_eq!(field(&s, t, "AREA"), UNKNOWN);
    run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"AREA_UNIT":"SF"}}));
    assert_eq!(field(&s, t, "AREA"), "215.28");
}

#[test]
fn fixed_unit_text_keeps_a_redundant_unit_rename_safe() {
    for sync in [true, false] {
        for competing in [false, true] {
            let fields = &[("AREA", "0.00"), ("UNIT", ""), ("HEADING", if competing { "AREA m2" } else { "" })];
            let mut d = studio(4, fields, vec![fixed("ft²")]);
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"unit":"ft2","attribs":{"UNIT":"SF"}})));
            assert_eq!(field(&s, t, "AREA"), "215.28");
            let result = s.execute("battman", &json!({"name":"TAG","action":"edit","tag":"UNIT","newTag":"LABEL","sync":sync}));
            if competing {
                assert!(result.expect_err("competing area unit hints must stay protected").to_string().contains("UNIT"));
            } else {
                result.unwrap();
                run(&mut s, "attsync", json!({"name":"TAG"}));
                assert_eq!(field(&s, t, "LABEL"), "SF");
                assert_eq!(field(&s, t, "AREA"), "215.28");
            }
        }
    }
}

#[test]
fn whole_unsupported_suffixes_are_units_and_short_codes_are_labels() {
    let mut d = studio(4, &[("AREA", "0.00"), ("SUFFIX", "mm\u{b2}")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    assert!(refusal(&mut s, json!({"block":"TAG","outline":o.hex()})).contains("unsupported area unit"));

    let mut d = studio(4, &[("AREA", "0.00"), ("SUFFIX", "m\u{b2}"), ("LEVEL", "HA"), ("NUMBER", "MM2"), ("NOTE", "1.25 ha")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    assert_eq!(field(&s, t, "AREA"), "20.00");
    run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"SUFFIX":"cm\u{b2}"}}));
    assert_eq!(field(&s, t, "AREA"), UNKNOWN);
    run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"SUFFIX":"m\u{b2}"}}));
    assert_eq!(field(&s, t, "AREA"), "20.00");
}

#[test]
fn constant_room_codes_do_not_supply_an_unsupported_unit() {
    let codes = [("LEVEL", "HA"), ("NUMBER", "MM2")];
    let mut d = studio(4, &[("AREA", "0.00"), codes[0], codes[1]], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    for (code, _) in codes {
        run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":code,"constant":true}));
        assert_eq!(field(&s, t, "AREA"), "20.00", "{code}");
    }
    let second = tag(&mut s, o);
    assert_eq!(field(&s, second, "AREA"), "20.00");
    widen(&mut s, 0.0, 0.0);
    assert_eq!(areas(&mut s), ["24.00", "24.00"]);

    for (tag, value) in
        [("UNIT", "MM2"), ("AREA_UNIT", "mm2"), ("Area_Units", "cm2"), ("AREA_UOM", "yd2"), ("SUFFIX", "mm²"), ("NOTE", "NET AREA (mm²)")]
    {
        let mut unit = attdef(0.0, tag, value);
        unit.constant = true;
        let mut d = studio(4, &[("AREA", "0.00")], vec![EntityKind::AttDef(unit)]);
        let o = room(&mut d, 0.0, 0.0);
        assert!(refusal(&mut open(d), json!({"block":"TAG","outline":o.hex()})).contains("unsupported area unit"), "{tag}");
    }
}

#[test]
fn editable_unsupported_default_can_reach_the_late_unit_choice() {
    let mut d = studio(4, &[("AREA", "0.00"), ("UNIT", "mm²")], vec![fixed("m² / ft²")]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    s.script(&format!("ROOMTAG\nTAG\n{}\n10,20\n", o.hex())).unwrap();
    assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some("mm²"), "{:?}", s.log);
    let _ = s.input(cadcraft_engine::Input::Enter);
    assert!(labels(&s).is_empty());
    assert!(said(&s, "unsupported area unit"), "{:?}", s.log);
    s.script("10,20\nSF\n").unwrap();
    assert!(s.prompt_text().contains("Choose the area unit"), "{:?}", s.log);
    assert!(labels(&s).is_empty());
    s.script("ft2\n").unwrap();
    let t = labels(&s)[0];
    assert_eq!(field(&s, t, "UNIT"), "SF");
    assert_eq!(field(&s, t, "AREA"), "215.28");
    assert_eq!(reference(&s, t).insert.xy(), Vec2::new(10.0, 20.0));
}

/// AREA `0.00` beside a fixed `ft²` text and an editable LABEL `SF`, on a 6.2 m by 3.5 m room.
fn fixed_ft2_label(extra: &[(&str, &str)], unit: Option<&str>) -> (Session, Handle, Handle) {
    let fields: Vec<_> = [("AREA", "0.00"), ("LABEL", "SF")].into_iter().chain(extra.iter().copied()).collect();
    let mut d = studio(4, &fields, vec![fixed("ft²")]);
    let o = rect(&mut d, 0.0, 0.0, 6200.0, 3500.0);
    let mut s = open(d);
    let mut args = json!({"block":"TAG","outline":o.hex()});
    if let Some(unit) = unit {
        args["unit"] = json!(unit);
    }
    let t = handle(&run(&mut s, "roomtag", args));
    assert_eq!(field(&s, t, "AREA"), "233.58");
    (s, o, t)
}

fn blank_label(sync: bool) -> Value {
    json!({"name":"TAG","action":"edit","tag":"LABEL","default":"","sync":sync})
}

#[test]
fn fixed_unit_text_keeps_a_blank_unit_code_default_safe() {
    let blank = blank_label;
    for sync in [false, true] {
        let (mut s, _, t) = fixed_ft2_label(&[], None);
        run(&mut s, "battman", blank(sync));
        assert_eq!(field(&s, t, "LABEL"), "SF");
        assert_eq!(field(&s, t, "AREA"), "233.58");
        // The fixed text also covers removing the redundant LABEL.
        let (mut s, _, t) = fixed_ft2_label(&[], None);
        run(&mut s, "battman", json!({"name":"TAG","action":"remove","tag":"LABEL","sync":sync}));
        assert_eq!(field(&s, t, "AREA"), "233.58");

        // A competing hint still needs the LABEL default.
        let (mut s, _, t) = fixed_ft2_label(&[("HEADING", "AREA m2")], Some("ft2"));
        let before = s.state().unwrap().doc.clone();
        assert!(s.execute("battman", &blank(sync)).expect_err("competing hint").to_string().contains("LABEL"));
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        assert_eq!(field(&s, t, "AREA"), "233.58");
    }
}

#[test]
fn fixed_unit_text_lets_oops_restore_after_a_blank_unit_code_default() {
    let (mut s, _, t) = fixed_ft2_label(&[], None);
    erase(&mut s, t);
    run(&mut s, "battman", blank_label(false));
    assert_eq!(run(&mut s, "oops", json!({}))["restored"], 1);
    assert_eq!(field(&s, t, "AREA"), "233.58");
}

#[test]
fn fixed_unit_text_lets_a_redefinition_blank_the_unit_code_default() {
    // A redefinition keeping the fixed unit may blank the default; one changing it may not.
    let (mut s, _, t) = fixed_ft2_label(&[], None);
    add_block(s.doc_mut().unwrap(), "SAME", &[("AREA", "0.00"), ("LABEL", "")], vec![fixed("ft²")]);
    add_block(s.doc_mut().unwrap(), "METRIC", &[("AREA", "0.00"), ("LABEL", "")], vec![fixed("m²")]);
    let before = s.state().unwrap().doc.clone();
    let result = s.execute("blockreplace", &json!({"block":"TAG","with":"METRIC"}));
    assert!(result.expect_err("changed fixed unit").to_string().contains("LABEL"));
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    run(&mut s, "blockreplace", json!({"block":"TAG","with":"SAME"}));
    assert_eq!(field(&s, t, "LABEL"), "SF");
    assert_eq!(field(&s, t, "AREA"), "233.58");
}

#[test]
fn a_carried_attribute_masks_a_constant_unit_of_the_same_tag() {
    let mut note = attdef(300.0, "NOTE", "mm²");
    note.constant = true;
    let mut d = studio(4, &[("AREA", "0.00 m²"), ("NOTE", "ROOM")], vec![EntityKind::AttDef(note.clone())]);
    let rooms = [room(&mut d, 0.0, 0.0), room(&mut d, 10_000.0, 0.0)];
    let mut s = open(d);
    let [masked, bare] = rooms.map(|o| tag(&mut s, o));
    assert_eq!(field(&s, masked, "AREA"), "20.00 m²");
    // The same block without the carried NOTE draws the constant mm²: its label cannot be read.
    let mut d = s.doc().unwrap().clone();
    d.modify_entity(bare, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs.retain(|a| a.tag != "NOTE");
        }
    })
    .unwrap();
    let mut s = open(d);
    widen(&mut s, 0.0, 0.0);
    assert_eq!(field(&s, masked, "AREA"), "24.00 m²");
    assert_eq!(field(&s, bare, "AREA"), UNKNOWN);

    let mut d = studio(4, &[("AREA", "0.00 m²")], vec![EntityKind::AttDef(note)]);
    let o = room(&mut d, 0.0, 0.0);
    assert!(refusal(&mut open(d), json!({"block":"TAG","outline":o.hex()})).contains("unsupported area unit"));
}

#[test]
fn nested_xref_edit_refreshes_only_its_own_labels() {
    let temp = TempDir::new("roomtag-nested-scope");
    let mut d = studio(4, &[("AREA", "0.00")], vec![fixed("ft²")]);
    add_block(&mut d, "OTHER", &[("AREA", "0.00")], vec![]);
    let rooms = [room(&mut d, 0.0, 0.0), room(&mut d, 10_000.0, 0.0), room(&mut d, 20_000.0, 0.0)];
    let mut src = open(d);
    let own = tag(&mut src, rooms[0]);
    let others = [rooms[1], rooms[2]].map(|o| handle(&run(&mut src, "roomtag", json!({"block":"OTHER","outline":o.hex()}))));
    assert_eq!(field(&src, own, "AREA"), "215.28");
    // Another program widened one OTHER room and erased the other's outline without updating the labels.
    let mut d = src.doc().unwrap().clone();
    d.modify_entity(rooms[1], |e| {
        if let EntityKind::LwPolyline(p) = &mut e.kind {
            p.vertices[1].p.x += 1000.0;
            p.vertices[2].p.x += 1000.0;
        }
    })
    .unwrap();
    d.remove_entity(rooms[2]);
    let path = temp.file("plan.dxf", cadcraft_io::write(&d, "plan.dxf").unwrap());
    let host = file_of(&mut open(plain()), &temp, "host.dxf");
    let mut s = reopen(&host);
    let x = handle(&run(&mut s, "xattach", json!({"path":"plan.dxf","at":[0,0]})));
    run(&mut s, "refedit", json!({"handle":x.hex(),"nested":"plan|TAG"}));
    let unit = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Text(t) if t.value == "ft²")).unwrap().handle;
    erase(&mut s, unit);
    run(&mut s, "refclose", json!({}));
    let file = written(&path);
    let label = |h: Handle| match &file.entity(h).unwrap().kind {
        EntityKind::Insert(i) => (i.attribs[0].text.value.clone(), file.entity(h).unwrap().common.xdata.iter().any(|x| x.value == APP)),
        _ => panic!("not a label"),
    };
    assert_eq!(label(own), ("20.00".to_string(), true), "the edited block's label follows the edit");
    for other in others {
        assert_eq!(label(other), ("20.00".to_string(), true), "an unrelated label is left as the file had it");
    }
}

/// Block `name`: AREA `0.00`, LABEL `label` and a constant NOTE `ft²`; with `note`, also an editable
/// NOTE, which a synced reference draws in place of the constant.
fn constant_ft2(d: &mut Drawing, name: &str, label: &str, note: bool) {
    let mut unit = attdef(-600.0, "NOTE", "ft²");
    unit.constant = true;
    let mut fields = vec![("AREA", "0.00"), ("LABEL", label)];
    if note {
        fields.push(("NOTE", "ROOM"));
    }
    add_block(d, name, &fields, vec![EntityKind::AttDef(unit)]);
}

fn constant_ft2_label() -> (Session, Handle, Handle) {
    let mut d = studio(4, &[], vec![]);
    constant_ft2(&mut d, "TAG", "SF", false);
    constant_ft2(&mut d, "HIDDEN", "", true);
    constant_ft2(&mut d, "SAME", "", false);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    assert_eq!(field(&s, t, "AREA"), "215.28");
    (s, o, t)
}

#[test]
fn a_fixed_unit_must_outlast_the_sync_a_redefinition_brings() {
    let (mut s, _, t) = constant_ft2_label();
    let before = s.state().unwrap().doc.clone();
    let err = s.execute("blockreplace", &json!({"block":"TAG","with":"HIDDEN"})).expect_err("the synced NOTE hides the constant ft²");
    assert!(err.to_string().contains("LABEL"), "{err}");
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
    run(&mut s, "blockreplace", json!({"block":"TAG","with":"SAME"}));
    run(&mut s, "attsync", json!({"name":"TAG"}));
    assert_eq!(area(&mut s, t), "215.28");
}

#[test]
fn a_fixed_unit_must_outlast_the_sync_after_a_paste_or_oops() {
    for hidden in [true, false] {
        let (mut source, o, t) = constant_ft2_label();
        run(&mut source, "copyclip", json!({"handles":[o.hex(),t.hex()]}));
        let serialized = clipboard::system_text(&source).expect("DXF clipboard text");
        let mut d = studio(4, &[], vec![]);
        constant_ft2(&mut d, "TAG", "", hidden);
        let mut target = open(d);
        assert!(clipboard::load_system_text(&mut target, &serialized));
        let paste = json!({"at":[0,9000]});
        if hidden {
            let before = target.state().unwrap().doc.clone();
            assert!(target.execute("pasteclip", &paste).expect_err("paste").to_string().contains("LABEL"));
            assert!(Arc::ptr_eq(&before, &target.state().unwrap().doc));
        } else {
            run(&mut target, "pasteclip", paste);
            run(&mut target, "attsync", json!({"name":"TAG"}));
            assert_eq!(areas(&mut target), ["215.28"]);
        }

        // OOPS after the definition changed under the erased label, keeping its attribute definitions.
        let (mut s, _, t) = constant_ft2_label();
        erase(&mut s, t);
        run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"LABEL","default":""}));
        if hidden {
            let d = s.doc_mut().unwrap();
            let note = Entity::new(d.new_handle(), EntityKind::AttDef(attdef(-900.0, "NOTE", "ROOM")));
            Arc::make_mut(d.blocks.get_mut("TAG").unwrap()).entities.push(note);
        }
        if hidden {
            assert!(s.execute("oops", &json!({})).is_err());
            assert!(s.doc().unwrap().entity(t).is_none());
        } else {
            assert_eq!(run(&mut s, "oops", json!({}))["restored"], 1);
            run(&mut s, "attsync", json!({"name":"TAG"}));
            assert_eq!(area(&mut s, t), "215.28");
        }
    }
}

#[test]
fn xref_bind_keeps_a_label_whose_host_block_prints_the_same_unit() {
    let temp = TempDir::new("roomtag-bind-unit");
    let (mut source, _, _) = fixed_ft2_label(&[], None);
    let path = file_of(&mut source, &temp, "room.dxf");
    for unit in ["ft²", "m²"] {
        let mut s = open(studio(4, &[("AREA", "0.00"), ("LABEL", "")], vec![fixed(unit)]));
        run(&mut s, "xattach", json!({"path":path,"at":[0,0]}));
        let bind = json!({"option":"bind","names":"room","insert":true});
        if unit == "ft²" {
            run(&mut s, "-xref", bind);
            let room = s.doc().unwrap().block("room").unwrap().clone();
            let label = room.entities.iter().find_map(|e| match &e.kind {
                EntityKind::Insert(i) if i.block == "TAG" => Some(i.attribs.clone()),
                _ => None,
            });
            // Inside the bound block the label shows no area; its entered unit code stays.
            assert!(label.unwrap().iter().any(|a| a.tag == "LABEL" && a.text.value == "SF"));
        } else {
            let before = s.state().unwrap().doc.clone();
            assert!(s.execute("-xref", &bind).expect_err("another unit").to_string().contains("LABEL"));
            assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
        }
    }
}

/// A dynamic Door label (AREA `0.00`, LABEL `SF`, fixed `ft²`) with a block of its own, erased.
fn erased_dynamic_label() -> (Session, Handle) {
    let mut d = dynamic_door();
    d.header.set_i64("INSUNITS", 4);
    let parts = [EntityKind::AttDef(attdef(0.0, "AREA", "0.00")), EntityKind::AttDef(attdef(-300.0, "LABEL", "SF")), fixed("ft²")];
    for kind in parts {
        let h = d.new_handle();
        let door = d.blocks.values_mut().find(|b| b.name == "Door").unwrap();
        Arc::make_mut(door).entities.push(Entity::new(h, kind));
    }
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({ "block": "Door", "outline": o.hex() })));
    run(&mut s, "blocks.reference.set", json!({ "handle": t.hex(), "name": "Width", "value": 30 }));
    assert!(reference(&s, t).block.starts_with('*'));
    assert_eq!(area(&mut s, t), "215.28");
    erase(&mut s, t);
    (s, t)
}

#[test]
fn oops_restores_a_dynamic_label_whose_fixed_unit_is_kept() {
    let (mut s, t) = erased_dynamic_label();
    run(&mut s, "battman", json!({"name":"Door","action":"edit","tag":"LABEL","default":""}));
    assert_eq!(run(&mut s, "oops", json!({}))["restored"], 1);
    assert_eq!(area(&mut s, t), "215.28");

    // Fixed text changed in the definition: what the label's own block drew is not known.
    let (mut s, t) = erased_dynamic_label();
    run(&mut s, "battman", json!({"name":"Door","action":"edit","tag":"LABEL","default":""}));
    let door = s.doc_mut().unwrap().blocks.values_mut().find(|b| b.name == "Door").unwrap();
    let texts = |e: &Entity| matches!(e.kind, EntityKind::Text(_)).then_some(());
    Arc::make_mut(door).entities.modify_each(texts, |e, ()| {
        if let EntityKind::Text(text) = &mut e.kind {
            text.value = "m²".into();
        }
    });
    assert!(s.execute("oops", &json!({})).is_err());
    assert!(s.doc().unwrap().entity(t).is_none());
}

#[test]
fn codes_in_descriptive_fixed_text_do_not_set_the_unit() {
    for insunits in [4, 2] {
        let measured = |kind: Option<EntityKind>| {
            let mut d = studio(insunits, &[("AREA", "0.00")], kind.into_iter().collect());
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            let t = tag(&mut s, o);
            field(&s, t, "AREA")
        };
        let plain = measured(None);
        for text in ["FLOOR FINISH: FT2", "LEVEL: SF", "ROOM: M2"] {
            let mut constant = attdef(-600.0, "FINISH", text);
            constant.constant = true;
            for kind in [fixed(text), EntityKind::MText(mtext(text)), EntityKind::AttDef(constant)] {
                assert_eq!(measured(Some(kind)), plain, "{text} in INSUNITS {insunits}");
            }
        }
        // Headings and units standing alone still name it.
        let (other, units) = if insunits == 4 { ("ft²", ["NET AREA (SF)", "SF", "AREA FT2"]) } else { ("m²", ["NET AREA (M2)", "M2", "AREA M2"]) };
        for text in units.into_iter().chain([other]) {
            assert_ne!(measured(Some(fixed(text))), plain, "{text} in INSUNITS {insunits}");
        }
    }
}

#[test]
fn a_script_missing_the_late_unit_choice_says_so_and_takes_no_command_for_it() {
    let rooms = |d: &mut Drawing| [room(d, 0.0, 0.0), room(d, 10_000.0, 0.0)];
    let mut d = studio(4, &[("AREA", "0.00"), ("UNIT", "")], vec![fixed("SF")]);
    let [first, second] = rooms(&mut d);
    let mut s = open(d);
    let script = format!("ROOMTAG\nTAG\n{}\n1000,1000\nM2\nROOMTAG\nTAG\n{}\n11000,1000\nSF\n", first.hex(), second.hex());
    let _ = s.script(&script);
    assert!(said(&s, "both m² and ft²"), "{:?}", s.log);
    // The next command is not taken for the unit: nothing reads the second room's SF for the first.
    assert!(labels(&s).iter().all(|h| field(&s, *h, "UNIT") != "M2"), "{:?}", s.log);
    assert!(!said(&s, "Choose m² or ft²"), "{:?}", s.log);

    // Typed at the command line, a wrong answer asks again.
    let mut d = studio(4, &[("AREA", "0.00"), ("UNIT", "")], vec![fixed("SF")]);
    let [first, _] = rooms(&mut d);
    let mut s = open(d);
    for line in ["ROOMTAG", "TAG", &first.hex(), "1000,1000", "M2", "ROOMTAG"] {
        s.cmdline(line).unwrap();
    }
    assert!(s.prompt_text().contains("Choose the area unit"), "{:?}", s.log);
    s.cmdline("ft2").unwrap();
    let t = labels(&s)[0];
    assert_eq!((field(&s, t, "UNIT"), field(&s, t, "AREA")), ("M2".into(), "215.28".into()));
}

#[test]
fn choosing_the_area_attribute_at_the_prompt_is_not_an_error() {
    let mut d = studio(4, &[("ROOM", "ROOM"), ("NIA", "0,00")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    s.script(&format!("ROOMTAG\nTAG\nNIA\n{}\n1000,1000\nLOBBY\n", o.hex())).unwrap();
    assert!(!said(&s, "areaTag") && !said(&s, "invalid parameters"), "{:?}", s.log);
    assert!(said(&s, "NIA"), "{:?}", s.log);
    assert_eq!(field(&s, labels(&s)[0], "NIA"), "20,00");
}

/// `text` as fixed text, as MTEXT and as a constant attribute.
fn printed(text: &str) -> [EntityKind; 3] {
    let mut constant = attdef(-600.0, "HEADING", text);
    constant.constant = true;
    [fixed(text), EntityKind::MText(mtext(text)), EntityKind::AttDef(constant)]
}

#[test]
fn area_headings_in_fixed_text_name_the_unit() {
    for insunits in [4, 2] {
        let place = |kind: Option<EntityKind>| {
            let mut d = studio(insunits, &[("AREA", "0.00")], kind.into_iter().collect());
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            s.execute("roomtag", &json!({"block":"TAG","outline":o.hex()})).map(|v| v["area"].to_string()).map_err(|e| e.to_string())
        };
        let plain = place(None).unwrap();
        let headings: &[&str] = if insunits == 4 {
            &["AREA IN SF", "NET SF", "GROSS SF", "NET S.F.", "SF NET", "NET SF/GROSS SF", "UNIT: SF", "RENTABLE: SF"]
        } else {
            &["NET M2", "AREA IN M2", "M2 NET", "UOM: M2", "NIA: M2"]
        };
        for text in headings {
            for kind in printed(text) {
                assert_ne!(place(Some(kind)).unwrap(), plain, "{text} in INSUNITS {insunits}");
            }
        }
        for text in ["AREA M2 / FT2", "M2/SF"] {
            for kind in printed(text) {
                let e = place(Some(kind)).expect_err("names both units");
                assert!(e.contains("both m² and ft²"), "{text}: {e}");
            }
        }
    }
}

/// A dynamic Door label (AREA `0.00`, NOTE `HAND`, ROOM `Z-45`, LABEL `SF`) on a 6.2 m by 3.5 m
/// room, drawn with a block of its own: 233.58 ft².
fn door_label() -> (Session, Handle, Handle) {
    let mut d = dynamic_door();
    d.header.set_i64("INSUNITS", 4);
    for (i, (tag, sample)) in [("AREA", "0.00"), ("NOTE", ""), ("ROOM", ""), ("LABEL", "SF")].into_iter().enumerate() {
        let h = d.new_handle();
        let door = d.blocks.values_mut().find(|b| b.name == "Door").unwrap();
        Arc::make_mut(door).entities.push(Entity::new(h, EntityKind::AttDef(attdef(i as f64 * -300.0, tag, sample))));
    }
    let o = rect(&mut d, 0.0, 0.0, 6200.0, 3500.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"Door","outline":o.hex(),"attribs":{"NOTE":"HAND","ROOM":"Z-45"}})));
    run(&mut s, "blocks.reference.set", json!({ "handle": t.hex(), "name": "Width", "value": 30 }));
    assert!(reference(&s, t).block.starts_with('*'));
    assert_eq!(area(&mut s, t), "233.58");
    (s, o, t)
}

#[test]
fn the_area_attribute_of_a_dynamic_labels_own_block_cannot_be_removed() {
    for sync in [true, false] {
        let (mut s, _, t) = door_label();
        let own = reference(&s, t).block.clone();
        let before = s.state().unwrap().doc.clone();
        let e = s.execute("battman", &json!({"name":own,"action":"remove","tag":"AREA","sync":sync})).expect_err("refused").to_string();
        assert!(e.contains("AREA"), "{e}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "sync {sync}");
        // Another attribute of it can go.
        run(&mut s, "battman", json!({"name":own,"action":"remove","tag":"ROOM","sync":sync}));
        assert_eq!((area(&mut s, t), field(&s, t, "NOTE")), ("233.58".into(), "HAND".into()), "sync {sync}");
    }
}

#[test]
fn a_copy_of_a_dynamic_label_cannot_lose_its_parents_defaults() {
    let (mut s, o, t) = door_label();
    let own = reference(&s, t).block.clone();
    run(&mut s, "battman", json!({"name":own,"action":"edit","tag":"LABEL","default":""}));
    assert_eq!(area(&mut s, t), "233.58");
    let before = s.state().unwrap().doc.clone();
    for cmd in ["copyclip", "cutclip"] {
        let e = s.execute(cmd, &json!({"handles":[o.hex(), t.hex()]})).expect_err("refused").to_string();
        assert!(e.contains("Door"), "{cmd}: {e}");
        assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "{cmd}");
    }
    assert!(s.clipboard.is_empty());

    // A label whose own block still says what its parent says copies, also through the system clipboard.
    let (mut s, o, t) = door_label();
    run(&mut s, "copyclip", json!({"handles":[o.hex(), t.hex()]}));
    let serialized = clipboard::system_text(&s).expect("DXF clipboard text");
    run(&mut s, "pasteclip", json!({"at":[0,9000]}));
    let mut target = open(studio(4, &[], vec![]));
    assert!(clipboard::load_system_text(&mut target, &serialized));
    run(&mut target, "pasteclip", json!({"at":[0,9000]}));
    for s in [&mut s, &mut target] {
        settled(s);
        let shown: Vec<String> = s
            .doc()
            .unwrap()
            .model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Insert(i) => i.attribs.iter().find(|a| a.tag == "AREA").map(|a| a.text.value.clone()),
                _ => None,
            })
            .collect();
        assert!(!shown.is_empty() && shown.iter().all(|a| a == "233.58"), "{shown:?}");
    }
}

#[test]
fn attribute_prompts_follow_the_block_the_label_draws() {
    let (mut s, _, t) = door_label();
    let own = reference(&s, t).block.clone();
    run(&mut s, "battman", json!({"name":own,"action":"edit","tag":"LABEL","newTag":"UNIT"}));
    let o = {
        let d = s.doc_mut().unwrap();
        rect(d, 10_000.0, 0.0, 6200.0, 3500.0)
    };
    let _ = s.script(&format!("ROOMTAG\n{own}\n{}\n12000,2000\nabc\nLOBBY\nM2\n", o.hex()));
    let placed = s
        .doc()
        .unwrap()
        .model
        .iter()
        .filter(|e| e.handle != t && matches!(e.kind, EntityKind::Insert(_)))
        .map(|e| e.handle)
        .next()
        .unwrap_or_else(|| panic!("{:?}", s.log));
    assert_eq!((field(&s, placed, "ROOM"), field(&s, placed, "UNIT")), ("LOBBY".into(), "M2".into()), "{:?}", s.log);
    assert_eq!(area(&mut s, placed), "21.70");
}

/// One label on a 5 m by 4 m room of a block TAG (NAME `Suite`, AREA `0.00 m²`), and the drawing
/// as another program returns it after `change`, opened.
fn returned(change: impl FnOnce(&mut Drawing, Handle)) -> (Session, Handle) {
    let mut d = studio(4, &[("NAME", "Suite"), ("AREA", "0.00 m²")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"NAME":"Cafe"}})));
    assert_eq!(field(&s, t, "AREA"), "20.00 m²");
    let mut d = s.doc().unwrap().clone();
    // The outline changed too, so a label that still followed it would be written.
    d.modify_entity(o, |e| {
        if let EntityKind::LwPolyline(p) = &mut e.kind {
            p.vertices[1].p.x += 1000.0;
            p.vertices[2].p.x += 1000.0;
        }
    })
    .unwrap();
    change(&mut d, t);
    (open(d), t)
}

/// A field added to block TAG and to label `t`.
fn add_field(d: &mut Drawing, t: Handle, tag: &str, default: &str, value: &str) {
    let def = Entity::new(d.new_handle(), EntityKind::AttDef(attdef(-900.0, tag, default)));
    Arc::make_mut(d.blocks.get_mut("TAG").unwrap()).entities.push(def);
    d.modify_entity(t, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            let mut a = i.attribs[0].clone();
            (a.tag, a.text.value) = (tag.into(), value.into());
            i.attribs.push(a);
        }
    })
    .unwrap();
}

/// Rename field `old` of block TAG and of label `t`.
fn rename_field(d: &mut Drawing, t: Handle, old: &str, new: &str) {
    let tag = |a: &mut Attrib| {
        if a.tag == old {
            a.tag = new.into();
        }
    };
    let defs = |e: &Entity| matches!(e.kind, EntityKind::AttDef(_)).then_some(());
    Arc::make_mut(d.blocks.get_mut("TAG").unwrap()).entities.modify_each(defs, |e, ()| {
        if let EntityKind::AttDef(a) = &mut e.kind {
            tag(a);
        }
    });
    d.modify_entity(t, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs.iter_mut().for_each(tag);
        }
    })
    .unwrap();
}

fn shown(s: &Session, t: Handle) -> Vec<(String, String)> {
    reference(s, t).attribs.iter().map(|a| (a.tag.clone(), a.text.value.clone())).collect()
}

fn linked(s: &Session, t: Handle) -> bool {
    s.doc().unwrap().entity(t).unwrap().common.xdata.iter().any(|x| x.value == APP)
}

#[test]
fn a_returned_label_keeps_what_was_entered_in_a_field_it_cannot_tell_apart() {
    let pairs = |p: &[(&str, &str)]| p.iter().map(|(t, v)| (t.to_string(), v.to_string())).collect::<Vec<_>>();
    // A second AREA beside the linked one.
    let (s, t) = returned(|d, t| add_field(d, t, "AREA", "0.00 SF", "216.00 SF"));
    assert_eq!(shown(&s, t), pairs(&[("NAME", "Cafe"), ("AREA", "20.00 m²"), ("AREA", "216.00 SF")]));
    assert!(!linked(&s, t) && said(&s, "no longer follows") && !said(&s, UNKNOWN), "{:?}", s.log);

    // The linked AREA renamed NIA and the tag reused for a zone, with a default or without.
    for default in ["Zone", ""] {
        let (s, t) = returned(|d, t| {
            rename_field(d, t, "AREA", "NIA");
            add_field(d, t, "AREA", default, "Front of House");
        });
        assert_eq!(shown(&s, t), pairs(&[("NAME", "Cafe"), ("NIA", "20.00 m²"), ("AREA", "Front of House")]), "{default:?}");
        assert!(!linked(&s, t) && said(&s, "no longer follows") && !said(&s, UNKNOWN), "{:?}", s.log);
    }

    // Renamed with nothing in its place: nothing shows ####, so the note does not say so.
    let (s, t) = returned(|d, t| rename_field(d, t, "AREA", "NIA"));
    assert_eq!(shown(&s, t), pairs(&[("NAME", "Cafe"), ("NIA", "20.00 m²")]));
    assert!(!linked(&s, t) && said(&s, "no longer follows") && !said(&s, UNKNOWN), "{:?}", s.log);

    // Controls: a returned label whose area was only out of date, or shows a sample, is corrected.
    for sample in [None, Some("AREA"), Some("X.XX m²")] {
        let (mut s, t) = returned(|d, t| {
            if let Some(sample) = sample {
                d.modify_entity(t, |e| {
                    if let EntityKind::Insert(i) = &mut e.kind {
                        i.attribs.iter_mut().filter(|a| a.tag == "AREA").for_each(|a| a.text.value = sample.into());
                    }
                })
                .unwrap();
            }
        });
        assert_eq!(area(&mut s, t), "24.00 m²", "{sample:?}");
        assert!(linked(&s, t));
    }

    // Text typed over a linked area in this program is the same field: the area comes back, as on any edit.
    let (mut s, _, t) = tagged();
    run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"AREA":"TBC"}}));
    assert_eq!(area(&mut s, t), "20.00 m²");
    assert!(linked(&s, t), "{:?}", s.log);
}

/// One label of block TAG whose area default is `sample`, returned with `value` in its AREA after
/// another program reused the tag for a field of its own (`reused`, its default) or only typed over it.
fn returned_value(sample: &str, value: &str, reused: Option<&str>) -> (Session, Handle) {
    let (d, t) = returned_drawing(sample, value, reused);
    (open(d), t)
}

/// [`returned_value`] before it is opened.
fn returned_drawing(sample: &str, value: &str, reused: Option<&str>) -> (Drawing, Handle) {
    let mut d = studio(4, &[("NAME", "Suite"), ("AREA", sample)], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex()})));
    assert!(field(&s, t, "AREA").contains("20"), "{sample:?} {}", field(&s, t, "AREA"));
    let mut d = s.doc().unwrap().clone();
    // The outline changed too (24 m²), so a label that still followed it would be written.
    d.modify_entity(o, |e| {
        if let EntityKind::LwPolyline(p) = &mut e.kind {
            p.vertices[1].p.x += 1000.0;
            p.vertices[2].p.x += 1000.0;
        }
    })
    .unwrap();
    if let Some(default) = reused {
        rename_field(&mut d, t, "AREA", "NIA");
        add_field(&mut d, t, "AREA", default, value);
    } else {
        d.modify_entity(t, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.attribs.iter_mut().filter(|a| a.tag == "AREA").for_each(|a| a.text.value = value.into());
            }
        })
        .unwrap();
    }
    (d, t)
}

#[test]
fn a_returned_label_tells_names_with_digits_from_areas() {
    // A name, room or zone code in a reused AREA tag is kept, whatever digits it has.
    for value in ["Front of House 2", "A1", "Zone 1.25", "Zone 2B", "Front of House"] {
        for default in ["Zone", ""] {
            let (s, t) = returned_value("0.00 m²", value, Some(default));
            assert_eq!(field(&s, t, "AREA"), value, "{default:?}");
            assert!(!linked(&s, t) && said(&s, "no longer follows") && !said(&s, UNKNOWN), "{value} {default:?} {:?}", s.log);
        }
    }
    // An area as the label writes it, or a number typed over it with a unit or none, follows the outline again.
    for (sample, value, now) in [
        ("0.00 m²", "20.00 m²", "24.00 m²"),
        ("0.00 m²", "18", "24.00 m²"),
        ("0.00 m²", "18,50 m2", "24.00 m²"),
        ("0.00 m²", "21.5 SF", "24.00 m²"),
        ("0.00 m²", UNKNOWN, "24.00 m²"),
        ("NIA: 0.00 m²", "NIA: 20.00 m²", "NIA: 24.00 m²"),
        ("Zone 0.00", "Zone 1.25", "Zone 24.00"),
        ("0,000 m²", "20,000 m²", "24,000 m²"),
        ("AREA", "20.00", "24.00"),
        ("", "20.00", "24.00"),
        ("", "", "24.00"),
    ] {
        let (mut s, t) = returned_value(sample, value, None);
        assert_eq!(area(&mut s, t), now, "{sample:?} {value:?} {:?}", s.log);
        assert!(linked(&s, t));
    }
}

#[test]
fn typing_over_a_label_in_this_program_never_ends_its_link() {
    // A sealed copy keeps its marker, so a later edit or ATTSYNC still protects its field.
    let (mut s, _, t) = tagged();
    run(&mut s, "copy", json!({ "handles": [t.hex()], "delta": [0, 9000] }));
    let copy = labels(&s).into_iter().find(|h| *h != t).unwrap();
    run(&mut s, "attedit", json!({"handle":copy.hex(),"values":{"AREA":"TBC"}}));
    assert_eq!(area(&mut s, copy), UNKNOWN);
    assert!(linked(&s, copy) && !said(&s, "no longer follows"), "{:?}", s.log);

    // A link waiting for ATTSYNC survives text typed over it, and a reopened drawing keeps it.
    let (mut s, _, t) = tagged();
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","newTag":"SIZE","sync":false}));
    run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"AREA":"TBC"}}));
    assert_eq!(area(&mut s, t), UNKNOWN);
    let mut s = open(s.doc().unwrap().clone());
    assert!(linked(&s, t), "{:?}", s.log);
    run(&mut s, "attsync", json!({"name":"TAG"}));
    assert_eq!(field(&s, t, "SIZE"), "20.00 m²");
}

/// IMPORT, an exploded file INSERT and WBLOCK leave behind the block a dynamic label came from:
/// one whose own block reads another unit is refused, and one whose own block reads the same goes.
#[test]
fn a_dynamic_label_taken_to_another_drawing_cannot_lose_its_parents_defaults() {
    let temp = TempDir::new("roomtag-dynamic-transfer");
    let shown = |s: &mut Session| {
        settled(s);
        let d = s.doc().unwrap();
        d.model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Insert(i) => i.attribs.iter().find(|a| a.tag == "AREA").map(|a| a.text.value.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for blank in [true, false] {
        let (mut s, o, t) = door_label();
        if blank {
            let own = reference(&s, t).block.clone();
            run(&mut s, "battman", json!({"name":own,"action":"edit","tag":"LABEL","default":""}));
            assert_eq!(area(&mut s, t), "233.58");
        }
        let path = file_of(&mut s, &temp, &format!("door-{blank}.dxf"));
        let mut dest = Drawing::new_metric();
        dest.header.set_i64("INSUNITS", 4);
        let mut dest = open(dest);
        let text = std::fs::read_to_string(&path).unwrap();
        run(&mut dest, "line", json!({"points":[[0,0],[1,1]]}));
        let prior = dest.doc().unwrap().model.iter().next().unwrap().handle;
        run(&mut dest, "copyclip", json!({"handles":[prior.hex()]}));
        assert!(clipboard::load_system_text(&mut dest, &text));
        let pasted = dest.execute("pasteclip", &json!({"at":[0,0]}));
        if blank {
            assert!(pasted.is_err(), "unexpected paste: {:?}", shown(&mut dest));
            assert_eq!(dest.doc().unwrap().model.len(), 1);
        } else {
            pasted.unwrap();
            assert_eq!(shown(&mut dest), ["233.58"]);
        }
        let written = temp.path_str(&format!("w-{blank}.dxf"));
        for (cmd, args) in [
            ("import", json!({"path":path})),
            ("insert", json!({"name":"OTHER","file":path,"explode":true,"at":[0,0]})),
            ("wblock", json!({"path":written,"handles":[o.hex(), t.hex()]})),
        ] {
            let mut target = if cmd == "wblock" {
                reopen(&path)
            } else {
                let mut d = Drawing::new_metric();
                d.header.set_i64("INSUNITS", 4);
                open(d)
            };
            let before = target.state().unwrap().doc.clone();
            match target.execute(cmd, &args) {
                Ok(_) => {
                    let mut result = if cmd == "wblock" { reopen(&written) } else { target };
                    let areas = shown(&mut result);
                    assert!(!areas.is_empty() && areas.iter().all(|a| a == "233.58"), "{cmd} blank {blank}: {areas:?}");
                }
                Err(e) => {
                    assert!(blank && e.to_string().contains("Door"), "{cmd}: {e}");
                    assert!(Arc::ptr_eq(&before, &target.state().unwrap().doc), "{cmd}");
                    assert!(!std::path::Path::new(&written).exists(), "{cmd}");
                }
            }
        }
    }
}

#[test]
fn an_outline_running_back_along_its_own_wall_is_refused() {
    let mut d = plain();
    let back = outline(
        &mut d,
        &[(0.0, 0.0, 0.0), (5000.0, 0.0, 0.0), (5000.0, 4000.0, 0.0), (0.0, 4000.0, 0.0), (0.0, 1800.0, 0.0), (0.0, 2400.0, 0.0)],
        true,
    );
    let first =
        outline(&mut d, &[(0.0, 0.0, 0.0), (5000.0, 0.0, 0.0), (5000.0, 4000.0, 0.0), (0.0, 4000.0, 0.0), (0.0, 0.0, 0.0), (1500.0, 0.0, 0.0)], true);
    // A corner in the middle of a wall is no retrace.
    let straight = outline(&mut d, &[(0.0, 0.0, 0.0), (5000.0, 0.0, 0.0), (5000.0, 4000.0, 0.0), (0.0, 4000.0, 0.0), (0.0, 2000.0, 0.0)], true);
    let mut s = open(d);
    for o in [back, first] {
        let e = refusal(&mut s, json!({ "block": "TAG", "outline": o.hex(), "at": [0, 0] }));
        assert!(e.contains("crosses itself"), "{e}");
    }
    let t = tag(&mut s, straight);
    assert_eq!(area(&mut s, t), "20.00 m²");
}

/// COMPAREEXPORT copies a dynamic label, either drawing's, away from the block it came from: one
/// whose own block reads another unit is refused before the new drawing opens, one that reads the
/// same goes.
#[test]
fn compareexport_cannot_lose_a_dynamic_labels_parents_defaults() {
    for blank in [true, false] {
        for door_is_current in [true, false] {
            let (mut s, _, t) = door_label();
            if blank {
                let own = reference(&s, t).block.clone();
                run(&mut s, "battman", json!({"name":own,"action":"edit","tag":"LABEL","default":""}));
                assert_eq!(area(&mut s, t), "233.58");
            }
            let mut empty = Drawing::new_metric();
            empty.header.set_i64("INSUNITS", 4);
            s.open_drawing(empty, "empty", None);
            let other = if door_is_current {
                run(&mut s, "document.switch", json!({"index": 0}));
                "empty"
            } else {
                "plan"
            };
            run(&mut s, "compare", json!({"document": other}));
            let (docs, before) = (s.docs.len(), s.state().unwrap().doc.clone());
            let case = format!("blank {blank}, door current {door_is_current}");
            match s.execute("compareexport", &json!({})) {
                Ok(_) => {
                    assert!(!blank, "{case}");
                    settled(&s);
                    let areas: Vec<String> = s
                        .doc()
                        .unwrap()
                        .model
                        .iter()
                        .filter_map(|e| match &e.kind {
                            EntityKind::Insert(i) => i.attribs.iter().find(|a| a.tag == "AREA").map(|a| a.text.value.clone()),
                            _ => None,
                        })
                        .collect();
                    assert!(!areas.is_empty() && areas.iter().all(|a| a == "233.58"), "{case}: {areas:?}");
                }
                Err(e) => {
                    assert!(blank && e.to_string().contains("Door"), "{case}: {e}");
                    assert_eq!(s.docs.len(), docs, "{case}");
                    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "{case}");
                }
            }
        }
    }
}

/// Another program renamed the linked AREA to NIA, which still shows its measurement, and gave the
/// tag to a zone: a number typed there is the zone's, kept as typed.
#[test]
fn a_number_in_a_reused_zone_field_is_kept() {
    let pairs = |p: &[(&str, &str)]| p.iter().map(|(t, v)| (t.to_string(), v.to_string())).collect::<Vec<_>>();
    for value in ["101", "18"] {
        let (s, t) = returned_value("0.00 m²", value, Some("Zone"));
        assert_eq!(shown(&s, t), pairs(&[("NAME", "Suite"), ("NIA", "20.00 m²"), ("AREA", value)]));
        assert!(!linked(&s, t) && said(&s, "no longer follows") && !said(&s, UNKNOWN), "{value} {:?}", s.log);
    }
    // The returned file imported, or inserted exploded, into another drawing: the copy keeps it too.
    let temp = TempDir::new("roomtag-reused-zone");
    let path = temp.path_str("returned.dxf");
    std::fs::write(&path, cadcraft_io::write_dxf(&returned_drawing("0.00 m²", "101", Some("Zone")).0)).unwrap();
    for (cmd, args) in [("import", json!({"path":path})), ("insert", json!({"name":"OTHER","file":path,"explode":true,"at":[0,0]}))] {
        let mut d = Drawing::new_metric();
        d.header.set_i64("INSUNITS", 4);
        let mut s = open(d);
        run(&mut s, cmd, args);
        settled(&s);
        let shown: Vec<String> = s
            .doc()
            .unwrap()
            .model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Insert(i) => i.attribs.iter().find(|a| a.tag == "AREA").map(|a| a.text.value.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(shown, vec!["101".to_string()], "{cmd} {:?}", s.log);
    }
    // A blank default says nothing of what the field is: the number still reads as an area.
    let (mut s, t) = returned_value("0.00 m²", "101", Some(""));
    assert_eq!(area(&mut s, t), "24.00");
    assert!(linked(&s, t));
}

/// The same block chosen on purpose: AREA (default `Zone`) takes the area, NIA was filled in by
/// hand. What the label wrote is followed on reopening, and a number typed over it comes back.
#[test]
fn an_area_chosen_on_a_zone_default_keeps_following() {
    for nia in ["18.00 m²", "0.00 m²"] {
        let chosen = || {
            let mut d = studio(4, &[("NAME", "Suite"), ("NIA", "0.00 m²"), ("AREA", "Zone")], vec![]);
            let o = room(&mut d, 0.0, 0.0);
            let mut s = open(d);
            let r = run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","attribs":{"NIA":nia}}));
            let t = handle(&r);
            assert_eq!((area(&mut s, t), field(&s, t, "NIA")), ("20.00".into(), nia.into()));
            (s, o, t)
        };
        // Reopened as it was, and with the outline widened elsewhere.
        for widen in [false, true] {
            let (s, o, t) = chosen();
            let mut d = s.doc().unwrap().clone();
            if widen {
                d.modify_entity(o, |e| {
                    if let EntityKind::LwPolyline(p) = &mut e.kind {
                        p.vertices[1].p.x += 1000.0;
                        p.vertices[2].p.x += 1000.0;
                    }
                })
                .unwrap();
            }
            let mut s = open(d);
            assert_eq!(area(&mut s, t), if widen { "24.00" } else { "20.00" }, "{nia} {widen}");
            assert!(linked(&s, t), "{nia} {widen} {:?}", s.log);
        }
        // Typed over in this program: the area comes back.
        let (mut s, _, t) = chosen();
        run(&mut s, "attedit", json!({"handle":t.hex(),"values":{"AREA":"101"}}));
        assert_eq!(area(&mut s, t), "20.00");
        assert!(linked(&s, t));
    }
    // Typed over in another program beside an NIA that shows only its sample: still an area.
    let mut d = studio(4, &[("NAME", "Suite"), ("NIA", "0.00 m²"), ("AREA", "Zone")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA"})));
    let mut d = s.doc().unwrap().clone();
    d.modify_entity(t, |e| {
        if let EntityKind::Insert(i) = &mut e.kind {
            i.attribs.iter_mut().filter(|a| a.tag == "AREA").for_each(|a| a.text.value = "101".into());
        }
    })
    .unwrap();
    let mut s = open(d);
    assert_eq!(area(&mut s, t), "20.00");
    assert!(linked(&s, t));
}

/// An area chosen on purpose beside a filled SQM, whose sample becomes `ZONE A` in the Block
/// Editor: the label takes the new sample when it closes and keeps following.
#[test]
fn a_zone_sample_set_in_the_block_editor_keeps_the_link() {
    let mut d = studio(4, &[("NAME", "ROOM"), ("AREA", "18.35 m²"), ("SQM", "0.0 m²")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","attribs":{"SQM":"19.00"}})));
    assert_eq!(area(&mut s, t), "20.00 m²");
    run(&mut s, "bedit", json!({ "name": "TAG" }));
    let sample = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "AREA")).unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(sample, |e| {
            if let EntityKind::AttDef(a) = &mut e.kind {
                a.text.value = "ZONE A".into();
            }
        })
        .unwrap();
    run(&mut s, "bclose", json!({}));
    assert!(linked(&s, t), "{:?}", s.log);
    assert_eq!(area(&mut s, t), "20.00");
}

#[test]
fn closing_the_block_editor_reformats_the_linked_area_before_a_stretch() {
    let mut d = studio(4, &[("AREA", "NIA: 0.00 m²")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    assert_eq!(area(&mut s, t), "NIA: 20.00 m²");
    run(&mut s, "bedit", json!({"name":"TAG"}));
    let h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::AttDef(_))).unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::AttDef(a) = &mut e.kind {
                a.text.value = "GIA: 0.00 m²".into();
            }
        })
        .unwrap();
    run(&mut s, "bclose", json!({}));
    assert!(linked(&s, t), "{:?}", s.log);
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "GIA: 24.00 m²");
}

/// BATTMAN gives the area a new sample format: what the label wrote in the old one is its own, so
/// it keeps following its outline.
#[test]
fn a_sample_reformatted_by_battman_keeps_the_link() {
    let mut d = studio(4, &[("AREA", "A: 0.0 sqm")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    assert_eq!(area(&mut s, t), "A: 20.0 sqm");
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","default":"0.00 m²"}));
    assert!(linked(&s, t) && !said(&s, "no longer follows"), "{:?}", s.log);
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24.00 m²");
}

/// Field `tag` of block TAG gets default `default`.
fn set_default(d: &mut Drawing, tag: &str, default: &str) {
    let defs = |e: &Entity| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == tag).then_some(());
    Arc::make_mut(d.blocks.get_mut("TAG").unwrap()).entities.modify_each(defs, |e, ()| {
        if let EntityKind::AttDef(a) = &mut e.kind {
            a.text.value = default.into();
        }
    });
}

/// The renamed field's default is a measurement of its own rather than a zero sample: the number
/// in the reused zone field is still the zone's.
#[test]
fn a_reused_zone_field_beside_a_measured_default_is_kept() {
    let (mut d, t) = returned_drawing("0.00 m²", "101", Some("Zone"));
    set_default(&mut d, "NIA", "18.35 m²");
    let s = open(d);
    assert_eq!(field(&s, t, "AREA"), "101");
    assert!(!linked(&s, t) && said(&s, "no longer follows"), "{:?}", s.log);
}

/// An xref edited in place and written back: its file may come from another program, so a reused
/// zone field there keeps its number, for a whole-xref edit and a nested block edit alike.
#[test]
fn an_xref_written_back_keeps_a_reused_zone_field() {
    for nested in [false, true] {
        let temp = TempDir::new("roomtag-xref-reused");
        let (d, t) = returned_drawing("0.00 m²", "101", Some("Zone"));
        let path = temp.path_str("plan.dxf");
        std::fs::write(&path, cadcraft_io::write_dxf(&d)).unwrap();
        let host = file_of(&mut open(plain()), &temp, "host.dxf");
        let mut s = reopen(&host);
        let x = handle(&run(&mut s, "xattach", json!({"path":"plan.dxf","at":[0,0]})));
        let edit = if nested { json!({"handle":x.hex(),"nested":"plan|TAG"}) } else { json!({"handle":x.hex()}) };
        run(&mut s, "refedit", edit);
        run(&mut s, "line", json!({"points":[[100,100],[200,200]]}));
        run(&mut s, "refclose", json!({}));
        let source = written(&path);
        let EntityKind::Insert(i) = &source.entity(t).unwrap().kind else { panic!("not a reference") };
        let zone = i.attribs.iter().find(|a| a.tag == "AREA").unwrap().text.value.clone();
        assert_eq!(zone, "101", "nested {nested}: {:?}", s.log);
    }
}

/// BATTMAN gives an erased label's area a new heading: OOPS brings back this program's own label,
/// which takes the new heading and keeps following its outline.
#[test]
fn a_label_brought_back_by_oops_after_a_new_heading_keeps_following() {
    let mut d = studio(4, &[("AREA", "GIA: 0.00 m²")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "GIA: 24.00 m²");
    erase(&mut s, t);
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"AREA","default":"NIA: 0.00 m²"}));
    assert_eq!(run(&mut s, "oops", json!({}))["restored"], 1);
    assert!(linked(&s, t) && !said(&s, "no longer follows"), "{:?}", s.log);
    assert_eq!(area(&mut s, t), "NIA: 24.00 m²");
    widen(&mut s, 1000.0, 0.0);
    assert_eq!(area(&mut s, t), "NIA: 28.00 m²");
}

/// A nested block edit of an xref gives the area a new heading: the label written back to the
/// file takes the new heading and keeps its link.
#[test]
fn a_heading_changed_in_a_nested_xref_edit_is_written_back_linked() {
    let temp = TempDir::new("roomtag-xref-heading");
    let mut d = studio(4, &[("AREA", "NIA: 0.00 m²")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut src = open(d);
    let t = tag(&mut src, o);
    let path = file_of(&mut src, &temp, "plan.dxf");
    let host = file_of(&mut open(plain()), &temp, "host.dxf");
    let mut s = reopen(&host);
    let x = handle(&run(&mut s, "xattach", json!({"path":"plan.dxf","at":[0,0]})));
    run(&mut s, "refedit", json!({"handle":x.hex(),"nested":"plan|TAG"}));
    let def = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "AREA")).unwrap().handle;
    run(&mut s, "textedit", json!({"handle":def.hex(),"text":"GIA: 0.00 m²"}));
    run(&mut s, "refclose", json!({}));
    let file = written(&path);
    let label = file.entity(t).unwrap();
    let EntityKind::Insert(i) = &label.kind else { panic!("not a reference") };
    assert_eq!(i.attribs[0].text.value, "GIA: 20.00 m²", "{:?}", s.log);
    assert!(label.common.xdata.iter().any(|x| x.value == APP), "{:?}", s.log);
}

/// A reused zone field whose default is `Zone 0`, beside the renamed area that still shows its
/// measurement: the number there is the zone's, kept as typed. Control: a label that chose that
/// field for its area on purpose writes `Zone 20` and still follows its outline when reopened.
#[test]
fn a_reused_zone_field_with_a_zero_default_is_kept() {
    // The last is the returned file as it came, with a measurement typed in the renamed area.
    for (nia, shown) in [("0.00 m²", None), ("18.35 m²", None), ("18.35 m²", Some("18.00 m²"))] {
        let (mut d, t) = returned_drawing("0.00 m²", "101", Some("Zone 0"));
        set_default(&mut d, "NIA", nia);
        if let Some(shown) = shown {
            d.modify_entity(t, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    i.attribs.iter_mut().filter(|a| a.tag == "NIA").for_each(|a| a.text.value = shown.into());
                }
            })
            .unwrap();
        }
        let s = open(d);
        assert_eq!(field(&s, t, "AREA"), "101", "{nia}");
        assert!(!linked(&s, t) && said(&s, "no longer follows"), "{nia} {:?}", s.log);
    }
    let mut d = studio(4, &[("NAME", "Suite"), ("NIA", "0.00 m²"), ("AREA", "Zone 0")], vec![]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"areaTag":"AREA","attribs":{"NIA":"18.00 m²"}})));
    assert_eq!(area(&mut s, t), "Zone 20");
    let mut d = s.doc().unwrap().clone();
    d.modify_entity(o, |e| {
        if let EntityKind::LwPolyline(p) = &mut e.kind {
            p.vertices[1].p.x += 1000.0;
            p.vertices[2].p.x += 1000.0;
        }
    })
    .unwrap();
    let mut s = open(d);
    assert_eq!(area(&mut s, t), "Zone 24");
    assert!(linked(&s, t), "{:?}", s.log);
}

/// A returned file with a reused zone field, taken into another drawing as a block by INSERT or
/// XREF Bind: the zone keeps its number, while a label of the file that measured its room shows
/// #### in the block, as any label there does.
#[test]
fn a_reused_zone_field_taken_into_a_block_is_kept() {
    let temp = TempDir::new("roomtag-reused-zone-block");
    let mut d = studio(4, &[("NAME", "Suite"), ("AREA", "0.00 m²")], vec![]);
    add_block(&mut d, "OTHER", &[("AREA", "0.00")], vec![]);
    let (o, g) = (room(&mut d, 0.0, 0.0), room(&mut d, 10_000.0, 0.0));
    let mut s = open(d);
    let t = tag(&mut s, o);
    run(&mut s, "roomtag", json!({"block":"OTHER","outline":g.hex()}));
    let mut d = s.doc().unwrap().clone();
    rename_field(&mut d, t, "AREA", "NIA");
    add_field(&mut d, t, "AREA", "Zone", "101");
    set_default(&mut d, "NIA", "18.35 m²");
    let path = temp.path_str("plan.dxf");
    std::fs::write(&path, cadcraft_io::write_dxf(&d)).unwrap();
    for bind in [None, Some(true), Some(false)] {
        let mut host = Drawing::new_metric();
        host.header.set_i64("INSUNITS", 4);
        let mut s = open(host);
        let block = match bind {
            None => {
                run(&mut s, "insert", json!({"name":"PLAN","file":path,"at":[0,0]}));
                "PLAN"
            }
            Some(insert) => {
                run(&mut s, "xattach", json!({"path":path,"at":[0,0]}));
                run(&mut s, "-xref", json!({"option":"bind","names":"plan","insert":insert}));
                "plan"
            }
        };
        settled(&s);
        let d = s.doc().unwrap();
        let shown = |name: &str| {
            d.block(block).unwrap().entities.iter().find_map(|e| match &e.kind {
                EntityKind::Insert(i) if i.block.ends_with(name) => i.attribs.iter().find(|a| a.tag == "AREA").map(|a| a.text.value.clone()),
                _ => None,
            })
        };
        assert_eq!((shown("TAG"), shown("OTHER")), (Some("101".into()), Some(UNKNOWN.into())), "{bind:?} {:?}", s.log);
    }
}

/// The returned file copied as DXF text by another program and pasted: the zone keeps its number.
#[test]
fn a_reused_zone_field_pasted_from_another_program_is_kept() {
    let text = cadcraft_io::write_dxf(&returned_drawing("0.00 m²", "101", Some("Zone")).0);
    let mut d = Drawing::new_metric();
    d.header.set_i64("INSUNITS", 4);
    let mut s = open(d);
    assert!(clipboard::load_system_text(&mut s, &text));
    run(&mut s, "pasteclip", json!({"at":[0,0]}));
    settled(&s);
    let shown: Vec<String> = labels(&s).into_iter().map(|h| field(&s, h, "AREA")).collect();
    assert_eq!(shown, ["101"], "{:?}", s.log);
}

// ---------------- recovery, xref edits and prompts ----------------

/// The AREA a label in `d` shows: in a space, or in block `block`.
fn shown_in(d: &Drawing, block: Option<&str>, h: Handle) -> String {
    let e = match block {
        Some(name) => d.block(name).unwrap().entities.get(h).unwrap().clone(),
        None => d.entity(h).unwrap().clone(),
    };
    let EntityKind::Insert(i) = &e.kind else { panic!("not a reference") };
    i.attribs.iter().find(|a| a.tag == "AREA").unwrap().text.value.clone()
}

/// The values of the unit texts of the Starter block.
fn starter_units(d: &Drawing) -> Vec<String> {
    let texts = d.block("Starter").unwrap().entities.iter().filter_map(|e| match &e.kind {
        EntityKind::Text(t) => Some(t.value.clone()),
        _ => None,
    });
    texts.collect()
}

/// A new heading in the Block Editor, not saved yet, goes into the recovery file with the labels
/// written for it: RECOVER keeps their links.
#[test]
fn recovery_writes_the_labels_of_an_unsaved_heading_change() {
    recovered_heading(false);
}

/// The same once BSAVE put the heading in the block and the editor is still open.
#[test]
fn recovery_writes_the_labels_of_a_heading_saved_in_the_open_block_editor() {
    recovered_heading(true);
}

fn recovered_heading(bsave: bool) {
    let mut d = studio(4, &[("NAME", "ROOM"), ("AREA", "NIA: 0.00 m²")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    run(&mut s, "bedit", json!({"name":"TAG"}));
    let def = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "AREA")).unwrap().handle;
    run(&mut s, "textedit", json!({"handle":def.hex(),"text":"GIA: 0.00 m²"}));
    if bsave {
        run(&mut s, "bsave", json!({}));
    }
    let host = s.state().unwrap().drawing().clone();
    let recovered = s.state().unwrap().recovery_drawing().unwrap();
    assert!(Arc::ptr_eq(&host, s.state().unwrap().drawing()), "the drawing open stays as it is");
    let temp = TempDir::new("roomtag-recovery-heading");
    let path = temp.file("plan.dxf", cadcraft_io::write(&recovered, "plan.dxf").unwrap());
    let mut r = open(plain());
    run(&mut r, "recover", json!({"path":path}));
    assert!(linked(&r, t), "{:?}", r.log);
    assert_eq!(area(&mut r, t), "GIA: 20.00 m²");
    widen(&mut r, 0.0, 0.0);
    assert_eq!(area(&mut r, t), "GIA: 24.00 m²");
}

/// A drawing file written while the Block Editor is open shows the labels of a heading BSAVE
/// saved the way SAVE writes them. Headless output and connected export leave the open drawing as it is.
#[test]
fn drawing_for_output_brings_the_labels_of_a_saved_heading_up_to_date() {
    let mut d = studio(4, &[("NAME", "ROOM"), ("AREA", "NIA: 0.00 m²")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    run(&mut s, "bedit", json!({"name":"TAG"}));
    let def = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == "AREA")).unwrap().handle;
    run(&mut s, "textedit", json!({"handle":def.hex(),"text":"GIA: 0.00 m²"}));
    run(&mut s, "bsave", json!({}));
    let host = s.state().unwrap().drawing().clone();
    let EntityKind::Insert(stale) = &host.entity(t).unwrap().kind else { panic!("not a reference") };
    assert_ne!(stale.attribs.iter().find(|a| a.tag == "AREA").unwrap().text.value, "GIA: 20.00 m²", "BSAVE leaves the labels for BCLOSE");
    let (written, _) = cadcraft_engine::cmd::file::drawing_for_output(&s).unwrap();
    let EntityKind::Insert(label) = &written.entity(t).unwrap().kind else { panic!("not a reference") };
    let shown = label.attribs.iter().find(|a| a.tag == "AREA").unwrap().text.value.clone();
    assert_eq!(shown, "GIA: 20.00 m²");
    assert!(Arc::ptr_eq(&host, s.state().unwrap().drawing()), "the drawing open stays as it is");

    let error = s.execute("document.bytes", &json!({"format": "dwg", "binary": true})).unwrap_err();
    assert!(error.to_string().contains("binary applies to DXF files only"));
    assert!(Arc::ptr_eq(&host, s.state().unwrap().drawing()), "a writer error leaves the open drawing as it was");

    let reply = run(&mut s, "document.bytes", json!({}));
    let bytes = cadcraft_engine::cmd::file::base64_decode(reply["data"].as_str().unwrap()).unwrap();
    let copy = cadcraft_io::read(&bytes, "copy.dxf").unwrap();
    assert_eq!(shown_in(&copy, None, t), shown);
    assert!(Arc::ptr_eq(&host, s.state().unwrap().drawing()), "the open drawing stays as it was after export");
}

#[test]
fn drawing_bytes_does_not_refresh_live_labels_while_lisp_waits() {
    use cadcraft_engine::cmd::file::{EntityCodec, set_entity_codec, set_entity_sub_record};
    set_entity_codec(EntityCodec { groups: cadcraft_io::entity_groups, entity: cadcraft_io::entity_from_groups });
    set_entity_sub_record(cadcraft_io::entity_sub_record);
    let mut d = studio(0, &[("AREA", "0.00")], Vec::new());
    let o = rect(&mut d, 0.0, 0.0, 5.0, 4.0);
    let mut s = open(d);
    let t = tag(&mut s, o);
    let prior = field(&s, t, "AREA");
    s.cmdline(&format!(r#"(progn (setq ed (entget (handent "{}"))) (entmod (subst '(10 -1.0 3.0) '(10 5.0 0.0) ed)) (getpoint))"#, o.hex())).unwrap();
    assert!(s.lisp_running());
    assert_eq!(field(&s, t, "AREA"), prior, "the routine has yet to refresh the label");
    let live = s.state().unwrap().doc.clone();

    let reply = run(&mut s, "document.bytes", json!({}));
    let bytes = cadcraft_engine::cmd::file::base64_decode(reply["data"].as_str().unwrap()).unwrap();
    let copy = cadcraft_io::read(&bytes, "copy.dxf").unwrap();
    assert_eq!(shown_in(&copy, None, t), UNKNOWN);
    assert!(reply["warnings"].as_array().is_some_and(|notes| !notes.is_empty()));
    assert!(Arc::ptr_eq(&live, &s.state().unwrap().doc), "export leaves the routine's drawing alone");
}

/// A heading BSAVE put in the block, with the editor still open and a later edit BSAVE refuses: the
/// labels the saved heading left out of date are brought up to date in the recovery file, so
/// RECOVER keeps their links; only the labels the refused edit changes are held.
#[test]
fn recovery_keeps_the_link_of_a_label_a_saved_heading_changed_beside_a_refused_edit() {
    let mut d = studio(4, &[("AREA", "NIA: 0.00 m²"), ("NOTE", "DESC")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"NOTE":"VIP"}})));
    run(&mut s, "bedit", json!({"name":"TAG"}));
    let def_of =
        |s: &Session, tag: &str| s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == tag)).unwrap().handle;
    let heading = def_of(&s, "AREA");
    run(&mut s, "textedit", json!({"handle":heading.hex(),"text":"GIA: 0.00 m²"}));
    run(&mut s, "bsave", json!({}));
    let note = def_of(&s, "NOTE");
    run(&mut s, "erase", json!({"handles":[note.hex()]}));
    let err = s.execute("bsave", &json!({})).expect_err("the NOTE value would be lost").to_string();
    assert!(err.contains("NOTE"), "{err}");
    let recovered = s.state().unwrap().recovery_drawing().unwrap();
    let temp = TempDir::new("roomtag-recovery-saved-heading-refused");
    let path = temp.file("plan.dxf", cadcraft_io::write(&recovered, "plan.dxf").unwrap());
    let mut r = open(plain());
    run(&mut r, "recover", json!({"path":path}));
    assert!(linked(&r, t), "{:?}", r.log);
    assert_eq!(area(&mut r, t), "GIA: 20.00 m²", "{:?}", r.log);
    widen(&mut r, 0.0, 0.0);
    assert_eq!(area(&mut r, t), "GIA: 24.00 m²");
}

/// A whole xref edited in place replaces only its model space: written back, the labels of its
/// layouts and blocks keep what the file says, even out of date, and one holding text typed there
/// keeps its link. A Starter its model draws follows the file's units.
#[test]
fn a_whole_xref_edit_writes_back_only_model_space_labels() {
    let temp = TempDir::new("roomtag-xref-model");
    let mut d = plain();
    let o = room(&mut d, 0.0, 0.0);
    let small = rect(&mut d, 0.0, 20_000.0, 1000.0, 2000.0);
    let mut src = open(d);
    let model = tag(&mut src, o);
    run(&mut src, "roomtag", json!({"block":"Starter","height":200,"outline":small.hex()}));
    run(&mut src, "layout.set", json!({"name":"Layout1"}));
    let po = handle(&run(&mut src, "rectang", json!({"p1":[0,0],"p2":[5000,4000]})));
    let paper = tag(&mut src, po);
    let typed_room = handle(&run(&mut src, "rectang", json!({"p1":[10_000,0],"p2":[15_000,4000]})));
    let typed = tag(&mut src, typed_room);
    let path = file_of(&mut src, &temp, "plan.dxf");
    // Another program left a paper label out of date, typed a name in another, put a label in a
    // block, and left a Starter unit stale.
    let mut d = written(&path);
    d.modify_entity(paper, |e| show_area(e, "1.00 m²")).unwrap();
    d.modify_entity(typed, |e| show_area(e, "Lobby")).unwrap();
    let mut nested = (**d.entity(model).unwrap()).clone();
    nested.handle = d.new_handle();
    show_area(&mut nested, "7.00 m²");
    let in_block = nested.handle;
    let mut b = Block::new("NEST");
    b.entities.push(nested);
    d.blocks.insert("NEST".into(), Arc::new(b));
    Arc::make_mut(d.blocks.get_mut("Starter").unwrap()).entities.modify_each(
        |e| matches!(&e.kind, EntityKind::Text(t) if t.value == "m²").then_some(()),
        |e, ()| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.value = "ft²".into();
            }
        },
    );
    std::fs::write(&path, cadcraft_io::write(&d, "plan.dxf").unwrap()).unwrap();

    let host = file_of(&mut open(plain()), &temp, "host.dxf");
    let mut s = reopen(&host);
    let x = handle(&run(&mut s, "xattach", json!({"path":"plan.dxf","at":[0,0]})));
    run(&mut s, "refedit", json!({"handle":x.hex()}));
    widen(&mut s, 0.0, 0.0);
    run(&mut s, "refclose", json!({}));
    let file = written(&path);
    let shown = [shown_in(&file, None, model), shown_in(&file, None, paper), shown_in(&file, Some("NEST"), in_block), shown_in(&file, None, typed)];
    let typed_linked = file.entity(typed).unwrap().common.xdata.iter().any(|x| x.value == APP);
    assert_eq!(
        (shown, starter_units(&file), typed_linked),
        (["24.00 m²", "1.00 m²", "7.00 m²", "Lobby"].map(String::from), vec!["m²".to_string()], true),
        "{:?}",
        s.log
    );
}

/// A whole xref edited in place rewrites only the labels of objects the edit worked on: a label and
/// outline left out of the working set keep what the file says, even out of date. An outline
/// stretched before it and its label were taken out of the set is written back stretched, and so is
/// the label's area.
#[test]
fn a_whole_xref_edit_leaves_the_labels_it_did_not_work_on_as_they_are() {
    // (taken out of the working set, the second room stretched before that)
    for (leave, edited) in [(true, false), (false, false), (true, true)] {
        let temp = TempDir::new("roomtag-xref-left-out");
        let mut d = plain();
        let first = room(&mut d, 0.0, 0.0);
        let second = room(&mut d, 10_000.0, 0.0);
        let mut src = open(d);
        let (t1, t2) = (tag(&mut src, first), tag(&mut src, second));
        let path = file_of(&mut src, &temp, "plan.dxf");
        // Another program left both labels out of date.
        let mut d = written(&path);
        for t in [t1, t2] {
            d.modify_entity(t, |e| show_area(e, "1.00 m²")).unwrap();
        }
        std::fs::write(&path, cadcraft_io::write(&d, "plan.dxf").unwrap()).unwrap();

        let host = file_of(&mut open(plain()), &temp, "host.dxf");
        let mut s = reopen(&host);
        let x = handle(&run(&mut s, "xattach", json!({"path":"plan.dxf","at":[0,0]})));
        run(&mut s, "refedit", json!({"handle":x.hex()}));
        if edited {
            widen(&mut s, 10_000.0, 0.0);
        }
        if leave {
            let r = s.doc().unwrap().refedit.clone().unwrap();
            let sources = r.xref.as_ref().unwrap().sources.clone();
            let out = |h: Handle| sources.iter().any(|(block, file)| *block == h && [t2, second].contains(file));
            let hexes: Vec<String> = r.items.iter().filter(|i| i.source.is_some_and(out)).map(|i| i.copy.hex()).collect();
            assert_eq!(hexes.len(), 2, "{sources:?}");
            run(&mut s, "refset", json!({"remove":hexes}));
        }
        widen(&mut s, 0.0, 0.0);
        run(&mut s, "refclose", json!({}));
        let file = written(&path);
        let second_label = match (leave, edited) {
            (_, true) => "24.00 m²",
            (true, false) => "1.00 m²",
            (false, false) => "20.00 m²",
        };
        let shown = [shown_in(&file, None, t1), shown_in(&file, None, t2)];
        assert_eq!(shown, ["24.00 m²", second_label].map(String::from), "leave: {leave} edited: {edited} {:?}", s.log);
    }
}

fn show_area(e: &mut Entity, value: &str) {
    if let EntityKind::Insert(i) = &mut e.kind {
        i.attribs.iter_mut().filter(|a| a.tag == "AREA").for_each(|a| a.text.value = value.into());
    }
}

/// Every unit text of a Starter block follows the drawing units, not only the first.
#[test]
fn every_starter_unit_follows_the_drawing_units() {
    let mut d = Drawing::new_metric();
    d.header.set_i64("INSUNITS", 4);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    run(&mut s, "roomtag", json!({"block":"Starter","height":200,"outline":o.hex()}));
    // A second unit text, as a copy made in the Block Editor leaves it.
    let d = s.doc_mut().unwrap();
    let h = d.new_handle();
    let b = Arc::make_mut(d.blocks.get_mut("Starter").unwrap());
    let mut copy = (**b.entities.iter().find(|e| matches!(&e.kind, EntityKind::Text(_))).unwrap()).clone();
    copy.handle = h;
    b.entities.push(copy);
    assert_eq!(starter_units(s.doc().unwrap()), ["m²", "m²"]);
    run(&mut s, "setvar", json!({"name":"INSUNITS","value":1}));
    assert_eq!(starter_units(s.doc().unwrap()), ["ft²", "ft²"]);
}

/// The answers belong to the block they were asked for: one a JSON call changes while ROOMTAG
/// asks takes no label, and ROOMTAG says why rather than drop an answer. The same answers given to
/// the block as it is now place one.
#[test]
fn interactive_roomtag_cancels_when_its_block_changes_while_it_asks() {
    block_changed_while_asked(false);
}

/// The same when the block changes before the late unit answer.
#[test]
fn interactive_roomtag_cancels_when_its_block_changes_before_the_late_unit() {
    block_changed_while_asked(true);
}

fn block_changed_while_asked(late: bool) {
    let mut d = studio(4, &[("NAME", ""), ("UNIT", ""), ("AREA", "0.00")], vec![fixed("m²")]);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let (first, rest) = if late { ("Kitchen\nSF\n", "m2\n") } else { ("", "Kitchen\nSF\n") };
    s.script(&format!("ROOMTAG\nTAG\n{}\n10,20\n{first}", o.hex())).unwrap();
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"NAME","newTag":"TITLE"}));
    let _ = s.script(rest);
    assert!(labels(&s).is_empty(), "{:?}", s.log);
    assert!(said(&s, "changed while"), "{:?}", s.log);
    assert!(s.current_prompt().is_none(), "{:?}", s.log);
    s.script(&format!("ROOMTAG\nTAG\n{}\n10,20\nKitchen\nSF\nm2\n", o.hex())).unwrap();
    let t = labels(&s)[0];
    assert_eq!((field(&s, t, "TITLE"), field(&s, t, "AREA")), ("Kitchen".into(), "20.00".into()));
}

/// A Starter block made while the first Starter label is asked for is not replaced.
#[test]
fn interactive_starter_keeps_a_starter_block_made_while_it_asks() {
    let mut d = Drawing::new_metric();
    d.header.set_i64("INSUNITS", 4);
    let [first, second] = [room(&mut d, 0.0, 0.0), room(&mut d, 10_000.0, 0.0)];
    let mut s = open(d);
    s.script(&format!("ROOMTAG\nStarter\n200\n{}\n10,20\n", first.hex())).unwrap();
    run(&mut s, "roomtag", json!({"block":"Starter","height":100,"outline":second.hex()}));
    let made = s.doc().unwrap().block("Starter").unwrap().clone();
    let _ = s.script("Kitchen\n101\n");
    assert!(Arc::ptr_eq(&made, s.doc().unwrap().block("Starter").unwrap()), "{:?}", s.log);
    assert!(said(&s, "changed while"), "{:?}", s.log);
}

/// The first Starter label is drawn under the cursor at its scale before its block exists, and
/// Escape leaves no block behind.
#[test]
fn the_first_starter_label_previews_without_a_definition() {
    let mut d = Drawing::new_metric();
    d.header.set_i64("INSUNITS", 4);
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let before = s.state().unwrap().doc.clone();
    s.script(&format!("ROOMTAG\nStarter\n200\n{}\nScale\n2\n", o.hex())).unwrap();
    assert!(s.prompt_text().contains("insertion point"), "{:?}", s.log);
    let at = Vec2::new(30_000.0, 40_000.0);
    let texts: Vec<Text> = s
        .preview(at)
        .into_iter()
        .filter_map(|e| match e.kind {
            EntityKind::Text(t) => Some(t),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|t| t.value == "m²"), "{texts:?}");
    assert!(texts.iter().all(|t| t.insert.xy().dist(at) < 5000.0 && t.height == 400.0), "{texts:?}");
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc), "previewing changes nothing");
    s.cancel();
    assert!(s.doc().unwrap().block("Starter").is_none());
    assert!(Arc::ptr_eq(&before, &s.state().unwrap().doc));
}

/// The system clipboard's text is what another program pastes: a label copied without its room
/// shows no area there, and one copied with its room shows its area and follows it.
#[test]
fn system_clipboard_text_shows_no_area_for_a_label_copied_alone() {
    for with_room in [true, false] {
        let (mut s, o, t) = tagged();
        let picked = if with_room { json!([t.hex(), o.hex()]) } else { json!([t.hex()]) };
        run(&mut s, "copyclip", json!({ "handles": picked }));
        let text = clipboard::system_text(&s).expect("DXF text");
        let d = cadcraft_io::read(text.as_bytes(), "clipboard.dxf").unwrap();
        let shown: Vec<String> = d
            .model
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Insert(i) => Some(i.attribs.iter().find(|a| a.tag == "AREA").unwrap().text.value.clone()),
                _ => None,
            })
            .collect();
        let own = if with_room { "20.00 m²" } else { UNKNOWN };
        assert_eq!(shown, [own], "with room {with_room}");
    }
}

/// A default can decide the area's unit: one a JSON call changes while ROOMTAG asks takes no
/// label, as a changed definition does, rather than show the area in a unit the answers no longer
/// name.
#[test]
fn interactive_roomtag_cancels_when_a_default_changes_while_it_asks() {
    let mut d = studio(4, &[("AREA", "0.00"), ("LABEL", "SF"), ("NAME", "")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    s.script(&format!("ROOMTAG\nTAG\n{}\n10,20\nSF\n", o.hex())).unwrap();
    run(&mut s, "battman", json!({"name":"TAG","action":"edit","tag":"LABEL","default":""}));
    let _ = s.script("Kitchen\n");
    assert!(labels(&s).is_empty(), "{:?}", s.log);
    assert!(said(&s, "changed while"), "{:?}", s.log);
    assert!(s.current_prompt().is_none(), "{:?}", s.log);
}

/// ROOMTAG on a new room with block `block`, answered up to `first`; the JSON BATTMAN call `change`
/// comes before the answers `rest`. No label is placed, and ROOMTAG says why.
fn changed_while_asked(s: &mut Session, block: &str, first: &str, change: Value, rest: &str) {
    let o = rect(s.doc_mut().unwrap(), 20_000.0, 0.0, 5000.0, 4000.0);
    let references = |s: &Session| s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Insert(_))).count();
    let before = references(s);
    s.script(&format!("ROOMTAG\n{block}\n{}\n22000,2000\n{first}", o.hex())).unwrap();
    run(s, "battman", change);
    let _ = s.script(rest);
    assert_eq!(references(s), before, "{:?}", s.log);
    assert!(said(s, "changed while"), "{:?}", s.log);
    assert!(s.current_prompt().is_none(), "{:?}", s.log);
}

/// The area attribute's default, and the unit it names, can change while ROOMTAG asks, also
/// before the late unit answer.
#[test]
fn interactive_roomtag_cancels_when_the_area_sample_changes_while_it_asks() {
    for (first, rest) in [("", "Kitchen\nSF\n"), ("Kitchen\nSF\n", "m2\n")] {
        let mut s = open(studio(4, &[("NAME", ""), ("UNIT", ""), ("AREA", "0.00")], vec![fixed("m²")]));
        changed_while_asked(&mut s, "TAG", first, json!({"name":"TAG","action":"edit","tag":"AREA","default":"0.00 SF"}), rest);
    }
}

/// A dynamic label's own block reads the defaults of the block it came from, which can change
/// while ROOMTAG asks.
#[test]
fn interactive_roomtag_cancels_when_a_dynamic_labels_parent_changes_while_it_asks() {
    let (mut s, _, t) = door_label();
    let own = reference(&s, t).block.clone();
    let change = json!({"name":"Door","action":"edit","tag":"AREA","default":"0.00 m²"});
    changed_while_asked(&mut s, &own, "abc\n", change, "LOBBY\nSF\n");
}

/// Constant and Preset attributes are not asked for, but the unit they name can change while
/// ROOMTAG asks.
#[test]
fn interactive_roomtag_cancels_when_an_unasked_unit_changes_while_it_asks() {
    let mut constant = attdef(-600.0, "LABEL", "m²");
    constant.constant = true;
    let mut preset = attdef(-600.0, "LABEL", "SF");
    preset.modes.preset = true;
    for (unit, now) in [(constant, "ft²"), (preset, "m²")] {
        let mut s = open(studio(4, &[("NAME", ""), ("AREA", "0.00")], vec![EntityKind::AttDef(unit)]));
        changed_while_asked(&mut s, "TAG", "", json!({"name":"TAG","action":"edit","tag":"LABEL","default":now}), "Kitchen\n");
    }
}

/// The default a label's unit comes from: the Block Editor clears it, BSAVE refuses, and the
/// recovery file still holds the edit. The label keeps the area it showed there, and RECOVER
/// shows it as unknown, saying so, rather than in the unit the drawing reads without that default.
#[test]
fn recovery_keeps_the_area_of_a_label_whose_unit_the_block_editor_drops() {
    recovered_unit(None);
}

/// The same edit gives the area a new heading too: the area kept in the old heading is not taken
/// for text typed elsewhere, and RECOVER shows it as unknown.
#[test]
fn recovery_shows_no_area_for_a_label_whose_unit_and_heading_the_block_editor_change() {
    recovered_unit(Some(("NIA: 0.00", "GIA: 0.00")));
}

fn recovered_unit(heading: Option<(&str, &str)>) {
    let sample = heading.map_or("0.00", |(old, _)| old);
    let mut d = studio(4, &[("AREA", sample), ("LABEL", "SF")], Vec::new());
    let o = room(&mut d, 0.0, 0.0);
    let mut s = open(d);
    let t = handle(&run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex(),"attribs":{"LABEL":"SF"}})));
    let good = field(&s, t, "AREA");
    run(&mut s, "bedit", json!({"name":"TAG"}));
    let def_of =
        |s: &Session, tag: &str| s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.tag == tag)).unwrap().handle;
    let def = def_of(&s, "LABEL");
    run(&mut s, "textedit", json!({"handle":def.hex(),"text":""}));
    if let Some((_, new)) = heading {
        let area_def = def_of(&s, "AREA");
        run(&mut s, "textedit", json!({"handle":area_def.hex(),"text":new}));
    }
    let err = s.execute("bsave", &json!({})).expect_err("the unit is lost").to_string();
    assert!(err.contains("LABEL"), "{err}");
    let recovered = s.state().unwrap().recovery_drawing().unwrap();
    let cleared =
        |d: &Drawing| d.block("TAG").unwrap().entities.get(def).is_some_and(|e| matches!(&e.kind, EntityKind::AttDef(a) if a.text.value.is_empty()));
    assert!(cleared(&recovered), "the edit is kept");
    if heading.is_none() {
        assert_eq!(shown_in(&recovered, None, t), good);
    }
    let temp = TempDir::new("roomtag-recovery-unit");
    let path = temp.file("plan.dxf", cadcraft_io::write(&recovered, "plan.dxf").unwrap());
    let mut r = open(plain());
    run(&mut r, "recover", json!({"path":path}));
    assert!(cleared(r.doc().unwrap()), "{:?}", r.log);
    assert_eq!(area(&mut r, t), UNKNOWN, "{:?}", r.log);
    assert!(said(&r, UNKNOWN), "{:?}", r.log);
    assert_eq!(field(&r, t, "LABEL"), "SF");
}

/// A Starter block that the file's model space and a layout both draw, its unit text and areas
/// in ft² from another program: written back, a whole xref edit would put the model's unit beside
/// the area the layout keeps. The file is not written, and the edit stays open.
#[test]
fn a_whole_xref_edit_does_not_change_a_starter_unit_a_layout_also_shows() {
    let temp = TempDir::new("roomtag-xref-shared-starter");
    let mut d = plain();
    let o = room(&mut d, 0.0, 0.0);
    let mut src = open(d);
    let model = handle(&run(&mut src, "roomtag", json!({"block":"Starter","height":200,"outline":o.hex()})));
    run(&mut src, "layout.set", json!({"name":"Layout1"}));
    let po = handle(&run(&mut src, "rectang", json!({"p1":[0,0],"p2":[5000,4000]})));
    let paper = handle(&run(&mut src, "roomtag", json!({"block":"Starter","height":200,"outline":po.hex()})));
    let path = file_of(&mut src, &temp, "plan.dxf");
    let mut d = written(&path);
    for h in [model, paper] {
        d.modify_entity(h, |e| show_area(e, "215.28")).unwrap();
    }
    Arc::make_mut(d.blocks.get_mut("Starter").unwrap()).entities.modify_each(
        |e| matches!(&e.kind, EntityKind::Text(t) if t.value == "m²").then_some(()),
        |e, ()| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.value = "ft²".into();
            }
        },
    );
    std::fs::write(&path, cadcraft_io::write(&d, "plan.dxf").unwrap()).unwrap();
    let before = std::fs::read(&path).unwrap();

    let host = file_of(&mut open(plain()), &temp, "host.dxf");
    let mut s = reopen(&host);
    let x = handle(&run(&mut s, "xattach", json!({"path":"plan.dxf","at":[0,0]})));
    run(&mut s, "refedit", json!({"handle":x.hex()}));
    widen(&mut s, 0.0, 0.0);
    let err = s.execute("refclose", &json!({})).map(|_| written(&path));
    assert!(err.is_err(), "written: {:?}", err.as_ref().map(|f| (shown_in(f, None, model), shown_in(f, None, paper), starter_units(f))).ok());
    let err = err.unwrap_err().to_string();
    assert!(err.contains("Starter"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), before, "the file is not written");
    run(&mut s, "refclose", json!({"save":false}));
}

/// The same for a Starter block that a model space label left out of the working set draws too.
#[test]
fn a_whole_xref_edit_does_not_change_a_starter_unit_a_label_left_out_also_shows() {
    let temp = TempDir::new("roomtag-xref-left-out-starter");
    let mut d = plain();
    let first = room(&mut d, 0.0, 0.0);
    let second = room(&mut d, 10_000.0, 0.0);
    let mut src = open(d);
    let t1 = handle(&run(&mut src, "roomtag", json!({"block":"Starter","height":200,"outline":first.hex()})));
    let t2 = handle(&run(&mut src, "roomtag", json!({"block":"Starter","height":200,"outline":second.hex()})));
    let path = file_of(&mut src, &temp, "plan.dxf");
    let mut d = written(&path);
    for h in [t1, t2] {
        d.modify_entity(h, |e| show_area(e, "215.28")).unwrap();
    }
    Arc::make_mut(d.blocks.get_mut("Starter").unwrap()).entities.modify_each(
        |e| matches!(&e.kind, EntityKind::Text(t) if t.value == "m²").then_some(()),
        |e, ()| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.value = "ft²".into();
            }
        },
    );
    std::fs::write(&path, cadcraft_io::write(&d, "plan.dxf").unwrap()).unwrap();
    let before = std::fs::read(&path).unwrap();

    let host = file_of(&mut open(plain()), &temp, "host.dxf");
    let mut s = reopen(&host);
    let x = handle(&run(&mut s, "xattach", json!({"path":"plan.dxf","at":[0,0]})));
    run(&mut s, "refedit", json!({"handle":x.hex()}));
    let r = s.doc().unwrap().refedit.clone().unwrap();
    let sources = r.xref.as_ref().unwrap().sources.clone();
    let out = |h: Handle| sources.iter().any(|(block, file)| *block == h && [t2, second].contains(file));
    let left: Vec<String> = r.items.iter().filter(|i| i.source.is_some_and(out)).map(|i| i.copy.hex()).collect();
    assert_eq!(left.len(), 2, "{sources:?}");
    run(&mut s, "refset", json!({"remove":left}));
    widen(&mut s, 0.0, 0.0);
    let err = s.execute("refclose", &json!({})).expect_err("the unit would no longer match the label left out").to_string();
    assert!(err.contains("Starter"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), before, "the file is not written");
    run(&mut s, "refclose", json!({"save":false}));
}

#[test]
fn cutting_an_xref_room_label_cannot_discard_its_source_link() {
    let temp = TempDir::new("roomtag-xref-cut");
    let (mut s, path, reference) = with_xref(&temp);
    let before = std::fs::read(&path).unwrap();
    run(&mut s, "refedit", json!({"handle":reference}));
    let outline = polylines(&s)[0];
    let label = s.doc().unwrap().model.iter().find(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block.ends_with("|TAG"))).unwrap().handle;
    for cmd in ["cutbase", "cutclip"] {
        let err = s.execute(cmd, &json!({"handles":[outline.hex(),label.hex()],"base":[0,0]})).unwrap_err();
        assert!(err.to_string().contains("MOVE"), "{err}");
        assert!(s.doc().unwrap().entity(label).is_some() && s.doc().unwrap().entity(outline).is_some());
    }
    run(&mut s, "refclose", json!({"save":false}));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// `TAG` holds a metric definition whose own name reads `tag`; the block `tag` is imperial.
fn mismatched_units() -> (Session, Handle) {
    let mut d = studio(4, &[("AREA", "0.00 m²")], vec![]);
    add_block(&mut d, "tag", &[("AREA", "0.00 ft²")], vec![]);
    Arc::make_mut(d.blocks.get_mut("TAG").unwrap()).name = "tag".into();
    let o = room(&mut d, 0.0, 0.0);
    (open(d), o)
}

/// The block and AREA of every reference in model space, in draw order.
fn placed(s: &mut Session) -> Vec<(String, String)> {
    settled(s);
    let d = s.doc().unwrap();
    d.model
        .iter()
        .filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some((i.block.clone(), field(s, e.handle, "AREA"))) } else { None })
        .collect()
}

#[test]
fn roomtag_places_the_table_entry_it_looked_up() {
    let (mut s, o) = mismatched_units();
    run(&mut s, "roomtag", json!({"block":"TAG","outline":o.hex()}));
    let labels = placed(&mut s);
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].0, "TAG");
    assert!(labels[0].1.ends_with("m²"), "{labels:?}");
}

#[test]
fn roomtag_prompts_keep_the_table_entry_they_chose() {
    let (mut s, o) = mismatched_units();
    s.script(&format!("ROOMTAG\nTAG\n{}\n10,20\n", o.hex())).unwrap();
    s.script("ROOMTAG\n").unwrap();
    assert_eq!(s.current_prompt().unwrap().default.as_deref(), Some("TAG"));
    s.script(&format!("\n{}\n30,20\n", o.hex())).unwrap();
    let labels = placed(&mut s);
    assert_eq!(labels.len(), 2, "{labels:?}");
    assert!(labels.iter().all(|(block, area)| block == "TAG" && area.ends_with("m²")), "{labels:?}");
}

#[test]
fn roomtag_previews_the_table_entry_it_chose() {
    let (mut s, o) = mismatched_units();
    s.script(&format!("ROOMTAG\nTAG\n{}\n", o.hex())).unwrap();
    let shown: Vec<_> =
        s.preview(Vec2::new(10.0, 20.0)).into_iter().filter_map(|e| if let EntityKind::Insert(i) = e.kind { Some(i.block) } else { None }).collect();
    assert_eq!(shown, ["TAG"]);
}
