//! Text along an arc: its letters measured and shaped with the font, then placed by
//! [`ArcText::place`].

use cadcraft_doc::{ArcText, Drawing};
use cadcraft_fonts::{MAX_SHAPED_POINTS, Shaped};
use cadcraft_geom::{Line, Mat3, TAU, Vec2, norm_angle};

/// One letter where it is drawn.
#[derive(Clone, Debug)]
pub struct ArcLetter {
    pub text: String,
    /// The left end of its baseline.
    pub at: Vec2,
    pub rotation: f64,
}

/// A line under or over letters: an arc about the text's centre.
#[derive(Clone, Copy, Debug)]
pub struct ArcRule {
    pub radius: f64,
    /// The angles it runs over counter-clockwise, at most a full turn.
    pub from: f64,
    pub turn: f64,
}

/// A text along an arc as it is drawn.
#[derive(Clone, Debug, Default)]
pub struct ArcTextLayout {
    /// The letters in display order.
    pub letters: Vec<ArcLetter>,
    /// The lines under them, then those over them.
    pub rules: Vec<ArcRule>,
    pub shaped: Shaped,
    /// The closed outline of the band the letters stand in. Empty when nothing is drawn.
    pub outline: Vec<Vec2>,
}

/// Whether `t` is drawn with a font or face its text style doesn't have.
pub fn arc_text_own_font(d: &Drawing, t: &ArcText) -> bool {
    let (style, (name, big)) = (crate::text_style(d, &t.style), arc_text_fonts(d, t));
    t.bold || t.italic || !name.trim().eq_ignore_ascii_case(style.font.trim()) || !big.trim().eq_ignore_ascii_case(style.big_font.trim())
}

/// The font and big font `t` is drawn with: its own when it names one, else its style's.
pub fn arc_text_fonts(d: &Drawing, t: &ArcText) -> (String, String) {
    if t.font.trim().is_empty() {
        let style = crate::text_style(d, &t.style);
        return (style.font.clone(), style.big_font.clone());
    }
    (t.font.clone(), t.big_font.clone())
}

fn font(d: &Drawing, t: &ArcText) -> cadcraft_fonts::TextFont {
    let (name, big) = arc_text_fonts(d, t);
    cadcraft_fonts::styled_face(&name, t.bold, t.italic).unwrap_or_else(|| cadcraft_fonts::TextFont::resolve_style(&name, &big, false))
}

/// Lay `t` out with its font. Nothing in it when it draws nothing (blank, or an offset that
/// leaves no room to stand on).
pub fn arc_text_in(d: &Drawing, t: &ArcText) -> ArcTextLayout {
    lay_out(d, t, MAX_SHAPED_POINTS)
}

/// [`arc_text_in`], drawing the letters up to this many points in all: as many as one line of text
/// gets, which each letter shaped by itself would get again.
fn lay_out(d: &Drawing, t: &ArcText, most: usize) -> ArcTextLayout {
    let style = crate::text_style(d, &t.style);
    let font = font(d, t);
    let letters = cadcraft_fonts::letters(&t.value);
    let widths = cadcraft_fonts::letter_advances(&font, &letters, t.height, t.width_factor);
    let (Some(places), Some(stands)) = (t.place(&widths), t.stands(&widths)) else { return ArcTextLayout::default() };
    if t.value.trim().is_empty() {
        return ArcTextLayout::default();
    }
    let mut out = ArcTextLayout::default();
    let mut left = Some(most);
    for (l, &(at, rotation)) in letters.iter().zip(&places) {
        if let Some(points) = left {
            let mut sh = cadcraft_fonts::shape_line_dir(&font, &l.text, t.height, t.width_factor, style.oblique, Some(false));
            left = points.checked_sub(sh.strokes.iter().chain(sh.glyphs.iter().flatten()).map(Vec::len).sum());
            if left.is_some() {
                let m = Mat3::rotate(rotation).then(Mat3::translate(at));
                sh.map(|p| m.apply(p));
                out.shaped.extend(sh);
            }
        }
        out.letters.push(ArcLetter { text: l.text.clone(), at, rotation });
    }
    // Lines under and over the letters, as far from them as a TEXT's.
    for (on, y) in
        [(letters.iter().map(|l| t.underline || l.underline).collect::<Vec<_>>(), -0.2), (letters.iter().map(|l| l.overline).collect(), 1.2)]
    {
        for run in on.chunk_by(|a, b| a == b).scan(0, |i, run| {
            let at = *i;
            *i += run.len();
            Some((at, run))
        }) {
            let (from, flags) = run;
            if flags.first() == Some(&true)
                && let Some(over) = stands.get(from..from + flags.len()).and_then(ArcText::over)
            {
                let radius = t.baseline() + if t.inward { -y * t.height } else { y * t.height };
                // Past the centre there is no arc to follow.
                if radius > 0.0 {
                    out.rules.push(ArcRule { radius, from: over.0, turn: (over.1 - over.0).min(TAU) });
                }
            }
        }
    }
    let mut points_left = MAX_LINE_POINTS;
    out.shaped.strokes.extend(out.rules.iter().map_while(|r| r.drawn(t.center.xy(), &mut points_left)));
    if let Some(span) = ArcText::over(&stands) {
        let (span, (below, above)) = reach(t, span, &out.shaped);
        out.outline = t.band(span, below, above);
    }
    out
}

