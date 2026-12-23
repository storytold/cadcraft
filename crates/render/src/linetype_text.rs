//! Text and shapes embedded in complex linetypes (a gas line's `---- GAS ---- GAS ----`, a
//! fence's crosses).
//!
//! A dash element may carry a text (DXF `74` bit 2, `9` string) or a shape (`74` bit 4, `75`
//! shape number). As in a `.lin` definition, where the bracketed text or shape follows the dash
//! or gap that carries it, it is placed where that element ends, at every repeat of the pattern
//! (laid out on the run as [`crate::linetype::apply_as`] lays out its dashes, so none on a run
//! drawn continuous):
//! - height: the element's scale (`46`), times the text style's fixed height when it has one,
//!   times the linetype scale;
//! - origin: the anchor shifted by the X/Y offsets (`44`/`45`, times the linetype scale) along
//!   and across the line;
//! - rotation (`50`): relative to the line direction, or absolute (`74` bit 1);
//! - font, width factor, oblique angle and mirroring from the text style (`340`).
//!
//! A shape comes from the SHX shape file its style (`340`) names, as the font table finds it
//! ([`cadcraft_fonts::shx::find`]): an unnamed shape-file style is read as its file name, a
//! named style by its font. It is drawn at the element's scale times the linetype scale per
//! text height of the file (its font record's `above`, else one vector unit), rotated and
//! offset like text. A shape whose file isn't found draws nothing and leaves its gap empty.

use cadcraft_doc::{Drawing, Linetype};
use cadcraft_fonts::{Shaped, TextParams};
use cadcraft_geom::Vec2;

use crate::linetype::Layout;

/// Upper bound on the texts and shapes drawn along one run (hostile scales; `apply` caps the
/// dashes).
const MAX_TEXTS: usize = 10_000;
/// Most points all the placed texts and shapes of one polyline hold together (a large shape
/// repeated many times).
const MAX_POINTS: usize = 2_000_000;

/// Upper bound on the points of all the texts of one run: each placement keeps its own copy of the
/// label's outline, so a long label times [`MAX_TEXTS`] would otherwise be too much to hold.
const MAX_TEXT_POINTS: usize = 4_000_000;

/// One text or shape element of the pattern, shaped once at the origin.
struct Element {
    /// Distance from the start of a pattern repeat to the anchor (where the element ends).
    at: f64,
    local: Shaped,
    /// Points in `local`, each placement's cost against [`MAX_TEXT_POINTS`].
    points: usize,
    rotation: f64,
    absolute: bool,
    offset: Vec2,
}

/// The texts and shapes of `lt` along the polyline `pts`, in the coordinates of `pts`. Empty
/// when the linetype has none or its scaled pattern is drawn continuous (shorter than
/// `min_pattern`, or, in a display build, repeating too often: see [`crate::linetype::phase`]).
pub fn texts(d: &Drawing, pts: &[Vec2], lt: &Linetype, scale: f64, min_pattern: f64, how: Layout) -> Vec<Shaped> {
    texts_within(d, pts, lt, scale, min_pattern, how, &[(0.0, f64::INFINITY)])
}

