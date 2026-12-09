//! A REGION read from DWG or DXF is drawn from the outline its ACIS data gives (#2174), and its
//! groups are saved as they were read. The SAT text here is synthetic: a rectangle with a circular
//! hole, written with the record layouts of the SAT format (public description: Spatial's ACIS 7.0
//! SAT chapter), encoded as pre-2013 DXF stores it. No attachment or AutoCAD file is used.

use cadcraft_color::Color;
use cadcraft_doc::{Common, Drawing, EntityKind, Unknown};
use craft_dxf::{records, sections};

/// The SAT lines of a 10 by 6 rectangle with a unit circle hole centred at (5, 3), on z = 0.
/// Each record is one line; a record lists its identifier, attribute, ID (-1), history and data.
fn rectangle_with_hole() -> Vec<String> {
    [
        "20800 33 1 0",
        "@8 Autodesk @3 ASM",
        "25.4 1e-006 1e-010",
        "asmheader $-1 -1 @12 216.0.0.4501 #",
        "body $-1 -1 $-1 $-1 $2 $-1 $-1 #",
        "lump $-1 -1 $-1 $-1 $3 $1 #",
        "shell $-1 -1 $-1 $-1 $-1 $4 $-1 $2 #",
        "face $-1 -1 $-1 $-1 $5 $3 $-1 $6 forward single out #",
        "loop $-1 -1 $-1 $27 $7 $4 #",
        "plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #",
        "coedge $-1 -1 $-1 $8 $10 $-1 $11 forward $5 $-1 #",
        "coedge $-1 -1 $-1 $9 $7 $-1 $12 forward $5 $-1 #",
        "coedge $-1 -1 $-1 $10 $8 $-1 $13 forward $5 $-1 #",
        "coedge $-1 -1 $-1 $7 $9 $-1 $14 forward $5 $-1 #",
        "edge $-1 -1 $-1 $15 0 $16 10 $7 $19 forward @7 unknown #",
        "edge $-1 -1 $-1 $16 0 $17 6 $8 $20 forward @7 unknown #",
        "edge $-1 -1 $-1 $17 0 $18 10 $9 $21 forward @7 unknown #",
        "edge $-1 -1 $-1 $18 0 $15 6 $10 $22 forward @7 unknown #",
        "vertex $-1 -1 $-1 $11 $23 #",
        "vertex $-1 -1 $-1 $12 $24 #",
        "vertex $-1 -1 $-1 $13 $25 #",
        "vertex $-1 -1 $-1 $14 $26 #",
        "straight-curve $-1 -1 $-1 0 0 0 1 0 0 I I #",
        "straight-curve $-1 -1 $-1 10 0 0 0 1 0 I I #",
        "straight-curve $-1 -1 $-1 10 6 0 -1 0 0 I I #",
        "straight-curve $-1 -1 $-1 0 6 0 0 -1 0 I I #",
        "point $-1 -1 $-1 0 0 0 #",
        "point $-1 -1 $-1 10 0 0 #",
        "point $-1 -1 $-1 10 6 0 #",
        "point $-1 -1 $-1 0 6 0 #",
        "loop $-1 -1 $-1 $-1 $28 $4 #",
        "coedge $-1 -1 $-1 $28 $28 $-1 $29 forward $27 $-1 #",
        "edge $-1 -1 $-1 $30 0 $30 6.283185307179586 $28 $31 forward @7 unknown #",
        "vertex $-1 -1 $-1 $29 $32 #",
        "ellipse-curve $-1 -1 $-1 5 3 0 0 0 1 1 0 0 1 F 0 F 6.283185307179586 #",
        "point $-1 -1 $-1 6 3 0 #",
        "End-of-ACIS-data",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Pre-2013 DXF stores each SAT character but a space as 159 minus it.
fn encode(line: &str) -> String {
    line.chars().map(|c| if c == ' ' { ' ' } else { char::from(159 - c as u8) }).collect()
}

/// A DXF with one foreign REGION whose SAT text is `sat`: one group 1 line each, and a line longer
/// than 255 characters split into a group 1 of its first 255 and a group 3 with the rest.
fn dxf_with_region(sat: &[String]) -> String {
    let mut t = String::from("0\nSECTION\n2\nENTITIES\n0\nREGION\n5\n2B\n100\nAcDbEntity\n8\n0\n100\nAcDbModelerGeometry\n70\n1\n");
    for line in sat {
        let enc = encode(line);
        if enc.len() > 255 {
            t.push_str(&format!("1\n{}\n3\n{}\n", &enc[..255], &enc[255..]));
        } else {
            t.push_str(&format!("1\n{enc}\n"));
        }
    }
    t.push_str("0\nENDSEC\n0\nEOF\n");
    t
}

fn region_entity(d: &Drawing) -> &Unknown {
    d.model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Unknown(u) if u.dxf_type == "REGION" => Some(u),
            _ => None,
        })
        .expect("the REGION is kept as an unknown object")
}

