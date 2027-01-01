//! A fence along a side of a filled arrowhead takes the dimension or multileader that draws it
//! (#4095, case 5).

use cadcraft_engine::doc::{EntityKind, Handle, MLeaderUnderline, Space};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::{Session, render, select};
use serde_json::json;

fn fenced(s: &Session, a: Vec2, b: Vec2) -> bool {
    !select::select_fence(s.doc().unwrap(), &Space::Model, &[a, b]).is_empty()
}

/// Fences along the part of each side of `tri` from 20% to 40% of its length, which stays clear of
/// the corners and of the line through the tip, each paired with the same fence moved outwards.
fn along_and_beside(tri: &[Vec2]) -> Vec<([Vec2; 2], [Vec2; 2])> {
    let centre = tri.iter().fold(Vec2::ZERO, |c, p| c + *p) / tri.len() as f64;
    let size = tri.iter().map(|p| (*p - centre).len()).fold(0.0, f64::max);
    (0..tri.len())
        .map(|i| {
            let (p, q) = (tri[i], tri[(i + 1) % tri.len()]);
            let along = [p + (q - p) * 0.2, p + (q - p) * 0.4];
            let mid = (along[0] + along[1]) / 2.0;
            let out = (mid - centre).normalized() * (size * 1e-3);
            (along, [along[0] + out, along[1] + out])
        })
        .collect()
}

#[test]
fn a_fence_along_a_side_of_a_filled_arrowhead_selects_its_object() {
    // A multileader as the issue draws it: the arrowhead's corners are (0, 0), (2, 0.333) and
    // (2, -0.333).
    let mut s = Session::new();
    let r = s.execute("mleader", &json!({ "points": [[0, 0], [10, 0], [10, 10]], "text": "A" })).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    s.doc_mut()
        .unwrap()
        .modify_entity(h, |e| {
            if let EntityKind::MLeader(m) = &mut e.kind {
                m.arrow_size = 2.0;
            }
        })
        .unwrap();
    let back = [Vec2::new(2.0, 0.1), Vec2::new(2.0, 0.2)];
    let long = [Vec2::new(0.06, 0.01), Vec2::new(1.98, 0.33)];
    assert!(fenced(&s, back[0], back[1]), "multileader: along the back");
    assert!(fenced(&s, long[0], long[1]), "multileader: along a long side");
    let right = Vec2::new(0.01, 0.0);
    assert!(!fenced(&s, back[0] + right, back[1] + right), "multileader: beside the back");
    let up = (long[1] - long[0]).perp().normalized() * 0.01;
    assert!(!fenced(&s, long[0] + up, long[1] + up), "multileader: beside the long side");

    // A dimension drawn from its definition: each side of each arrowhead.
    let mut s = Session::new();
    s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, 3] })).unwrap();
    let d = s.doc().unwrap();
    let dim = d
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => Some(dm.clone()),
            _ => None,
        })
        .unwrap();
    assert!(dim.block.is_none(), "drawn from its definition");
    let fills = render::dimension_in(d, &dim).fills;
    assert!(!fills.is_empty(), "filled arrowheads");
    for tri in &fills {
        for (along, beside) in along_and_beside(tri) {
            assert!(fenced(&s, along[0], along[1]), "dimension: along {along:?}");
            assert!(!fenced(&s, beside[0], beside[1]), "dimension: beside {beside:?}");
        }
    }
}

/// A fence that only runs along a multileader's underline takes the multileader (#1321).
#[test]
fn a_fence_along_a_multileader_underline_selects_it() {
    let mut s = Session::new();
    let r = s.execute("mleader", &json!({ "points": [[0, 0], [10, 0], [10, 10]], "text": "MMMMMM\\PMMMMMM" })).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    let set = |s: &mut Session, underline| {
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                if let EntityKind::MLeader(m) = &mut e.kind {
                    m.underline = underline;
                }
            })
            .unwrap();
    };
    set(&mut s, Some(MLeaderUnderline::AllLines));
    let d = s.doc().unwrap();
    let m = d
        .model
        .iter()
        .find_map(|e| match &e.kind {
            EntityKind::MLeader(m) => Some(m.clone()),
            _ => None,
        })
        .unwrap();
    let lines = render::mleader_underlines(d, &m);
    assert_eq!(lines.len(), 2);
    // The middle of each underline, clear of the text box's sides and of the dogleg.
    let fences: Vec<_> = lines.iter().map(|[a, b]| [*a + (*b - *a) * 0.4, *a + (*b - *a) * 0.6]).collect();
    for [a, b] in &fences {
        assert!(fenced(&s, *a, *b), "along the underline {a:?} {b:?}");
    }
    set(&mut s, None);
    for [a, b] in &fences {
        assert!(!fenced(&s, *a, *b), "no underline there {a:?} {b:?}");
    }
}
