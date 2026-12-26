//! A negative DIMLFAC applies in paper space only, as its absolute value
//! (`DimStyle::linear_factor_in`): the echo and the previews read what the dimension will draw.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::render;
use serde_json::json;

/// A session with DIMLFAC -2, on a layout (`paper`) or in model space.
fn session(paper: bool) -> Session {
    let mut s = Session::new();
    if paper {
        s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
    }
    s.cmdline("DIMLFAC").unwrap();
    s.cmdline("-2").unwrap();
    s
}

/// The number on the one dimension in the preview at `cursor`.
fn previewed(s: &Session, cursor: Vec2) -> String {
    let dims: Vec<String> = s
        .preview(cursor)
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => Some(render::dimension_in(s.doc().unwrap(), dm).value),
            _ => None,
        })
        .collect();
    assert_eq!(dims.len(), 1, "{dims:?}");
    dims[0].clone()
}

// 100 units: |-2| x 100 = 200 in paper space; model space ignores the negative factor.
const SPACES: [(bool, &str); 2] = [(true, "200.0000"), (false, "100.0000")];

#[test]
fn the_dimlinear_echo_reads_as_the_space_draws() {
    for (paper, number) in SPACES {
        let mut s = session(paper);
        s.cmdline("dimlinear 0,0 100,0 50,30").unwrap();
        let echo = format!("Dimension text = {number}");
        assert!(s.log.iter().any(|l| l.contains(&echo)), "paper: {paper}: {:?}", s.log);
    }
}

#[test]
fn the_dimlinear_preview_reads_as_the_space_draws() {
    for (paper, number) in SPACES {
        let mut s = session(paper);
        s.cmdline("dimlinear 0,0 100,0").unwrap();
        assert_eq!(previewed(&s, Vec2::new(50.0, 30.0)), number, "paper: {paper}");
    }
}

#[test]
fn a_grip_dragged_paper_space_dimension_reads_its_scaled_number() {
    let mut s = session(true);
    let r = s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30]})).unwrap();
    let h = Handle::parse_hex(r.get("handle").unwrap_or(&r["handles"][0]).as_str().unwrap()).unwrap();
    // A grip on the dimension line (y = 30): dragging it moves the line, not the measured points.
    let grip = s.grips_of(h).unwrap().iter().position(|g| (g.y - 30.0).abs() < 1e-9).unwrap();
    s.start_grip_edit(&[(h, grip)]).unwrap();
    assert_eq!(previewed(&s, Vec2::new(100.0, 45.0)), "200.0000");
}
