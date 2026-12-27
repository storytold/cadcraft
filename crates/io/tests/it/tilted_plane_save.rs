//! 2D objects drawn in a tilted plane (an elevation in a vertical plane, a plane tilted down) keep
//! that plane when the drawing is saved, as DXF and as DWG: the reader turns their object
//! coordinates into world coordinates and keeps the extrusion on the object; the writer writes the
//! object coordinates and the extrusion (group 210) again. Without it they land flat in the XY plane.

use cadcraft_doc::{Drawing, EntityKind};
use cadcraft_geom::{Mat4, Vec3};
use cadcraft_io::{SaveOptions, Version, read, write, write_with};

/// The plane normals: a wall facing along -Y, one tilted down, one facing along X, one tilted up.
const NORMALS: [[f64; 3]; 4] = [[0.0, -1.0, 0.0], [0.0, -0.6, -0.8], [1.0, 0.0, 0.0], [0.6, 0.0, 0.8]];

/// The DXF of one entity of each kind in the plane of `n`, as another program writes it: the object
/// coordinate system's coordinates in groups 10 to 13 (ELLIPSE and POINT are in world coordinates).
fn dxf(n: [f64; 3], thickness: f64) -> String {
    let normal = format!("210\n{}\n220\n{}\n230\n{}\n", n[0], n[1], n[2]);
    // The ellipse's major axis lies in the plane: normal x Z (normal x Y for the Z axis itself), 2 long.
    let up = if n[0] == 0.0 && n[1] == 0.0 { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let m = [n[1] * up[2] - n[2] * up[1], n[2] * up[0] - n[0] * up[2], n[0] * up[1] - n[1] * up[0]];
    let len = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
    let (mx, my, mz) = (2.0 * m[0] / len, 2.0 * m[1] / len, 2.0 * m[2] / len);
    let thick = if thickness == 0.0 { String::new() } else { format!("39\n{thickness}\n") };
    format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n0\n20\n0\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n2\n21\n0\n0\nENDBLK\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n\
         0\nCIRCLE\n8\n0\n10\n3\n20\n4\n30\n5\n40\n2\n{thick}{normal}\
         0\nARC\n8\n0\n10\n3\n20\n4\n30\n5\n40\n2\n50\n10\n51\n80\n{thick}{normal}\
         0\nELLIPSE\n8\n0\n10\n1\n20\n2\n30\n3\n11\n{mx}\n21\n{my}\n31\n{mz}\n40\n0.5\n41\n0.2\n42\n1.5\n{normal}\
         0\nINSERT\n8\n0\n2\nB\n10\n4\n20\n5\n30\n6\n50\n30\n{normal}\
         0\nSOLID\n8\n0\n10\n0\n20\n0\n11\n1\n21\n0\n12\n0\n22\n1\n13\n1\n23\n1\n{thick}{normal}\
         0\nTRACE\n8\n0\n10\n0\n20\n0\n11\n1\n21\n0\n12\n0\n22\n2\n13\n1\n23\n2\n{normal}\
         0\nPOINT\n8\n0\n10\n7\n20\n8\n30\n9\n{thick}{normal}\
         0\nENDSEC\n0\nEOF\n"
    )
}

fn json(d: &Drawing) -> Vec<(serde_json::Value, Vec3, f64)> {
    d.model.iter().map(|e| (serde_json::to_value(&e.kind).unwrap(), e.common.extrusion, e.common.thickness)).collect()
}

/// JSON values equal up to 1e-9 in their numbers.
fn near(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    use serde_json::Value;
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => (x.as_f64().unwrap_or(f64::NAN) - y.as_f64().unwrap_or(f64::NAN)).abs() < 1e-9,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| near(x, y)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| near(v, w))),
        _ => a == b,
    }
}

