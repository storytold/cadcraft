//! Text along an arc: its letters measured and shaped with the font, then placed by
//! [`ArcText::place`].

use cadcraft_doc::{ArcText, Drawing};
use cadcraft_fonts::Shaped;
use cadcraft_geom::{Mat3, Vec2};

/// One letter where it is drawn.
#[derive(Clone, Debug)]
pub struct ArcLetter {
    pub text: String,
    /// The left end of its baseline.
    pub at: Vec2,
    pub rotation: f64,
}

/// A text along an arc as it is drawn.
#[derive(Clone, Debug, Default)]
pub struct ArcTextLayout {
    /// The letters in display order.
    pub letters: Vec<ArcLetter>,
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
    let style = crate::text_style(d, &t.style);
    let font = font(d, t);
    let letters = cadcraft_fonts::letters(&t.value);
    let widths = cadcraft_fonts::letter_advances(&font, &letters, t.height, t.width_factor);
    let (Some(places), Some(span)) = (t.place(&widths), t.span(&widths)) else { return ArcTextLayout::default() };
    if t.value.trim().is_empty() {
        return ArcTextLayout::default();
    }
    let mut out = ArcTextLayout { outline: t.band(span, false), ..Default::default() };
    for (l, &(at, rotation)) in letters.iter().zip(&places) {
        let mut sh = cadcraft_fonts::shape_line_dir(&font, &l.text, t.height, t.width_factor, style.oblique, Some(false));
        let m = Mat3::rotate(rotation).then(Mat3::translate(at));
        sh.map(|p| m.apply(p));
        out.shaped.extend(sh);
        out.letters.push(ArcLetter { text: l.text.clone(), at, rotation });
    }
    // Lines under and over the letters, as far from them as a TEXT's.
    let stood: Vec<(Vec2, f64, f64)> = places.iter().zip(&widths).map(|(&(p, r), &w)| (p, r, w)).collect();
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
                && let Some(part) = stood.get(from..from + flags.len())
            {
                out.shaped.strokes.push(ruled(t, part, y * t.height));
            }
        }
    }
    out
}

/// The line at height `y` over the baseline of the letters `part`, following the arc.
fn ruled(t: &ArcText, part: &[(Vec2, f64, f64)], y: f64) -> Vec<Vec2> {
    let c = t.center.xy();
    let base = t.baseline();
    let r = base + if t.inward { -y } else { y };
    // From end to end in the order the letters stand in, a point at both ends and the middle of each.
    let ordered: Vec<&(Vec2, f64, f64)> = if t.reversed { part.iter().rev().collect() } else { part.iter().collect() };
    ordered
        .into_iter()
        .flat_map(|&(at, rotation, width)| {
            let middle = c.angle_to(at + Vec2::from_angle(rotation) * (width / 2.0));
            let half = if t.inward { width / base / 2.0 } else { -width / base / 2.0 };
            [middle - half, middle, middle + half].map(|a| Vec2::polar(c, r, a))
        })
        .collect()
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
            for value in ["WWWWWWWW", "Âgjy", "一二三", "i"] {
                let t = ArcText { align, underline: true, end: 1.0, ..text(value) };
                let drawn = Bounds2::from_points(ink(&t));
                let e =
                    cadcraft_doc::Entity { handle: cadcraft_doc::Handle(1), common: Default::default(), kind: cadcraft_doc::EntityKind::ArcText(t) };
                let b = cadcraft_doc::entity_bounds(&d, &e, 0);
                assert!(b.contains_box(&drawn), "{align:?} {value}: {b:?} misses some of {drawn:?}");
            }
        }
    }
}
