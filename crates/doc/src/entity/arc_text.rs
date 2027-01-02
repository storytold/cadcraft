//! Text along an arc (DXF `ARCALIGNEDTEXT`): what the object holds and where each of its letters
//! goes. The renderer measures the letters with the font and places them by [`ArcText::place`].
//!
//! Meaning of the values: the class and its place in a file are in the DXF Reference (CLASSES,
//! default class values); alignment (1 fit, 2 left, 3 right, 4 centre), side (1 convex, 2 concave),
//! direction (1 outward, 2 inward), the offsets and the link to the arc are in the published
//! developer guide of the ODA Drawings SDK, "Specific Arc-Aligned Text Properties" (2021.11).

use super::{Deserialize, Handle, Mat3, Serialize, Vec2, Vec3, one, standard};
use cadcraft_geom::{Arc as GArc, Bounds2, TAU, ccw_sweep, norm_angle};

/// Where the letters go along the arc.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ArcTextAlign {
    /// Spread over the whole arc, the space between the letters taking up what is left.
    #[default]
    Fit,
    /// From the end the reader has on the left.
    Left,
    /// Up to the end the reader has on the right.
    Right,
    /// In the middle of the arc, whatever the offsets from its ends.
    Center,
}

impl ArcTextAlign {
    /// Whether the letters are placed by the offset from the reader's left end.
    pub fn uses_left_offset(self) -> bool {
        matches!(self, ArcTextAlign::Fit | ArcTextAlign::Left)
    }

    /// Whether the letters are placed by the offset from the reader's right end.
    pub fn uses_right_offset(self) -> bool {
        matches!(self, ArcTextAlign::Fit | ArcTextAlign::Right)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArcText {
    pub center: Vec3,
    pub radius: f64,
    /// The arc's ends, radians, counter-clockwise.
    pub start: f64,
    pub end: f64,
    pub value: String,
    pub height: f64,
    #[serde(default = "one")]
    pub width_factor: f64,
    /// Added between letters (not used by [`ArcTextAlign::Fit`]).
    #[serde(default)]
    pub spacing: f64,
    /// Gap between the arc and the letters.
    #[serde(default)]
    pub offset: f64,
    /// Distance along the arc kept free at the reader's left and right end, for the alignments
    /// that use it ([`ArcTextAlign::uses_left_offset`]).
    #[serde(default)]
    pub left_offset: f64,
    #[serde(default)]
    pub right_offset: f64,
    #[serde(default)]
    pub align: ArcTextAlign,
    /// On the inside of the arc, not the outside.
    #[serde(default)]
    pub concave: bool,
    /// The tops of the letters point to the centre, not away from it.
    #[serde(default)]
    pub inward: bool,
    /// The letters in reverse order.
    #[serde(default)]
    pub reversed: bool,
    #[serde(default = "standard")]
    pub style: String,
    /// The font it is drawn with; empty: the style's.
    #[serde(default)]
    pub font: String,
    #[serde(default)]
    pub big_font: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underline: bool,
    /// The arc it was made along. A file gets it only while the arc is still where the text is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc: Option<Handle>,
    /// Values other programs keep and nothing here draws with, as read.
    #[serde(default)]
    pub kept: ArcTextKept,
}

/// What a file holds of an [`ArcText`] beyond how it is drawn, written back as it was read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArcTextKept {
    /// Groups 77 and 78: the font's character set, pitch and family.
    pub charset: i64,
    pub pitch: i64,
    /// Group 90, its own colour number, when it is not that of the object's colour (group 62), which
    /// is what is drawn. `None`: the two agree, and the file goes on giving both the same colour
    /// after the object's is changed.
    pub color: Option<i64>,
    /// Group 280, whether an arc edit goes through the wizard that made it.
    pub wizard: bool,
}

/// Room below the baseline for descenders and above the letters for accents, in heights.
const BELOW: f64 = 0.45;
const ABOVE: f64 = 1.45;

impl ArcText {
    /// Whether it can be laid out: a real arc and a real letter size.
    pub fn is_valid(&self) -> bool {
        let sizes = [self.spacing, self.offset, self.left_offset, self.right_offset, self.start, self.end];
        self.center.is_finite()
            && [self.radius, self.height, self.width_factor].iter().all(|v| v.is_finite() && *v > 0.0)
            && sizes.iter().all(|v| v.is_finite())
    }

    /// Draw it with the text style `style`, not a font of its own.
    pub fn set_style(&mut self, style: &str) {
        // Read as following its style, it may still keep what the file said of that style's font.
        if !style.trim().eq_ignore_ascii_case(self.style.trim()) {
            (self.kept.charset, self.kept.pitch) = (0, 0);
        }
        self.style = style.to_string();
        self.set_font("");
    }