/// Points equal up to 1e-9.
fn close(a: Vec3, b: Vec3) -> bool {
    (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9 && (a.z - b.z).abs() < 1e-9
}

fn assert_same(before: &Drawing, after: &Drawing, what: &str) {
    let (a, b) = (json(before), json(after));
    assert_eq!(a.len(), b.len(), "{what}: entity count");
    for (i, ((ka, na, ta), (kb, nb, tb))) in a.iter().zip(&b).enumerate() {
        assert!(close(*na, *nb), "{what}: entity {i} extrusion {na:?} became {nb:?}");
        assert!((ta - tb).abs() < 1e-9, "{what}: entity {i} thickness {ta} became {tb}");
        assert!(near(ka, kb), "{what}: entity {i}: {ka} became {kb}");
    }
}

#[test]
fn objects_in_a_tilted_plane_keep_it_through_dxf() {
    for n in NORMALS {
        for thickness in [0.0, 1.5] {
            let d = read(dxf(n, thickness).as_bytes(), "t.dxf").unwrap();
            // Seven objects, each in the plane that was read.
            assert_eq!(d.model.len(), 7, "{n:?}");
            assert!(d.model.iter().all(|e| e.common.extrusion != Vec3::Z), "{n:?}");
            let saved = write(&d, "t.dxf").unwrap();
            let back = read(&saved, "t.dxf").unwrap();
            assert_same(&d, &back, &format!("DXF {n:?} thickness {thickness}"));
        }
    }
}

#[test]
fn objects_in_a_tilted_plane_keep_it_through_dwg() {
    cadcraft_io::dwg_worker::allow_in_process();
    for n in NORMALS {
        let d = read(dxf(n, 1.5).as_bytes(), "t.dxf").unwrap();
        let dwg = write_with(&d, "t.dwg", &SaveOptions { version: Some(Version::R2018), binary: false }).unwrap();
        let back = read(&dwg, "t.dwg").unwrap();
        assert_same(&d, &back, &format!("DWG {n:?}"));
    }
}

#[test]
fn the_saved_circle_is_in_object_coordinates_with_its_normal() {
    // The centre of a circle in the plane of normal (0,-1,0) is (3,4,5) in that plane's own
    // coordinates; the file must say so again, with group 210.
    let n = [0.0, -1.0, 0.0];
    let d = read(dxf(n, 0.0).as_bytes(), "t.dxf").unwrap();
    let Some(EntityKind::Circle(c)) = d.model.iter().map(|e| e.kind.clone()).next() else { panic!("no circle") };
    // The reader's world centre: the object coordinates through the plane's frame.
    let world = Mat4::ocs(Vec3::new(n[0], n[1], n[2])).apply(Vec3::new(3.0, 4.0, 5.0));
    assert!(close(c.center, world), "{:?} vs {world:?}", c.center);
    let text = String::from_utf8(write(&d, "t.dxf").unwrap()).unwrap();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at = lines.windows(2).position(|w| w == ["0", "CIRCLE"]).expect("circle record");
    let record: Vec<(&str, &str)> = lines[at + 2..].chunks(2).take_while(|p| p[0] != "0").map(|p| (p[0], p[1])).collect();
    let value = |code: &str| record.iter().find(|(c, _)| *c == code).map(|(_, v)| v.parse::<f64>().unwrap()).unwrap_or(f64::NAN);
    assert!((value("10") - 3.0).abs() < 1e-9 && (value("20") - 4.0).abs() < 1e-9 && (value("30") - 5.0).abs() < 1e-9, "{record:?}");
    assert!(value("210").abs() < 1e-9 && (value("220") + 1.0).abs() < 1e-9 && value("230").abs() < 1e-9, "{record:?}");
}

#[test]
fn a_mirrored_plane_is_still_written_in_world_form() {
    // Extrusion (0,0,-1), what MIRROR leaves: the reader turns it into world coordinates and the
    // writer keeps writing them as such, with no normal. Not changed here. An arc is the exception
    // since #4695: it keeps its normal, with its centre and angles as seen from below.
    let text = "0\nSECTION\n2\nENTITIES\n\
                0\nCIRCLE\n8\n0\n10\n-5\n20\n1\n40\n2\n210\n0\n220\n0\n230\n-1\n\
                0\nARC\n8\n0\n10\n-5\n20\n1\n40\n2\n50\n0\n51\n90\n210\n0\n220\n0\n230\n-1\n\
                0\nENDSEC\n0\nEOF\n";
    let d = read(text.as_bytes(), "m.dxf").unwrap();
    let saved = String::from_utf8(write(&d, "m.dxf").unwrap()).unwrap();
    let circle = records(&saved, "CIRCLE");
    assert!(circle.len() == 1 && num(&circle[0], "210").is_none(), "a normal was written for a mirrored circle: {circle:?}");
    let arc = records(&saved, "ARC");
    assert!(arc.len() == 1 && num(&arc[0], "230") == Some(-1.0), "the arc facing down lost its normal: {arc:?}");
    let back = read(saved.as_bytes(), "m.dxf").unwrap();
    for (a, b) in d.model.iter().zip(back.model.iter()) {
        assert!(near(&serde_json::to_value(&a.kind).unwrap(), &serde_json::to_value(&b.kind).unwrap()));
    }
}

#[test]
fn the_noise_limit_of_a_normal_decides_between_flat_and_tilted_for_an_arc_facing_down() {
    // Up to 1e-3 of its Z component off the axis a normal is noise: the arc is written flat, facing
    // straight down (#4695). Beyond it the plane is a tilted one, and the arc keeps it.
    for (x, tilted) in [(0.0005, false), (0.01, true)] {
        let text =
            format!("0\nSECTION\n2\nENTITIES\n0\nARC\n8\n0\n10\n3\n20\n4\n40\n2\n50\n10\n51\n80\n210\n{x}\n220\n0\n230\n-1\n0\nENDSEC\n0\nEOF\n");
        let d = read(text.as_bytes(), "n.dxf").unwrap();
        let saved = String::from_utf8(write(&d, "n.dxf").unwrap()).unwrap();
        let arc = records(&saved, "ARC");
        assert_eq!(arc.len(), 1);
        assert_eq!(num(&arc[0], "210").is_some_and(|v| v.abs() > 1e-4), tilted, "x = {x}: {arc:?}");
        // Either way the angles the file names are those it was read with.
        let back = read(saved.as_bytes(), "n.dxf").unwrap();
        for (a, b) in d.model.iter().zip(back.model.iter()) {
            assert!(near(&serde_json::to_value(&a.kind).unwrap(), &serde_json::to_value(&b.kind).unwrap()), "x = {x}");
        }
    }
}

#[test]
fn a_normal_too_short_to_name_a_plane_is_not_written() {
    // `Mat4::ocs` takes a normal no longer than the drawing tolerance (1e-9) as the Z axis, so the
    // centre stays a world point: no normal may be written beside it. Just above the limit the plane
    // is a tilted one, and the centre goes out in its own coordinates with the normal.
    let text = "0\nSECTION\n2\nENTITIES\n0\nCIRCLE\n8\n0\n10\n3\n20\n-5\n30\n4\n40\n2\n0\nENDSEC\n0\nEOF\n";
    // A normal whose components are finite but whose length overflows names no plane either: the
    // frame is the identity for it, while the written normal would be a unit one.
    let huge = f64::MAX;
    for (n, written) in [
        (Vec3::new(0.0, -1e-10, 0.0), false),
        (Vec3::new(0.0, -1e-9, 0.0), false),
        (Vec3::new(0.0, -2e-9, 0.0), true),
        (Vec3::new(0.0, -huge, huge), false),
        (Vec3::new(0.0, -1e300, 0.0), true),
    ] {
        let y = n.y;
        let mut d = read(text.as_bytes(), "s.dxf").unwrap();
        let at = d.model.iter().next().expect("a circle").handle;
        d.model.modify(at, |e| e.common.extrusion = n);
        let saved = String::from_utf8(write(&d, "s.dxf").unwrap()).unwrap();
        let circle = records(&saved, "CIRCLE");
        assert_eq!(circle.len(), 1);
        assert_eq!(num(&circle[0], "220").is_some(), written, "y = {y}: {circle:?}");
        let centre = (num(&circle[0], "10"), num(&circle[0], "20"), num(&circle[0], "30"));
        if !written {
            assert_eq!(centre, (Some(3.0), Some(-5.0), Some(4.0)), "y = {y}: {circle:?}");
        }
        // Either way the circle reads back where it was.
        let back = read(saved.as_bytes(), "s.dxf").unwrap();
        let (a, b) = (d.model.get(at).unwrap(), back.model.iter().next().unwrap());
        assert!(near(&serde_json::to_value(&a.kind).unwrap(), &serde_json::to_value(&b.kind).unwrap()), "y = {y}");
    }
}

#[test]
fn a_circle_keeps_its_place_at_the_arbitrary_axis_switch() {
    // The arbitrary axis algorithm takes another reference axis from 1/64 on. A normal there is
    // written as a unit vector of its own, and the centre must be in the frame of that vector, so
    // that a reader, which builds its frame from the written numbers, puts it back.
    let text = "0\nSECTION\n2\nENTITIES\n0\nCIRCLE\n8\n0\n10\n3\n20\n-5\n30\n4\n40\n2\n0\nENDSEC\n0\nEOF\n";
    let edge = 1.0f64 / 64.0;
    for k in -40i64..=40 {
        for scale in [1.0, 3.0, 1e-3, 1e5] {
            let x = f64::from_bits((edge.to_bits() as i64 + k) as u64);
            let n = Vec3::new(x, 0.0, (1.0 - x * x).sqrt()) * scale;
            let mut d = read(text.as_bytes(), "s.dxf").unwrap();
            let at = d.model.iter().next().expect("a circle").handle;
            d.model.modify(at, |e| e.common.extrusion = n);
            for name in ["s.dxf", "s.dwg"] {
                let saved = if name == "s.dwg" {
                    cadcraft_io::dwg_worker::allow_in_process();
                    write_with(&d, name, &SaveOptions { version: Some(Version::R2018), binary: false }).unwrap()
                } else {
                    write(&d, name).unwrap()
                };
                let back = read(&saved, name).unwrap();
                let EntityKind::Circle(c) = &back.model.iter().next().unwrap().kind else { panic!("no circle") };
                assert!(close(c.center, Vec3::new(3.0, -5.0, 4.0)), "{name} k = {k}, scale = {scale}: {:?}", c.center);
            }
        }
    }
}

#[test]
fn an_ellipse_axis_too_long_to_measure_is_not_taken_for_one_in_the_plane() {
    // The axis (1.7e308, 1.7e308, 0) is not in the plane of normal (1,0,1), and its length overflows:
    // no normal is written for the ellipse, as for any axis out of the plane.
    let text = "0\nSECTION\n2\nENTITIES\n0\nELLIPSE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n1\n21\n1\n31\n0\n40\n0.5\n41\n0\n42\n6.283185307179586\n0\nENDSEC\n0\nEOF\n";
    let mut d = read(text.as_bytes(), "s.dxf").unwrap();
    let at = d.model.iter().next().expect("an ellipse").handle;
    d.model.modify(at, |e| {
        e.common.extrusion = Vec3::new(1.0, 0.0, 1.0);
        let EntityKind::Ellipse(el) = &mut e.kind else { unreachable!() };
        el.major = Vec3::new(1.7e308, 1.7e308, 0.0);
    });
    let saved = String::from_utf8(write(&d, "s.dxf").unwrap()).unwrap();
    let ellipse = records(&saved, "ELLIPSE");
    assert!(ellipse.len() == 1 && num(&ellipse[0], "210").is_none(), "{ellipse:?}");
}

#[test]
fn a_solid_that_left_its_plane_is_written_in_world_form() {
    // What an exploded dimension leaves: arrowhead corners in the XY plane under the extrusion of
    // a vertical one. Its corners are not at one elevation of that plane, so no plane is written.
    let text = dxf([0.0, -1.0, 0.0], 0.0);
    let mut d = read(text.as_bytes(), "t.dxf").unwrap();
    let at = d.model.iter().find(|e| matches!(e.kind, EntityKind::Solid(_))).expect("a solid").handle;
    d.model.modify(at, |e| {
        let EntityKind::Solid(s) = &mut e.kind else { unreachable!() };
        s.corners = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)];
    });
    let saved = write(&d, "t.dxf").unwrap();
    // No normal is written for it: the corners go out as world points.
    let text = String::from_utf8(saved.clone()).unwrap();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let at_record = lines.windows(2).position(|w| w == ["0", "SOLID"]).expect("solid record");
    let record: Vec<&str> = lines[at_record + 2..].chunks(2).take_while(|p| p[0] != "0").map(|p| p[0]).collect();
    assert!(!record.contains(&"210"), "a normal was written for a solid that left its plane: {record:?}");
    let back = read(&saved, "t.dxf").unwrap();
    let EntityKind::Solid(b) = &back.model.iter().find(|e| matches!(e.kind, EntityKind::Solid(_))).unwrap().kind else { unreachable!() };
    let EntityKind::Solid(a) = &d.model.get(at).unwrap().kind else { unreachable!() };
    for (x, y) in a.corners.iter().zip(&b.corners) {
        assert!(close(*x, *y), "{:?} became {:?}", a.corners, b.corners);
    }
}