fn read(sat: &[String]) -> Drawing {
    cadcraft_io::read_dxf(dxf_with_region(sat).as_bytes()).unwrap()
}

#[test]
fn a_region_with_a_planar_outline_is_drawn_with_its_hole() {
    let d = read(&rectangle_with_hole());
    let u = region_entity(&d);
    let [outline] = u.graphics.as_slice() else { panic!("the region draws one outline, got {}", u.graphics.len()) };
    let EntityKind::Region(r) = &outline.kind else { panic!("the outline is a region") };
    assert_eq!(r.loops.len(), 2, "the outer loop and the hole");
    let outer: Vec<_> = r.loops.iter().filter(|l| l.outer).collect();
    assert_eq!(outer.len(), 1, "one outer loop");
    assert_eq!(outer[0].vertices.len(), 4, "the rectangle's corners");
    let corners: Vec<(f64, f64)> = outer[0].vertices.iter().map(|v| (v.p.x, v.p.y)).collect();
    for want in [(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)] {
        assert!(corners.iter().any(|&(x, y)| (x - want.0).abs() < 1e-6 && (y - want.1).abs() < 1e-6), "corner {want:?} is in the outline");
    }
    let hole = r.loops.iter().find(|l| !l.outer).unwrap();
    assert!(hole.vertices.len() > 8, "the circle is flattened into many points");
    for v in &hole.vertices {
        let d = ((v.p.x - 5.0).powi(2) + (v.p.y - 3.0).powi(2)).sqrt();
        assert!((d - 1.0).abs() < 1e-6, "every hole point is on the unit circle at (5, 3), got distance {d}");
    }
}

#[test]
fn the_drawn_region_keeps_its_acis_groups_in_order_and_is_not_saved_twice() {
    let sat = rectangle_with_hole();
    let out = cadcraft_io::write_dxf(&read(&sat));
    let tags = craft_dxf::parse(out.as_bytes()).unwrap();
    let ents = records(&sections(&tags).into_iter().find(|s| s.name == "ENTITIES").unwrap().tags);
    let regions: Vec<_> = ents.iter().filter(|(k, _)| k == "REGION").collect();
    assert_eq!(regions.len(), 1, "one REGION is saved");
    let saved: Vec<String> = regions[0].1.iter().filter(|g| g.code == 1 || g.code == 3).map(|g| g.str().to_string()).collect();
    let expected: Vec<String> = sat.iter().map(|l| encode(l)).collect();
    assert_eq!(saved, expected, "its group 1 and 3 lines come back in order");
    assert!(!ents.iter().any(|(k, _)| k == "LWPOLYLINE"), "the drawn outline is not saved as a polyline");
}

