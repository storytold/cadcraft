//! 3D orbit: a polyface mesh is drawn at its vertices' Z, like 3D faces and 3D polylines, not
//! flattened to Z 0 (a terrain surface or a waste dump at its real elevation).

use cadcraft_doc::{Common, Drawing, EntityKind, PolyfaceMesh, Space};
use cadcraft_geom::Vec3;
use cadcraft_render::{Options, Orbit3d, build};

#[test]
fn polyface_mesh_is_drawn_at_its_elevation_in_an_orbit() {
    // One 10 × 10 face high above the XY plane, as surveyed terrain is.
    let z = 3000.0;
    let corners = [Vec3::new(0.0, 0.0, z), Vec3::new(10.0, 0.0, z), Vec3::new(10.0, 10.0, z), Vec3::new(0.0, 10.0, z)];
    let mut d = Drawing::new_metric();
    let mesh = PolyfaceMesh { vertices: corners.to_vec(), faces: vec![[1, 2, 3, 4]] };
    d.add(&Space::Model, Common::default(), EntityKind::PolyfaceMesh(mesh)).unwrap();

    let orbit = Orbit3d { yaw: 45f64.to_radians(), pitch: 55f64.to_radians(), pivot: Vec3::new(5.0, 5.0, z) };
    let l = build(&d, &Space::Model, &Options { orbit, ..Options::default() });

    assert!(!l.bounds.is_empty(), "the mesh is drawn");
    let near = |a: f64, lo: f64, hi: f64| a >= lo - 1e-6 && a <= hi + 1e-6;
    for c in corners {
        let p = orbit.project(c);
        assert!(
            near(p.x, l.bounds.min.x, l.bounds.max.x) && near(p.y, l.bounds.min.y, l.bounds.max.y),
            "corner {c:?} seen at {p:?} lies on the drawn mesh {:?}",
            l.bounds
        );
    }
    // Flattened to Z 0 it would be thousands of units away from where the corners are seen.
    let flat = orbit.project(Vec3::new(5.0, 5.0, 0.0));
    assert!(!near(flat.y, l.bounds.min.y, l.bounds.max.y), "not drawn at Z 0 ({flat:?} vs {:?})", l.bounds);
}