/// [`texts`], only those anchored within the stretches `within` of the polyline, (start, end)
/// distances along it in order.
pub fn texts_within(d: &Drawing, pts: &[Vec2], lt: &Linetype, scale: f64, min_pattern: f64, how: Layout, within: &[(f64, f64)]) -> Vec<Shaped> {
    // Whether distance `s` lies in one of the stretches.
    let wanted = |s: f64| {
        let after = within.partition_point(|r| r.0 <= s + 1e-9);
        after.checked_sub(1).and_then(|i| within.get(i)).is_some_and(|r| s <= r.1 + 1e-9)
    };
    let mut out = Vec::new();
    if pts.len() < 2 || !lt.pattern.iter().any(|e| e.text.as_deref().is_some_and(|t| !t.trim().is_empty()) || e.shape.is_some()) {
        return out;
    }
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let total = lt.pattern_length() * scale;
    let len: f64 = pts.windows(2).map(|w| w.first().zip(w.get(1)).map(|(a, b)| a.dist(*b)).unwrap_or(0.0)).sum();
    if !(total.is_finite() && total > 1e-12 && len.is_finite()) || total < min_pattern {
        return out;
    }
    let elements = elements(d, lt, scale);
    let Some((start, stretch)) = crate::linetype::phase(len, lt, scale, min_pattern, how) else { return out };
    if elements.is_empty() {
        return out;
    }
    let mut walk = Walk { pts, i: 0, start: 0.0 };
    let mut points_left = MAX_TEXT_POINTS;
    // From the period before the run's start (a centred or anchored pattern starts before it).
    let mut base = start - total * stretch;
    let mut points = 0usize;
    'repeats: while base <= len {
        for el in &elements {
            let s = base + el.at * stretch;
            if s < 0.0 || !wanted(s) {
                continue;
            }
            points = points.saturating_add(point_count(&el.local));
            if s > len + 1e-9 || out.len() >= MAX_TEXTS || points > MAX_POINTS {
                break 'repeats;
            }
            let Some(left) = points_left.checked_sub(el.points) else { break 'repeats };
            points_left = left;
            let Some((p, dir)) = walk.at(s) else { break 'repeats };
            let origin = p + dir * el.offset.x + dir.perp() * el.offset.y;
            let rot = if el.absolute { el.rotation } else { dir.angle() + el.rotation };
            let mut sh = el.local.clone();
            sh.map(|q| origin + q.rotate(rot));
            out.push(sh);
        }
        base += total * stretch;
    }
    out
}

fn point_count(s: &Shaped) -> usize {
    s.strokes.iter().map(Vec::len).chain(s.glyphs.iter().flatten().map(Vec::len)).fold(0, usize::saturating_add)
}

/// The shape element `el` at the origin (scaled by the element's and the linetype's scale), if
/// its shape file is found and has the shape.
fn shape(d: &Drawing, el: &cadcraft_doc::DashElement, scale: f64) -> Option<Shaped> {
    let number = el.shape.filter(|n| *n != 0)?;
    let style = el.style.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
    let file = d.text_style(style).map_or_else(|| style.to_string(), |ts| ts.font.clone());
    if number == 1 && file.eq_ignore_ascii_case(cadcraft_doc::library::INSULATION_SHAPE_FILE) {
        return insulation_shape(el.scale * scale, el.length.abs() * scale);
    }
    let font = cadcraft_fonts::shx::find(&file)?;
    let glyph = font.glyph(number, false)?;
    let k = if el.scale.is_finite() && el.scale > 0.0 { el.scale } else { 1.0 } * scale / font.units_per_height();
    if !(k.is_finite() && k > 0.0) {
        return None;
    }
    let strokes = glyph.strokes.iter().map(|s| s.iter().map(|p| *p * k).collect()).collect();
    Some(Shaped { strokes, width: glyph.advance.x * k, ..Shaped::default() })
}

/// Alternating rounded caps on a half-pitch stagger joined by sloping flanks.
fn insulation_shape(thickness: f64, repeat: f64) -> Option<Shaped> {
    if !thickness.is_finite() || thickness <= 0.0 || !repeat.is_finite() || repeat <= 0.0 {
        return None;
    }
    // Older drawings store a wider dash period. Fit whole loops into that period
    // so adjoining shape placements meet without changing the saved linetype.
    let count = (repeat / (cadcraft_doc::library::INSULATION_PITCH_RATIO * thickness)).round().clamp(1., 32.) as usize;
    let pitch = repeat / count as f64;
    let tilt = 15_f64.to_radians();
    // The centre-to-centre displacement projected on the flank normal is two radii.
    // Saved dash periods can be arbitrary. Fit the measured profile horizontally
    // when the period differs, keeping the caps disjoint even for narrow dashes.
    let profile_pitch = thickness * cadcraft_doc::library::INSULATION_PITCH_RATIO;
    let horizontal_scale = pitch / profile_pitch;
    let radius = (0.5 * profile_pitch * tilt.cos() + thickness * tilt.sin()) / (2. * (1. + tilt.sin()));
    let center_y = thickness * 0.5 - radius;
    let mut stroke = Vec::new();
    for i in 0..count {
        let x = (i as f64 + 0.5) * profile_pitch;
        for (cx, cy, sign) in [(x, center_y, 1.), (x + 0.5 * profile_pitch, -center_y, -1.)] {
            for step in 0..=28 {
                let angle = (7.5 * step as f64).to_radians() - tilt;
                stroke.push(Vec2::new((cx - radius * angle.cos()) * horizontal_scale, cy + sign * radius * angle.sin()));
            }
        }
    }
    stroke.push(stroke[0] + Vec2::new(repeat, 0.));
    Some(Shaped { strokes: vec![stroke], width: repeat, ..Shaped::default() })
}

/// The text and shape elements of `lt`, scaled by `scale`, in pattern order.
fn elements(d: &Drawing, lt: &Linetype, scale: f64) -> Vec<Element> {
    let mut out = Vec::new();
    let mut at = 0.0;
    let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
    for el in &lt.pattern {
        at += el.length.abs() * scale;
        if el.text.is_none()
            && let Some(local) = shape(d, el, scale)
        {
            out.push(Element {
                at,
                points: point_count(&local),
                local,
                rotation: finite(el.rotation),
                absolute: el.absolute,
                offset: Vec2::new(finite(el.offset.x), finite(el.offset.y)) * scale,
            });
            continue;
        }
        let Some(text) = el.text.as_deref().filter(|t| !t.trim().is_empty()) else { continue };
        let ts = d.text_style(el.style.as_deref().unwrap_or("Standard")).cloned().unwrap_or_default();
        let k = if el.scale.is_finite() && el.scale > 0.0 { el.scale } else { 1.0 };
        let fixed = if ts.height.is_finite() && ts.height > 0.0 { ts.height } else { 1.0 };
        let height = k * fixed * scale;
        if !(height.is_finite() && height > 0.0) {
            continue;
        }
        let font = crate::style_font(&ts);
        let params = TextParams {
            width_factor: if ts.width_factor.is_finite() && ts.width_factor > 0.0 { ts.width_factor } else { 1.0 },
            oblique: if ts.oblique.is_finite() { ts.oblique } else { 0.0 },
            backwards: ts.backwards,
            upside_down: ts.upside_down,
            ..TextParams::new(Vec2::ZERO, height)
        };
        let (local, _) = cadcraft_fonts::place(&font, text, &params);
        // Points plus one per stroke and glyph slot, and one for the label itself, so a label of empty
        // glyphs still has a cost proportional to its size.
        let points = local.strokes.iter().map(Vec::len).sum::<usize>()
            + local.glyphs.iter().flatten().map(Vec::len).sum::<usize>()
            + local.strokes.len()
            + local.glyphs.len()
            + 1;
        out.push(Element {
            at,
            points,
            local,
            rotation: finite(el.rotation),
            absolute: el.absolute,
            offset: Vec2::new(finite(el.offset.x), finite(el.offset.y)) * scale,
        });
    }
    out
}

/// Points along a polyline at increasing distances.
struct Walk<'a> {
    pts: &'a [Vec2],
    /// Current segment `pts[i]..pts[i + 1]`.
    i: usize,
    /// Distance from the start of the polyline to `pts[i]`.
    start: f64,
}

