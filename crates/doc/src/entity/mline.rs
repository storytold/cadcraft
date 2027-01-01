//! Multilines (MLINE) and multiline styles (MLINESTYLE): parallel lines — the style's
//! elements — run at fixed offsets along a path of vertices, with optional caps, joints and a
//! fill between the outermost elements (DXF Reference: MLINE entity, MLINESTYLE object).
//!
//! An [`MLine`] carries a copy of its style ([`MLine::def`]), so its geometry needs nothing
//! else from the drawing: snapping, selection and trimming work from the entity alone.

use cadcraft_color::Color;
use cadcraft_geom::{Arc as GArc, Line as GLine, PI, Segment, Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// Most elements a multiline style has (as in the style dialog of the reference program).
pub const MAX_MLINE_ELEMENTS: usize = 16;
/// Most vertices of one multiline (hostile files).
pub const MAX_MLINE_VERTICES: usize = 100_000;
/// Most breaks per vertex (all elements together).
pub const MAX_MLINE_CUTS: usize = 1_000;
/// The style every drawing has.
pub const STANDARD_MLINE_STYLE: &str = "STANDARD";

/// One line of a multiline style: its offset from the style's zero line (+ = left of the
/// drawing direction), colour and linetype.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MLineElement {
    pub offset: f64,
    pub color: Color,
    pub linetype: String,
}

impl Default for MLineElement {
    fn default() -> Self {
        MLineElement { offset: 0.0, color: Color::ByLayer, linetype: "ByLayer".into() }
    }
}

/// The caps at one end of a multiline.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MLineCaps {
    /// A line across all elements.
    pub line: bool,
    /// A half circle joining the outermost elements.
    pub outer_arc: bool,
    /// Half circles joining pairs of inner elements.
    pub inner_arcs: bool,
    /// Angle of the end against the drawing direction, radians (π/2 = square).
    pub angle: f64,
}

impl Default for MLineCaps {
    fn default() -> Self {
        MLineCaps { line: false, outer_arc: false, inner_arcs: false, angle: PI / 2.0 }
    }
}

/// A multiline style (MLSTYLE).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MLineStyle {
    pub name: String,
    pub description: String,
    /// Elements from the largest offset down.
    pub elements: Vec<MLineElement>,
    pub start_caps: MLineCaps,
    pub end_caps: MLineCaps,
    /// Lines across all elements at every vertex ("display joints").
    pub joints: bool,
    /// Fill colour between the outermost elements; `None` = no fill.
    pub fill: Option<Color>,
}

impl Default for MLineStyle {
    /// The STANDARD style: two lines one unit apart, no caps, no fill.
    fn default() -> Self {
        MLineStyle {
            name: STANDARD_MLINE_STYLE.into(),
            description: String::new(),
            elements: vec![MLineElement { offset: 0.5, ..Default::default() }, MLineElement { offset: -0.5, ..Default::default() }],
            start_caps: MLineCaps::default(),
            end_caps: MLineCaps::default(),
            joints: false,
            fill: None,
        }
    }
}

impl MLineStyle {
    /// The style with hostile values made safe: 1..=16 finite elements sorted by offset (largest
    /// first), cap angles within 10°..170°.
    pub fn sanitized(mut self) -> MLineStyle {
        self.elements.retain(|e| e.offset.is_finite() && e.offset.abs() < 1e12);
        self.elements.truncate(MAX_MLINE_ELEMENTS);
        if self.elements.is_empty() {
            self.elements.push(MLineElement::default());
        }
        self.elements.sort_by(|a, b| b.offset.total_cmp(&a.offset));
        for c in [&mut self.start_caps, &mut self.end_caps] {
            c.angle = if c.angle.is_finite() { c.angle.clamp(10f64.to_radians(), 170f64.to_radians()) } else { PI / 2.0 };
        }
        self
    }
    pub fn max_offset(&self) -> f64 {
        self.elements.iter().map(|e| e.offset).fold(f64::NEG_INFINITY, f64::max).max(-1e12)
    }
    pub fn min_offset(&self) -> f64 {
        self.elements.iter().map(|e| e.offset).fold(f64::INFINITY, f64::min).min(1e12)
    }
}

/// Which line of the style runs through the picked points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MLineJust {
    /// The element with the largest offset.
    #[default]
    Top,
    /// The style's zero line.
    Zero,
    /// The element with the smallest offset.
    Bottom,
}

