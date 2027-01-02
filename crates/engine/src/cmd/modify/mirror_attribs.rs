//! How MIRROR and grip MIRROR place a block reference's attributes: readable, over the place their
//! mirror image takes (#4395). Everything else that moves a reference places them with
//! `EntityKind::transform`.

use cadcraft_doc::{Attrib, Drawing, HAlign, MText, Text, VAlign};
use cadcraft_fonts::TextParams;

use super::{Mat3, Vec2, norm_angle};

/// How far apart the points of text `t` and of its mirror image lie across its lines, when the
/// mirror turns the text over and its justification stays: its height for text on its baseline,
/// less for text placed by its middle or top, more for text placed by its bottom.
pub(super) fn turned_over_by(d: &Drawing, t: &Text) -> f64 {
    // The points of aligned text set the height it is drawn at.
    let height = if t.halign == HAlign::Aligned { cadcraft_render::fitted_text_entity(d, t, &t.value).height } else { d.text_height(t) };
    let by = match (t.halign, t.valign) {
        (HAlign::Middle, _) | (_, VAlign::Middle) => 0.0,
        (_, VAlign::Baseline) => height,
        (_, VAlign::Top) => -height,
        (_, VAlign::Bottom) => {
            let font = cadcraft_render::style_font(&d.text_style(&t.style).cloned().unwrap_or_default());
            let bottom = TextParams { v: cadcraft_fonts::VAlign::Bottom, ..TextParams::new(Vec2::ZERO, height) };
            height + 2.0 * cadcraft_fonts::baseline_start(&font, &t.value, &bottom).y
        }
    };
    if t.upside_down { -by } else { by }
}

/// MIRROR shifts the baseline across the letters. A grip edit can move it by
/// any other distance and does not change the stretch that Scale must remove.
pub(in crate::cmd) fn has_mirror_shift(d: &Drawing, a: &Attrib, placed: Vec2) -> bool {
    let t = &a.text;
    let offset = t.justify_point() - placed;
    if a.multiline.is_some() || offset.len() <= 1e-7 {
        return false;
    }
    let shift = Vec2::from_angle(angle(t)).perp() * turned_over_by(d, t);
    offset.near(shift, 1e-7) || offset.near(-shift, 1e-7)
}

/// Whether the justified and distributed paragraphs of multiline attribute `a` are drawn
/// left-aligned (none of its lines is spread), so that reversing it makes them right-aligned.
pub(super) fn justified_left(d: &Drawing, a: &Attrib) -> bool {
    let Some(t) = a.multiline.as_ref().map(|ml| &ml.mtext) else { return false };
    let contents = cadcraft_fonts::unjustified(&t.contents);
    contents != t.contents && {
        let left = MText { contents, ..t.clone() };
        cadcraft_render::layout_mtext_entity(d, t).strokes == cadcraft_render::layout_mtext_entity(d, &left).strokes
    }
}

/// `a`, which the reflection `m` took from `was`, reading along whichever mirrored direction is
/// nearer its own. Reversed along its lines, left and right swap, which needs no width; turned over
/// (`by`: [`turned_over_by`]), its points move across its lines. A multiline attribute is drawn by
/// its multiline text, which its attachment keeps in place, so the point its single-line text is
/// placed by, where the grip is, stays where `m` put it. `justified_left` is what
/// [`justified_left`] found of `was`.
pub(super) fn keep_readable(a: &mut Attrib, was: &Attrib, m: &Mat3, by: f64, justified_left: bool) {
    let t = &mut a.text;
    let grip = t.justify_point();
    let (dir, forward) = direction(angle(&was.text), m);
    t.rotation = norm_angle(dir.angle());
    if forward {
        move_by(t, dir.perp() * -by);
    } else {
        reverse(t);
    }
    if a.multiline.is_some() {
        // Undoes the move across the lines, and keeps Aligned and Fit text placed from the same end.
        let back = grip - t.justify_point();
        move_by(t, back);
    }
    if let (Some(ml), Some(was)) = (&mut a.multiline, &was.multiline) {
        let (dir, forward) = direction(was.mtext.rotation, m);
        ml.mtext.rotation = norm_angle(dir.angle());
        // Attachments 1 to 9 run left, centre, right along the top, middle and bottom row.
        let at = was.mtext.attach.clamp(1, 9) - 1;
        let (row, column) = (at / 3, at % 3);
        let (row, column) = if forward { (2 - row, column) } else { (row, 2 - column) };
        ml.mtext.attach = row * 3 + column + 1;
        // A paragraph's own sides override the attachment's column.
        if !forward {
            ml.mtext.contents = cadcraft_fonts::swap_paragraph_sides(&ml.mtext.contents, justified_left);
        }
    }
}

/// The angle `t` is drawn at: from the first to the second point of aligned and fit text.
fn angle(t: &Text) -> f64 {
    match t.align_pt {
        Some(end) if matches!(t.halign, HAlign::Aligned | HAlign::Fit) && end.xy().dist(t.insert.xy()) > 1e-12 => t.insert.xy().angle_to(end.xy()),
        _ => t.rotation,
    }
}

/// The direction text at angle `rotation` reads in once mirrored by `m`, and whether that is its
/// mirrored direction rather than the reverse of it. At right angles to its own, where rounding
/// would decide, it is the mirrored one, so that the same mirror takes the text back.
fn direction(rotation: f64, m: &Mat3) -> (Vec2, bool) {
    let dir = Vec2::from_angle(rotation);
    let mirrored = m.apply_vec(dir).normalized();
    if mirrored.dot(dir) >= -1e-9 { (mirrored, true) } else { (mirrored * -1.0, false) }
}

/// Move both points of `t` by `by`.
fn move_by(t: &mut Text, by: Vec2) {
    t.insert = t.insert + by.to3(0.0);
    t.align_pt = t.align_pt.map(|p| p + by.to3(0.0));
}

/// Swap the ends of `t`'s lines.
fn reverse(t: &mut Text) {
    match t.halign {
        // Placed by both points.
        HAlign::Aligned | HAlign::Fit => {
            if let Some(end) = &mut t.align_pt {
                std::mem::swap(end, &mut t.insert);
            }
        }
        HAlign::Left | HAlign::Right => {
            let at = t.justify_point().to3(t.insert.z);
            t.halign = if t.halign == HAlign::Left { HAlign::Right } else { HAlign::Left };
            t.insert = at;
            t.align_pt = (t.halign == HAlign::Right || t.valign != VAlign::Baseline).then_some(at);
        }
        HAlign::Center | HAlign::Middle => {}
    }
}