impl Walk<'_> {
    /// The point at distance `s` (not less than the previous call's) and the unit direction of
    /// its segment; the last segment is extended for `s` slightly past the end.
    fn at(&mut self, s: f64) -> Option<(Vec2, Vec2)> {
        loop {
            let (a, b) = (*self.pts.get(self.i)?, *self.pts.get(self.i + 1)?);
            let seg = a.dist(b);
            let last = self.i + 2 >= self.pts.len();
            if seg > 1e-15 && (s <= self.start + seg || last) {
                let dir = (b - a) / seg;
                return Some((a + dir * (s - self.start), dir));
            }
            if last {
                return None;
            }
            self.start += seg;
            self.i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::DashElement;

    #[test]
    fn linetype_manager_soft_insulation_140_has_staggered_caps_and_backward_flanks() {
        let drawing = Drawing::new_metric();
        let standard = cadcraft_doc::library::standard_linetypes_for(&drawing).into_iter().find(|lt| lt.name == "SOFT_INSULATION_100").unwrap();
        let measured = standard.pattern_length() * 1.4;
        assert!((measured - 49.4).abs() < 1e-9);
        for repeat in [measured, 49., 210.] {
            let shape = insulation_shape(140., repeat).unwrap();
            let line = &shape.strokes[0];
            let tops: Vec<_> = line.iter().filter(|p| (p.y - 70.).abs() < 1e-9).collect();
            let bottoms: Vec<_> = line.iter().filter(|p| (p.y + 70.).abs() < 1e-9).collect();
            let pitch = repeat / tops.len() as f64;
            assert!((pitch / 140. - 0.35).abs() < 0.03);
            assert_eq!(tops.len(), bottoms.len());
            assert!((bottoms[0].x - tops[0].x - pitch / 2.).abs() < 1e-9);
            assert!(line.windows(2).any(|v| v[1].x < v[0].x && v[1].y < v[0].y));
            assert!((line.last().unwrap().x - line[0].x - repeat).abs() < 1e-9);
            if repeat == measured {
                let near = |a: f64, b: f64| assert!((a - b).abs() < 0.06, "{a} != {b}");
                near(tops[0].y - bottoms[0].y, 140.);
                near((line[28].x - line[0].x).abs(), 46.1);
                near((line[29] - line[28]).len(), 82.7);
                let radius = tops[0].y - line[2].y;
                near(radius, 23.9);
                near(pitch - 2. * radius, 1.7);
                let flank = line[29] - line[28];
                near(2. * flank.x.abs().atan2(flank.y.abs()).to_degrees(), 30.);
            }
            let mut joined = line.clone();
            for offset in [repeat, 2. * repeat] {
                joined.extend(line.iter().skip(1).map(|p| *p + Vec2::new(offset, 0.)));
            }
            let edges: Vec<_> = joined.windows(2).map(|v| cadcraft_geom::Line { a: v[0], b: v[1] }).collect();
            for (i, edge) in edges.iter().enumerate() {
                for other in edges.iter().skip(i + 2) {
                    assert!(cadcraft_geom::line_line(edge, other).is_none(), "insulation flanks intersect");
                }
            }
        }
    }

    #[test]
    fn linetype_manager_insulation_draws_and_previews_without_a_shape_file() {
        let d = Drawing::new_metric();
        let lt = cadcraft_doc::library::standard_linetypes_for(&d).into_iter().find(|lt| lt.name == "SOFT_INSULATION_100").unwrap();
        let shapes = texts(&d, &[Vec2::ZERO, Vec2::new(500.0, 0.0)], &lt, 1.4, 0.0, Layout::Open);
        assert!(!shapes.is_empty());
        let stroke = &shapes[0].strokes[0];
        let min = stroke.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let max = stroke.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        assert!((max - min - 140.0).abs() < 1e-6);
        let preview = crate::linetype_preview(&d, &lt);
        assert!(preview.iter().flatten().any(|p| p.y.abs() > 1.0));
    }

    fn gas() -> Linetype {
        Linetype {
            name: "GAS".into(),
            description: String::new(),
            pattern: vec![
                DashElement::dash(0.5),
                DashElement { text: Some("G".into()), scale: 0.1, ..DashElement::dash(-0.2) },
                DashElement::dash(-0.25),
            ],
        }
    }

    /// The leftmost x of each text.
    fn starts(sh: &[Shaped]) -> Vec<f64> {
        sh.iter().map(|s| s.strokes.iter().flatten().map(|p| p.x).fold(f64::INFINITY, f64::min)).collect()
    }

    #[test]
    fn one_text_per_repeat_at_the_end_of_its_element() {
        let d = Drawing::new_imperial();
        let t = texts(&d, &[Vec2::ZERO, Vec2::new(2.0, 0.0)], &gas(), 1.0, 0.0, Layout::Open);
        // Pattern 0.95 long, centred on the 2.0 run (p0 = 0.2): anchors at 0.7 − 0.2 and 1.65 − 0.2.
        assert_eq!(t.len(), 2);
        let x = starts(&t);
        assert!(x[0] >= 0.49 && x[0] < 0.55, "{x:?}");
        assert!(x[1] >= 1.44 && x[1] < 1.50, "{x:?}");
    }

    #[test]
    fn no_text_when_drawn_continuous() {
        let d = Drawing::new_imperial();
        assert!(texts(&d, &[Vec2::ZERO, Vec2::new(2.0, 0.0)], &gas(), 1.0, 5.0, Layout::Open).is_empty());
        let plain = Linetype::simple("DASHED", "", &[0.5, -0.25]);
        assert!(texts(&d, &[Vec2::ZERO, Vec2::new(2.0, 0.0)], &plain, 1.0, 0.0, Layout::Open).is_empty());
    }

    /// A long label repeated along a long run stops at the point allowance, well before MAX_TEXTS.
    #[test]
    fn placed_labels_stop_at_the_point_allowance() {
        let d = Drawing::new_imperial();
        let mut lt = gas();
        lt.pattern[1].text = Some("MMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMM".into());
        // 0.95 per repeat over 9,000: about 9,500 repeats, under the 50,000 the run is drawn for.
        let t = texts(&d, &[Vec2::ZERO, Vec2::new(9_000.0, 0.0)], &lt, 1.0, 0.0, Layout::Open);
        let points: usize =
            t.iter().map(|s| s.strokes.iter().map(Vec::len).sum::<usize>() + s.glyphs.iter().flatten().map(Vec::len).sum::<usize>()).sum();
        assert!(!t.is_empty() && t.len() < MAX_TEXTS, "{}", t.len());
        assert!(points <= MAX_TEXT_POINTS, "{points}");
    }

    /// A shape file written for this test: shape 130 a 2 x 2 box with its pen ending at x = 2.
    fn register_shapes() {
        let src = "*130,7,BOX\n1,020,024,028,02C,2,020,0\n";
        cadcraft_fonts::shx::register("cadcraft-render-lt.shx", &cadcraft_fonts::shx::compile(src).unwrap()).unwrap();
    }

    fn fence(style: &str) -> Linetype {
        Linetype {
            name: "FENCE".into(),
            description: String::new(),
            pattern: vec![
                DashElement::dash(0.5),
                DashElement { shape: Some(130), style: Some(style.into()), scale: 0.1, ..DashElement::dash(-0.2) },
                DashElement::dash(-0.25),
            ],
        }
    }

    #[test]
    fn shape_elements_draw_their_shape_at_each_repeat() {
        register_shapes();
        let d = Drawing::new_imperial();
        // An unnamed shape-file style reads as its file name (DXF); scale 0.1 per vector unit.
        let t = texts(&d, &[Vec2::ZERO, Vec2::new(2.0, 0.0)], &fence("cadcraft-render-lt.shx"), 1.0, 0.0, Layout::Open);
        // Laid out as the text above: the 0.95 pattern centred on the 2.0 run, anchors at 0.7 − 0.2
        // and 1.65 − 0.2.
        assert_eq!(t.len(), 2);
        let x = starts(&t);
        assert!((x[0] - 0.5).abs() < 1e-9 && (x[1] - 1.45).abs() < 1e-9, "{x:?}");
        let ys = t[0].strokes.iter().flatten().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
        assert!((ys.0).abs() < 1e-9 && (ys.1 - 0.2).abs() < 1e-9, "{ys:?}");
        // Along a vertical line the shape turns with it; absolute rotation keeps it level.
        let t = texts(&d, &[Vec2::ZERO, Vec2::new(0.0, 2.0)], &fence("cadcraft-render-lt.shx"), 2.0, 0.0, Layout::Open);
        assert_eq!(t.len(), 1);
        let xs = t[0].strokes.iter().flatten().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)));
        assert!((xs.0 + 0.4).abs() < 1e-9 && xs.1.abs() < 1e-9, "{xs:?}");
        // A named style whose font is the shape file.
        let mut d = Drawing::new_imperial();
        d.text_styles.push(cadcraft_doc::TextStyle { name: "SHAPES".into(), font: "cadcraft-render-lt.shx".into(), ..Default::default() });
        assert_eq!(texts(&d, &[Vec2::ZERO, Vec2::new(2.0, 0.0)], &fence("SHAPES"), 1.0, 0.0, Layout::Open).len(), 2);
        // A shape file that isn't found, or a shape it lacks, draws nothing.
        assert!(texts(&d, &[Vec2::ZERO, Vec2::new(2.0, 0.0)], &fence("cadcraft-no-such-file.shx"), 1.0, 0.0, Layout::Open).is_empty());
        let mut lt = fence("cadcraft-render-lt.shx");
        lt.pattern[1].shape = Some(131);
        assert!(texts(&d, &[Vec2::ZERO, Vec2::new(2.0, 0.0)], &lt, 1.0, 0.0, Layout::Open).is_empty());
    }

    #[test]
    fn a_large_shape_repeated_many_times_is_bounded() {
        // A shape of 1,000 one-unit vectors there and back: about 1,000 points each time.
        let body: Vec<&str> = (0..500).flat_map(|_| ["010", "018"]).collect();
        let src = format!("*131,1002,ZIGZAG\n1,{},0\n", body.join(","));
        cadcraft_fonts::shx::register("cadcraft-render-big.shx", &cadcraft_fonts::shx::compile(&src).unwrap()).unwrap();
        let d = Drawing::new_imperial();
        let mut lt = fence("cadcraft-render-big.shx");
        lt.pattern[1].shape = Some(131);
        // 3,000 repeats would hold about 3 million points.
        let t = texts(&d, &[Vec2::ZERO, Vec2::new(2850.0, 0.0)], &lt, 1.0, 0.0, Layout::Open);
        let points: usize = t.iter().map(point_count).sum();
        assert!(!t.is_empty() && t.len() < 3000 && points <= MAX_POINTS, "{} shapes, {points} points", t.len());
    }

    #[test]
    fn text_in_an_shx_style_uses_the_font_metrics() {
        // A text font written for this test: A is 4 wide with a gap of 2, cap height 6.
        let src = "*0,4,render test\n6,2,0,0\n*65,7,UCA\n1,064,040,06C,2,020,0\n";
        cadcraft_fonts::shx::register("cadcraft-render-text.shx", &cadcraft_fonts::shx::compile(src).unwrap()).unwrap();
        let mut d = Drawing::new_imperial();
        d.text_styles.push(cadcraft_doc::TextStyle { name: "SHX".into(), font: "cadcraft-render-text.shx".into(), ..Default::default() });
        let t = cadcraft_doc::Text {
            insert: cadcraft_geom::Vec3::new(0.0, 0.0, 0.0),
            align_pt: None,
            height: 3.0,
            value: "AA".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "SHX".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        };
        let (sh, bb) = crate::place_text_entity(&d, &t, "AA");
        assert!((sh.width - 6.0).abs() < 1e-9 && (bb.width() - 6.0).abs() < 1e-9);
        let maxy = sh.strokes.iter().flatten().map(|p| p.y).fold(f64::MIN, f64::max);
        assert!((maxy - 3.0).abs() < 1e-9);
    }

    #[test]
    fn hostile_values_never_panic() {
        let d = Drawing::new_imperial();
        let mut lt = gas();
        for el in &mut lt.pattern {
            el.scale = f64::NAN;
            el.offset = Vec2::new(f64::INFINITY, f64::NAN);
            el.rotation = f64::NEG_INFINITY;
        }
        let pts = [Vec2::ZERO, Vec2::ZERO, Vec2::new(1e6, 0.0), Vec2::new(1e6, 0.0)];
        for scale in [f64::NAN, 0.0, -1.0, 1e-9, 1e300] {
            let t = texts(&d, &pts, &lt, scale, 0.0, Layout::Open);
            assert!(t.len() <= MAX_TEXTS);
        }
    }
}