impl MLineJust {
    /// DXF group 70 of MLINE (and CMLJUST).
    pub fn to_dxf(self) -> i64 {
        match self {
            MLineJust::Top => 0,
            MLineJust::Zero => 1,
            MLineJust::Bottom => 2,
        }
    }
    pub fn from_dxf(v: i64) -> MLineJust {
        match v {
            1 => MLineJust::Zero,
            2 => MLineJust::Bottom,
            _ => MLineJust::Top,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            MLineJust::Top => "Top",
            MLineJust::Zero => "Zero",
            MLineJust::Bottom => "Bottom",
        }
    }
}

/// A break in one element along the segment that starts at a vertex: distances from the
/// element's start on that segment (MLEDIT Cut).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MLineCut {
    pub element: usize,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MLineVertex {
    pub p: Vec3,
    /// Breaks in the segment that starts here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cuts: Vec<MLineCut>,
}

impl MLineVertex {
    pub fn new(p: Vec3) -> Self {
        MLineVertex { p, cuts: Vec::new() }
    }
}

/// A multiline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MLine {
    /// Style name (the MLINESTYLE it was drawn with).
    pub style: String,
    /// The style's elements, caps, joints and fill as this multiline uses them.
    #[serde(default)]
    pub def: MLineStyle,
    /// Element offsets are multiplied by this; negative flips the elements to the other side.
    #[serde(default = "one")]
    pub scale: f64,
    #[serde(default)]
    pub justification: MLineJust,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub no_start_caps: bool,
    #[serde(default)]
    pub no_end_caps: bool,
    pub vertices: Vec<MLineVertex>,
}

fn one() -> f64 {
    1.0
}

/// A multiline's drawn geometry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MLineGeometry {
    /// Element pieces: (element index into `def.elements`, from, to).
    pub lines: Vec<(usize, Vec2, Vec2)>,
    /// Caps and joints, drawn with the multiline's own properties.
    pub caps: Vec<Segment>,
    /// The fill between the outermost elements (even-odd loops); empty without fill.
    pub fill: Vec<Vec<Vec2>>,
}

/// For each segment direction in `dirs`, the first non-zero direction at or after it and the
/// first at or before it, both wrapping around (`Vec2::X` when every direction is zero).
///
/// Two linear passes: searching from every segment separately is quadratic in a run of
/// coincident vertices, which a hostile file can make as long as it likes (CWE-407).
fn usable_directions(dirs: &[Vec2]) -> (Vec<Vec2>, Vec<Vec2>) {
    let n = dirs.len();
    let (Some(first), Some(last)) = (dirs.iter().position(|d| *d != Vec2::ZERO), dirs.iter().rposition(|d| *d != Vec2::ZERO)) else {
        return (vec![Vec2::X; n], vec![Vec2::X; n]);
    };
    let (mut ahead, mut behind) = (vec![Vec2::X; n], vec![Vec2::X; n]);
    // Walking backwards from the last usable direction, the latest one seen is the next ahead.
    let mut cur = Vec2::X;
    for k in 0..n {
        let i = (last + n - k) % n;
        if let Some(d) = dirs.get(i).filter(|d| **d != Vec2::ZERO) {
            cur = *d;
        }
        if let Some(a) = ahead.get_mut(i) {
            *a = cur;
        }
    }
    // Walking forwards from the first usable direction, the latest one seen is the nearest behind.
    for k in 0..n {
        let i = (first + k) % n;
        if let Some(d) = dirs.get(i).filter(|d| **d != Vec2::ZERO) {
            cur = *d;
        }
        if let Some(b) = behind.get_mut(i) {
            *b = cur;
        }
    }
    (ahead, behind)
}

impl MLine {
    /// A multiline through `pts` in style `def`.
    pub fn new(def: &MLineStyle, pts: &[Vec2], closed: bool, just: MLineJust, scale: f64) -> MLine {
        MLine {
            style: def.name.clone(),
            def: def.clone(),
            scale,
            justification: just,
            closed,
            no_start_caps: false,
            no_end_caps: false,
            vertices: pts.iter().map(|p| MLineVertex::new(p.to3(0.0))).collect(),
        }
    }

