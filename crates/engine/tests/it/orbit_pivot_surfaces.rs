//! 3DORBIT's pivot sits at the drawing's own elevation when the drawing is only a terrain
//! surface: 3D faces or a polyface mesh, as a TIN often comes from survey software.

use cadcraft_doc::{Common, EntityKind, Face3d, PolyfaceMesh, Space};
use cadcraft_engine::Session;
use cadcraft_geom::Vec3;
use serde_json::json;

/// Far from the origin and high up, as projected (UTM) survey coordinates are.
const X: f64 = 350_000.0;
const Y: f64 = 7_450_000.0;
const Z: f64 = 3000.0;

fn corners(dz: f64) -> [Vec3; 4] {
    [Vec3::new(X, Y, Z), Vec3::new(X + 10.0, Y, Z + dz), Vec3::new(X + 10.0, Y + 10.0, Z + dz), Vec3::new(X, Y + 10.0, Z)]
}

fn pivot_z_after_orbit(s: &mut Session) -> f64 {
    s.zoom_extents().unwrap();
    s.execute("3dorbit", &json!({"preset": "swiso"})).unwrap();
    s.state().unwrap().orbit.pivot.z
}

#[test]
fn pivot_follows_a_surface_of_3d_faces() {
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    for dz in [0.0, 20.0] {
        d.add(&Space::Model, Common::default(), EntityKind::Face3d(Face3d { corners: corners(dz), hidden_edges: 0 })).unwrap();
    }
    let z = pivot_z_after_orbit(&mut s);
    assert!((Z..=Z + 20.0).contains(&z), "pivot at Z {z}, the faces span {Z}..{}", Z + 20.0);
}

#[test]
fn pivot_follows_a_polyface_mesh() {
    let mut s = Session::new();
    let mesh = PolyfaceMesh { vertices: corners(20.0).to_vec(), faces: vec![[1, 2, 3, 4]] };
    s.doc_mut().unwrap().add(&Space::Model, Common::default(), EntityKind::PolyfaceMesh(mesh)).unwrap();
    let z = pivot_z_after_orbit(&mut s);
    assert!((Z..=Z + 20.0).contains(&z), "pivot at Z {z}, the mesh spans {Z}..{}", Z + 20.0);
}
