//! The side a multileader's landing runs to.

use cadcraft_geom::Vec2;

use crate::{Drawing, Entity, EntityKind, Handle, Insert, MLeader, any_layer_bounds};

/// Extents centre of a multileader's block reference, preferring its block geometry alone (as a
/// new multileader centres it) and falling back to the full bounds when geometry is empty.
/// Hidden layers count, so turning one off does not move the landing.
fn block_center(d: &Drawing, b: &Insert) -> Option<Vec2> {
    let center_of = |ins: Insert| {
        let probe = Entity { handle: Handle(0), common: Default::default(), kind: EntityKind::Insert(ins) };
        let bounds = any_layer_bounds(d, &probe);
        (!bounds.is_empty()).then(|| bounds.center()).filter(|c| c.is_finite())
    };
    if !b.attribs.is_empty() { center_of(Insert { attribs: Vec::new(), ..b.clone() }).or_else(|| center_of(b.clone())) } else { center_of(b.clone()) }
}

/// X coordinate of the attachment anchor of a multileader's block: its extents centre or its
/// insertion point, whichever sits closer to a landing end (the attachment mode is not stored on
/// the multileader).
pub fn mleader_block_anchor_x(d: &Drawing, m: &MLeader, b: &Insert) -> f64 {
    let ins = b.insert.xy();
    let land = m.landing.xy();
    let pos = land + Vec2::new(m.dogleg, 0.0);
    let neg = land + Vec2::new(-m.dogleg, 0.0);
    let end_dist = |pt: Vec2| pt.dist(pos).min(pt.dist(neg));
    let Some(ctr) = block_center(d, b) else {
        return ins.x;
    };
    let d_ins = end_dist(ins);
    let d_ctr = end_dist(ctr);
    if d_ctr + 1e-9 < d_ins {
        return ctr.x;
    }
    if d_ins + 1e-9 < d_ctr {
        return ins.x;
    }
    // Tie (e.g. a symmetric block, or one whose insertion point and centre land on opposite
    // dogleg ends): prefer whichever sits closer to the leader-inferred landing end.
    let leader_end = if m.leaders.first().and_then(|l| l.first()).is_some_and(|a| a.x > land.x) { neg } else { pos };
    if ctr.dist(leader_end) + 1e-9 < ins.dist(leader_end) { ctr.x } else { ins.x }
}

impl MLeader {
    /// Side the landing runs toward (`+1.0` or `-1.0`): the side of the landing that `content_x`
    /// lies on, falling back to the leader direction when it sits on the landing.
    pub fn dogleg_dir(&self, content_x: f64) -> f64 {
        let dx = content_x - self.landing.x;
        let left = dx < -1e-12 || (dx <= 1e-12 && self.leaders.first().and_then(|l| l.first()).is_some_and(|a| a.x > self.landing.x));
        if left { -1.0 } else { 1.0 }
    }

    /// Side the landing runs toward to meet the block content `b`.
    pub fn block_dogleg_dir(&self, d: &Drawing, b: &Insert) -> f64 {
        self.dogleg_dir(mleader_block_anchor_x(d, self, b))
    }
}