    /// The offset the vertex path sits at, in style units.
    pub fn ref_offset(&self) -> f64 {
        match self.justification {
            MLineJust::Top => self.def.max_offset(),
            MLineJust::Zero => 0.0,
            MLineJust::Bottom => self.def.min_offset(),
        }
    }

    /// Each element's distance from the vertex path (+ = left of the drawing direction).
    pub fn offsets(&self) -> Vec<f64> {
        let r = self.ref_offset();
        let s = if self.scale.is_finite() { self.scale } else { 1.0 };
        self.def.elements.iter().map(|e| (e.offset - r) * s).collect()
    }

    pub fn points(&self) -> Vec<Vec2> {
        self.vertices.iter().map(|v| v.p.xy()).collect()
    }

    /// Number of segments (the closing one included).
    pub fn segment_count(&self) -> usize {
        let n = self.vertices.len();
        if n < 2 {
            0
        } else if self.closed {
            n
        } else {
            n - 1
        }
    }

    /// Unit direction of each segment (zero for a degenerate one).
    pub fn directions(&self) -> Vec<Vec2> {
        let pts = self.points();
        let n = pts.len();
        (0..self.segment_count())
            .map(|i| (pts.get((i + 1) % n.max(1)).copied().unwrap_or_default() - pts.get(i).copied().unwrap_or_default()).normalized())
            .collect()
    }

    /// The miter vector at each vertex: the element at offset `d` passes through `v + m * d`.
    pub fn miters(&self) -> Vec<Vec2> {
        let dirs = self.directions();
        let n = self.vertices.len();
        let nseg = dirs.len();
        // A degenerate segment takes its neighbour's direction: the first usable one at or after
        // it (`ahead`), or at or before it (`behind`), wrapping around.
        let (ahead, behind) = usable_directions(&dirs);
        let dir = |i: usize| -> Vec2 { ahead.get(i).copied().unwrap_or(Vec2::X) };
        let dir_back = |i: usize| -> Vec2 { behind.get(i).copied().unwrap_or(Vec2::X) };
        let end = |d: Vec2, angle: f64| {
            let u = d.rotate(angle);
            let s = angle.sin();
            if s.abs() < 1e-6 { d.perp() } else { u / s }
        };
        (0..n)
            .map(|i| {
                if nseg == 0 {
                    return Vec2::Y;
                }
                let open_end = !self.closed && (i == 0 || i + 1 == n);
                if open_end {
                    return if i == 0 { end(dir(0), self.def.start_caps.angle) } else { end(dir_back(n - 2), PI - self.def.end_caps.angle) };
                }
                let d_in = dir_back((i + nseg - 1) % nseg);
                let d_out = dir(i % nseg);
                let (n1, n2) = (d_in.perp(), d_out.perp());
                let b = (n1 + n2).normalized();
                if b == Vec2::ZERO {
                    return n1;
                }
                // Keep sharp corners finite.
                b / b.dot(n1).max(0.05)
            })
            .collect()
    }