    /// Draw it with the font `font`, its style's when that is empty. What was kept of the old
    /// font does not fit the new one; the same font again keeps it.
    pub fn set_font(&mut self, font: &str) {
        if font.trim().eq_ignore_ascii_case(self.font.trim()) {
            return;
        }
        self.font = font.trim().to_string();
        self.big_font.clear();
        (self.kept.charset, self.kept.pitch) = (0, 0);
    }

    /// Draw it with `font` as the big font beside its own font. False without one: the style's
    /// two fonts are drawn then.
    pub fn set_big_font(&mut self, font: &str) -> bool {
        let own = !self.font.trim().is_empty();
        if own {
            self.big_font = font.trim().to_string();
        }
        own
    }

    /// The arc's sweep: a full turn when both ends are one point.
    pub fn sweep(&self) -> f64 {
        ccw_sweep(self.start, self.end)
    }

    pub fn geom_arc(&self) -> GArc {
        GArc::new(self.center.xy(), self.radius, self.start, self.end)
    }

    /// Radius the letters stand on: beyond the arc by the offset on its convex side, within it on
    /// the other, and a letter's height further when their tops point back to the arc.
    pub fn baseline(&self) -> f64 {
        match (self.concave, self.inward) {
            (false, false) => self.radius + self.offset,
            (false, true) => self.radius + self.offset + self.height,
            (true, false) => self.radius - self.offset - self.height,
            (true, true) => self.radius - self.offset,
        }
    }

    /// How far along the baseline the first letter starts and the space after each one, for
    /// letters of these widths in the order they are read.
    fn run(&self, base: f64, widths: impl ExactSizeIterator<Item = f64>, spacing: f64) -> (f64, f64) {
        let gaps = widths.len().saturating_sub(1) as f64;
        let letters: f64 = widths.sum();
        let along = |d: f64| d / self.radius * base;
        let (from, to) = (along(self.left_offset), self.sweep() * base - along(self.right_offset));
        let total = letters + gaps * spacing;
        match self.align {
            ArcTextAlign::Fit if gaps > 0.0 => (from, (to - from - letters) / gaps),
            ArcTextAlign::Fit => ((from + to - letters) / 2.0, 0.0),
            ArcTextAlign::Left => (from, spacing),
            ArcTextAlign::Right => (to - total, spacing),
            ArcTextAlign::Center => ((self.sweep() * base - total) / 2.0, spacing),
        }
    }

    /// The angle about the centre at distance `s` along the baseline from the reader's left.
    /// Letters standing outward are read clockwise, inward ones counter-clockwise.
    fn angle(&self, base: f64, s: f64) -> f64 {
        if self.inward { self.start + s / base } else { self.start + self.sweep() - s / base }
    }

    /// Where each letter goes, given the letters' widths in the order the text is read: the left
    /// end of its own baseline and its rotation. The letter stands square on the arc at its middle.
    /// `None` when there is no room to stand on (an offset past the centre) or it is not valid.
    pub fn place(&self, widths: &[f64]) -> Option<Vec<(Vec2, f64)>> {
        let base = self.baseline();
        if !self.is_valid() || !(base.is_finite() && base > self.height * 1e-6) {
            return None;
        }
        let count = widths.len();
        let nth = |i: usize| if self.reversed { count - 1 - i } else { i };
        let width = |i: usize| widths.get(nth(i)).copied().unwrap_or(0.0);
        let (mut at, gap) = self.run(base, (0..count).map(width), self.spacing);
        let mut out = vec![(Vec2::ZERO, 0.0); count];
        for i in 0..count {
            let w = width(i);
            let angle = self.angle(base, at + w / 2.0);
            let turn = if self.inward { angle + TAU / 4.0 } else { angle - TAU / 4.0 };
            let foot = Vec2::polar(self.center.xy(), base, angle) - Vec2::from_angle(turn) * (w / 2.0);
            if let Some(place) = out.get_mut(nth(i)) {
                *place = (foot, norm_angle(turn));
            }
            at += w + gap;
        }
        out.iter().all(|(p, r)| p.is_finite() && r.is_finite()).then_some(out)
    }

    /// The angles the letters take up (counter-clockwise, at most a full turn), for their widths in
    /// the order they are read and this space between them. `None` when there is nothing to show.
    fn span_at(&self, widths: &[f64], spacing: f64) -> Option<(f64, f64)> {
        let (a, b) = Self::over(&self.stands_at(widths, spacing)?)?;
        Some((a, a + (b - a).min(TAU)))
    }

