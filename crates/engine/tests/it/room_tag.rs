//! ROOMTAG: a reference of the user's own block on a closed outline, whose area attribute follows
//! the outline through everyday edits, or shows `####` with a reason. The numbers in the test names
//! are the rows of the feature's list of everyday cases. Rooms are 5 m by 4 m unless a test says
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

/// Writing the drawing brings every label up to date first: after a command that did its work
/// there is nothing to change, so it stays the very same drawing.
fn settled(s: &mut Session) {
    let held = s.state().unwrap().doc.clone();
    run(s, "document.bytes", json!({}));
    assert!(Arc::ptr_eq(&held, &s.state().unwrap().doc), "a command left an area behind");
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
fn case_03_the_area_is_written_as_the_sample_is() {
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
fn case_04_and_48_every_drawing_unit_gives_true_areas() {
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
fn case_05_l_shapes_curved_walls_and_rotated_plans() {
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
fn case_16_each_label_has_its_own_outline() {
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
fn case_21_and_41_a_wrong_pick_is_refused_with_the_reason() {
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
fn case_28_samples_that_are_refused_and_samples_that_work() {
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
fn case_27_and_50_the_number_is_in_the_unit_printed_beside_it() {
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
fn case_27_a_label_naming_both_units_needs_an_answer_and_units_can_be_corrected() {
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
fn case_29_a_named_unit_needs_the_drawings_unit() {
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
fn case_30_an_outline_closed_by_clicking_its_first_corner() {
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
fn case_31_outlines_whose_area_cannot_be_trusted() {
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
fn case_37_the_named_field_is_used_and_the_other_reported() {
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
fn case_46_a_round_room_of_two_arcs() {
    let mut d = plain();
    let o = outline(&mut d, &[(0.0, 0.0, 1.0), (2000.0, 0.0, 1.0)], true);
    let mut s = open(d);
    let t = tag(&mut s, o);
    assert_eq!(area(&mut s, t), "3.14 m²");
}

#[test]
fn case_44_and_52_the_unit_in_a_field_of_its_own_or_in_a_heading() {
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
    for typed in ["Net area SF", "NET (SF)", "NET%%u (ft%%178)"] {
        let mut d = studio(4, &[("HEADING", "NET"), ("AREA", "0.00")], Vec::new());
        let o = room(&mut d, 0.0, 0.0);
        let mut s = open(d);
        let t = handle(&run(&mut s, "roomtag", json!({ "block": "TAG", "outline": o.hex(), "attribs": { "HEADING": typed } })));
        assert_eq!(area(&mut s, t), "215.28", "{typed:?}");
    }
}

#[test]
fn case_54_a_room_numbered_m2_or_a_floor_named_sf_is_not_a_unit() {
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
fn case_55_a_zone_name_in_area_is_not_overwritten_unasked() {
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

// ---------------- editing the outline ----------------

#[test]
fn case_06_and_09_outline_and_label_edited_together_in_one_undo_step() {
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
fn case_07_one_corner_moved_added_or_removed() {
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
fn case_08_a_label_moved_out_of_its_room_still_measures_it() {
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
fn case_13_an_outline_that_is_gone_or_open() {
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
fn case_38_and_47_undo_and_oops_bring_the_area_back_and_a_new_outline_does_not() {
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
fn case_39_fillet_trim_and_pedit() {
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
fn case_14_a_typed_area_is_put_back_and_other_fields_are_kept() {
    let (mut s, _, t) = tagged();
    run(&mut s, "attedit", json!({ "handle": t.hex(), "values": { "AREA": "99 m²", "NAME": "KITCHEN" } }));
    assert_eq!((area(&mut s, t), field(&s, t, "NAME")), ("20.00 m²".into(), "KITCHEN".into()));
}

#[test]
fn case_17_and_32_layers_do_not_stop_the_area() {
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
fn case_10_copies_of_a_room_with_its_label() {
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
fn case_11_a_label_copied_alone() {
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

#[test]
fn case_12_cut_copy_and_paste_in_one_drawing() {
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
fn case_12_and_33_paste_into_another_drawing_where_handle_numbers_repeat() {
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
fn case_33_wblock_writes_a_room_with_its_label_a_label_alone_and_a_label_with_another_room() {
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
fn case_43_import_of_twelve_rooms_with_repeating_handle_numbers() {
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
fn case_34_a_drawing_inserted_exploded() {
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
fn case_34_a_label_whose_link_died_before_stays_dead_in_another_drawing() {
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
fn case_20_labels_inside_blocks_and_arrays_show_no_area() {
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
fn case_20_an_exploded_label_is_plain_objects() {
    for cmd in ["explode", "burst"] {
        let (mut s, _, t) = tagged();
        run(&mut s, cmd, json!({ "handles": [t.hex()] }));
        assert!(labels(&s).is_empty());
        widen(&mut s, 0.0, 0.0);
        settled(&mut s);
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
fn case_15_and_36_a_new_look_or_sample_is_taken_and_the_link_stays() {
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

#[test]
fn case_35_the_area_field_renamed_or_removed() {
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
fn case_40_a_multiline_and_an_annotative_label() {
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

#[test]
fn case_40_a_dynamic_label_takes_its_sample_from_the_block_it_came_from() {
    let text: String = include_str!("../../../io/tests/data/dynblock_door.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| l.split_once(' ').unwrap_or((l, "")))
        .map(|(code, value)| format!("{code}\n{value}\n"))
        .collect();
    let mut d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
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
    widen(&mut s, 0.0, 0.0);
    assert_eq!(area(&mut s, t), "24,0 m²");
}

#[test]
fn case_51_a_copied_layout_and_a_replaced_block() {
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
    assert_eq!((area(&mut s, copy), area(&mut s, t)), (UNKNOWN.into(), "20.00 m²".into()));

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
fn case_18_saved_reopened_and_stretched() {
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
fn case_19_a_file_edited_elsewhere_is_corrected_on_opening() {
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
fn case_49_a_copy_made_by_another_program_never_shows_another_rooms_area() {
    // The link copied as it was, or with its object handles translated to the copy, as DXF allows.
    for translated in [false, true] {
        let (s, o, t) = tagged();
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
        assert!(s.doc().unwrap().entity(new_t).unwrap().common.xdata.is_empty(), "its link is gone for good");
        // The same file brought in by IMPORT, as the other program left it.
        let mut s = open(plain());
        run(&mut s, "import", json!({ "path": path }));
        assert_eq!(areas(&mut s), ["20.00 m²", UNKNOWN], "imported, translated: {translated}");
    }
    let (s, _, t) = tagged();
    // Links no program of ours writes.
    let raw = |code: i32, value: &str| RawTag { code, value: value.into() };
    for broken in [vec![raw(1001, APP)], vec![raw(1001, APP), raw(1005, "zz"), raw(1005, "FFFFFFFFFFFFFFFFFF"), raw(1070, "x")]] {
        let mut d = s.doc().unwrap().clone();
        d.modify_entity(t, |e| e.common.xdata = broken).unwrap();
        settled(&mut open(d));
    }
}

#[test]
fn case_42_audit_and_recover_keep_the_link() {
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
fn case_45_a_tagged_xref_edited_in_place_keeps_its_links() {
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
fn case_53_a_host_label_added_to_a_tagged_xref() {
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

// ---------------- many rooms ----------------

#[test]
fn case_23_an_edit_on_a_large_floor_touches_only_its_own_label() {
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
    settled(&mut s);
}
