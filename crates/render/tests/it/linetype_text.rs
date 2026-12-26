//! Text embedded in complex linetypes is drawn along the line (issue #312).

use cadcraft_doc::{Common, DashElement, Drawing, EntityKind, Line, Linetype, Space, library};
use cadcraft_geom::{Bounds2, Vec2, Vec3};
use cadcraft_render::{Kind, Options, build};

fn drawing(lt: Linetype, a: Vec2, b: Vec2) -> Drawing {
    let mut d = Drawing::new_imperial();
    let name = lt.name.clone();
    d.linetypes.push(lt);
    let common = Common { linetype: name, ..Default::default() };
    d.add(&Space::Model, common, EntityKind::Line(Line { a: Vec3::new(a.x, a.y, 0.0), b: Vec3::new(b.x, b.y, 0.0) })).unwrap();
    d
}

/// Bounds of the drawn polylines that leave the line through `a`-`b` (the text strokes).
fn off_line(d: &Drawing, opts: &Options, a: Vec2, b: Vec2) -> Vec<Bounds2> {
    let l = build(d, &Space::Model, opts);
    let dir = (b - a).normalized();
    let dist = |p: Vec2| (p - a).x * dir.y - (p - a).y * dir.x;
    l.prims
        .iter()
        .filter(|p| p.kind == Kind::Polyline)
        .map(|p| l.points(p))
        .filter(|pts| pts.iter().any(|q| dist(*q).abs() > 1e-6))
        .map(|pts| Bounds2::from_points(pts.iter().copied()))
        .collect()
}

#[test]
fn fenceline_draws_a_circle_in_every_gap() {
    let fence = library::standard_linetypes().into_iter().find(|l| l.name == "FENCELINE1").unwrap();
    let (a, b) = (Vec2::ZERO, Vec2::new(9.5, 0.0));
    let d = drawing(fence, a, b);
    let marks = off_line(&d, &Options::default(), a, b);
    // Pattern 0.25 on, 0.1 off, "o", 0.1 off, 0.5 on = 0.95: ten repeats along 9.5, the pattern
    // centred on it (p0 = (9.5 + 0.25 − 9.5) / 2 = 0.125, so it starts 0.125 before the line).
    assert_eq!(marks.len(), 10, "{marks:?}");
    for (i, m) in marks.iter().enumerate() {
        let gap = i as f64 * 0.95 + 0.25 - 0.125;
        assert!(m.min.x > gap && m.max.x < gap + 0.2, "mark {i} at {m:?} outside its gap");
        // Centred on the line.
        assert!((m.min.y + m.max.y).abs() < 0.01 && m.max.y > 0.02, "{m:?}");
    }
    // No text at all when text is off (coarse previews).
    assert!(off_line(&d, &Options { text: false, ..Options::default() }, a, b).is_empty());
}

fn gas(absolute: bool) -> Linetype {
    Linetype {
        name: "GAS".into(),
        description: "Gas line ---- GAS ---- GAS ----".into(),
        pattern: vec![
            DashElement::dash(0.5),
            DashElement {
                text: Some("GAS".into()),
                style: Some("Standard".into()),
                scale: 0.1,
                absolute,
                offset: Vec2::new(-0.1, -0.05),
                ..DashElement::dash(-0.2)
            },
            DashElement::dash(-0.25),
        ],
    }
}