    /// The angles (the lower one first) each letter takes up, for their widths in the order they are
    /// read. They run on past a full turn, so what lies between two letters is what lies between
    /// their angles. `None` when there is nothing to show.
    pub fn stands(&self, widths: &[f64]) -> Option<Vec<(f64, f64)>> {
        self.stands_at(widths, self.spacing)
    }

    fn stands_at(&self, widths: &[f64], spacing: f64) -> Option<Vec<(f64, f64)>> {
        let base = self.baseline();
        if widths.is_empty() || !self.is_valid() || !(base.is_finite() && base > self.height * 1e-6) {
            return None;
        }
        let (mut at, gap) = self.run(base, widths.iter().copied(), spacing);
        let mut stand = |w: &f64| {
            let (a, b) = (self.angle(base, at), self.angle(base, at + w));
            at += w + gap;
            (a.min(b), a.max(b))
        };
        Some(if self.reversed {
            let mut out: Vec<_> = widths.iter().rev().map(&mut stand).collect();
            out.reverse();
            out
        } else {
            widths.iter().map(&mut stand).collect()
        })
    }

    /// The angles these letters of [`Self::stands`] take up together, with what is between them.
    /// Letters pushed over each other, by a fit too short for them or a negative spacing, need not
    /// end with the last one.
    pub fn over(stands: &[(f64, f64)]) -> Option<(f64, f64)> {
        let (a, b) = stands.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), s| (a.min(s.0), b.max(s.1)));
        (a.is_finite() && b.is_finite()).then_some((a, b))
    }

    /// The outline of the band over `span` between `below` the letters' feet and `above` them, in
    /// heights, closed.
    pub fn band(&self, span: (f64, f64), below: f64, above: f64) -> Vec<Vec2> {
        let base = self.baseline();
        let up = if self.inward { -self.height } else { self.height };
        let (feet, tops) = ((base - up * below).max(0.0), (base + up * above).max(0.0));
        // A turn in 96 steps: the outer edge is pushed out by what the chords cut off.
        let steps = ((span.1 - span.0) / TAU * 96.0).ceil().clamp(1.0, 96.0) as usize;
        let step = (span.1 - span.0) / steps as f64;
        let (near, far) = (feet.min(tops), feet.max(tops) / (step / 2.0).cos());
        let c = self.center.xy();
        let point = |r: f64, i: usize| Vec2::polar(c, r, span.0 + step * i as f64);
        let mut out: Vec<Vec2> = (0..=steps).map(|i| point(far, i)).chain((0..=steps).rev().map(|i| point(near, i))).collect();
        out.extend(out.first().copied());
        out
    }

    /// A box that holds the text whatever font it is drawn with, each letter up to `widest` heights
    /// wide and leaning by `oblique` (radians).
    pub fn room(&self, letters: usize, widest: f64, oblique: f64) -> Bounds2 {
        // Fonts draw letters of next to no width at their full one: some set them as far apart, and
        // some all in one place, which each then runs on from.
        let thin = self.width_factor <= 1e-6;
        let w = self.height * widest * if thin { 1.0 } else { self.width_factor };
        // The widest letters could sit anywhere along the arc, so the band runs over all of it.
        let Some((a, b)) = self.span_at(&vec![w; letters.min(MAX_ROOM_LETTERS)], self.spacing.max(0.0)) else { return Bounds2::EMPTY };
        // Pushed over each other, narrow letters go further than wide ones: back by the spacing at
        // each, or, in a fit too short for them, by what wide ones before them take from its gaps.
        let base = self.baseline();
        let n = letters as f64;
        let back = match self.align {
            ArcTextAlign::Fit if n * w > self.sweep() * base - (self.left_offset + self.right_offset) / self.radius * base => n * w / 4.0 + w,
            ArcTextAlign::Fit => 0.0,
            _ => n * (-self.spacing).max(0.0),
        } / base;
        let (from, to) = ((a - back).min(self.start), (b + back).max(self.start + self.sweep()));
        let (from, to) = if letters > MAX_ROOM_LETTERS || to - from > TAU { (0.0, TAU) } else { (from, to) };
        // The limit the fonts lean letters by.
        let lean = oblique.tan().clamp(-10.0, 10.0).abs() * ABOVE * self.height;
        Bounds2::from_points(self.band((from, to), BELOW, ABOVE)).expand(if thin { w } else { w / 2.0 } + if lean.is_finite() { lean } else { 0.0 })
    }

    pub(super) fn transform(&mut self, m: &Mat3) {
        let (s, mirror) = (m.scale_factor(), m.is_mirroring());
        let c = self.center.xy();
        let end_at = |a: f64| m.apply(Vec2::polar(c, self.radius, a));
        let (from, to) = (end_at(self.start), end_at(self.end));
        let at = m.apply(c);
        (self.center.x, self.center.y) = (at.x, at.y);
        let (from, to) = if mirror { (to, from) } else { (from, to) };
        (self.start, self.end) = (at.angle_to(from), at.angle_to(to));
        for v in [&mut self.radius, &mut self.height, &mut self.spacing, &mut self.offset, &mut self.left_offset, &mut self.right_offset] {
            *v *= s;
        }
        // A mirrored text keeps reading forward (as with MIRRTEXT 0), so what was at the reader's
        // left is now at the right.
        if mirror {
            std::mem::swap(&mut self.left_offset, &mut self.right_offset);
            self.align = match self.align {
                ArcTextAlign::Left => ArcTextAlign::Right,
                ArcTextAlign::Right => ArcTextAlign::Left,
                a => a,
            };
        }
    }
}