    /// The drawn geometry: element pieces (breaks taken out), caps, joints and fill.
    pub fn geometry(&self) -> MLineGeometry {
        let mut g = MLineGeometry::default();
        let pts = self.points();
        let n = pts.len();
        let nseg = self.segment_count();
        if nseg == 0 || pts.iter().any(|p| !p.is_finite()) {
            return g;
        }
        let miters = self.miters();
        let offs = self.offsets();
        let at = |k: usize, d: f64| pts.get(k % n).copied().unwrap_or_default() + miters.get(k % n).copied().unwrap_or_default() * d;
        for k in 0..nseg {
            let cuts = self.vertices.get(k).map(|v| v.cuts.as_slice()).unwrap_or(&[]);
            for (e, d) in offs.iter().enumerate() {
                let (a, b) = (at(k, *d), at(k + 1, *d));
                let len = a.dist(b);
                if len <= 1e-12 {
                    continue;
                }
                let dir = (b - a) / len;
                for (s, t) in pieces(len, cuts.iter().filter(|c| c.element == e).map(|c| (c.start, c.end))) {
                    g.lines.push((e, a + dir * s, a + dir * t));
                }
            }
        }
        // Elements by offset, largest (leftmost) first.
        let mut order: Vec<usize> = (0..offs.len()).collect();
        order.sort_by(|a, b| offs.get(*b).copied().unwrap_or(0.0).total_cmp(&offs.get(*a).copied().unwrap_or(0.0)));
        let (Some(&top), Some(&bottom)) = (order.first(), order.last()) else { return g };
        let off = |e: usize| offs.get(e).copied().unwrap_or(0.0);
        let across = |k: usize| Segment::Line(GLine::new(at(k, off(top)), at(k, off(bottom))));
        if !self.closed {
            for (k, caps, skip, start) in [(0, self.def.start_caps, self.no_start_caps, true), (n - 1, self.def.end_caps, self.no_end_caps, false)] {
                if skip {
                    continue;
                }
                if caps.line && order.len() > 1 {
                    g.caps.push(across(k));
                }
                let pairs = order.len() / 2;
                for i in 0..pairs {
                    if (i == 0 && !caps.outer_arc) || (i > 0 && !caps.inner_arcs) {
                        continue;
                    }
                    let (Some(&ea), Some(&eb)) = (order.get(i), order.get(order.len() - 1 - i)) else { continue };
                    let (a, b) = (at(k, off(ea)), at(k, off(eb)));
                    if let Some(arc) = half_circle(a, b, start) {
                        g.caps.push(arc);
                    }
                }
            }
        }
        if self.def.joints && order.len() > 1 {
            let inner = if self.closed { 0..n } else { 1..n.saturating_sub(1) };
            for k in inner {
                g.caps.push(across(k));
            }
        }
        if self.def.fill.is_some() {
            let mut seg_results = Vec::with_capacity(nseg);
            let mut any_cut = false;
            for k in 0..nseg {
                let seg_origin = pts.get(k % n).copied().unwrap_or_default();
                let seg_end = pts.get((k + 1) % n).copied().unwrap_or_default();
                let cuts = self.vertices.get(k).map(|v| v.cuts.as_slice()).unwrap_or(&[]);
                let top_seg = (top, at(k, off(top)), at(k + 1, off(top)));
                let bot_seg = (bottom, at(k, off(bottom)), at(k + 1, off(bottom)));
                if let Some(slabs) = cut_fill_segment(cuts, top_seg, bot_seg, (seg_origin, seg_end)) {
                    any_cut = true;
                    seg_results.push(SegFill::Cut(slabs));
                } else {
                    seg_results.push(SegFill::Uncut { ta: top_seg.1, tb: top_seg.2, ba: bot_seg.1, bb: bot_seg.2 });
                }
            }
            if !any_cut {
                // No effective outer-element breaks: keep one loop per side (closed) or one loop
                // around it (open).
                let side = |e: usize| (0..n).map(|k| at(k, off(e))).collect::<Vec<Vec2>>();
                if self.closed {
                    g.fill = vec![side(top), side(bottom)];
                } else {
                    let mut poly = side(top);
                    poly.extend(side(bottom).into_iter().rev());
                    g.fill = vec![poly];
                }
            } else {
                let mut fill = Vec::new();
                let mut run_top = Vec::new();
                let mut run_bot = Vec::new();
                let start_offset =
                    if self.closed { seg_results.iter().position(|r| matches!(r, SegFill::Cut(_))).map_or(0, |idx| (idx + 1) % nseg) } else { 0 };
                for step in 0..nseg {
                    let idx = (start_offset + step) % nseg;
                    match seg_results.get(idx) {
                        Some(SegFill::Uncut { ta, tb, ba, bb }) => {
                            if ta.dist(*tb) <= 1e-12 && ba.dist(*bb) <= 1e-12 {
                                continue;
                            }
                            if run_top.is_empty() {
                                run_top.push(*ta);
                                run_bot.push(*ba);
                            }
                            run_top.push(*tb);
                            run_bot.push(*bb);
                        }
                        Some(SegFill::Cut(slabs)) => {
                            push_uncut_run(&mut run_top, &mut run_bot, &mut fill);
                            fill.extend(slabs.iter().cloned());
                        }
                        None => {}
                    }
                }
                push_uncut_run(&mut run_top, &mut run_bot, &mut fill);
                g.fill = fill;
            }
        }
        g
    }

    /// Segments of every element piece, cap and joint.
    pub fn segments(&self) -> Vec<Segment> {
        let g = self.geometry();
        g.lines.iter().map(|(_, a, b)| Segment::Line(GLine::new(*a, *b))).chain(g.caps).collect()
    }
}