#[test]
fn text_follows_the_line_or_keeps_an_absolute_rotation() {
    // A vertical line: relative text runs up the line, absolute text stays horizontal.
    let (a, b) = (Vec2::ZERO, Vec2::new(0.0, 1.0));
    for absolute in [false, true] {
        let marks = off_line(&drawing(gas(absolute), a, b), &Options::default(), a, b);
        assert!(!marks.is_empty(), "absolute {absolute}: no text");
        let all = Bounds2::from_points(marks.iter().flat_map(|m| [m.min, m.max]));
        // The pattern centred on the line (p0 = (0.95 + 0.5 − 1) / 2 = 0.225): anchor 0.7 − 0.225
        // up the line, shifted 0.1 back along it and 0.05 to its right: the text starts at
        // (0.05, 0.375). In the Hershey table the first glyph 'G' inks 0.6 stroke units right
        // of its origin (1/100 at this text height), which moves the relative text's first
        // ink up the line and the absolute text's first ink right by that much.
        let expect_y = if absolute { 0.375 } else { 0.375 + 0.01 };
        assert!((all.min.y - expect_y).abs() < 0.01, "absolute {absolute}: {all:?}");
        if absolute {
            assert!(all.width() > all.height(), "{all:?}");
            assert!((all.min.x - (0.05 + 0.01)).abs() < 0.01, "{all:?}");
        } else {
            assert!(all.height() > all.width(), "{all:?}");
            assert!((all.max.x - 0.05).abs() < 0.01, "{all:?}");
        }
    }
}

#[test]
fn text_height_follows_the_linetype_scale() {
    let (a, b) = (Vec2::ZERO, Vec2::new(10.0, 0.0));
    let height = |ltscale: f64| {
        let mut d = drawing(gas(false), a, b);
        d.header.set_f64("LTSCALE", ltscale);
        let marks = off_line(&d, &Options::default(), a, b);
        marks.iter().map(|m| m.max.y).fold(f64::MIN, f64::max) - marks.iter().map(|m| m.min.y).fold(f64::MAX, f64::min)
    };
    let (h1, h2) = (height(1.0), height(2.0));
    assert!(h1 > 0.05 && h1 < 0.2, "{h1}");
    assert!((h2 / h1 - 2.0).abs() < 1e-6, "{h1} {h2}");
}

#[test]
fn soft_insulation_renders_and_remains_visible_in_fallbacks() {
    let lt = library::standard_linetypes().into_iter().find(|l| l.name == "SOFT_INSULATION_100").unwrap();
    let period = lt.pattern_length();
    let a = Vec2::ZERO;
    let b = Vec2::new(40.7 * period, 0.0);
    let d = drawing(lt.clone(), a, b);
    let marks = off_line(&d, &Options::default(), a, b);
    assert_eq!(marks.len(), 40);
    assert!(marks.iter().all(|m| m.min.x >= -1e-6 && m.max.x <= b.x + 1e-6));
    let coarse = Options { text: false, ..Options::default() };
    assert!(off_line(&d, &coarse, a, b).is_empty());
    let coarse_list = build(&d, &Space::Model, &coarse);
    let lines: Vec<_> = coarse_list.prims.iter().filter(|p| p.kind == Kind::Polyline).collect();
    assert_eq!(lines.len(), 1);
    let bounds = Bounds2::from_points(coarse_list.points(lines[0]).iter().copied());
    assert!((bounds.width() - b.x).abs() < 1e-7 && bounds.height() < 1e-7);
    // Short, sub-pixel or extremely long runs: one continuous centre line, never invisible.
    for (length, min_dash) in [(0.5 * period, 0.0), (1.0 * period, 0.0), (40.7 * period, 2.0 * period), (20_000.0 * period, 0.0)] {
        let b = Vec2::new(length, 0.0);
        let d = drawing(lt.clone(), a, b);
        let opts = Options { min_dash, ..Options::default() };
        let l = build(&d, &Space::Model, &opts);
        let lines: Vec<_> = l.prims.iter().filter(|p| p.kind == Kind::Polyline).map(|p| l.points(p)).collect();
        assert_eq!(lines.len(), 1, "fallback on {length}");
        let bounds = Bounds2::from_points(lines[0].iter().copied());
        assert!((bounds.min.x - a.x).abs() < 1e-7 && (bounds.max.x - b.x).abs() < 1e-7);
        assert!(bounds.height() < 1e-7);
    }
}
