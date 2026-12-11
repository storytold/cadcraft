//! A WIPEOUT with a rectangular clip boundary (group 71 = 1) stores only two opposite corners
//! (DXF Reference, WIPEOUT / IMAGE groups 71, 91 and 14). It is read as the whole rectangle,
//! placed by the image's u and v vectors like a polygonal boundary.

use cadcraft_doc::EntityKind;
use cadcraft_geom::Vec2;

/// Model space with one WIPEOUT at `o`, with pixel vectors `u` and `v` (image size 1 x 1) and the
/// clip boundary `corners` of type `kind`.
fn dxf(o: Vec2, u: Vec2, v: Vec2, kind: i32, corners: &[(f64, f64)]) -> String {
    let mut s = String::from("0\nSECTION\n2\nENTITIES\n0\nWIPEOUT\n5\n2A\n8\n0\n100\nAcDbEntity\n100\nAcDbWipeout\n90\n0\n");
    s.push_str(&format!("10\n{}\n20\n{}\n30\n0\n11\n{}\n21\n{}\n31\n0\n12\n{}\n22\n{}\n32\n0\n", o.x, o.y, u.x, u.y, v.x, v.y));
    s.push_str(&format!("13\n1\n23\n1\n70\n7\n280\n1\n71\n{kind}\n91\n{}\n", corners.len()));
    for (x, y) in corners {
        s.push_str(&format!("14\n{x}\n24\n{y}\n"));
    }
    s.push_str("0\nENDSEC\n0\nEOF\n");
    s
}

fn boundary(text: &str) -> Vec<Vec2> {
    let d = cadcraft_io::read(text.as_bytes(), "w.dxf").unwrap();
    let Some(EntityKind::Wipeout(w)) = d.model.iter().map(|e| e.kind.clone()).next() else { panic!("no wipeout") };
    w.vertices().to_vec()
}

/// Twice the signed area of a closed polygon.
fn area2(p: &[Vec2]) -> f64 {
    p.iter().zip(p.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - b.x * a.y).sum()
}

#[test]
fn a_wipeout_stored_as_two_corners_is_read_as_its_turned_rectangle() {
    // Turned 30 degrees: the rectangle is the image's, not one along the drawing's axes.
    let (c, s) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
    let (o, u, v) = (Vec2::new(2.0, 1.0), Vec2::new(3.0 * c, 3.0 * s), Vec2::new(-2.0 * s, 2.0 * c));
    // The image's top-left and bottom-right pixel corners.
    let two = boundary(&dxf(o, u, v, 1, &[(-0.5, -0.5), (0.5, 0.5)]));
    let four = boundary(&dxf(o, u, v, 2, &[(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5), (-0.5, -0.5)]));
    assert_eq!(two.len(), 4, "{two:?}");
    for q in [o, o + u, o + u + v, o + v] {
        assert!(two.iter().any(|p| p.dist(q) < 1e-9), "corner {q:?} in {two:?}");
    }
    // The same region as the same rectangle stored as a polygon.
    assert!((area2(&two).abs() - area2(&four).abs()).abs() < 1e-9 && area2(&four).abs() > 1.0, "{two:?} / {four:?}");
}

#[test]
fn an_application_group_71_does_not_hide_a_rectangular_boundary() {
    // An application's own group 71 (inside a 102 {APP ... 102 } group) is not the boundary type.
    let (o, u, v) = (Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(0.0, 2.0));
    let text = dxf(o, u, v, 1, &[(-0.5, -0.5), (0.5, 0.5)]).replacen("100\nAcDbWipeout\n", "102\n{APP\n71\n2\n102\n}\n100\nAcDbWipeout\n", 1);
    assert_eq!(boundary(&text).len(), 4);
}