/// The parts of `[0, len]` left after taking out the `gaps` (each `(start, end)`, any order).
fn pieces(len: f64, gaps: impl Iterator<Item = (f64, f64)>) -> Vec<(f64, f64)> {
    let mut gaps: Vec<(f64, f64)> =
        gaps.filter(|(a, b)| a.is_finite() && b.is_finite()).map(|(a, b)| (a.min(b).max(0.0), a.max(b).min(len))).filter(|(a, b)| b > a).collect();
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut from = 0.0;
    for (a, b) in gaps {
        if a > from + 1e-12 {
            out.push((from, a));
        }
        from = f64::max(from, b);
    }
    if len > from + 1e-12 {
        out.push((from, len));
    }
    out
}

enum SegFill {
    Uncut { ta: Vec2, tb: Vec2, ba: Vec2, bb: Vec2 },
    Cut(Vec<Vec<Vec2>>),
}

fn push_uncut_run(run_top: &mut Vec<Vec2>, run_bot: &mut Vec<Vec2>, out: &mut Vec<Vec<Vec2>>) {
    if run_top.is_empty() && run_bot.is_empty() {
        return;
    }
    let mut poly = Vec::with_capacity(run_top.len() + run_bot.len());
    let mut push_pt = |p: Vec2| {
        if poly.last().is_none_or(|prev: &Vec2| prev.dist(p) > 1e-12) {
            poly.push(p);
        }
    };
    for &p in run_top.iter() {
        push_pt(p);
    }
    for &p in run_bot.iter().rev() {
        push_pt(p);
    }
    if poly.len() > 1 && poly.first().zip(poly.last()).is_some_and(|(a, b)| a.dist(*b) <= 1e-12) {
        poly.pop();
    }
    if poly.len() >= 3 {
        out.push(poly);
    }
    run_top.clear();
    run_bot.clear();
}

