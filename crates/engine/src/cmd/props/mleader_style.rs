//! Giving a multileader another multileader style (`properties.set {mleaderStyle}`, #3276).

use cadcraft_doc::{Drawing, MLeader, MLeaderStyle, MText, mleader_block_anchor_x};
use serde_json::Value;

use super::set::set_dogleg;
use crate::cmd::str_param;

/// `m` in the multileader style `st`: with the style's arrowhead, landing, text style, text height
/// and landing gap, as a new multileader of that style has them. Its points, its contents and the
/// side of the landing its content is on stay. What the call `p` sets itself (landing length, text
/// and its style and height) goes before the style's, so the text is placed as it ends up.
pub(super) fn styled(d: &Drawing, m: &MLeader, st: &MLeaderStyle, p: &Value) -> MLeader {
    let usable = |v: f64| Some(v).filter(|v| v.is_finite() && *v >= 0.0);
    let set = |key: &str| p.get(key).and_then(Value::as_f64).and_then(usable);
    let mut out = m.clone();
    out.style.clone_from(&st.name);
    if let Some(v) = usable(st.arrow_size) {
        out.arrow_size = v;
    }
    // Leader type None has no landing.
    let led = !m.leaders.is_empty();
    if let Some(v) = set("dogleg").or(usable(st.dogleg)).filter(|_| led) {
        let anchor = m.block.as_ref().map(|b| mleader_block_anchor_x(d, m, b));
        set_dogleg(&mut out, v, anchor);
    }
    let end = m.text.as_ref().map(|t| {
        let dir = m.dogleg_dir(t.insert.x);
        (dir, m.landing.x + dir * out.dogleg)
    });
    if let (Some(t), Some((dir, end))) = (&mut out.text, end) {
        let before = t.clone();
        if let Some(text) = str_param(p, "text") {
            t.contents = text.replace('\n', "\\P");
        }
        if let Some(ts) = str_param(p, "style").and_then(|n| d.text_style(n)).or_else(|| d.text_style(&st.text_style)) {
            t.style.clone_from(&ts.name);
        }
        if let Some(v) = set("height").filter(|v| *v > 0.0).or(usable(st.text_height)).filter(|v| *v > 0.0) {
            t.height = v;
        }
        if let Some(gap) = usable(st.landing_gap).filter(|_| led) {
            let to = end + dir * gap;
            let x = if near_side(t, dir) {
                to
            } else {
                // Text set from its far side or its middle: the edge facing the landing goes where
                // the gap puts it, whatever room the text takes now. Text over the landing's end
                // (attached by its top or bottom) stays there.
                let beside = facing_edge(d, &before, dir).is_some_and(|x| dir * (x - end) >= -1e-6 * before.height);
                let edge = facing_edge(d, t, dir).filter(|_| beside);
                edge.map_or(t.insert.x, |x| t.insert.x + (to - x))
            };
            if x.is_finite() {
                t.insert.x = x;
            }
        }
    }
    out
}

/// Whether `t` is placed by the side that faces the landing, `dir` being the way from the landing
/// to the text, as new multileaders have it.
fn near_side(t: &MText, dir: f64) -> bool {
    t.rotation == 0.0 && (t.attach.clamp(1, 9) - 1) % 3 == if dir > 0.0 { 0 } else { 2 }
}

/// The X of the edge of the drawn text `t` that faces the landing; `None` when it draws nothing.
fn facing_edge(d: &Drawing, t: &MText, dir: f64) -> Option<f64> {
    let b = cadcraft_render::layout_mtext_entity(d, t).bounds;
    (!b.is_empty()).then_some(if dir > 0.0 { b.min.x } else { b.max.x }).filter(|x| x.is_finite())
}
