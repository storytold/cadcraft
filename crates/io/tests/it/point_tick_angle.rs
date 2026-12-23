//! DXF POINT group 50 controls the direction of the PDMODE 4 tick (#4383).

use cadcraft_doc::{Drawing, EntityKind, Space};
use cadcraft_geom::Vec2;
use cadcraft_io::{read_dxf, write_dxf};
use cadcraft_render::{Kind, Options, build_plot};

fn drawing(degrees: f64) -> Drawing {
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n9\n$PDMODE\n70\n4\n9\n$PDSIZE\n40\n20\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n0\nPOINT\n5\n100\n8\n0\n10\n30\n20\n40\n30\n0\n50\n{degrees}\n0\nENDSEC\n0\nEOF\n"
    );
    read_dxf(dxf.as_bytes()).unwrap()
}

#[test]
fn point_tick_follows_the_dxf_angle_when_plotted() {
    let base = Vec2::new(30.0, 40.0);
    // The Autodesk DXF Release 12 Reference (p. 20, POINT) stores the negative
    // of the entity-plane rotation. With default +Z, rotate the initial (0, 10)
    // tick in XY by 0°, -90°, +90° and +30°, respectively (modulo one turn).
    for (degrees, offset) in
        [(0.0, Vec2::new(0.0, 10.0)), (90.0, Vec2::new(10.0, 0.0)), (270.0, Vec2::new(-10.0, 0.0)), (330.0, Vec2::new(-5.0, 5.0 * 3.0_f64.sqrt()))]
    {
        let tip = base + offset;
        let d = drawing(degrees);
        let list = build_plot(&d, &Space::Model, &Options::default());
        assert_eq!(list.prims.len(), 1, "POINT at {degrees}°");
        let p = &list.prims[0];
        assert!(matches!(p.kind, Kind::Polyline));
        let start = p.start as usize;
        let pts = &list.verts[start..start + p.len as usize];
        assert_eq!(pts.len(), 2);
        assert!(pts[0].near(base, 1e-9));
        assert!(pts[1].near(tip, 1e-9), "POINT at {degrees}°: tip {:?}, expected {tip:?}", pts[1]);
    }
}

#[test]
fn point_group_50_keeps_its_value_through_dxf_save() {
    for degrees in [90.0_f64, 270.0] {
        let d = drawing(degrees);
        let saved = write_dxf(&d);
        let mut tags = saved.lines().map(str::trim);
        let mut entity =
            std::iter::from_fn(|| tags.next().zip(tags.next())).skip_while(|&tag| tag != ("0", "POINT")).skip(1).take_while(|&(code, _)| code != "0");
        let written: f64 = entity.find_map(|(code, value)| (code == "50").then_some(value)).unwrap().parse().unwrap();
        assert!((written - degrees).abs() < 1e-9);
        let reread = read_dxf(saved.as_bytes()).unwrap();
        let point = reread.model.iter().next().unwrap();
        let EntityKind::Point(p) = &point.kind else { panic!("expected POINT") };
        assert!((p.angle - degrees.to_radians()).abs() < 1e-9);
    }
}
