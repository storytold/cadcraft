//! The direction an ordinate dimension is measured along: DXF group 51, minus the angle from the
//! OCS X axis to the X axis of the UCS the dimension was placed in (#5265).

use cadcraft_doc::{Drawing, EntityKind};
use cadcraft_geom::Vec2;

/// An X ordinate of the point 10 along a UCS X axis at 30 degrees, with its origin at (100, 50).
fn file(groups: &str) -> Drawing {
    let f = Vec2::new(100.0, 50.0) + Vec2::from_angle(30f64.to_radians()) * 10.0;
    let end = f + Vec2::from_angle(120f64.to_radians()) * 5.0;
    let text = format!(
        "0\nSECTION\n2\nENTITIES\n0\nDIMENSION\n5\n40\n100\nAcDbEntity\n8\n0\n100\nAcDbDimension\n10\n100\n20\n50\n30\n0\n70\n102\n{groups}100\nAcDbOrdinateDimension\n13\n{}\n23\n{}\n33\n0\n14\n{}\n24\n{}\n34\n0\n0\nENDSEC\n0\nEOF\n",
        f.x, f.y, end.x, end.y
    );
    cadcraft_io::read(text.as_bytes(), "a.dxf").unwrap()
}

fn measured(d: &Drawing) -> f64 {
    let dm = d.model.iter().find_map(|e| if let EntityKind::Dimension(dm) = &e.kind { Some(dm) } else { None }).expect("the dimension");
    cadcraft_render::dimension_in(d, dm).measurement
}

/// Group 51 of the DIMENSION in the DXF of `d`, in degrees.
fn group_51(d: &Drawing) -> Option<f64> {
    let text = String::from_utf8(cadcraft_io::write(d, "a.dxf").unwrap()).unwrap();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let pairs: Vec<(&str, &str)> = lines.chunks_exact(2).map(|p| (p[0], p[1])).collect();
    let at = pairs.iter().position(|p| *p == ("0", "DIMENSION")).expect("the dimension");
    pairs[at + 1..].iter().take_while(|p| p.0 != "0").find(|p| p.0 == "51").map(|p| p.1.parse().unwrap())
}

#[test]
fn group_51_turns_the_axes_the_other_way() {
    // Seen from below, the OCS X axis is the world's -X: 30 degrees in the world are 150 there.
    for groups in ["51\n-30\n", "51\n330\n", "51\n-150\n210\n0\n220\n0\n230\n-1\n"] {
        let d = file(groups);
        assert!((measured(&d) - 10.0).abs() < 1e-9, "{groups:?}: {}", measured(&d));
        let written = group_51(&d).expect("group 51");
        assert!((written + 30.0).rem_euclid(360.0).min((-written - 30.0).rem_euclid(360.0)) < 1e-9, "{groups:?}: {written}");
    }
    let world = file("");
    assert!((measured(&world) - 10.0 * 30f64.to_radians().cos()).abs() < 1e-9, "without the group: the world axes");
    assert_eq!(group_51(&world), None);
}