/// Clips one multiline segment's fill polygon against cuts projected onto its segment axis.
/// Returns `Some(slabs)` when at least one outer-element cut removes fill on this segment,
/// or `None` when the segment is completely uncut.
fn cut_fill_segment(cuts: &[MLineCut], top: (usize, Vec2, Vec2), bottom: (usize, Vec2, Vec2), seg_pts: (Vec2, Vec2)) -> Option<Vec<Vec<Vec2>>> {
    let ((top_e, ta, tb), (bot_e, ba, bb)) = (top, bottom);
    let (lt, lb) = (ta.dist(tb), ba.dist(bb));
    if lt <= 1e-12 && lb <= 1e-12 {
        return None;
    }
    let quad = if lt <= 1e-12 {
        vec![ta, bb, ba]
    } else if lb <= 1e-12 {
        vec![ta, tb, ba]
    } else {
        vec![ta, tb, bb, ba]
    };
    let mut seg_dir = (seg_pts.1 - seg_pts.0).normalized();
    if seg_dir == Vec2::ZERO {
        seg_dir = (tb - ta).normalized();
    }
    if seg_dir == Vec2::ZERO {
        seg_dir = (bb - ba).normalized();
    }
    if seg_dir == Vec2::ZERO {
        return None;
    }
    let proj = |q: Vec2| (q - seg_pts.0).dot(seg_dir);
    let (mut x_min, mut x_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for &v in &quad {
        let x = proj(v);
        x_min = x_min.min(x);
        x_max = x_max.max(x);
    }
    if x_max <= x_min + 1e-12 {
        return None;
    }
    let mut gaps = Vec::new();
    for (e, a, b, len) in [(top_e, ta, tb, lt), (bot_e, ba, bb, lb)] {
        if len <= 1e-12 {
            continue;
        }
        let dir = (b - a) / len;
        for c in cuts.iter().filter(|c| c.element == e && c.start.is_finite() && c.end.is_finite()) {
            let (s, t) = (c.start.min(c.end).max(0.0), c.start.max(c.end).min(len));
            if t <= s {
                continue;
            }
            let (xs, xt) = (proj(a + dir * s), proj(a + dir * t));
            let (lo, hi) = (xs.min(xt).max(x_min), xs.max(xt).min(x_max));
            if hi > lo + 1e-12 {
                gaps.push((lo, hi));
            }
        }
    }
    if gaps.is_empty() {
        return None;
    }
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut push_slab = |u0: f64, u1: f64| {
        let p = clip_half_plane(&quad, |q| proj(q) - u0);
        let p = clip_half_plane(&p, |q| u1 - proj(q));
        if p.len() >= 3 {
            out.push(p);
        }
    };
    let mut from = x_min;
    for (a, b) in gaps {
        if a > from + 1e-12 {
            push_slab(from, a);
        }
        from = from.max(b);
    }
    if x_max > from + 1e-12 {
        push_slab(from, x_max);
    }
    Some(out)
}

/// Clips a polygon to the half-plane `keep(p) >= 0.0`.
fn clip_half_plane(poly: &[Vec2], keep: impl Fn(Vec2) -> f64) -> Vec<Vec2> {
    if poly.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(poly.len() + 1);
    let n = poly.len();
    for i in 0..n {
        let (Some(&a), Some(&b)) = (poly.get(i), poly.get((i + 1) % n)) else { continue };
        let (ka, kb) = (keep(a), keep(b));
        if ka >= 0.0 {
            out.push(a);
        }
        if (ka > 0.0 && kb < 0.0) || (ka < 0.0 && kb > 0.0) {
            let denom = ka - kb;
            if denom.abs() > 0.0 {
                out.push(a + (b - a) * (ka / denom));
            }
        }
    }
    out
}

/// A half circle from `a` to `b` bulging backwards (`start`) or forwards along the multiline.
fn half_circle(a: Vec2, b: Vec2, start: bool) -> Option<Segment> {
    let r = a.dist(b) / 2.0;
    if r <= 1e-12 {
        return None;
    }
    let c = a.mid(b);
    let (sa, sb) = (c.angle_to(a), c.angle_to(b));
    // From the left element to the right one: counter-clockwise passes behind the start.
    Some(if start { Segment::Arc { arc: GArc::new(c, r, sa, sb), ccw: true } } else { Segment::Arc { arc: GArc::new(c, r, sb, sa), ccw: false } })
}

impl crate::Drawing {
    /// The multiline style named `name` (any case).
    pub fn mline_style(&self, name: &str) -> Option<&MLineStyle> {
        self.mline_styles.iter().find(|s| s.name.eq_ignore_ascii_case(name.trim()))
    }
    /// The current multiline style (CMLSTYLE), STANDARD when it is missing.
    pub fn current_mline_style(&self) -> MLineStyle {
        let name = self.header.str("CMLSTYLE", STANDARD_MLINE_STYLE);
        self.mline_style(&name).or_else(|| self.mline_style(STANDARD_MLINE_STYLE)).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The nearest usable directions found by searching from each segment, as miters did before.
    fn searched(dirs: &[Vec2]) -> (Vec<Vec2>, Vec<Vec2>) {
        let n = dirs.len();
        let ahead = (0..n).map(|i| (0..n).filter_map(|k| dirs.get((i + k) % n).copied()).find(|d| *d != Vec2::ZERO).unwrap_or(Vec2::X));
        let behind = (0..n).map(|i| (0..n).filter_map(|k| dirs.get((i + n - k) % n).copied()).find(|d| *d != Vec2::ZERO).unwrap_or(Vec2::X));
        (ahead.collect(), behind.collect())
    }

    #[test]
    fn usable_directions_match_a_search_from_each_segment() {
        let (z, a, b, c) = (Vec2::ZERO, Vec2::Y, -Vec2::X, Vec2::new(0.6, 0.8));
        for dirs in [
            vec![],
            vec![z],
            vec![a],
            vec![z, z, z],
            vec![a, z, z, b],
            vec![z, a, z, b, z],
            vec![z, z, c],
            vec![c, z, z],
            vec![a, b, c],
            vec![z, a, z, z, b, c, z],
        ] {
            assert_eq!(usable_directions(&dirs), searched(&dirs), "{dirs:?}");
        }
    }

    #[test]
    fn coincident_vertices_at_a_corner_take_the_corner_miter() {
        // Every vertex of a run on one point mitres between the segment before the run and the one after.
        let style = MLineStyle::default();
        let corner = MLine::new(&style, &[Vec2::ZERO, Vec2::Y, Vec2::new(-1.0, 1.0)], false, MLineJust::Zero, 1.0);
        let pts = [Vec2::ZERO, Vec2::Y, Vec2::Y, Vec2::Y, Vec2::new(-1.0, 1.0)];
        let run = MLine::new(&style, &pts, false, MLineJust::Zero, 1.0);
        let (expected, got) = (corner.miters(), run.miters());
        assert_eq!(got.get(1..4), Some(&[expected[1]; 3][..]));
        assert_eq!((got.first(), got.last()), (expected.first(), expected.last()));
    }

    #[test]
    fn a_long_run_of_coincident_vertices_takes_linear_time() {
        // 200 000 vertices on one point but the last: the miters must not search the run once per
        // vertex (quadratic, minutes) to find the one usable direction.
        let mut pts = vec![Vec2::ZERO; 200_000];
        pts.push(Vec2::new(1.0, 0.0));
        let m = MLine::new(&MLineStyle::default(), &pts, false, MLineJust::Zero, 1.0);
        let t = std::time::Instant::now();
        let miters = m.miters();
        assert_eq!(miters.len(), pts.len());
        assert!(miters.iter().all(|v| v.is_finite()));
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
    }

    /// Whether the even-odd region `loops` covers `p`.
    fn covers(loops: &[Vec<Vec2>], p: Vec2) -> bool {
        loops.iter().filter(|l| cadcraft_geom::point_in_polygon(l, p)).count() % 2 == 1
    }

    #[test]
    fn a_cut_takes_the_fill_out_with_it() {
        let style = MLineStyle {
            fill: Some(Color::Index(7)),
            elements: vec![MLineElement { offset: 1.0, ..Default::default() }, MLineElement { offset: -1.0, ..Default::default() }],
            ..Default::default()
        };
        let mut m = MLine::new(&style, &[Vec2::ZERO, Vec2::new(10.0, 0.0)], false, MLineJust::Zero, 1.0);
        for e in 0..2 {
            m.vertices[0].cuts.push(MLineCut { element: e, start: 4.0, end: 6.0 });
        }
        let g = m.geometry();
        assert!(!g.fill.is_empty());
        assert!(!covers(&g.fill, Vec2::new(5.0, 0.0)), "the fill runs through the cut");
        assert!(covers(&g.fill, Vec2::new(2.0, 0.0)), "the fill is left before the cut");

        // Without the cut the same multiline is filled right across.
        m.vertices[0].cuts.clear();
        assert!(covers(&m.geometry().fill, Vec2::new(5.0, 0.0)));
    }

    #[test]
    fn a_cut_keeps_the_fill_of_a_collapsed_side() {
        // A sharp bend: the inner element of the first segment collapses to a point, so the band
        // there is a triangle. A cut on the second segment must not remove it.
        let style = MLineStyle {
            fill: Some(Color::Index(7)),
            elements: vec![MLineElement { offset: 1.0, ..Default::default() }, MLineElement { offset: -1.0, ..Default::default() }],
            ..Default::default()
        };
        let mut m = MLine::new(&style, &[Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(1.0, 5.0)], false, MLineJust::Zero, 1.0);
        // Cut both outer elements of the second segment across y = 2..3 (top starts at y = 1 so
        // distance 1..2; bottom starts at y = -1 so distance 3..4).
        m.vertices[1].cuts.push(MLineCut { element: 0, start: 1.0, end: 2.0 });
        m.vertices[1].cuts.push(MLineCut { element: 1, start: 3.0, end: 4.0 });
        let g = m.geometry();
        assert!(!g.fill.is_empty());
        assert!(covers(&g.fill, Vec2::new(0.5, -0.5)), "the collapsed side's triangle is filled");
        assert!(covers(&g.fill, Vec2::new(1.0, 1.75)), "the second segment is filled before the cut");
        assert!(!covers(&g.fill, Vec2::new(1.0, 2.5)), "the cut leaves no fill");
        assert!(covers(&g.fill, Vec2::new(1.0, 3.5)), "the second segment is filled after the cut");
    }

    #[test]
    fn a_cut_on_a_mitered_segment_lines_up_with_the_element_lines() {
        let style = MLineStyle {
            fill: Some(Color::Index(7)),
            elements: vec![MLineElement { offset: 1.0, ..Default::default() }, MLineElement { offset: -1.0, ..Default::default() }],
            ..Default::default()
        };
        // L-bend: segment 0 upper side is x = 0..9 (len 9), lower side is x = 0..11 (len 11).
        // Cut All across x = 4..6 stores distance 4..6 on both elements.
        let mut open = MLine::new(&style, &[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0)], false, MLineJust::Zero, 1.0);
        for e in 0..2 {
            open.vertices[0].cuts.push(MLineCut { element: e, start: 4.0, end: 6.0 });
        }
        let g = open.geometry();
        assert!(covers(&g.fill, Vec2::new(3.5, 0.0)));
        assert!(covers(&g.fill, Vec2::new(3.8, 0.0)), "filled right up to the x=4 cut");
        assert!(!covers(&g.fill, Vec2::new(4.5, 0.0)), "cut removes fill at x=4.5");
        assert!(!covers(&g.fill, Vec2::new(5.5, 0.0)), "cut removes fill at x=5.5");
        assert!(covers(&g.fill, Vec2::new(6.2, 0.0)), "filled immediately after the x=6 cut");
        assert!(covers(&g.fill, Vec2::new(6.5, 0.0)));
        assert!(covers(&g.fill, Vec2::new(7.0, 0.0)));
        assert!(covers(&g.fill, Vec2::new(9.5, -0.5)), "miter corner after the cut stays filled");

        // Closed square: segment 0 top runs x = 1..9 (cut x = 4..6 => distance 3..5) and bottom
        // runs x = -1..11 (cut x = 4..6 => distance 5..7).
        let mut closed =
            MLine::new(&style, &[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)], true, MLineJust::Zero, 1.0);
        closed.vertices[0].cuts.push(MLineCut { element: 0, start: 3.0, end: 5.0 });
        closed.vertices[0].cuts.push(MLineCut { element: 1, start: 5.0, end: 7.0 });
        let cg = closed.geometry();
        assert!(covers(&cg.fill, Vec2::new(3.8, 0.0)));
        assert!(!covers(&cg.fill, Vec2::new(5.0, 0.0)));
        assert!(covers(&cg.fill, Vec2::new(6.2, 0.0)));
    }

    #[test]
    fn contiguous_uncut_segments_merge_into_one_fill_loop() {
        let style = MLineStyle {
            fill: Some(Color::Index(7)),
            elements: vec![MLineElement { offset: 1.0, ..Default::default() }, MLineElement { offset: -1.0, ..Default::default() }],
            ..Default::default()
        };
        // 10-segment open staircase with 1 cut in segment 5 -> 4 fill polys max (2 runs + 2 slabs).
        let open_pts: Vec<Vec2> = (0..=10).map(|i| Vec2::new(i as f64 * 10.0, if i % 2 == 0 { 0.0 } else { 4.0 })).collect();
        let mut open = MLine::new(&style, &open_pts, false, MLineJust::Zero, 1.0);
        open.vertices[5].cuts.push(MLineCut { element: 0, start: 2.0, end: 4.0 });
        let og = open.geometry();
        assert!(og.fill.len() <= 4, "expected merged uncut runs, got {} loops", og.fill.len());
        assert!(covers(&og.fill, Vec2::new(25.0, 2.0)));
        assert!(!covers(&og.fill, Vec2::new(52.8, 2.8)));
        assert!(covers(&og.fill, Vec2::new(85.0, 2.0)));

        // 10-segment closed decagon with 1 cut in segment 5 -> 3 fill polys max (1 merged run + 2 slabs).
        let closed_pts: Vec<Vec2> = (0..10)
            .map(|i| {
                let a = std::f64::consts::TAU * (i as f64) / 10.0;
                Vec2::new(20.0 * a.cos(), 20.0 * a.sin())
            })
            .collect();
        let mut closed = MLine::new(&style, &closed_pts, true, MLineJust::Zero, 1.0);
        let seg5_mid = closed_pts[5].mid(closed_pts[6]);
        let seg5_len = closed_pts[5].dist(closed_pts[6]);
        let half_len = seg5_len * 0.5;
        closed.vertices[5].cuts.push(MLineCut { element: 0, start: half_len - 1.5, end: half_len + 1.5 });
        let cg = closed.geometry();
        assert!(cg.fill.len() <= 3, "expected 1 wrapped uncut run + slabs, got {} loops", cg.fill.len());
        assert!(!covers(&cg.fill, seg5_mid), "cut opening removes fill at seg5 midpoint");
        assert!(covers(&cg.fill, closed_pts[0].mid(closed_pts[1])), "uncut wrap across vertex 0 remains filled");
    }
}