/// The angles what is drawn takes up, at least the letters' own `span` (a slanted one leans out of
/// it), at most a full turn; and how far it reaches below their feet and above them, in heights: at
/// least from the feet to the tops of capitals.
fn reach(t: &ArcText, span: (f64, f64), drawn: &Shaped) -> ((f64, f64), (f64, f64)) {
    let (c, base) = (t.center.xy(), t.baseline());
    let up = if t.inward { -t.height } else { t.height };
    let (middle, half) = ((span.0 + span.1) / 2.0, (span.1 - span.0) / 2.0);
    let (mut before, mut after) = (half, half);
    let (ahead, edge) = (Vec2::from_angle(middle), half.cos());
    let mut out = (0.0f64, 1.0f64);
    let lines = drawn.strokes.iter().chain(drawn.glyphs.iter().flatten());
    for (p, before_it) in lines.flat_map(|l| l.iter().zip(l.first().into_iter().chain(l))) {
        let (at, r) = (*p - c, p.dist(c));
        // A straight stroke comes nearer the centre than either of its ends.
        for r in [r, Line { a: *before_it, b: *p }.dist(c)] {
            let y = (r - base) / up;
            if y.is_finite() {
                out = (out.0.max(-y), out.1.max(y));
            }
        }
        // Only a point outside the span is worth an angle: how far past its middle, or before it,
        // whichever is nearer.
        if half < TAU / 2.0 && at.dot(ahead) < edge * r {
            let past = norm_angle(at.angle() - middle);
            if past < TAU / 2.0 {
                after = after.max(past);
            } else {
                before = before.max(TAU - past);
            }
        }
    }
    let from = middle - before;
    ((from, from + (before + after).min(TAU)), out)
}

/// Most points the lines under and over the letters of one text get.
const MAX_LINE_POINTS: usize = 100_000;