#[test]
fn a_sat_line_longer_than_255_characters_split_into_groups_1_and_3_still_draws() {
    let mut sat = rectangle_with_hole();
    // The hole's edge parameter is padded with zeros past the 255th character, so the group 1 /
    // group 3 split falls inside the number. A newline there would make two numbers of it.
    let i = sat.iter().position(|l| l.starts_with("edge $-1 -1 $-1 $30 0 $30 6.28")).unwrap();
    sat[i] = sat[i].replacen("6.283185307179586 $28", &format!("6.283185307179586{} $28", "0".repeat(260)), 1);
    assert!(encode(&sat[i]).len() > 255, "the fixture line is longer than one group holds");
    assert!(sat[i].find("6.283").unwrap() < 255 && sat[i].find(" $28").unwrap() > 255, "the split is inside the number");
    let d = read(&sat);
    let u = region_entity(&d);
    assert_eq!(u.graphics.len(), 1, "the region is still drawn");
    let EntityKind::Region(r) = &u.graphics[0].kind else { panic!("the outline is a region") };
    assert_eq!(r.loops.len(), 2, "the outer loop and the hole");
}

#[test]
fn a_vertex_off_its_edge_stays_undrawn() {
    let mut sat = rectangle_with_hole();
    // The vertex at (10, 0) moves to (10, 0.5): the edge that ends there no longer does.
    let i = sat.iter().position(|l| l == "point $-1 -1 $-1 10 0 0 #").unwrap();
    sat[i] = "point $-1 -1 $-1 10 0.5 0 #".to_string();
    assert!(region_entity(&read(&sat)).graphics.is_empty());
}