/// Past this many letters the box of a text is that of its whole circle.
const MAX_ROOM_LETTERS: usize = 4096;

#[cfg(test)]
mod tests {
    use super::*;

    /// A half circle over the origin, radius 10.
    fn text() -> ArcText {
        ArcText {
            center: Vec3::ZERO,
            radius: 10.0,
            start: 0.0,
            end: TAU / 2.0,
            value: "abc".into(),
            height: 1.0,
            width_factor: 1.0,
            spacing: 0.0,
            offset: 0.5,
            left_offset: 0.0,
            right_offset: 0.0,
            align: ArcTextAlign::Fit,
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
            kept: ArcTextKept::default(),
        }
    }

    /// The four corners of every letter's box, in the order the text is read.
    fn boxes(t: &ArcText, widths: &[f64]) -> Vec<[Vec2; 4]> {
        let places = t.place(widths).unwrap();
        places
            .iter()
            .zip(widths)
            .map(|(&(p, r), w)| {
                let (x, y) = (Vec2::from_angle(r) * *w, Vec2::from_angle(r).perp() * t.height);
                [p, p + x, p + x + y, p + y]
            })
            .collect()
    }

    #[test]
    fn letters_stay_on_their_side_of_the_arc_and_face_as_asked() {
        for (concave, inward) in [(false, false), (false, true), (true, false), (true, true)] {
            let t = ArcText { concave, inward, ..text() };
            for b in boxes(&t, &[0.6, 0.8, 0.6]) {
                let mid = (b[0] + b[2]) * 0.5;
                assert_eq!(mid.len() < t.radius, concave, "{concave} {inward}");
                assert!((mid.len() - t.radius).abs() > t.offset, "{concave} {inward}: the offset stays free");
                assert_eq!((b[3] - b[0]).dot(mid) < 0.0, inward, "{concave} {inward}: tops");
            }
        }
    }

    #[test]
    fn the_reader_has_the_first_letter_on_the_left() {
        // Over the top of a circle outward text runs left to right; under it, inward text does.
        let over = boxes(&text(), &[0.6; 3]);
        assert!(over[0][0].x < over[1][0].x && over[1][0].x < over[2][0].x);
        let under = boxes(&ArcText { start: TAU / 2.0, end: TAU, inward: true, ..text() }, &[0.6; 3]);
        assert!(under[0][0].x < under[1][0].x && under[1][0].x < under[2][0].x);
        let back = boxes(&ArcText { reversed: true, ..text() }, &[0.6; 3]);
        assert!(back[0][0].x > back[2][0].x, "reversed");
    }

    #[test]
    fn alignment_and_offsets_place_the_run() {
        let mid = |t: &ArcText| boxes(t, &[0.6; 3])[1][0].x;
        let [left, right, center] = [ArcTextAlign::Left, ArcTextAlign::Right, ArcTextAlign::Center].map(|align| ArcText { align, ..text() });
        assert!(mid(&left) < mid(&center) && mid(&center) < mid(&right));
        assert!(mid(&ArcText { left_offset: 2.0, ..left.clone() }) > mid(&left), "away from the left end");
        assert!(mid(&ArcText { right_offset: 2.0, ..right.clone() }) < mid(&right), "away from the right end");
        assert!(mid(&ArcText { spacing: 1.0, ..left.clone() }) > mid(&left), "spacing");
        // Fit reaches from end to end.
        let fit = boxes(&text(), &[0.6; 3]);
        assert!(fit[0][0].y.abs() < 0.2 && fit[2][1].y.abs() < 0.2, "{fit:?}");
    }

