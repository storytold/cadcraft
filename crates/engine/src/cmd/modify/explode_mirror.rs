//! Text that EXPLODE takes out of a mirrored block reference (#5540). The reference draws its
//! block's text mirrored; [`EntityKind::transform`] only moves the text's points and keeps it
//! reading forward, which puts it on the other side of them. A TEXT or attribute can say it is
//! mirrored (Backwards, Upside down), so it is left exactly as it was drawn. An MTEXT can't, so
//! it reads forward over the box it was drawn in, with its attachment point on the other side.

use cadcraft_doc::{Attrib, EntityKind, HAlign, MText, Text};
use cadcraft_geom::{Mat3, Vec2};

/// Correct `now`, which is `was` after the transform `m` of its block reference.
pub(super) fn keep_place(was: &EntityKind, now: &mut EntityKind, m: &Mat3) {
    if !m.is_mirroring() {
        return;
    }
    match (was, now) {
        (EntityKind::Text(a), EntityKind::Text(b)) => text(a, b, m),
        (EntityKind::MText(a), EntityKind::MText(b)) => mtext(a, b, m),
        (EntityKind::AttDef(a), EntityKind::AttDef(b)) => attrib(a, b, m),
        // A nested reference keeps its attributes, which are drawn through `m` as well.
        (EntityKind::Insert(a), EntityKind::Insert(b)) => a.attribs.iter().zip(&mut b.attribs).for_each(|(a, b)| attrib(a, b, m)),
        _ => {}
    }
}

fn attrib(was: &Attrib, now: &mut Attrib, m: &Mat3) {
    text(&was.text, &mut now.text, m);
    if let (Some(a), Some(b)) = (&was.multiline, &mut now.multiline) {
        mtext(&a.mtext, &mut b.mtext, m);
    }
}

/// Where `m` takes the direction `rotation` of a line of text, and whether that turns it round.
fn turned(rotation: f64, m: &Mat3) -> (Vec2, bool) {
    let dir = Vec2::from_angle(rotation);
    // As long as the reference scales it, which can be next to nothing: only its direction is read.
    let to = m.apply_vec(dir);
    (to, to.dot(dir) < -1e-9 * to.len())
}

fn text(was: &Text, now: &mut Text, m: &Mat3) {
    // Aligned and fit text run from their first point to their second, both mirrored already, so
    // only Upside down keeps them between those points.
    let second = was.align_pt.filter(|p| matches!(was.halign, HAlign::Aligned | HAlign::Fit) && p.xy().dist(was.insert.xy()) > 1e-12);
    let (to, round) = turned(second.map_or(was.rotation, |p| was.insert.xy().angle_to(p.xy())), m);
    // The same picture two ways: take the one whose angle stays nearer the text's own.
    if round && second.is_none() {
        now.rotation = (-to).angle();
        now.backwards = !was.backwards;
    } else {
        now.rotation = to.angle();
        now.upside_down = !was.upside_down;
    }
}

fn mtext(was: &MText, now: &mut MText, m: &Mat3) {
    let (to, round) = turned(was.rotation, m);
    // Attachment points count 1 to 9: top left, top centre ... bottom right.
    let at = was.attach.clamp(1, 9) - 1;
    let (mut row, mut column) = (at / 3, at % 3);
    if round {
        now.rotation = (-to).angle();
        column = 2 - column;
    } else {
        now.rotation = to.angle();
        row = 2 - row;
    }
    now.attach = row * 3 + column + 1;
}