/// The SAT lines of a square of four straight edges, 10 by 6, on z = 0. The last edge ends at
/// (0, 6) and runs down to (0, 0) when `gap` is false, and to (0, 1) when it is true: a loop that
/// does not close.
fn square(gap: bool) -> Vec<String> {
    let last =
        if gap { "edge $-1 -1 $-1 $18 0 $19 5 $10 $28 forward @7 unknown #" } else { "edge $-1 -1 $-1 $18 0 $15 6 $10 $28 forward @7 unknown #" };
    [
        "20800 33 1 0",
        "@8 Autodesk @3 ASM",
        "25.4 1e-006 1e-010",
        "asmheader $-1 -1 @12 216.0.0.4501 #",
        "body $-1 -1 $-1 $-1 $2 $-1 $-1 #",
        "lump $-1 -1 $-1 $-1 $3 $1 #",
        "shell $-1 -1 $-1 $-1 $-1 $4 $-1 $2 #",
        "face $-1 -1 $-1 $-1 $5 $3 $-1 $6 forward single out #",
        "loop $-1 -1 $-1 $-1 $7 $4 #",
        "plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #",
        "coedge $-1 -1 $-1 $8 $10 $-1 $11 forward $5 $-1 #",
        "coedge $-1 -1 $-1 $9 $7 $-1 $12 forward $5 $-1 #",
        "coedge $-1 -1 $-1 $10 $8 $-1 $13 forward $5 $-1 #",
        "coedge $-1 -1 $-1 $7 $9 $-1 $14 forward $5 $-1 #",
        "edge $-1 -1 $-1 $15 0 $16 10 $7 $25 forward @7 unknown #",
        "edge $-1 -1 $-1 $16 0 $17 6 $8 $26 forward @7 unknown #",
        "edge $-1 -1 $-1 $17 0 $18 10 $9 $27 forward @7 unknown #",
        last,
        "vertex $-1 -1 $-1 $11 $20 #",
        "vertex $-1 -1 $-1 $12 $21 #",
        "vertex $-1 -1 $-1 $13 $22 #",
        "vertex $-1 -1 $-1 $14 $23 #",
        "vertex $-1 -1 $-1 $14 $24 #",
        "point $-1 -1 $-1 0 0 0 #",
        "point $-1 -1 $-1 10 0 0 #",
        "point $-1 -1 $-1 10 6 0 #",
        "point $-1 -1 $-1 0 6 0 #",
        "point $-1 -1 $-1 0 1 0 #",
        "straight-curve $-1 -1 $-1 0 0 0 1 0 0 I I #",
        "straight-curve $-1 -1 $-1 10 0 0 0 1 0 I I #",
        "straight-curve $-1 -1 $-1 10 6 0 -1 0 0 I I #",
        "straight-curve $-1 -1 $-1 0 6 0 0 -1 0 I I #",
        "End-of-ACIS-data",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// The square with its body placed by a transform: the body's third data pointer names a transform
/// record, the last record of the file. The transform moves the square 100 along x.
fn square_in_translated_body() -> Vec<String> {
    let mut sat = square(false);
    let records = sat.iter().skip(3).take_while(|l| *l != "End-of-ACIS-data").count();
    let body = sat.iter().position(|l| l.starts_with("body ")).unwrap();
    sat[body] = format!("body $-1 -1 $-1 $2 $-1 ${records} #");
    sat.insert(sat.len() - 1, "transform $-1 -1 $-1 1 0 0 0 1 0 0 0 1 100 0 0 1 no_rotate no_reflect no_shear #".to_string());
    sat
}

/// The REGION read with properties of its own, none of them the default: layer WALLS, linetype
/// DASHED, linetype scale `ltscale` (group 48), colour 1, lineweight 0.5 mm and 50 % transparency.
fn read_region_with_properties(sat: &[String], ltscale: f64) -> Drawing {
    let own = format!("8\nWALLS\n6\nDASHED\n48\n{ltscale}\n62\n1\n370\n50\n440\n33554482\n100\nAcDbModelerGeometry");
    let dxf = dxf_with_region(sat).replacen("8\n0\n100\nAcDbModelerGeometry", &own, 1);
    cadcraft_io::read_dxf(dxf.as_bytes()).unwrap()
}

#[test]
fn an_edge_reversed_against_its_curve_stays_undrawn() {
    let mut sat = square(false);
    let i = sat.iter().position(|l| l.starts_with("edge $-1 -1 $-1 $15 0 $16 10 $7 $25 forward")).unwrap();
    sat[i] = sat[i].replace("$25 forward", "$25 reversed");
    assert_eq!(region_entity(&read(&square(false))).graphics.len(), 1, "the forward square is drawn");
    assert!(region_entity(&read(&sat)).graphics.is_empty(), "an edge whose sense is not read is not drawn");
}

#[test]
fn a_loop_whose_area_overflows_between_finite_points_stays_undrawn() {
    // The square scaled to 1e200 a side: every point is finite, the products of two of them are not.
    let mut sat = square(false);
    let scaled = [
        ("point $-1 -1 $-1 10 0 0 #", "point $-1 -1 $-1 1e200 0 0 #"),
        ("point $-1 -1 $-1 10 6 0 #", "point $-1 -1 $-1 1e200 1e200 0 #"),
        ("point $-1 -1 $-1 0 6 0 #", "point $-1 -1 $-1 0 1e200 0 #"),
        ("$15 0 $16 10 $7", "$15 0 $16 1e200 $7"),
        ("$16 0 $17 6 $8", "$16 0 $17 1e200 $8"),
        ("$17 0 $18 10 $9", "$17 0 $18 1e200 $9"),
        ("$18 0 $15 6 $10", "$18 0 $15 1e200 $10"),
        ("straight-curve $-1 -1 $-1 10 0 0 0 1 0", "straight-curve $-1 -1 $-1 1e200 0 0 0 1 0"),
        ("straight-curve $-1 -1 $-1 10 6 0 -1 0 0", "straight-curve $-1 -1 $-1 1e200 1e200 0 -1 0 0"),
        ("straight-curve $-1 -1 $-1 0 6 0 0 -1 0", "straight-curve $-1 -1 $-1 0 1e200 0 0 -1 0"),
    ];
    for (old, new) in scaled {
        let i = sat.iter().position(|l| l.contains(old)).unwrap_or_else(|| panic!("{old} is in the fixture"));
        sat[i] = sat[i].replace(old, new);
    }
    assert_eq!(region_entity(&read(&square(false))).graphics.len(), 1, "the square at ordinary size is drawn");
    assert!(region_entity(&read(&sat)).graphics.is_empty(), "a loop whose area is not a number is not drawn");
}

#[test]
fn a_region_whose_body_has_a_transform_stays_undrawn() {
    // The same square with an identity body is drawn, so only the transform keeps this one back.
    assert_eq!(region_entity(&read(&square(false))).graphics.len(), 1, "the untransformed square is drawn");
    assert!(region_entity(&read(&square_in_translated_body())).graphics.is_empty(), "a body with a transform is not drawn");
}

#[test]
fn a_region_whose_body_transform_is_not_a_pointer_stays_undrawn() {
    let mut sat = square_in_translated_body();
    let body = sat.iter().position(|l| l.starts_with("body ")).unwrap();
    sat[body] = "body $-1 -1 $-1 $2 $-1 5 #".to_string();
    assert!(region_entity(&read(&sat)).graphics.is_empty(), "a transform field that is not a pointer is not read as none");
}

#[test]
fn the_drawn_outline_leaves_every_property_to_its_parent_region() {
    let d = read_region_with_properties(&square(false), 2.0);
    let parent = d.model.iter().find(|e| matches!(&e.kind, EntityKind::Unknown(u) if u.dxf_type == "REGION")).unwrap();
    assert_eq!(parent.common.layer, "WALLS", "the REGION itself keeps the layer it was read with");
    assert_ne!(parent.common.ltscale, Common::default().ltscale, "and a linetype scale of its own");
    let EntityKind::Unknown(u) = &parent.kind else { unreachable!() };
    let [outline] = u.graphics.as_slice() else { panic!("the region draws one outline") };
    // Layer 0 and everything ByBlock: the proxy context supplies the REGION's own, once, and a
    // later edit of the REGION's properties reaches the outline.
    let by_block = Common {
        layer: "0".into(),
        color: Color::ByBlock,
        linetype: "ByBlock".into(),
        lineweight: cadcraft_doc::Lineweight::ByBlock,
        transparency: cadcraft_doc::Transparency::ByBlock,
        plot_style: "ByBlock".into(),
        ..Common::default()
    };
    assert_eq!(outline.common, by_block, "the outline copies none of its REGION's properties");
}

#[test]
fn a_square_of_four_straight_edges_is_drawn() {
    let d = read(&square(false));
    let u = region_entity(&d);
    let [outline] = u.graphics.as_slice() else { panic!("the square draws one outline, got {}", u.graphics.len()) };
    let EntityKind::Region(r) = &outline.kind else { panic!("the outline is a region") };
    assert_eq!(r.loops.len(), 1, "one loop");
    assert_eq!(r.loops[0].vertices.len(), 4, "four corners");
}

#[test]
fn a_loop_that_does_not_close_stays_undrawn() {
    // The last edge ends at (0, 1), not where the first edge starts: the loop is open.
    assert!(region_entity(&read(&square(true))).graphics.is_empty());
}

#[test]
fn a_nan_coordinate_stays_undrawn_and_does_not_panic() {
    let mut sat = square(false);
    let i = sat.iter().position(|l| l == "point $-1 -1 $-1 10 0 0 #").unwrap();
    sat[i] = "point $-1 -1 $-1 NaN 0 0 #".to_string();
    assert!(region_entity(&read(&sat)).graphics.is_empty());
}

#[test]
fn an_ellipse_whose_arc_overflows_between_finite_ends_stays_undrawn() {
    // The circle is centred at (0, 1.7e308): its ends at angle 0 and 2 pi are finite, but the
    // points a quarter turn on overflow to infinity.
    let mut sat = rectangle_with_hole();
    let i = sat.iter().position(|l| l.starts_with("ellipse-curve")).unwrap();
    sat[i] = "ellipse-curve $-1 -1 $-1 0 1.7e308 0 0 0 1 1 0 0 2e307 F 0 F 6.283185307179586 #".to_string();
    let j = sat.iter().position(|l| l == "point $-1 -1 $-1 6 3 0 #").unwrap();
    sat[j] = "point $-1 -1 $-1 1 1.7e308 0 #".to_string();
    assert!(region_entity(&read(&sat)).graphics.is_empty());
}

#[test]
fn a_region_on_a_vertical_plane_stays_undrawn() {
    let mut sat = rectangle_with_hole();
    let i = sat.iter().position(|l| l.starts_with("plane-surface")).unwrap();
    sat[i] = "plane-surface $-1 -1 $-1 0 0 0 1 0 0 0 0 1 forward_v I I I I #".to_string();
    assert!(region_entity(&read(&sat)).graphics.is_empty());
}

#[test]
fn an_edge_on_an_unsupported_curve_leaves_the_region_undrawn() {
    let mut sat = rectangle_with_hole();
    let i = sat.iter().position(|l| l.starts_with("ellipse-curve")).unwrap();
    sat[i] = sat[i].replacen("ellipse-curve", "intcurve-curve", 1);
    assert!(region_entity(&read(&sat)).graphics.is_empty());
}

#[test]
fn another_acis_version_stays_undrawn() {
    let mut sat = rectangle_with_hole();
    sat[0] = sat[0].replacen("20800", "700", 1);
    assert!(region_entity(&read(&sat)).graphics.is_empty());
}

#[test]
fn a_dangling_pointer_leaves_the_region_undrawn() {
    let mut sat = rectangle_with_hole();
    let i = sat.iter().position(|l| l.starts_with("coedge $-1 -1 $-1 $8 ")).unwrap();
    sat[i] = sat[i].replacen("$8", "$999", 1);
    assert!(region_entity(&read(&sat)).graphics.is_empty());
}

#[test]
fn hostile_sat_text_does_not_panic_and_stays_undrawn() {
    let hostile = [
        "20800 1 1 0".to_string(),
        "@8 Autodesk @3 ASM".to_string(),
        "25.4 1e-006 1e-010".to_string(),
        "body @99999999999999999999 x #".to_string(),
        "body $ $ #".to_string(),
        "face $-1 -1 $-1 $-1 $9999999999999999999999 forward #".to_string(),
        "# # #".to_string(),
        "End-of-ACIS-data".to_string(),
    ];
    assert!(region_entity(&read(&hostile)).graphics.is_empty());
}

#[test]
fn a_region_with_too_many_records_stays_undrawn() {
    let mut sat = vec!["20800 200001 1 0".to_string(), "@8 Autodesk @3 ASM".to_string(), "25.4 1e-006 1e-010".to_string()];
    sat.extend((0..200_001).map(|_| "asmheader $-1 -1 #".to_string()));
    assert!(region_entity(&read(&sat)).graphics.is_empty());
}

#[test]
fn an_ellipse_whose_axes_are_not_unit_and_perpendicular_stays_undrawn() {
    let mut sat = rectangle_with_hole();
    let i = sat.iter().position(|l| l.starts_with("ellipse-curve")).unwrap();
    sat[i] = sat[i].replacen("0 0 1 1 0 0 1 F", "0 0 2 1 0 0 1 F", 1);
    assert!(region_entity(&read(&sat)).graphics.is_empty());
}

#[test]
fn a_plane_whose_normal_is_too_large_to_measure_stays_undrawn() {
    let mut sat = rectangle_with_hole();
    let i = sat.iter().position(|l| l.starts_with("plane-surface")).unwrap();
    sat[i] = "plane-surface $-1 -1 $-1 0 0 0 1e200 0 1e200 1 0 0 forward_v I I I I #".to_string();
    assert!(region_entity(&read(&sat)).graphics.is_empty());
}

#[test]
fn a_record_with_too_many_values_stays_undrawn() {
    // The asmheader record is read as data here: the drawn square would still be drawn without the
    // cap, so only the cap keeps this region undrawn.
    let mut sat = square(false);
    let values = "1 ".repeat(5000);
    sat[3] = format!("asmheader $-1 -1 @12 216.0.0.4501 {values}#");
    assert!(region_entity(&read(&sat)).graphics.is_empty());
}
