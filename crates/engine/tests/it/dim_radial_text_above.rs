//! DIMRADIUS / DIMDIAMETER with text aligned with the leader: DIMTAD puts it above or below the
//! line instead of in line with it, and the line runs under it (#661). The saved dimension says
//! the same after DXF and DWG.

use cadcraft_engine::Session;
use cadcraft_engine::doc::{Dimension, Drawing, EntityKind};
use cadcraft_engine::geom::Vec2;
use cadcraft_engine::render::{DimGeometry, LineRole};
use serde_json::json;

/// A metric drawing (ISO-25: DIMTAD 1, DIMTIH and DIMTOH off) with a circle of radius 25.
fn metric() -> (Session, String) {
    let mut s = Session::new();
    s.execute("new", &json!({ "metric": true })).unwrap();
    s.execute("circle", &json!({ "center": [0, 0], "radius": 25 })).unwrap();
    let c = s.doc().unwrap().model.last().unwrap().handle.hex();
    (s, c)
}

fn dims(d: &Drawing) -> Vec<(Dimension, DimGeometry)> {
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(dm) => Some((dm.clone(), cadcraft_engine::render::dimension_in(d, dm))),
            _ => None,
        })
        .collect()
}

fn last(s: &Session) -> (Dimension, DimGeometry) {
    dims(s.doc().unwrap()).pop().unwrap()
}

/// How far the text's middle is above the line through the centre and `toward`, "above" being
/// up as the text reads.
fn height(g: &DimGeometry, toward: Vec2) -> f64 {
    let up = Vec2::from_angle(g.text_angle).perp();
    let u = toward.normalized();
    (g.text_pos - u * g.text_pos.dot(u)).dot(up)
}

/// Whether a dimension line along the direction `toward` passes under the text's middle.
fn under(g: &DimGeometry, toward: Vec2) -> bool {
    let u = toward.normalized();
    let at = g.text_pos.dot(u);
    g.lines_of(LineRole::Dim).any(|l| {
        l.windows(2).any(|w| {
            let on = |p: Vec2| (p - u * p.dot(u)).len() < 1e-6;
            let (a, b) = (w[0].dot(u), w[1].dot(u));
            on(w[0]) && on(w[1]) && a.min(b) < at && at < a.max(b)
        })
    })
}

/// Text clear of the line, on the side `side` (1 above, -1 below), with the line under it.
fn assert_seated(g: &DimGeometry, toward: Vec2, side: f64) {
    let h = height(g, toward) * side;
    assert!(h > g.text_height / 2.0 && h < 2.0 * g.text_height, "{h} beside a text of {}", g.text_height);
    assert!(under(g, toward), "no line under the text: {:?}", g.lines_of(LineRole::Dim).collect::<Vec<_>>());
}

#[test]
fn outside_text_sits_above_the_line_that_runs_under_it() {
    let (mut s, c) = metric();
    for command in ["dimradius", "dimdiameter"] {
        // A location picked outside the circle, to the right and to the left (where the text
        // reads against the leader), and the default placement.
        for dir in [Vec2::new(4.0, 3.0), Vec2::new(-4.0, 3.0)] {
            s.execute(command, &json!({ "handle": c, "at": [dir.x * 10.0, dir.y * 10.0] })).unwrap();
            assert_seated(&last(&s).1, dir, 1.0);
        }
        s.execute(command, &json!({ "handle": c })).unwrap();
        assert_seated(&last(&s).1, Vec2::new(1.0, 1.0), 1.0);
    }
}

#[test]
fn inside_text_sits_above_an_unbroken_line() {
    let (mut s, c) = metric();
    for command in ["dimradius", "dimdiameter"] {
        s.execute(command, &json!({ "handle": c, "at": [12, 9] })).unwrap();
        assert_seated(&last(&s).1, Vec2::new(4.0, 3.0), 1.0);
    }
}

#[test]
fn dimtad_below_centred_and_horizontal_text() {
    let (mut s, c) = metric();
    let at = json!({ "handle": c, "at": [40, 30] });
    let toward = Vec2::new(4.0, 3.0);
    s.execute("dimradius", &at).unwrap();
    // The style's own settings, one at a time, over the dimension just made.
    let geometry = |s: &Session, tad: u8, horizontal: bool| {
        let d = s.doc().unwrap();
        let mut dm = last(s).0;
        dm.text_mid = Vec2::new(40.0, 30.0).to3(0.0);
        let mut style = d.dim_style(&dm.style).cloned().unwrap();
        style.text_above = tad;
        style.text_outside_horizontal = horizontal;
        cadcraft_engine::render::dimension_geometry(&dm, &style, 1.0)
    };
    assert_seated(&geometry(&s, 4, false), toward, -1.0);
    // Centred (DIMTAD 0) and horizontal (DIMTOH on) text stays at the location picked.
    for g in [geometry(&s, 0, false), geometry(&s, 1, true)] {
        assert!(g.text_pos.dist(Vec2::new(40.0, 30.0)) < 1e-9, "{:?}", g.text_pos);
    }
}

