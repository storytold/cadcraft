//! The attributes of a block reference whose X and Y scales differ are drawn as the reference draws
//! the rest of the block, not scaled evenly by the mean of the two scales.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Space};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

/// The strokes of a reference to a block that holds one attribute definition, turned by `angle`.
/// A constant one is drawn by the reference with the block; another one becomes an attribute.
fn strokes(constant: bool, angle: f64, reference: &Value, sync: bool) -> Vec<Vec2> {
    let mut s = Session::new();
    let def = json!({"tag": "T", "default": "HELP", "at": [4, 3], "height": 2, "rotation": angle, "constant": constant});
    s.execute("attdef", &def).unwrap();
    let hs: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": hs, "keep": "delete"})).unwrap();
    s.execute("insert", reference).unwrap();
    if sync {
        s.execute("attsync", &json!({"name": "B"})).unwrap();
    }
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Model, &cadcraft_render::Options::default());
    list.prims.iter().flat_map(|p| list.points(p).to_vec()).collect()
}

fn assert_drawn_alike(angle: f64, scale: [f64; 2], rotation: f64) {
    let reference = json!({"name": "B", "at": [100, 50], "scale": scale, "rotation": rotation});
    let expected = strokes(true, angle, &reference, false);
    assert!(expected.len() > 4, "the constant text is drawn");
    for sync in [false, true] {
        let got = strokes(false, angle, &reference, sync);
        assert_eq!(got.len(), expected.len());
        for (g, e) in got.iter().zip(&expected) {
            assert!(g.near(*e, 1e-6), "text at {angle}, scale {scale:?}, ATTSYNC {sync}: {g:?} is not {e:?}");
        }
    }
}

#[test]
fn attributes_stretch_with_their_reference() {
    for scale in [[3.0, 1.0], [1.0, 2.5]] {
        for rotation in [0.0, 25.0] {
            for angle in [0.0, 90.0, 35.0] {
                assert_drawn_alike(angle, scale, rotation);
            }
        }
    }
}

/// Mirrored, an attribute stays readable, with the size the reference draws the text at.
#[test]
fn attributes_of_a_mirrored_reference_stretch_and_stay_readable() {
    let size = |constant| {
        let pts = strokes(constant, 0.0, &json!({"name": "B", "at": [0, 0], "scale": [-3, 1]}), false);
        let xs = pts.iter().map(|p| p.x);
        let ys = pts.iter().map(|p| p.y);
        let span = |v: &mut dyn Iterator<Item = f64>| {
            let (lo, hi) = v.fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
            hi - lo
        };
        (span(&mut { xs }), span(&mut { ys }))
    };
    let (drawn, attribute) = (size(true), size(false));
    assert!((drawn.0 - attribute.0).abs() < 1e-6 && (drawn.1 - attribute.1).abs() < 1e-6, "{attribute:?} is not {drawn:?}");
}

/// A definition stored without a height, as the DXF reader gives it, is drawn in its style's: its
/// attribute is too, and stays large enough to see.
#[test]
fn an_attribute_without_a_height_stays_visible() {
    let mut s = Session::new();
    s.execute("attdef", &json!({"tag": "T", "default": "HELP", "at": [0, 0], "height": 2})).unwrap();
    let h = s.doc().unwrap().model.iter().last().unwrap().handle;
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            let EntityKind::AttDef(a) = &mut e.kind else { panic!("not a definition") };
            a.text.height = 1e-9;
        })
        .unwrap();
    s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [h.hex()], "keep": "delete"})).unwrap();
    s.execute("insert", &json!({"name": "B", "at": [0, 0], "scale": [1, 2.5]})).unwrap();
    let list = cadcraft_render::build(s.doc().unwrap(), &Space::Model, &cadcraft_render::Options::default());
    let top = list.prims.iter().flat_map(|p| list.points(p)).map(|p| p.y).fold(0.0, f64::max);
    assert!(top > 0.01, "drawn {top} high");
}
