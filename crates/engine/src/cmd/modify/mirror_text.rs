//! How MIRROR and grip MIRROR place a single-line TEXT and an attribute definition (#1169): read
//! forward over the place their mirror image takes (MIRRTEXT 0), or really mirrored (MIRRTEXT 1).
//! MTEXT and the attributes of a block reference have rules of their own.

use cadcraft_doc::{Drawing, HAlign, Text, VAlign};
use cadcraft_fonts::{Align, TextFont, TextParams};

use super::{Mat3, Vec2, norm_angle};

/// What a reflection has to know of a text before it moves it.
#[derive(Clone, Copy)]
pub(crate) enum TextMirror {
    /// MIRRTEXT 0: where the line starts and ends for justification, along the line from its
    /// baseline start ([`ends`]), to fill the box its mirror image would.
    Readable(f64, f64),
    /// MIRRTEXT 1: the text is mirrored with its Backwards or Upside down flag.
    Reflected,
}

/// The [`TextMirror`] of `t`, which draws the string `shown` (an attribute definition draws its
/// tag).
pub(super) fn measure(d: &Drawing, t: &Text, shown: &str) -> TextMirror {
    if d.header.i64("MIRRTEXT", 0) != 0 {
        return TextMirror::Reflected;
    }
    let (left, right) = ends(d, t, shown);
    TextMirror::Readable(left, right)
}

/// Where the line starts and ends as justification counts them: the edges of its ink in an SHX
/// font, else 0 and its advance. Both 0 for a vertical SHX line, which does not run along its
/// angle, so that only its points are mirrored.
fn ends(d: &Drawing, t: &Text, shown: &str) -> (f64, f64) {
    let font = cadcraft_render::style_font(&d.text_style(&t.style).cloned().unwrap_or_default());
    if matches!(&font, TextFont::Shx(shx) if shx.vertical) {
        return (0.0, 0.0);
    }
    // How far the baseline start lies before the point the line is placed by.
    let before = |h| {
        let p = TextParams { h, width_factor: t.width_factor, oblique: t.oblique, ..TextParams::new(Vec2::ZERO, d.text_height(t)) };
        -cadcraft_fonts::baseline_start(&font, shown, &p).x
    };
    let right = before(Align::Right);
    (2.0 * before(Align::Center) - right, right)
}

/// `t`, which the reflection `m` took from `was` with its points mirrored and its angle kept,
/// placed as MIRROR places it.
pub(super) fn place(t: &mut Text, was: &Text, m: &Mat3, how: TextMirror) {
    let two_points = matches!(was.halign, HAlign::Aligned | HAlign::Fit);
    let end = was.align_pt.map(|p| p.xy()).filter(|p| two_points && p.dist(was.insert.xy()) > 1e-12);
    let angle = end.map_or(was.rotation, |p| was.insert.xy().angle_to(p));
    let dir = Vec2::from_angle(angle);
    let mirrored = m.apply_vec(dir).normalized();
    let toward = mirrored.dot(dir);
    match how {
        TextMirror::Reflected => reflect(t, mirrored, toward, end.is_some()),
        // Aligned and fit text read from their first point to their second: swap them when the
        // mirrored points run the other way. Backwards text runs away from its second point, so it
        // keeps the mirrored points.
        TextMirror::Readable(..) if two_points => {
            if end.is_some()
                && !was.backwards
                && toward < -1e-9
                && let Some(p) = &mut t.align_pt
            {
                std::mem::swap(p, &mut t.insert);
            }
        }
        // Only a line across the text turns its reading direction round. Along the text or at
        // another angle the mirrored points stay.
        TextMirror::Readable(left, right) if toward <= -1.0 + 1e-9 => {
            // Half the difference of the two directions is the part of `dir` along the mirror
            // line's normal, so mirroring again moves the text exactly back.
            shift_across(t, was, (dir - mirrored) * 0.5, left, right);
        }
        TextMirror::Readable(..) => {}
    }
}

/// Write the mirror image of the text: its angle mirrored and upside down, or that angle turned
/// half round and backwards, which draws the same. `toward` is the cosine between the mirrored
/// direction and the text's own; the angle nearer the text's own is taken.
fn reflect(t: &mut Text, mirrored: Vec2, toward: f64, two_points: bool) {
    // Aligned and fit text run from their first point to their second, which are both mirrored
    // already: only upside down keeps them between those points.
    if two_points || toward >= -1e-9 {
        t.rotation = norm_angle(mirrored.angle());
        t.upside_down = !t.upside_down;
    } else {
        t.rotation = norm_angle((mirrored * -1.0).angle());
        t.backwards = !t.backwards;
    }
}

/// Move the points of a text whose line `m` turned round, along `dir`, so that the copy covers the
/// mirror image of the source and keeps its justification. `left` and `right` are its [`ends`].
fn shift_across(t: &mut Text, was: &Text, dir: Vec2, left: f64, right: f64) {
    // From the mirrored placing point to the copy's.
    let shift = match was.halign {
        HAlign::Center | HAlign::Middle => 0.0,
        HAlign::Right => right - left,
        _ => -(left + right),
    };
    if !shift.is_finite() {
        return;
    }
    let by = (dir * if was.backwards { -shift } else { shift }).to3(0.0);
    // Left text on its baseline is placed by its start, all other text by its alignment point.
    let by_start = was.halign == HAlign::Left && was.valign == VAlign::Baseline;
    match (&mut t.align_pt, was.align_pt) {
        (Some(p), Some(was_at)) if !by_start => {
            *p = *p + by;
            // The insertion point keeps its offset from the alignment point, as it was stored.
            t.insert = *p + (was.insert - was_at);
        }
        _ => t.insert = t.insert + by,
    }
}
