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
    let (pairs, _) = lines.as_chunks::<2>();
    let at = pairs.iter().position(|p| *p == ["0", "DIMENSION"]).expect("the dimension");
    pairs[at + 1..].iter().take_while(|p| p[0] != "0").find(|p| p[0] == "51").map(|p| p[1].parse().unwrap())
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

#[test]
fn tilted_ordinate_projects_the_ocs_direction_before_saving() {
    // At a 30 degree tilt about world Y, OCS X is world Y. Turning it back 90 degrees
    // puts the measured axis along world X in plan.
    let normal = "210\n0.5\n220\n0\n230\n0.8660254037844386\n";
    // At a 60 degree tilt, the projected UCS axes run along (-1, 2) and (-1, -2).
    // The feature lies on the latter, so its full plan distance is the Y ordinate.
    let oblique = b"0\nSECTION\n2\nENTITIES\n0\nDIMENSION\n8\n0\n10\n0\n20\n0\n70\n38\n51\n-45\n210\n0.8660254037844386\n220\n0\n230\n0.5\n13\n-1\n23\n-2\n33\n1.7320508075688772\n14\n-2\n24\n0\n0\nENDSEC\n0\nEOF\n";
    // Edge-on, the measured OCS direction projects to a point, leaving only world Y.
    let edge = |nz: f64| {
        let text = format!(
            "0\nSECTION\n2\nENTITIES\n0\nDIMENSION\n8\n0\n10\n0\n20\n0\n70\n102\n51\n90\n210\n1\n220\n0\n230\n{nz}\n13\n0\n23\n10\n33\n5\n14\n0\n24\n12\n0\nENDSEC\n0\nEOF\n"
        );
        cadcraft_io::read(text.as_bytes(), "a.dxf").unwrap()
    };
    let reflected = edge(-6.123233995736766e-17);
    // The projected X direction is along negative world X. The unsigned reading
    // is zero either way, so check the direction that will be saved as well.
    let written = group_51(&reflected).expect("group 51 for the reflected X direction");
    assert!((written.abs() - 180.0).abs() < 1e-9, "reflected group 51: {written}");
    let world_x = measured(&file(""));
    let world_y = measured(&file("51\n-90\n"));
    let dwg = !cfg!(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")));
    cadcraft_io::dwg_worker::allow_in_process();
    for (d, want) in [
        (file(&format!("51\n90\n{normal}")), world_x),
        (file(&format!("51\n0\n{normal}")), world_y),
        // Older drawings have no group 51 and keep their world measurements.
        (file(normal), world_x),
        (file(""), world_x),
        (edge(0.0), 0.0),
        (edge(6.123233995736766e-17), 0.0),
        (reflected, 0.0),
        (cadcraft_io::read(oblique, "a.dxf").unwrap(), 5f64.sqrt()),
    ] {
        assert!((measured(&d) - want).abs() < 1e-9, "in plan: {} instead of {want}", measured(&d));
        for name in ["a.dxf", "a.dwg"].into_iter().take(if dwg { 2 } else { 1 }) {
            let bytes = cadcraft_io::write(&d, name).unwrap();
            let read = cadcraft_io::read(&bytes, name).unwrap();
            assert!((measured(&read) - want).abs() < 1e-9, "{name}: {}", measured(&read));
        }
    }
}

#[test]
fn reflected_ordinate_keeps_group_51_across_round_trips() {
    let text = "0\nSECTION\n2\nENTITIES\n0\nDIMENSION\n8\n0\n10\n0\n20\n0\n70\n102\n51\n90\n210\n1\n220\n0\n230\n-6.123233995736766e-17\n13\n0\n23\n10\n33\n5\n14\n0\n24\n12\n0\nENDSEC\n0\nEOF\n";
    let reflected = cadcraft_io::read(text.as_bytes(), "a.dxf").unwrap();
    let dwg = !cfg!(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")));
    cadcraft_io::dwg_worker::allow_in_process();
    for name in ["a.dxf", "a.dwg"].into_iter().take(if dwg { 2 } else { 1 }) {
        let bytes = cadcraft_io::write(&reflected, name).unwrap();
        let read = cadcraft_io::read(&bytes, name).unwrap();
        assert!(measured(&read).abs() < 1e-9, "{name}: {}", measured(&read));
        let written = group_51(&read).expect("group 51 after round trip");
        assert!((written.abs() - 180.0).abs() < 1e-9, "{name}: reflected group 51 {written}");
    }
}
