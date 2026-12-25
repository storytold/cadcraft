//! A negative DIMLFAC applies in paper space only, as its absolute value
//! (`DimStyle::linear_factor_in`): the echo and the previews read what the dimension will draw, and
//! snaps and dimension edits use the text where it is drawn.

use cadcraft_engine::doc::{Dimension, EntityKind, Handle};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::render;
use cadcraft_engine::snap::{self, mode};
use cadcraft_engine::{Input, Session};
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

/// A horizontal dimension over 100 units whose number fits between the extension lines as measured
/// in model space (`100.0000`) but not as drawn in paper space with DIMLFAC -1000
/// (`100000.0000`).
fn narrow(paper: bool) -> (Session, Handle) {
    let mut s = session(paper);
    s.cmdline("DIMLFAC").unwrap();
    s.cmdline("-1000").unwrap();
    s.cmdline("DIMSCALE").unwrap();
    s.cmdline("50").unwrap();
    let r = s.execute("dimlinear", &json!({"p1": [0, 0], "p2": [100, 0], "at": [50, 30]})).unwrap();
    let h = Handle::parse_hex(r["handle"].as_str().unwrap()).unwrap();
    (s, h)
}

fn dimension(s: &Session, h: Handle) -> Dimension {
    match &s.doc().unwrap().entity(h).unwrap().kind {
        EntityKind::Dimension(dm) => dm.clone(),
        other => panic!("{other:?}"),
    }
}

/// The geometry as drawn, and as the other space would measure it.
fn drawn_and_other(s: &Session, h: Handle, paper: bool) -> (render::DimGeometry, render::DimGeometry) {
    let (d, dm) = (s.doc().unwrap(), dimension(s, h));
    (render::dimension_in_space(d, &dm, paper), render::dimension_in_space(d, &dm, !paper))
}

#[test]
fn endpoint_snaps_are_on_the_lines_a_dimension_draws() {
    for paper in [true, false] {
        let (s, h) = narrow(paper);
        let (drawn, other) = drawn_and_other(&s, h, paper);
        let ends = |g: &render::DimGeometry| g.lines.iter().flat_map(|l| [l.first().copied(), l.last().copied()]).flatten().collect::<Vec<_>>();
        let others = ends(&other);
        let only: Vec<Vec2> = ends(&drawn).into_iter().filter(|p| others.iter().all(|q| q.dist(*p) > 0.5)).collect();
        assert!(!only.is_empty(), "paper: {paper}: the two spaces draw the same line ends");
        for p in only {
            let hit = snap::osnap(s.doc().unwrap(), &s.space(), p + Vec2::new(0.02, 0.01), 0.1, mode::END, None, false);
            assert!(hit.as_ref().is_some_and(|hit| hit.point.dist(p) < 1e-9), "paper: {paper}: {p:?}: {hit:?}");
        }
    }
}

#[test]
fn a_default_jog_line_goes_halfway_to_the_drawn_text() {
    for (paper, typed) in [(true, false), (true, true), (false, false), (false, true)] {
        let (mut s, h) = narrow(paper);
        let (drawn, other) = drawn_and_other(&s, h, paper);
        assert!((drawn.text_pos.x - other.text_pos.x).abs() > 1.0, "paper: {paper}: {:?}", drawn.text_pos);
        if typed {
            s.cmdline("dimjogline").unwrap();
            s.input(Input::Pick(vec![h])).unwrap();
            s.input(Input::Enter).unwrap();
        } else {
            s.execute("dimjogline", &json!({"handle": h.hex()})).unwrap();
        }
        // The first extension line meets the dimension line at (0, 30).
        let at = dimension(&s, h).marks.jog_line.unwrap();
        assert!((at.x - drawn.text_pos.x / 2.0).abs() < 1e-9 && (at.y - 30.0).abs() < 1e-9, "paper: {paper}: {at:?} {:?}", drawn.text_pos);
    }
}

#[test]
fn an_automatic_break_is_put_where_the_drawn_lines_cross() {
    for (paper, typed) in [(true, false), (true, true), (false, false), (false, true)] {
        let (mut s, h) = narrow(paper);
        let (drawn, other) = drawn_and_other(&s, h, paper);
        // A short vertical line across the dimension line outside the extension lines, where only
        // one of the two spaces draws it.
        let far = |g: &render::DimGeometry| g.lines.iter().flatten().map(|p| p.x).fold(100.0, f64::max);
        let (a, b) = (far(&drawn), far(&other));
        assert!((a - b).abs() > 1.0, "paper: {paper}: {a} {b}");
        let x = (a + b) / 2.0;
        s.execute("line", &json!({"points": [[x, 25], [x, 35]]})).unwrap();
        if typed {
            s.cmdline("dimbreak").unwrap();
            s.input(Input::Pick(vec![h])).unwrap();
            s.input(Input::Keyword("Auto".into())).unwrap();
        } else {
            s.execute("dimbreak", &json!({"handles": [h.hex()], "mode": "auto"})).unwrap();
        }
        let breaks = dimension(&s, h).marks.breaks;
        assert_eq!(!breaks.is_empty(), a > b, "paper: {paper}: drawn to {a}, the other space to {b}: {breaks:?}");
    }
}