    #[test]
    fn mirroring_covers_the_same_ground_and_still_reads_forward() {
        let t = ArcText { align: ArcTextAlign::Left, left_offset: 1.0, end: 2.0, ..text() };
        let (m, widths) = (Mat3::mirror(Vec2::ZERO, Vec2::Y), [0.6; 3]);
        let mut k = t.clone();
        k.transform(&m);
        let (was, now) = (boxes(&t, &widths), boxes(&k, &widths));
        // The letters trade places: the first stands where the mirrored last one would.
        let center = |b: &[Vec2; 4]| (b[0] + b[2]) * 0.5;
        assert!(center(&now[0]).near(m.apply(center(&was[2])), 1e-9), "{now:?}");
        assert!(now[0][0].x < now[2][0].x);
    }

    /// A file says what set its font is of: that goes with the font, also when it is the style's.
    #[test]
    fn what_was_kept_of_a_font_goes_with_it() {
        let read = ArcText { kept: ArcTextKept { charset: 136, pitch: 34, ..Default::default() }, ..text() };
        let kept = |t: &ArcText| (t.kept.charset, t.kept.pitch);
        let mut t = read.clone();
        t.set_style("STANDARD");
        assert_eq!(kept(&t), kept(&read), "the same style");
        t.set_style("Notes");
        assert_eq!(kept(&t), (0, 0), "another style, so another font");
    }

    #[test]
    fn the_room_holds_every_letter() {
        for align in [ArcTextAlign::Fit, ArcTextAlign::Left, ArcTextAlign::Right, ArcTextAlign::Center] {
            for (concave, inward, end) in [(false, false, 0.3), (true, true, 3.0), (true, false, 6.0), (false, true, 1.0)] {
                let t = ArcText { align, concave, inward, end, spacing: 0.2, ..text() };
                let room = t.room(9, 1.0, 0.0);
                for b in boxes(&t, &[0.9, 0.2, 1.0, 1.0, 0.1, 0.5, 1.0, 0.9, 0.9]) {
                    assert!(b.iter().all(|p| room.contains(*p)), "{align:?} {concave} {inward} {end}: {b:?} outside {room:?}");
                }
            }
        }
    }

    /// Letters pushed over each other run backwards: the span and the room hold them all the same.
    #[test]
    fn letters_over_each_other_are_within_the_span_and_the_room() {
        let short = ArcText { radius: 100.0, end: 0.05, offset: 0.0, ..text() };
        for t in [
            ArcText { align: ArcTextAlign::Left, spacing: -10.0, ..short.clone() },
            ArcText { align: ArcTextAlign::Right, spacing: -10.0, inward: true, ..short.clone() },
            ArcText { align: ArcTextAlign::Center, spacing: -3.0, ..short.clone() },
            ArcText { align: ArcTextAlign::Fit, ..short.clone() },
            ArcText { align: ArcTextAlign::Fit, reversed: true, ..short },
        ] {
            for widths in [&[0.1; 9][..], &[1.0; 9], &[1.0, 1.0, 1.0, 1.0, 0.1, 0.1, 0.1, 0.1, 0.1], &[0.1, 5.0, 0.1]] {
                let (a, b) = t.span_at(widths, t.spacing).unwrap();
                let room = t.room(widths.len(), 5.0, 0.0);
                for corner in boxes(&t, widths).iter().flatten() {
                    assert!(room.contains(*corner), "{:?} {widths:?}: {corner:?} outside {room:?}", t.align);
                    let angle = (a + b) / 2.0 + cadcraft_geom::norm_angle(corner.angle() - (a + b) / 2.0 + TAU / 2.0) - TAU / 2.0;
                    assert!(angle > a - 1e-3 && angle < b + 1e-3, "{:?} {widths:?}: {angle} outside {a}..{b}", t.align);
                }
            }
        }
    }

    #[test]
    fn leaning_letters_need_more_room() {
        let (up, leaning) = (text().room(3, 1.0, 0.0), text().room(3, 1.0, 1.4));
        assert!(leaning.contains(up.min) && leaning.contains(up.max) && leaning.width() > up.width() + 2.0 * 1.4f64.tan());
    }

    #[test]
    fn an_arc_without_room_for_letters_places_none() {
        for t in [
            ArcText { concave: true, offset: 20.0, ..text() },
            ArcText { radius: 0.0, ..text() },
            ArcText { height: f64::NAN, ..text() },
            ArcText { offset: f64::INFINITY, ..text() },
        ] {
            assert_eq!(t.place(&[1.0]), None);
            assert!(t.room(1, 1.0, 0.0).is_empty());
        }
    }
}