/// The records of one kind in saved DXF text, each as its (group, value) pairs.
fn records(text: &str, kind: &str) -> Vec<Vec<(String, String)>> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < lines.len() {
        if lines[i] == "0" && lines[i + 1] == kind {
            let rec = lines[i + 2..].chunks(2).take_while(|p| p.len() == 2 && p[0] != "0").map(|p| (p[0].to_string(), p[1].to_string())).collect();
            out.push(rec);
        }
        i += 2;
    }
    out
}

fn num(rec: &[(String, String)], code: &str) -> Option<f64> {
    rec.iter().find(|(c, _)| c == code).map(|(_, v)| v.parse().unwrap())
}

#[test]
fn a_tilted_block_reference_with_attributes_is_written_without_its_normal() {
    // A reference in the plane of normal (0,-1,0): the one with an attribute keeps no normal (its
    // text would not follow it into the plane), the plain one is written with it.
    let normal = "210\n0\n220\n-1\n230\n0\n";
    let text = format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n0\n20\n0\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n2\n21\n0\n\
         0\nATTDEF\n8\n0\n10\n0\n20\n0\n40\n1\n1\nv\n3\nprompt\n2\nT\n70\n0\n0\nENDBLK\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n\
         0\nINSERT\n8\n0\n66\n1\n2\nB\n10\n4\n20\n5\n30\n6\n{normal}\
         0\nATTRIB\n8\n0\n10\n4\n20\n5\n30\n6\n40\n1\n1\nv\n2\nT\n70\n0\n{normal}0\nSEQEND\n8\n0\n\
         0\nINSERT\n8\n0\n2\nB\n10\n4\n20\n5\n30\n6\n{normal}\
         0\nENDSEC\n0\nEOF\n"
    );
    let d = read(text.as_bytes(), "t.dxf").unwrap();
    let inserts: Vec<_> =
        d.model.iter().filter_map(|e| if let EntityKind::Insert(i) = &e.kind { Some((i.attribs.len(), e.common.extrusion)) } else { None }).collect();
    assert_eq!(inserts.len(), 2, "{inserts:?}");
    assert_eq!(inserts.iter().filter(|(n, _)| *n == 1).count(), 1, "one reference has the attribute: {inserts:?}");
    assert!(inserts.iter().all(|(_, n)| close(*n, Vec3::new(0.0, -1.0, 0.0))), "{inserts:?}");

    let saved = String::from_utf8(write(&d, "t.dxf").unwrap()).unwrap();
    let all = records(&saved, "INSERT");
    let with = all.iter().find(|r| r.iter().any(|(c, _)| c == "66")).expect("the reference with the attribute");
    let plain = all.iter().find(|r| !r.iter().any(|(c, _)| c == "66")).expect("the plain reference");
    assert!(num(with, "210").is_none() && num(with, "230").is_none(), "{with:?}");
    assert_eq!((num(with, "10"), num(with, "20"), num(with, "30")), (Some(4.0), Some(5.0), Some(6.0)), "{with:?}");
    let attrib = records(&saved, "ATTRIB");
    assert_eq!(attrib.len(), 1, "{attrib:?}");
    assert!(num(&attrib[0], "210").is_none(), "{:?}", attrib[0]);
    assert_eq!((num(&attrib[0], "10"), num(&attrib[0], "20"), num(&attrib[0], "30")), (Some(4.0), Some(5.0), Some(6.0)), "{:?}", attrib[0]);
    assert_eq!((num(plain, "210"), num(plain, "220"), num(plain, "230")), (Some(0.0), Some(-1.0), Some(0.0)), "{plain:?}");
}
