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
pub(crate) const MAX_TEXTS: usize = 10_000;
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
    /// A native insulation shape fills a complete carrier gap; no partial cells at open ends.
    gap: Option<f64>,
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
    let wanted = |start: f64, end: f64| {
        let after = within.partition_point(|r| r.0 <= end + 1e-9);
        after.checked_sub(1).and_then(|i| within.get(i)).is_some_and(|r| start >= r.0 - 1e-9 && end <= r.1 + 1e-9)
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
    // A second forward walk finds the beginnings of insulation cells. Ordinary complex
    // linetypes use only their anchor at the end of the element.
    let mut cell_starts = Walk { pts, i: 0, start: 0.0 };
    let mut points_left = MAX_TEXT_POINTS;
    // From the period before the run's start (a centred or anchored pattern starts before it).
    let mut base = start - total * stretch;
    let mut points = 0usize;
    'repeats: while base <= len {
        for el in &elements {
            let s = base + el.at * stretch;
            if s < 0.0 {
                continue;
            }
            let gap = el.gap.map(|g| g * stretch);
            if let Some(gap) = gap {
                let start = s - gap;
                if how == Layout::Open {
                    // The phase of an open run may put an anchor from the preceding period
                    // inside the first dash. Its shape would start outside the entity.
                    let pad = gap * cadcraft_doc::library::SOFT_INSULATION_END_PAD_RATIO;
                    let eps = (gap * 1e-9).max(1e-9);
                    if start - pad < -eps || s + pad > len + eps || !wanted(start - pad, s + pad) {
                        continue;
                    }
                } else {
                    // On a closed run a whole gap may cross the seam. Do not place a second
                    // shape at the duplicate endpoint, or cross a thick section of a polyline.
                    // A gap ending at the seam uses the last segment's tangent, not
                    // the first segment's tangent at the duplicate anchor at zero.
                    if s <= 1e-9 || s > len + 1e-9 {
                        continue;
                    }
                    let crosses_seam = start < 0.0;
                    if crosses_seam {
                        if within.len() != 1 || !within.first().is_some_and(|r| r.0 <= 0.0 && r.1 >= len) {
                            continue;
                        }
                    } else if !wanted(start, s) {
                        continue;
                    }
                }
            } else if !wanted(s, s) {
                continue;
            }
            // One extra point can connect a rigid insulation cell on a bent run.
            let extra = usize::from(gap.is_some());
            points = points.saturating_add(point_count(&el.local)).saturating_add(extra);
            if s > len + 1e-9 || out.len() >= MAX_TEXTS || points > MAX_POINTS {
                break 'repeats;
            }
            let Some(left) = points_left.checked_sub(el.points.saturating_add(extra)) else { break 'repeats };
            points_left = left;
            let Some((p, dir)) = walk.at(s) else { break 'repeats };
            let origin = p + dir * gap.map_or(el.offset.x, |g| -g) + dir.perp() * el.offset.y;
            let rot = if el.absolute { el.rotation } else { dir.angle() + el.rotation };
            let mut sh = el.local.clone();
            // Closed runs stretch their dash pattern to an integral period count. Match the
            // filled gap horizontally, without changing the insulation's specified height.
            let x_scale = if gap.is_some() { stretch } else { 1.0 };
            sh.map(|q| origin + Vec2::new(q.x * x_scale, q.y).rotate(rot));
            // A rigid SHX cell ends on the run at s, but on a curve its beginning (one
            // tangent-vector gap back) need not be on the run. Connect it to the actual
            // beginning of the carrier gap, without distorting the rounded shape. The
            // preceding cell (or open end tail) ends at that same point. The one gap across
            // a closed seam has its own walk, so the ordinary walk remains increasing.
            if let Some(gap) = gap {
                let at = s - gap;
                let join = if at < 0.0 && matches!(how, Layout::Closed { .. }) {
                    Walk { pts, i: 0, start: 0.0 }.at((at + len).clamp(0.0, len))
                } else {
                    cell_starts.at(at.clamp(0.0, len))
                };
                if let Some((join, _)) = join
                    && let Some(stroke) = sh.strokes.first_mut()
                    && stroke.first().is_some_and(|p| p.dist(join) > (gap * 1e-9).max(1e-9))
                {
                    stroke.insert(0, join);
                }
            }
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
    let file = if cadcraft_doc::library::is_soft_insulation_gap(el) {
        style.to_string()
    } else {
        d.text_style(style).map_or_else(|| style.to_string(), |ts| ts.font.clone())
    };
    let font = cadcraft_fonts::shx::find(&file)?;
    let glyph = font.glyph(number, false)?;
    let k = if el.scale.is_finite() && el.scale > 0.0 { el.scale } else { 1.0 } * scale / font.units_per_height();
    if !(k.is_finite() && k > 0.0) {
        return None;
    }
    let strokes = glyph.strokes.iter().map(|s| s.iter().map(|p| *p * k).collect()).collect();
    Some(Shaped { strokes, width: glyph.advance.x * k, ..Shaped::default() })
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
            let gap = -el.length * scale;
            let gap = (cadcraft_doc::library::is_soft_insulation(lt)
                && cadcraft_doc::library::is_soft_insulation_gap(el)
                && (local.width - gap).abs() <= gap * 1e-9)
                .then_some(gap);
            out.push(Element {
                at,
                points: point_count(&local),
                local,
                rotation: finite(el.rotation),
                absolute: el.absolute,
                offset: Vec2::new(finite(el.offset.x), finite(el.offset.y)) * scale,
                gap,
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
            gap: None,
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

    #[test]
    fn soft_insulation_cells_join_on_open_and_closed_curves() {
        let d = Drawing::new_metric();
        let lt = cadcraft_doc::library::standard_linetypes_for(&d).into_iter().find(cadcraft_doc::library::is_soft_insulation).unwrap();
        for (sweep, how) in [(std::f64::consts::FRAC_PI_2, Layout::Open), (std::f64::consts::TAU, Layout::Closed { anchor: 10.0 })] {
            let mut pts: Vec<_> = (0..=128)
                .map(|i| {
                    let angle = sweep * f64::from(i) / 128.0;
                    Vec2::new(angle.cos(), angle.sin()) * 100.0
                })
                .collect();
            if matches!(how, Layout::Closed { .. }) {
                pts[128] = pts[0];
            }
            let cells = texts(&d, &pts, &lt, 1.0, 0.0, how);
            assert!(cells.len() > 1);
            let ends: Vec<_> = cells
                .iter()
                .map(|cell| {
                    assert_eq!(cell.strokes.len(), 1);
                    let stroke = &cell.strokes[0];
                    (stroke[0], *stroke.last().unwrap())
                })
                .collect();
            for pair in ends.windows(2) {
                assert!(pair[0].1.dist(pair[1].0) < 1e-6, "{pair:?}");
            }
            if matches!(how, Layout::Closed { .. }) {
                assert!(ends.last().unwrap().1.dist(ends[0].0) < 1e-6);
            } else {
                let len = pts.windows(2).map(|w| w[0].dist(w[1])).sum();
                let (margin, _) = crate::linetype::phase(len, &lt, 1.0, 0.0, how).unwrap();
                let mut walk = Walk { pts: &pts, i: 0, start: 0.0 };
                assert!(walk.at(margin).unwrap().0.dist(ends[0].0) < 1e-6);
                assert!(walk.at(len - margin).unwrap().0.dist(ends.last().unwrap().1) < 1e-6);
            }
        }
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
    fn soft_insulation_fills_only_complete_gaps_at_every_scale() {
        let d = Drawing::new_metric();
        let lt = cadcraft_doc::library::standard_linetypes_for(&d).into_iter().find(|l| l.name == "SOFT_INSULATION_100").unwrap();
        for scale in [0.5, 1.0, 1.4, 2.0] {
            let period = lt.pattern_length() * scale;
            for repeats in [1.0, 1.25, 1.9, 2.0, 20.7, 100.4] {
                let len = period * repeats;
                let end = Vec2::new(len, 0.0);
                let shapes = texts(&d, &[Vec2::ZERO, end], &lt, scale, 0.0, Layout::Open);
                let expected = (repeats - 2.0 * cadcraft_doc::library::SOFT_INSULATION_END_PAD_RATIO + 1e-9).floor().max(0.0) as usize;
                assert_eq!(shapes.len(), expected, "scale {scale}, repeats {repeats}");
                for pair in shapes.windows(2) {
                    let end = pair[0].strokes[0].last().unwrap();
                    let start = pair[1].strokes[0][0];
                    assert!((*end - start).len() < 1e-7, "a seam between cells");
                }
                for sh in &shapes {
                    let b = cadcraft_geom::Bounds2::from_points(sh.strokes.iter().flatten().copied());
                    assert!(b.min.x >= -1e-7 && b.max.x <= len + 1e-7, "{b:?}");
                    assert!((b.height() - 100.0 * scale).abs() < 1e-7, "{b:?}");
                    let expected_width = -lt.pattern[1].length * scale * (1.0 + 2.0 * cadcraft_doc::library::SOFT_INSULATION_END_PAD_RATIO);
                    assert!((b.width() - expected_width).abs() < 1e-7, "{b:?}");
                }
            }
        }
        let period = lt.pattern_length();
        let end = Vec2::new(0.0, 7.8 * period);
        let start = Vec2::ZERO;
        let shapes = texts(&d, &[end, start], &lt, 1.0, 0.0, Layout::Open);
        assert_eq!(shapes.len(), 7);
        for sh in &shapes {
            let b = cadcraft_geom::Bounds2::from_points(sh.strokes.iter().flatten().copied());
            assert!(b.min.y >= -1e-7 && b.max.y <= end.y + 1e-7);
            assert!((b.width() - 100.0).abs() < 1e-7);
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