#[test]
fn text_placed_away_from_the_line_stays() {
    let (mut s, c) = metric();
    s.execute("dimradius", &json!({ "handle": c, "at": [40, 30] })).unwrap();
    let d = s.doc().unwrap();
    let mut dm = last(&s).0;
    // As a grip drag or an imported file can leave it: well off the leader.
    dm.text_mid = Vec2::new(10.0, 60.0).to3(0.0);
    let g = cadcraft_engine::render::dimension_in(d, &dm);
    assert!(g.text_pos.dist(Vec2::new(10.0, 60.0)) < 1e-9, "{:?}", g.text_pos);
}

#[test]
fn a_scaled_or_mirrored_dimension_keeps_its_text_above_the_line() {
    let toward = Vec2::new(4.0, 3.0);
    for factor in [2.0, 0.5] {
        let (mut s, c) = metric();
        s.execute("dimradius", &json!({ "handle": c, "at": [40, 30] })).unwrap();
        let all: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        s.execute("scale", &json!({ "handles": all, "base": [0, 0], "factor": factor })).unwrap();
        assert_seated(&last(&s).1, toward, 1.0);
    }
    let (mut s, c) = metric();
    s.execute("dimradius", &json!({ "handle": c, "at": [40, 30] })).unwrap();
    let all: Vec<String> = s.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
    s.execute("mirror", &json!({ "handles": all, "p1": [0, 0], "p2": [1, 0], "erase": true })).unwrap();
    assert_seated(&last(&s).1, Vec2::new(4.0, -3.0), 1.0);
}

#[test]
fn text_just_outside_the_circle_beside_the_line_stays_horizontal() {
    let (mut s, c) = metric();
    s.execute("dimradius", &json!({ "handle": c, "at": [40, 30] })).unwrap();
    let d = s.doc().unwrap();
    let mut dm = last(&s).0;
    // As a grip drag can leave it: outside the circle of radius 25, one unit beside the leader,
    // though the point of the leader under it is inside.
    let at = Vec2::new(0.8 * 24.99 - 0.6, 0.6 * 24.99 + 0.8);
    dm.text_mid = at.to3(0.0);
    // Horizontal outside the circle, aligned inside it.
    let mut style = d.dim_style(&dm.style).cloned().unwrap();
    style.text_outside_horizontal = true;
    let g = cadcraft_engine::render::dimension_geometry(&dm, &style, 1.0);
    assert!(g.text_angle.abs() < 1e-9 && g.text_pos.dist(at) < 1e-9, "{} {:?}", g.text_angle, g.text_pos);
}

#[test]
fn a_fixed_text_height_is_cleared_and_turned_text_is_not_struck_through() {
    let (mut s, c) = metric();
    s.execute("style", &json!({ "name": "Standard", "height": 5 })).unwrap();
    s.execute("dimradius", &json!({ "handle": c, "at": [40, 30] })).unwrap();
    let g = last(&s).1;
    assert!(g.text_height > 4.0, "the style's fixed height is used: {}", g.text_height);
    assert_seated(&g, Vec2::new(4.0, 3.0), 1.0);

    // Text turned across the leader keeps the line short of it.
    let d = s.doc().unwrap();
    let mut dm = last(&s).0;
    dm.text_rotation = std::f64::consts::FRAC_PI_2;
    let g = cadcraft_engine::render::dimension_in(d, &dm);
    assert!(!under(&g, Vec2::new(4.0, 3.0)), "{:?}", g.lines_of(LineRole::Dim).collect::<Vec<_>>());
}

#[test]
fn saved_and_read_back_the_text_is_above_the_line() {
    // The bytes read back here are the ones written here.
    cadcraft_io::dwg_worker::allow_in_process();
    let (mut s, c) = metric();
    s.execute("dimradius", &json!({ "handle": c, "at": [40, 30] })).unwrap();
    s.execute("dimdiameter", &json!({ "handle": c, "at": [-40, 30] })).unwrap();
    s.execute("dimradius", &json!({ "handle": c })).unwrap();
    let drawing = s.doc().unwrap();
    let before = dims(drawing);
    let towards = [Vec2::new(4.0, 3.0), Vec2::new(-4.0, 3.0), Vec2::new(1.0, 1.0)];
    for name in ["a.dxf", "a.dwg"] {
        let back = cadcraft_io::read(&cadcraft_io::write(drawing, name).unwrap(), name).unwrap();
        let after = dims(&back);
        assert_eq!(after.len(), before.len());
        for (((was, a), (dm, b)), toward) in before.iter().zip(&after).zip(towards) {
            assert!(a.text_pos.dist(b.text_pos) < 1e-6, "{:?} {:?}", a.text_pos, b.text_pos);
            // The stored text point (group 11): the picked point stays as picked, so that scaling
            // keeps the text above the line; a default placement stores where the text is drawn.
            let stored = if was.user_text_pos { was.text_mid.xy() } else { a.text_pos };
            assert!(dm.text_mid.xy().dist(stored) < 1e-6, "{name}: {:?} stored, {stored:?} expected", dm.text_mid);
            assert_seated(b, toward, 1.0);
            // The saved dimension block, which is what other programs show, has it there too.
            let block = back.block(dm.block.as_deref().unwrap()).unwrap();
            let text = block
                .entities
                .iter()
                .find_map(|e| match &e.kind {
                    EntityKind::MText(t) => Some(t.insert.xy()),
                    _ => None,
                })
                .unwrap();
            assert!(text.dist(a.text_pos) < 1e-6, "{text:?} {:?}", a.text_pos);
        }
    }
}