impl ArcRule {
    /// Its points about the centre `c`. `None` once there are not enough left to follow the arc
    /// with: fewer would cut across it.
    fn drawn(&self, c: Vec2, points_left: &mut usize) -> Option<Vec<Vec2>> {
        let steps = ((self.turn / TAU * 360.0).ceil() as usize).max(1);
        *points_left = points_left.checked_sub(steps + 1)?;
        Some((0..=steps).map(|i| Vec2::polar(c, self.radius, self.from + self.turn * i as f64 / steps as f64)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::ArcTextAlign;
    use cadcraft_geom::{Bounds2, Vec3, point_in_polygon};

    /// `value` over the top half of a circle of radius 20 about 5,5.
    fn text(value: &str) -> ArcText {
        ArcText {
            center: Vec3::new(5.0, 5.0, 0.0),
            radius: 20.0,
            start: 0.0,
            end: std::f64::consts::PI,
            value: value.into(),
            height: 2.0,
            width_factor: 1.0,
            spacing: 0.0,
            offset: 1.0,
            left_offset: 0.0,
            right_offset: 0.0,
            align: ArcTextAlign::Center,
            concave: false,
            inward: false,
            reversed: false,
            style: "Standard".into(),
            font: String::new(),
            big_font: String::new(),
            bold: false,
            italic: false,
            underline: false,
            arc: None,
            kept: Default::default(),
        }
    }

    fn ink(t: &ArcText) -> Vec<Vec2> {
        let s = arc_text_in(&Drawing::new_metric(), t).shaped;
        s.strokes.into_iter().chain(s.glyphs.into_iter().flatten()).flatten().collect()
    }

    /// The nearest and farthest the letters come to the centre.
    fn reach(t: &ArcText) -> (f64, f64) {
        let c = t.center.xy();
        ink(t).iter().fold((f64::INFINITY, 0.0), |(near, far), p| (near.min(p.dist(c)), far.max(p.dist(c))))
    }

    #[test]
    fn letters_stand_on_their_side_of_the_arc() {
        for inward in [false, true] {
            let (near, _) = reach(&ArcText { inward, ..text("HHHHHH") });
            assert!(near > 20.0, "outside the arc (tops inward: {inward}): {near}");
            let (_, far) = reach(&ArcText { inward, concave: true, ..text("HHHHHH") });
            assert!(far < 20.0, "inside the arc (tops inward: {inward}): {far}");
        }
    }

    /// The band is where a click finds the text, so it holds the letters and not the arc's centre.
    #[test]
    fn the_band_holds_the_letters_and_not_the_middle() {
        for align in [ArcTextAlign::Fit, ArcTextAlign::Left, ArcTextAlign::Right, ArcTextAlign::Center] {
            for (reversed, inward) in [(false, false), (true, false), (false, true)] {
                let t = ArcText { align, reversed, inward, ..text("HELM") };
                let laid = arc_text_in(&Drawing::new_metric(), &t);
                for l in &laid.letters {
                    let (along, up) = (Vec2::from_angle(l.rotation), Vec2::from_angle(l.rotation + std::f64::consts::FRAC_PI_2));
                    assert!(point_in_polygon(&laid.outline, l.at + (along * 0.2 + up * 0.5) * t.height), "{align:?} {reversed} {inward}: {l:?}");
                }
                assert!(!point_in_polygon(&laid.outline, t.center.xy()));
            }
        }
    }

    #[test]
    fn an_underline_follows_the_arc_below_the_letters() {
        let plain = text("HHHHHHHHHH");
        let under = ArcText { underline: true, ..plain.clone() };
        assert!(reach(&under).0 < reach(&plain).0);
        // Its points keep one distance from the centre: a straight line would cut across.
        let laid = arc_text_in(&Drawing::new_metric(), &under);
        let line = laid.shaped.strokes.last().unwrap();
        let r = line[0].dist(under.center.xy());
        assert!(line.len() > 10 && line.iter().all(|p| (p.dist(under.center.xy()) - r).abs() < 1e-9));
        // Only the letters a code marks.
        let some = arc_text_in(&Drawing::new_metric(), &text("HH%%uHH%%uHHHHHH"));
        assert!(some.shaped.strokes.last().unwrap().len() < line.len());
    }

    #[test]
    fn nothing_is_drawn_without_letters_or_room() {
        for t in [text(""), text("   "), ArcText { concave: true, offset: 40.0, ..text("AB") }, ArcText { radius: f64::NAN, ..text("AB") }] {
            let laid = arc_text_in(&Drawing::new_metric(), &t);
            assert!(laid.outline.is_empty() && ink(&t).is_empty(), "{t:?}");
        }
    }

    #[test]
    fn the_document_box_holds_what_is_drawn() {
        let d = Drawing::new_metric();
        for align in [ArcTextAlign::Fit, ArcTextAlign::Left, ArcTextAlign::Right, ArcTextAlign::Center] {
            for (value, width_factor) in
                [("WWWWWWWW", 1.0), ("Âgjy", 1.0), ("一二三", 1.0), ("i", 1.0), ("WWW", 1e-7), ("WWWWWWWWWWWWWWWWWWWWWWWWWWWWWW", 1e-7), ("\\~", 1.0)]
            {
                // A font of strokes and one of outlines.
                for font in ["", "arial.ttf"] {
                    let t = ArcText { align, underline: true, end: 1.0, width_factor, font: font.into(), ..text(value) };
                    let drawn = Bounds2::from_points(ink(&t));
                    let kind = cadcraft_doc::EntityKind::ArcText(t);
                    let e = cadcraft_doc::Entity { handle: cadcraft_doc::Handle(1), common: Default::default(), kind };
                    let b = cadcraft_doc::entity_bounds(&d, &e, 0);
                    assert!(b.contains_box(&drawn), "{align:?} {value} {font}: {b:?} misses some of {drawn:?}");
                }
            }
        }
    }

    /// The line under letters pushed back over each other, or set round the whole circle, is an arc
    /// under them: it neither runs on round the circle nor cuts across it.
    #[test]
    fn a_line_goes_where_its_letters_are() {
        let packed = ArcText { align: ArcTextAlign::Left, underline: true, spacing: -4.0, ..text("HHHH") };
        let laid = arc_text_in(&Drawing::new_metric(), &packed);
        let line = laid.shaped.strokes.last().unwrap();
        assert!(line.iter().all(|p| laid.letters.iter().any(|l| l.at.dist(*p) < 6.0)), "{line:?}");

        for value in ["HH", "HHH"] {
            let round = ArcText { align: ArcTextAlign::Fit, underline: true, end: 0.0, ..text(value) };
            let laid = arc_text_in(&Drawing::new_metric(), &round);
            let line = laid.shaped.strokes.last().unwrap();
            let c = round.center.xy();
            let r = line[0].dist(c);
            assert!(line.windows(2).all(|w| ((w[0] + w[1]) * 0.5).dist(c) > r * 0.999), "no chord across the circle");
            assert!(line[0].near(line[line.len() - 1], 1e-6), "all the way round, as the letters go");
        }
    }

    /// However many letters and lines a text has, what is drawn of it is limited, and right as far
    /// as it goes: the letters are all placed, and no line is a chord across the bend.
    #[test]
    fn a_text_too_long_to_draw_is_drawn_in_part() {
        let d = Drawing::new_metric();
        let points = |s: &Shaped| s.strokes.iter().chain(s.glyphs.iter().flatten()).map(Vec::len).sum::<usize>();
        let t = text("HHHHHHHH");
        let whole = points(&lay_out(&d, &t, usize::MAX).shaped);
        let part = lay_out(&d, &t, whole / 2);
        assert!((1..=whole / 2).contains(&points(&part.shaped)));
        assert_eq!(part.letters.len(), 8);

        let t = ArcText { align: ArcTextAlign::Left, spacing: 61.0, ..text(&"%%uHH".repeat(1200)) };
        let laid = arc_text_in(&d, &t);
        let (c, rules) = (t.center.xy(), laid.rules.len());
        let drawn: Vec<_> = laid.shaped.strokes.iter().filter(|s| s.iter().all(|p| (p.dist(c) - laid.rules[0].radius).abs() < 1e-6)).collect();
        assert!(rules >= 600 && !drawn.is_empty() && drawn.len() < rules, "{} of {rules}", drawn.len());
        assert!(drawn.iter().all(|s| s.windows(2).all(|w| w[0].dist(w[1]) < 1.0)));
        assert!(drawn.iter().map(|s| s.len()).sum::<usize>() <= MAX_LINE_POINTS);
    }

    /// The middle of a straight stroke below the letters' feet is nearer the centre than its ends.
    #[test]
    fn the_band_holds_the_middle_of_a_straight_stroke() {
        let t = ArcText { height: 20.0, offset: 5.0, ..text("_") };
        let laid = arc_text_in(&Drawing::new_metric(), &t);
        let stroke = laid.shaped.strokes.iter().max_by(|a, b| a[0].dist(a[1]).total_cmp(&b[0].dist(b[1]))).unwrap();
        let middle = (stroke[0] + stroke[1]) * 0.5;
        let c = t.center.xy();
        assert!(point_in_polygon(&laid.outline, c + (middle - c) * 1.001), "{stroke:?}");
    }

    #[test]
    fn the_band_holds_what_slanted_letters_lean_out_to() {
        let mut d = Drawing::new_metric();
        for style in &mut d.text_styles {
            style.oblique = 1.2;
        }
        for (inward, value) in [(false, "HH"), (true, "HH"), (false, "I")] {
            let t = ArcText { inward, ..text(value) };
            let laid = arc_text_in(&d, &t);
            let c = t.center.xy();
            // Just inside its own edge, where the point that makes the edge is.
            let mid = laid.outline.iter().fold(Vec2::ZERO, |a, p| a + *p) / laid.outline.len() as f64;
            let ink = laid.shaped.strokes.iter().chain(laid.shaped.glyphs.iter().flatten()).flatten();
            assert!(ink.clone().count() > 0);
            for p in ink {
                assert!(point_in_polygon(&laid.outline, *p + (mid - *p) * 0.01), "{inward} {value}: {p:?} about {c:?}");
            }
        }
    }

    /// A line under letters far apart bends with the arc, and what is drawn under the letters is
    /// part of what a click finds.
    #[test]
    fn a_line_under_the_text_follows_the_arc_and_is_within_the_outline() {
        for (inward, reversed) in [(false, false), (true, true)] {
            let t = ArcText { align: ArcTextAlign::Fit, underline: true, inward, reversed, ..text("gj") };
            let laid = arc_text_in(&Drawing::new_metric(), &t);
            let line = laid.shaped.strokes.last().unwrap();
            let c = t.center.xy();
            let r = line[0].dist(c);
            assert!(line.windows(2).all(|w| ((w[0] + w[1]) * 0.5).dist(c) > r * 0.99), "no chord across the bend");
            assert!(line[0].dist(line[line.len() - 1]) > t.radius * 1.5, "from end to end");
            let inside = |p: Vec2| point_in_polygon(&laid.outline, c + (p - c) * (1.0 + 1e-3 * if inward { -1.0 } else { 1.0 }));
            assert!(line[1..line.len() - 1].iter().all(|p| inside(*p)), "{inward}");
            assert!(!point_in_polygon(&laid.outline, c));
        }
    }
}
