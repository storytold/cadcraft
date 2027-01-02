use std::collections::{HashMap, HashSet};

use cadcraft_constraints as cs;
use cadcraft_doc::{Constraint, Drawing, Group};

use super::{
    Accept, Chain, Entity, EntityKind, Handle, Input, Interactive, Line, LwPolyline, MAX_GEN, PolyVertex, Prompt, Result, Segment, SelOutcome,
    SelectPhase, Session, Spline, Step, Value, Vec2, Vec3, as_lwpoly, bad, bool_or, curves, f64_or, f64_req, json, line, line_line_infinite, number,
    other, pedit_vertex, point_req, polyline_of, set_kind, set_polyline, str_param, targets,
};
use crate::cmd::modify::Erased;
use crate::cmd::own_undo::{REFUSED, Watch};

/// Fit curve: a tangent-continuous pair of arcs (biarc) per segment through every vertex,
/// following the tangent directions given per vertex (Edit vertex Tangent).
pub(crate) fn fit_vertices(vs: &[PolyVertex], closed: bool, tans: &[Option<Vec2>]) -> Vec<PolyVertex> {
    let pts: Vec<Vec2> = vs.iter().map(|v| v.p).collect();
    let n = pts.len();
    if n < 3 {
        return vs.iter().map(|v| PolyVertex { bulge: 0.0, ..*v }).collect();
    }
    let at = |i: usize| pts.get(i).copied().unwrap_or_default();
    let tangent = |i: usize| -> Vec2 {
        let (prev, next) = if closed {
            (at((i + n - 1) % n), at((i + 1) % n))
        } else if i == 0 {
            (at(0), at(1))
        } else if i + 1 == n {
            (at(n - 2), at(n - 1))
        } else {
            (at(i - 1), at(i + 1))
        };
        let t = (next - prev).normalized();
        if t == Vec2::ZERO { Vec2::X } else { t }
    };
    // Open ends: mirror the neighbouring tangent across the chord for a natural end.
    let tan_at = |i: usize| -> Vec2 {
        if let Some(Some(t)) = tans.get(i) {
            return *t;
        }
        if closed || (i != 0 && i + 1 != n) {
            return tangent(i);
        }
        let (a, b, tb) = if i == 0 { (at(0), at(1), tangent(1)) } else { (at(n - 1), at(n - 2), -tangent(n - 2)) };
        let c = (b - a).normalized();
        let m = c * (2.0 * tb.dot(c)) - tb;
        let m = if i == 0 { m } else { -m };
        if m.len() < 1e-12 { c } else { m.normalized() }
    };
    let count = if closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(count * 2 + 1);
    for i in 0..count {
        let p0 = at(i);
        let p1 = at((i + 1) % n);
        let t0 = tan_at(i);
        let t1 = tan_at((i + 1) % n);
        let v = p1 - p0;
        let tsum = t0 + t1;
        let denom = 2.0 * (1.0 - t0.dot(t1));
        let d = if denom.abs() < 1e-12 {
            let vt = v.dot(t1);
            if vt.abs() < 1e-12 { v.len() / 2.0 } else { v.len2() / (4.0 * vt) }
        } else {
            let vt = v.dot(tsum);
            (-vt + (vt * vt + denom * v.len2()).max(0.0).sqrt()) / denom
        };
        let pm = (p0 + t0 * d + p1 - t1 * d) / 2.0;
        let b1 = curves::bulge_from_tangent(p0, pm, t0);
        let b2 = -curves::bulge_from_tangent(p1, pm, -t1);
        let w = vs.get(i).copied().unwrap_or_default();
        out.push(PolyVertex { p: p0, bulge: if b1.is_finite() { b1 } else { 0.0 }, start_width: w.start_width, end_width: w.end_width });
        out.push(PolyVertex { p: pm, bulge: if b2.is_finite() { b2 } else { 0.0 }, start_width: w.end_width, end_width: w.end_width });
    }
    if !closed {
        out.push(PolyVertex::new(at(n - 1)));
    }
    out
}

/// Spline curve: a cubic B-spline with the vertices as its frame (control points).
pub(crate) fn spline_vertices(pl: &LwPolyline, segs: usize) -> Vec<PolyVertex> {
    let vs = &pl.vertices;
    let pts: Vec<Vec2> = vs.iter().map(|v| v.p).collect();
    let n = pts.len();
    if n < 3 {
        return vs.to_vec();
    }
    let segs = segs.clamp(1, 64).min((MAX_GEN / n).max(1));
    let mut out: Vec<Vec2> = Vec::new();
    if pl.closed {
        // Uniform periodic cubic B-spline.
        let at = |i: usize| pts.get(i % n).copied().unwrap_or_default();
        for i in 0..n {
            let (p0, p1, p2, p3) = (at(i + n - 1), at(i), at(i + 1), at(i + 2));
            for k in 0..segs {
                let t = k as f64 / segs as f64;
                let (t2, t3) = (t * t, t * t * t);
                let b0 = (1.0 - t).powi(3) / 6.0;
                let b1 = (3.0 * t3 - 6.0 * t2 + 4.0) / 6.0;
                let b2 = (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) / 6.0;
                let b3 = t3 / 6.0;
                out.push(p0 * b0 + p1 * b1 + p2 * b2 + p3 * b3);
            }
        }
    } else {
        let sp = Spline::from_control(pts.clone(), 3);
        let (lo, hi) = sp.domain();
        let m = (segs * (n - 1)).min(MAX_GEN);
        for k in 0..=m {
            out.push(sp.eval(lo + (hi - lo) * k as f64 / m as f64));
        }
    }
    let mut vertices: Vec<_> = out.into_iter().map(PolyVertex::new).collect();
    if !pl.closed && pl.const_width <= 0.0 {
        // Widths belong to outgoing segments. The final endpoint uses the end of the last drawn segment.
        let start = vs[0].start_width.max(0.0);
        let end = vs[n - 2].end_width.max(0.0);
        if start.is_finite() && end.is_finite() && (start > 0.0 || end > 0.0) {
            taper_spline_widths(&mut vertices, start, end);
        }
    }
    vertices
}

/// Taper over the sampled curve's length and match widths at each shared segment endpoint.
fn taper_spline_widths(vertices: &mut [PolyVertex], start: f64, end: f64) {
    let segments = vertices.len().saturating_sub(1);
    let length: f64 = vertices.windows(2).map(|pair| pair[0].p.dist(pair[1].p)).sum();
    let has_length = length > 0.0 && length.is_finite();
    let mut travelled = 0.0;
    let mut width = start;
    for i in 0..segments {
        travelled += vertices[i].p.dist(vertices[i + 1].p);
        let next = if i + 1 == segments {
            end
        } else {
            let t = if has_length { travelled / length } else { (i + 1) as f64 / segments as f64 };
            start + (end - start) * t
        };
        vertices[i].start_width = width;
        vertices[i].end_width = next;
        width = next;
    }
}

/// Only another object in the edited curve's space can be a Join partner.
pub(super) fn join_partners(d: &Drawing, h: Handle, picked: &[Handle]) -> Vec<Handle> {
    let store = d.space_of(h).and_then(|space| d.space(&space));
    picked.iter().copied().filter(|o| *o != h && store.is_some_and(|s| s.contains(*o))).collect()
}

/// A selection from another tab alone still gets the space error: a set given at a Join prompt, or
/// the current selection SPLINEDIT's JSON Join takes without `handles2`.
pub(super) fn join_selection(d: &Drawing, h: Handle, picked: &[Handle]) -> Result<Vec<Handle>> {
    let partners = join_partners(d, h, picked);
    if partners.is_empty() {
        crate::cmd::modify::check_join_space(d, std::iter::once(&h).chain(picked))?;
    }
    Ok(partners)
}

/// Join connected lines/arcs/open polylines onto the ends of polyline `h` (kept in place).
///
/// As AutoCAD 2024 joins (measured), none facing the other way: an arc or a polyline whose normal
/// points down Z where the polyline's points up, or the other way round; a line counts as facing
/// up. Multiple's Join (`same_height` false) takes them at any height (lines at Z 5 and Z 0 join).
///
/// PEDIT's own Join takes only objects in one plane with the polyline: the plane the polyline and
/// every line picked share, when they share one, else the polyline's own. So a sloped line joins
/// only when the polyline and all the lines picked lie in one plane (a vertical one for a sloped
/// line continuing a straight polyline in plan), and then no arc or polyline joins, as those lie
/// flat; otherwise only objects at the polyline's height join (a line, arc or polyline at Z 0
/// stays off one at Z 5). Ends meet within `fuzz` in plan and within 1e-6 in height, which `fuzz`
/// doesn't widen. After a sloped line the chain's end is at the line's far end, so the next object
/// meets it there; AutoCAD's polyline then lies in the lines' plane, CADCraft's keeps the source's
/// elevation and runs through the objects' points seen from above.
///
/// With a fuzz, `kind` says how two objects are joined across a gap.
///
/// Returns the objects that went into the polyline.
pub(crate) fn pedit_join(s: &mut Session, h: Handle, others: &[Handle], fuzz: f64, kind: JoinType, same_height: bool) -> Result<Erased> {
    let e = curves::entity(s, h)?;
    let mut base = as_lwpoly(&e.kind).ok_or_else(|| other("Select a polyline."))?;
    if base.closed {
        return Err(other("Cannot join to a closed polyline."));
    }
    let mut chain = Chain::of(&EntityKind::LwPolyline(base.clone())).unwrap_or_default();
    let tol = fuzz.max(1e-6);
    // Two ends meet in plan within the fuzz distance and, for PEDIT's own Join, at the same height
    // ([`curves::ends_meet`]); which way an object faces and its end heights are
    // [`curves::faces_down`] and [`curves::end_heights`].
    let at = |p: Vec2, ph: f64, q: Vec2, qh: f64| curves::ends_meet((p, ph), (q, qh), tol, same_height.then_some(1e-6));
    let picked: Vec<(Handle, Entity)> = others.iter().filter(|o| **o != h).filter_map(|o| Some((*o, (**s.try_doc()?.entity(*o)?).clone()))).collect();
    // The plane PEDIT's own Join works in (AutoCAD 2024, measured): the polyline's points, with a
    // point off the chord of an arc segment, which lies flat, and the ends of every line picked.
    let z0 = curves::end_heights(&e).0;
    let mut pts: Vec<Vec3> = base.vertices.iter().map(|v| Vec3::new(v.p.x, v.p.y, z0)).collect();
    if let Some(w) = base.vertices.windows(2).find(|w| w[0].bulge.abs() > 1e-12) {
        let (a, b) = (w[0].p, w[1].p);
        let off = (a + b) * 0.5 + Vec2::new(a.y - b.y, b.x - a.x);
        pts.push(Vec3::new(off.x, off.y, z0));
    }
    let lines: Vec<(Vec3, Vec3)> =
        picked.iter().filter_map(|(_, oe)| if let EntityKind::Line(l) = &oe.kind { Some((l.a, l.b)) } else { None }).collect();
    pts.extend(lines.iter().flat_map(|(a, b)| [*a, *b]));
    let shared = coplanar(&pts);
    // That plane is the polyline's own, flat, when every line is at its height.
    let level = lines.iter().all(|(a, b)| (a.z - z0).abs() < 1e-6 && (b.z - z0).abs() < 1e-6);
    let mut pool: Vec<(Handle, Chain, (f64, f64))> = Vec::new();
    for (o, oe) in &picked {
        if curves::faces_down(oe) != curves::faces_down(&e) {
            continue;
        }
        let line = matches!(oe.kind, EntityKind::Line(_));
        let (ah, bh) = curves::end_heights(oe);
        // A sloped line lies in no flat plane, and an arc or a polyline in no other.
        let off_plane = if shared && !level { !line } else { (ah - bh).abs() >= 1e-6 };
        if same_height && off_plane {
            continue;
        }
        let ok = line || matches!(&oe.kind, EntityKind::Arc(_)) || matches!(&oe.kind, EntityKind::LwPolyline(p) if !p.closed);
        if ok && let Some(c) = Chain::of(&oe.kind) {
            pool.push((*o, c, (ah, bh)));
        }
    }
    let (mut st_h, mut en_h) = curves::end_heights(&e);
    let mut joined = Vec::new();
    // The segments of the chain that start where two objects were joined.
    let mut joints: Vec<usize> = Vec::new();
    while let (Some(st), Some(en)) = (chain.start(), chain.end()) {
        let meets = |c: &Chain, (ah, bh): (f64, f64)| {
            c.start().zip(c.end()).is_some_and(|(a, b)| at(a, ah, en, en_h) || at(b, bh, en, en_h) || at(a, ah, st, st_h) || at(b, bh, st, st_h))
        };
        let Some(i) = pool.iter().position(|(_, c, z)| meets(c, *z)) else {
            break;
        };
        let (oh, c, (ah, bh)) = pool.remove(i);
        let (Some(a), Some(b)) = (c.start(), c.end()) else { continue };
        // An object short enough for both its ends to be within the requested fuzz of the same end
        // of the chain goes on by the nearer one, not by whichever way it was drawn. Ends that meet
        // only within the 1e-6 floor (always so with no fuzz) go on as drawn, as before.
        let nearer = |drawn: Vec2, other: Vec2, end: Vec2| fuzz > 0.0 && drawn.dist(end) <= fuzz && other.dist(end) < drawn.dist(end);
        let (before, added) = (chain.segs.len(), c.segs.len());
        let (a_en, b_en, a_st, b_st) = (at(a, ah, en, en_h), at(b, bh, en, en_h), at(a, ah, st, st_h), at(b, bh, st, st_h));
        if a_en && !(b_en && nearer(a, b, en)) {
            chain.segs.extend(c.segs);
            en_h = bh;
        } else if b_en {
            chain.segs.extend(c.reversed().segs);
            en_h = ah;
        } else if b_st && !(a_st && nearer(b, a, st)) {
            let mut v = c.segs;
            v.extend(chain.segs);
            chain.segs = v;
            st_h = ah;
        } else {
            let mut v = c.reversed().segs;
            v.extend(chain.segs);
            chain.segs = v;
            st_h = bh;
        }
        if a_en || b_en {
            joints.push(before);
        } else {
            joints.iter_mut().for_each(|j| *j += added);
            joints.push(added);
        }
        joined.push(oh);
    }
    if joined.is_empty() {
        return Ok(Erased::default());
    }
    chain.closed = chain.start().zip(chain.end()).is_some_and(|(a, b)| at(a, st_h, b, en_h)) && chain.segs.len() > 1;
    // The requested fuzz, not `tol`: below 1e-6 no end moves further than ten of it.
    if fuzz > 0.0 {
        if kind == JoinType::Both {
            trim_overlaps(&mut chain, fuzz);
        }
        if kind != JoinType::Add {
            meet_lines_at_corners(&mut chain, fuzz, kind);
        }
        if kind != JoinType::Extend {
            bridge_gaps(&mut chain, &joints);
        }
    }
    // The dimensions on the arcs of the polyline and of those that go into it.
    let (was, taken) = (base.clone(), polylines(s, &joined));
    base.vertices = chain.vertices();
    base.closed = chain.closed;
    let d = s.doc_mut()?;
    d.modify_entity(h, |e| e.kind = EntityKind::LwPolyline(base))?;
    crate::assoc::follow_arcs(d, &was, &[h]);
    crate::assoc::follow_join(d, &taken, h);
    Ok(Erased::take(d, &joined))
}

/// How Join closes a gap that a fuzz distance bridges (Autodesk's help, PEDIT, 2D polyline,
/// Jointype).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum JoinType {
    /// Two lines are extended or trimmed to their corner ([`meet_lines_at_corners`]); across any
    /// other gap the segment before it runs on to the next one's start.
    #[default]
    Extend,
    /// A straight segment between the two ends, which stay where they are.
    Add,
    /// Extend where two lines have a corner, Add across every other gap.
    Both,
}

impl JoinType {
    pub(super) const NAMES: [&str; 3] = ["Extend", "Add", "Both"];

    /// The join type called `name`, or by its first letter.
    pub(super) fn named(name: &str) -> Option<JoinType> {
        match name.trim().to_ascii_lowercase().as_str() {
            "extend" | "e" => Some(JoinType::Extend),
            "add" | "a" => Some(JoinType::Add),
            "both" | "b" => Some(JoinType::Both),
            _ => None,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            JoinType::Extend => "Extend",
            JoinType::Add => "Add",
            JoinType::Both => "Both",
        }
    }
}

/// Put a straight segment across every gap left in `chain` before the segments `joints`, where two
/// objects were joined, and where it closes, so each segment keeps its own ends. Ends within 1e-6
/// meet with no fuzz at all, so they are no gap. Inside an object there is none either: a nearly
/// flat arc of a polyline only rounds its end by more than that.
fn bridge_gaps(chain: &mut Chain, joints: &[usize]) {
    let first = chain.start().filter(|_| chain.closed);
    let mut segs: Vec<Segment> = Vec::with_capacity(chain.segs.len());
    let mut joint = vec![false; chain.segs.len()];
    for j in joints {
        if let Some(at) = joint.get_mut(*j) {
            *at = true;
        }
    }
    for (seg, joint) in std::mem::take(&mut chain.segs).into_iter().zip(joint) {
        if joint {
            add_across(&mut segs, seg.start());
        }
        segs.push(seg);
    }
    if let Some(start) = first {
        add_across(&mut segs, start);
    }
    chain.segs = segs;
}

/// End `segs` with a line to `next` when its last segment stops short of it.
fn add_across(segs: &mut Vec<Segment>, next: Vec2) {
    if let Some(end) = segs.last().map(Segment::end).filter(|end| end.dist(next) > 1e-6) {
        segs.push(Segment::Line(Line::new(end, next)));
    }
}

/// How far, in fuzz distances, an end may move to the crossing in [`meet_lines_at_corners`]. Two
/// ends within the fuzz of each other are at most fuzz / sin(angle) from where their lines cross,
/// so every corner at least asin(1/10), about 5.7 degrees, away from parallel meets at its
/// crossing unless a line is too short to reach it without turning round; lines nearer parallel
/// meet there only when the crossing is within reach.
///
/// A safety bound chosen here, not AutoCAD's: its help states no limit.
const CORNER_REACH: f64 = 10.0;

/// The shortest part of a line, as a fraction of its length, that [`meet_lines_at_corners`] leaves
/// it: a corner at or within rounding of a line's far end (its neighbour running exactly through
/// that end) would leave it of no length, and which side the rounding falls on would depend on
/// which way the chain runs, so such a line keeps its ends.
const SHORTEST: f64 = 1e-9;

/// Two lines in a row whose ends a fuzz distance bridged (#3784) meet where they cross, so each
/// keeps its direction and its far end. Autodesk's help describes the Extend join type as joining
/// "by extending or trimming the segments to the nearest endpoints" (PEDIT, 2D polyline, Jointype:
/// <https://help.autodesk.com/cloudhelp/2026/ENU/AutoCAD-LT/files/GUID-648BDC21-E835-478F-A318-9D201479998D.htm>);
/// it doesn't say which join type is the default, nor where the corner lands. Meeting at the
/// crossing is what #3784 asks for (a fillet of radius 0). Only when their ends are within `fuzz`
/// of each other, neither moves further than [`CORNER_REACH`] times `fuzz` and neither line turns
/// round; any other gap (an arc, parallel or nearly parallel lines, a line too short) stays as
/// before, the polyline running on to the next segment's start.
///
/// Every corner is worked out from the lines as joined, so none depends on which was met first. A
/// line whose two corners would pass each other or meet (a line shorter than its neighbours' trims),
/// or whose one corner would pass the neighbour's end across its other gap, keeps both its ends, and
/// its neighbours run to them at its corners, so it neither turns round nor depends on which way the
/// chain runs. A neighbour that runs to such an end is tested again from there, until every line is
/// drawn its own way; two lines in a row that both keep their ends are joined by a segment across
/// the gap, as the polyline runs from each segment's start to the next one's and would otherwise
/// drop the first line's end (#4151 review).
///
/// With the join type Both, the gaps left over get a segment ([`bridge_gaps`]), so a side of a line
/// without a corner keeps its end and a line that keeps its ends moves no neighbour. Lines along
/// one line have been trimmed before ([`trim_overlaps`]).
pub(super) fn meet_lines_at_corners(chain: &mut Chain, fuzz: f64, kind: JoinType) {
    let both = kind == JoinType::Both;
    let n = chain.segs.len();
    let pairs = if chain.closed { n } else { n.saturating_sub(1) };
    let line = |k: usize| if let Some(Segment::Line(l)) = chain.segs.get(k) { Some(*l) } else { None };
    // Corner i joins segment i to the next: where the two lines meet, if they do.
    let corners: Vec<Option<Vec2>> = (0..pairs)
        .map(|i| {
            let (a, b) = (line(i)?, line((i + 1) % n)?);
            if a.b == b.a || a.b.dist(b.a) > fuzz {
                return None;
            }
            crossing(a, b).filter(|x| meet_at(a, b, *x, fuzz))
        })
        .collect();
    let corner = |i: usize| corners.get(i).copied().flatten();
    let kept = |whole: &[bool], k: usize| whole.get(k).copied().unwrap_or(false);
    // Where the lines at corner i end and start, given the lines that keep both ends: at the
    // crossing; at the end of the one that keeps it, the other running to it; or, both keeping
    // theirs, each at its own, a segment across the gap joining them.
    let meeting = |whole: &[bool], i: usize| -> Option<(Vec2, Vec2)> {
        let (j, x) = ((i + 1) % n, corner(i)?);
        let (a, b) = (line(i)?, line(j)?);
        Some(match (kept(whole, i), kept(whole, j)) {
            (false, false) => (x, x),
            _ if both => (a.b, b.a),
            (true, false) => (a.b, a.b),
            (false, true) => (b.a, b.a),
            (true, true) => (a.b, b.a),
        })
    };
    // Whether line k, its ends where `meeting` puts them, would be drawn running back or of no
    // length. The polyline runs from each segment's start to the next segment's start, so on a side
    // with no corner it runs on to the next segment's start, or, with the chain the other way
    // round, comes from the previous segment's end: both are tested, so the line keeps its ends
    // whichever way the chain runs.
    let turns = |whole: &[bool], k: usize| {
        let Some(l) = line(k) else { return false };
        let (has_before, has_after) = (k > 0 || chain.closed, k + 1 < n || chain.closed);
        let before = if has_before { meeting(whole, (k + n - 1) % n).map(|m| m.1) } else { None };
        let after = if has_after { meeting(whole, k).map(|m| m.0) } else { None };
        if before.is_none() && after.is_none() {
            return false;
        }
        let neighbour = |has: bool, i: usize| if has && !both { chain.segs.get(i) } else { None };
        let on = after.or_else(|| neighbour(has_after, (k + 1) % n).map(Segment::start)).unwrap_or(l.b);
        let from = before.or_else(|| neighbour(has_before, (k + n - 1) % n).map(Segment::end)).unwrap_or(l.a);
        [(before.unwrap_or(l.a), on), (from, after.unwrap_or(l.b))].iter().any(|(p, q)| (*q - *p).dot(l.b - l.a) <= SHORTEST * (l.b - l.a).len2())
    };
    // The lines that keep both ends: meeting their corners would leave them running back or of no
    // length. A line that keeps its ends moves its neighbour's end there, so the others are tested
    // again with it, all at once so the order does not count, until none changes (#4151 review).
    let mut whole = vec![false; n];
    loop {
        let more: Vec<usize> = (0..n).filter(|k| !kept(&whole, *k) && turns(&whole, *k)).collect();
        if more.is_empty() {
            break;
        }
        for k in more {
            if let Some(w) = whole.get_mut(k) {
                *w = true;
            }
        }
    }
    // Only a corner moves ends; two lines that both keep theirs get a segment across the gap, so
    // the polyline, which runs from each segment's start to the next one's, keeps both.
    let joins: Vec<(usize, Vec2, Vec2)> = (0..pairs).filter_map(|i| meeting(&whole, i).map(|(p, q)| (i, p, q))).collect();
    let mut bridges = Vec::new();
    for (i, p, q) in joins {
        if let Some(Segment::Line(l)) = chain.segs.get_mut(i) {
            l.b = p;
        }
        if let Some(Segment::Line(l)) = chain.segs.get_mut((i + 1) % n) {
            l.a = q;
        }
        if p != q && !both {
            bridges.push((i, p, q));
        }
    }
    for (i, p, q) in bridges.into_iter().rev() {
        chain.segs.insert(i + 1, Segment::Line(Line::new(p, q)));
    }
}

/// Whether `b`, starting within `fuzz` of `a`'s end, can meet it at `x`: neither end moves further
/// than [`CORNER_REACH`] allows, and each stays on its own side of the line's far end.
fn meet_at(a: Line, b: Line, x: Vec2, fuzz: f64) -> bool {
    let keeps = |far: Vec2, near: Vec2| near.dist(x) <= CORNER_REACH * fuzz && (near - far).dot(x - far) > SHORTEST * (near - far).len2();
    keeps(a.a, a.b) && keeps(b.b, b.a)
}

/// Make two lines in a row along one line meet at an end of one of them, so that no segment has to
/// run back across their overlap. The lines of a run are taken one after the other, each as the one
/// before left it, so none is turned round. Whichever way the chain runs they are taken the same
/// way, to the right (or up), meeting at the first end that will do, which leaves the most of the
/// lines after it.
fn trim_overlaps(chain: &mut Chain, fuzz: f64) {
    let n = chain.segs.len();
    // The two lines at the gap after segment i, and whether they run to the right.
    let pair = |segs: &[Segment], i: usize| {
        let (Some(Segment::Line(a)), Some(Segment::Line(b))) = (segs.get(i).copied(), segs.get((i + 1) % n).copied()) else { return None };
        let along = (a.b - a.a) + (b.b - b.a);
        along_one_line(a, b).then_some((a, b, along, along.x > 0.0 || (along.x == 0.0 && along.y > 0.0)))
    };
    // An open chain starts after its last segment; a closed one after a corner, so that no run of
    // lines is cut in two. One all along one line has no corner: the gap left out is the one that
    // closes it, back over the whole run.
    let corner = (0..n).find(|i| pair(&chain.segs, *i).is_none()).filter(|_| chain.closed);
    let last = corner.unwrap_or(n.saturating_sub(1));
    let gaps: Vec<usize> = (1..n).map(|k| (last + k) % n).collect();
    for (i, right) in gaps.iter().map(|i| (*i, true)).chain(gaps.iter().rev().map(|i| (*i, false))) {
        let Some((a, b, along, _)) = pair(&chain.segs, i).filter(|p| p.3 == right) else { continue };
        if a.b == b.a || a.b.dist(b.a) > fuzz {
            continue;
        }
        let ends = if (along.dot(b.a - a.b) > 0.0) == right { [a.b, b.a] } else { [b.a, a.b] };
        let Some(x) = ends.into_iter().find(|x| meet_at(a, b, *x, fuzz)) else { continue };
        if let Some(seg) = chain.segs.get_mut(i) {
            *seg = Segment::Line(Line::new(a.a, x));
        }
        if let Some(seg) = chain.segs.get_mut((i + 1) % n) {
            *seg = Segment::Line(Line::new(x, b.b));
        }
    }
}

/// Whether `a` and `b` lie along one line and run the same way.
fn along_one_line(a: Line, b: Line) -> bool {
    let holds = |l: Line, m: Line| {
        let along = (l.b - l.a).normalized();
        [m.a, m.b].iter().all(|p| along.cross(*p - l.a).abs() <= 1e-6)
    };
    holds(a, b) && holds(b, a) && (a.b - a.a).dot(b.b - b.a) > 0.0
}

/// Where the lines through `a` and `b` cross, worked out from their points taken in one order
/// whichever way each runs and whichever comes first, so a chain and the same chain the other way
/// round get the same point to the last bit (for nearly parallel lines the two orders can round
/// apart visibly, by 0.002 in one generated chain).
pub(super) fn crossing(a: Line, b: Line) -> Option<Vec2> {
    let before = |p: Vec2, q: Vec2| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)).is_le();
    let sorted = |l: Line| if before(l.a, l.b) { (l.a, l.b) } else { (l.b, l.a) };
    let ((p1, p2), (q1, q2)) = (sorted(a), sorted(b));
    let first = p1.x.total_cmp(&q1.x).then(p1.y.total_cmp(&q1.y)).then(p2.x.total_cmp(&q2.x)).then(p2.y.total_cmp(&q2.y)).is_le();
    let (x, _, _) = if first { line_line_infinite(p1, p2, q1, q2) } else { line_line_infinite(q1, q2, p1, p2) }?;
    Some(x)
}

/// Whether the points `pts` lie in one plane, to within 1e-6 (points in a line always do).
fn coplanar(pts: &[Vec3]) -> bool {
    let Some(&p0) = pts.first() else { return true };
    let far = |a: &&Vec3, b: &&Vec3| (**a - p0).len().total_cmp(&(**b - p0).len());
    let Some(&p1) = pts.iter().max_by(far) else { return true };
    let d = p1 - p0;
    // The normal from the point farthest off the line p0 p1, for the least rounding.
    let Some(n) = pts.iter().map(|p| d.cross(*p - p0)).max_by(|a, b| a.len().total_cmp(&b.len())) else { return true };
    if n.len() <= 1e-6 * d.len() {
        return true;
    }
    let n = n.normalized();
    pts.iter().all(|p| n.dot(*p - p0).abs() < 1e-6)
}

/// The polylines among `hs`, as they are before a step for [`crate::assoc::follow_step`] or
/// [`crate::assoc::follow_join`].
pub(crate) fn polylines(s: &Session, hs: &[Handle]) -> HashMap<Handle, LwPolyline> {
    let Some(d) = s.try_doc() else { return HashMap::new() };
    let polyline = |h: &Handle| match &d.entity(*h)?.kind {
        EntityKind::LwPolyline(p) => Some((*h, p.clone())),
        _ => None,
    };
    hs.iter().filter_map(polyline).collect()
}

/// Apply option `opt` to each of `hs`, up to the first that refuses it. The dimensions on their
/// arcs go along.
pub(super) fn pedit_each(s: &mut Session, hs: &[Handle], opt: &str, p: &Value) -> Result<Vec<Value>> {
    // Check the whole JSON selection before even the first line or arc is converted.
    let others = if matches!(opt, "join" | "j") {
        let others = p
            .get("handles2")
            .or_else(|| p.get("join"))
            .and_then(Value::as_array)
            .map(|a| crate::cmd::distinct(a.iter().filter_map(curves::handle_value)))
            .unwrap_or_default();
        crate::cmd::modify::check_join_space(s.doc()?, hs.iter().chain(&others))?;
        others
    } else {
        Vec::new()
    };
    let was = polylines(s, hs);
    let done = hs.iter().map(|h| pedit_apply(s, *h, opt, p, &others)).collect();
    // Break moved the dimensions to its pieces, and Join to the joined polyline.
    if !(matches!(opt, "join" | "j") || matches!(opt, "vertex" | "e") && str_param(p, "action") == Some("break")) {
        crate::assoc::follow_step(s, &was, matches!(opt, "reverse" | "r"))?;
    }
    done
}

fn pedit_apply(s: &mut Session, h: Handle, opt: &str, p: &Value, others: &[Handle]) -> Result<Value> {
    let e = curves::entity(s, h)?;
    if curves::is_locked(s, h) {
        return Err(other("The object is on a locked layer."));
    }
    let (mut pl, normal) = match &e.kind {
        EntityKind::LwPolyline(pl) => (pl.clone(), e.common.extrusion),
        EntityKind::Line(_) | EntityKind::Arc(_) if bool_or(p, "convert", true) => polyline_of(&e).ok_or_else(|| other("Cannot convert."))?,
        _ => return Err(other("Object selected is not a polyline.")),
    };
    match opt {
        "close" | "c" => pl.closed = pl.vertices.len() > 1,
        "open" | "o" => pl.closed = false,
        "width" | "w" => {
            let w = f64_req("pedit", p, "width")?;
            if w < 0.0 {
                return Err(bad("pedit", "width must be non-negative"));
            }
            pl.const_width = w;
            for v in &mut pl.vertices {
                v.start_width = 0.0;
                v.end_width = 0.0;
            }
        }
        "fit" | "f" => pl.vertices = fit_vertices(&pl.vertices, pl.closed, &pedit_vertex::tangent_param(p, pl.vertices.len())?),
        "spline" | "s" => {
            let segs = s.doc()?.header.i64("SPLINESEGS", 8).clamp(1, 64) as usize;
            pl.vertices = spline_vertices(&pl, segs);
        }
        "decurve" | "d" => pl.vertices.iter_mut().for_each(|v| v.bulge = 0.0),
        "reverse" | "r" => pl.vertices = curves::reverse_vertices(&pl.vertices, pl.closed),
        "ltypegen" | "l" => pl.plinegen = bool_or(p, "on", !pl.plinegen),
        "join" | "j" => {
            let kind = match p.get("joinType") {
                None | Some(Value::Null) => JoinType::default(),
                Some(v) => v.as_str().and_then(JoinType::named).ok_or_else(|| bad("pedit", "`joinType` must be extend, add or both"))?,
            };
            set_polyline(s, h, pl, normal)?;
            let n = pedit_join(s, h, others, f64_or(p, "fuzz", 0.0), kind, true)?.len();
            return Ok(json!({ "handle": h.hex(), "joined": n }));
        }
        "vertex" | "e" => {
            let i = p.get("index").and_then(Value::as_u64).ok_or_else(|| bad("pedit", "`index` is required"))? as usize;
            let n = pl.vertices.len();
            if i >= n {
                return Err(bad("pedit", "vertex index out of range"));
            }
            match str_param(p, "action").unwrap_or("move") {
                "move" => {
                    let to = point_req("pedit", p, "to")?;
                    if let Some(v) = pl.vertices.get_mut(i) {
                        v.p = to;
                    }
                }
                "insert" => {
                    let to = point_req("pedit", p, "to")?;
                    if n >= MAX_GEN {
                        return Err(bad("pedit", "too many vertices"));
                    }
                    if let Some(v) = pl.vertices.get_mut(i) {
                        v.bulge = 0.0;
                    }
                    pl.vertices.insert(i + 1, PolyVertex::new(to));
                }
                "straighten" => {
                    let j = p.get("index2").and_then(Value::as_u64).map_or(i, |j| j as usize);
                    pedit_vertex::straighten(&mut pl, i, j)?;
                }
                "break" => {
                    let j = p.get("index2").and_then(Value::as_u64).map_or(i, |j| j as usize);
                    let hs = pedit_vertex::break_poly(s, h, &pl, i, j)?;
                    return Ok(json!({ "handle": h.hex(), "handles": hs.iter().map(|h| h.hex()).collect::<Vec<_>>() }));
                }
                // The display is always current; tangents only exist within an interactive PEDIT.
                "regen" => {}
                "width" => {
                    let sw = f64_or(p, "startWidth", 0.0).max(0.0);
                    let ew = f64_or(p, "endWidth", sw).max(0.0);
                    if let Some(v) = pl.vertices.get_mut(i) {
                        v.start_width = sw;
                        v.end_width = ew;
                    }
                }
                _ => return Err(bad("pedit", "action must be move, insert, straighten, break, width or regen")),
            }
        }
        _ => return Err(bad("pedit", "unknown option")),
    }
    set_polyline(s, h, pl, normal)?;
    Ok(json!({ "handle": h.hex() }))
}

pub(super) fn run_pedit(s: &mut Session, p: &Value) -> Result<Value> {
    let mut hs = targets(s, p)?;
    if hs.is_empty() {
        return Err(bad("pedit", "`handle` is required"));
    }
    let opt = str_param(p, "option").ok_or_else(|| bad("pedit", "`option` is required"))?.to_ascii_lowercase();
    // A selection can span spaces: Join edits what it holds of the current one, if anything.
    if matches!(opt.as_str(), "join" | "j") && ["handle", "handles"].iter().all(|k| p.get(*k).is_none_or(Value::is_null)) {
        let space = s.space();
        let d = s.doc()?;
        let here: Vec<Handle> = hs.iter().copied().filter(|h| d.space(&space).is_some_and(|store| store.contains(*h))).collect();
        if !here.is_empty() {
            hs = here;
        }
    }
    let mut out = pedit_each(s, &hs, &opt, p)?;
    Ok(if out.len() == 1 { out.pop().unwrap_or(Value::Null) } else { json!({ "results": out }) })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PPhase {
    #[default]
    Select,
    Convert,
    Main,
    Width,
    Join,
    Vertex,
    VMove,
    VInsert,
    VWidthStart,
    VWidthEnd,
    /// The second marker of Break / Straighten.
    VMark,
    VTangent,
    /// Multiple ([`super::pedit_multi`]): selecting the objects, converting lines, arcs and splines,
    /// the precision of a spline's straight segments, the options, the width for all, Join's fuzz
    /// distance and join type. One spline uses [`PPhase::SPrecision`] after the usual convert question.
    MSelect,
    MConvert,
    MPrecision,
    MMain,
    MWidth,
    MFuzz,
    MJoinType,
    /// One spline, after Yes: how many straight segments replace it.
    SPrecision,
}

/// The groups the objects of a Join were in. A command that runs while PEDIT waits takes the missing
/// objects out of them.
struct Ties {
    objects: HashSet<Handle>,
    /// Under the names they have now ([`Interactive::group_named`]).
    groups: Vec<Group>,
}

impl Ties {
    /// The ties of `joined`, just taken out of `d`.
    fn of(d: &Drawing, joined: &Erased) -> Ties {
        let objects: HashSet<Handle> = joined.handles().collect();
        Ties { groups: d.groups.iter().filter(|g| g.members.iter().any(|h| objects.contains(h))).cloned().collect(), objects }
    }

    /// Tie the objects again, now that they are back in `d`.
    fn bring_back(self, d: &mut Drawing) {
        for was in self.groups {
            group_again(d, was, &self.objects);
        }
    }
}

/// Put the objects `back` in the drawing into the group `was` they were in.
fn group_again(d: &mut Drawing, was: Group, back: &HashSet<Handle>) {
    let here: HashSet<Handle> = was.members.iter().copied().filter(|h| d.entity(*h).is_some()).collect();
    let i = match crate::cmd::groups::find(d, &was.name) {
        Some(i) => i,
        // A group goes by itself only when none of its objects is left.
        None if here.iter().all(|h| back.contains(h)) => {
            d.groups.push(Group { members: Vec::new(), ..was.clone() });
            d.groups.len() - 1
        }
        None => return,
    };
    let Some(group) = d.groups.get_mut(i) else { return };
    let now: HashSet<Handle> = group.members.iter().copied().collect();
    let first: Vec<Handle> = was.members.into_iter().filter(|h| now.contains(h) || (back.contains(h) && here.contains(h))).collect();
    let known: HashSet<Handle> = first.iter().copied().collect();
    let added = std::mem::take(&mut group.members).into_iter().filter(|h| !known.contains(h));
    group.members = first.into_iter().chain(added).collect();
}

/// The constraints on the objects of every Join that is not undone, and those that did not fit when
/// their objects came back. A command that runs while PEDIT waits takes them out of the drawing.
/// One may use the value of another, so they are kept together, whichever Join took their objects.
#[derive(Default)]
struct Pending(Vec<Constraint>);

/// Whether `d` has the constraint `c`, maybe under another name.
fn has_constraint(d: &Drawing, c: &Constraint) -> bool {
    d.constraints.iter().any(|x| same_constraint(x, c))
}

fn same_constraint(a: &Constraint, b: &Constraint) -> bool {
    a.id == b.id && a.kind == b.kind && a.refs == b.refs
}

fn has_objects(d: &Drawing, c: &Constraint) -> bool {
    c.refs.iter().all(|r| d.entity(r.handle).is_some())
}

impl Pending {
    /// Keep the constraints of `joined`, just taken out of `d`.
    fn take(&mut self, d: &Drawing, joined: &Erased) {
        self.free_names(d);
        let objects: HashSet<Handle> = joined.handles().collect();
        for c in d.constraints.iter().filter(|c| c.refs.iter().any(|r| objects.contains(&r.handle))) {
            match self.0.iter_mut().find(|x| same_constraint(x, c)) {
                Some(kept) => kept.clone_from(c),
                None => self.0.push(c.clone()),
            }
        }
    }

    /// Give the one at `i` a name that neither `d` nor the others have, also in their expressions.
    fn rename_away(&mut self, d: &Drawing, i: usize) {
        let mut all = d.clone();
        all.constraints.extend(self.0.iter().cloned());
        let Some(c) = self.0.get_mut(i) else { return };
        let new = cs::next_name(&all, c.kind);
        let old = std::mem::replace(&mut c.name, new.clone());
        self.rename_uses(&old, &new);
    }

    fn rename_uses(&mut self, old: &str, new: &str) {
        for c in &mut self.0 {
            c.expr = cs::expr::rename(&c.expr, old, new);
        }
    }

    /// Rename those whose name something else in `d` has taken.
    fn free_names(&mut self, d: &Drawing) {
        for i in 0..self.0.len() {
            if self.0.get(i).is_some_and(|c| !c.name.is_empty() && cs::name_in_use(d, &c.name) && !has_constraint(d, c)) {
                self.rename_away(d, i);
            }
        }
    }

    /// The parameter `old` of `was` got the name `new`.
    fn parameter_named(&mut self, was: &Drawing, old: &str, new: &str) {
        // One of these had the name before, so they do not mean the parameter that was renamed.
        if old == new || self.0.iter().any(|c| c.name == old && !has_constraint(was, c)) {
            return;
        }
        if let Some(i) = self.0.iter().position(|c| c.name == new) {
            self.rename_away(was, i);
        }
        self.rename_uses(old, new);
        for c in self.0.iter_mut().filter(|c| c.name == old) {
            c.name = new.to_string();
        }
    }

    /// Add those whose objects are back in `d` again, if they hold for the objects as they are:
    /// nothing moves. The others wait for the next Undo, which may bring back the shape or the
    /// parameter they need.
    fn bring_back(&mut self, d: &mut Drawing) {
        // Still there when no command ran meanwhile.
        self.0.retain(|c| !(has_objects(d, c) && has_constraint(d, c)));
        self.free_names(d);
        // One may use the value of another, so go round until no more fit.
        loop {
            let before = self.0.len();
            self.0.retain(|c| {
                if !has_objects(d, c) || !cs::holds(d, c) {
                    return true;
                }
                // Refuses what has become redundant. The solution itself is not used.
                let mut trial = d.clone();
                let Ok(id) = cs::add(&mut trial, c.clone(), &cs::SolveOptions::default()) else { return true };
                let id = if d.constraints.iter().any(|x| x.id == c.id) { id } else { c.id };
                d.constraints.push(Constraint { id, ..c.clone() });
                false
            });
            if self.0.len() == before {
                return;
            }
        }
    }

    /// PEDIT ends: say how many were left out though their objects are back.
    fn report(&mut self, s: &mut Session) {
        let all = std::mem::take(&mut self.0);
        let left = s.try_doc().map_or(0, |d| all.iter().filter(|c| has_objects(d, c) && !has_constraint(d, c)).count());
        if left > 0 {
            s.echo(format!("{left} constraint(s) no longer fit and were not restored."));
        }
    }
}

#[derive(Default)]
pub(super) struct PeditM {
    pub(super) phase: PPhase,
    pub(super) h: Option<Handle>,
    /// What Undo puts back: the object before each option, what the option did to the links of
    /// the dimensions on its arcs (for Join, on those of the objects picked too), and the
    /// vertices Decurve would restore before that step.
    pub(super) history: Vec<(EntityKind, Vec<crate::assoc::LinkChange>, Option<Vec<PolyVertex>>)>,
    /// Vertices before the first Fit or Spline since the last vertex-changing edit, which Decurve
    /// restores.
    pub(super) original: Option<Vec<PolyVertex>>,
    join: SelectPhase,
    pub(super) vertex: usize,
    vwidth: f64,
    /// Break / Straighten: the second marked vertex, and which of the two runs.
    pub(super) mark2: usize,
    pub(super) breaking: bool,
    /// Edit vertex Tangent directions by vertex position, used by Fit.
    pub(super) tangents: Vec<(Vec2, Vec2)>,
    /// Pieces split off by Break as it made them, with the history length after it (erased again by
    /// Undo).
    pub(super) split_off: Vec<(usize, Vec<std::sync::Arc<Entity>>)>,
    /// The objects each Join took in, with the history length after it (put back by Undo).
    joined: Vec<(usize, Erased, Ties)>,
    /// The constraints on those objects, for all the Joins together.
    pending: Pending,
    /// The straight polyline a single spline was turned into, so Undo does not write the spline
    /// back over a later edit of that polyline.
    converted: Option<LwPolyline>,
    /// The polyline as the last input left it: a different one now was edited outside the command.
    left: Option<std::sync::Arc<Entity>>,
    /// Steps were given up because of an outside edit.
    outdated: bool,
    /// The vertices Decurve would have put back were given up because of an outside edit.
    lost_original: bool,
    /// Multiple: the polylines being edited, their selection, and the drawing before each option
    /// (with those polylines and their Decurve record) for Undo.
    pub(super) multi: Vec<Handle>,
    pub(super) msel: SelectPhase,
    pub(super) mundo: Vec<(cadcraft_doc::Drawing, Vec<Handle>, HashMap<Handle, Vec<PolyVertex>>)>,
    /// Multiple: splines accepted at the convert question, waiting for the precision that turns
    /// them into straight segments.
    pub(super) msplines: Vec<Handle>,
    /// Multiple: how Join closes a gap.
    pub(super) join_type: JoinType,
    /// Multiple: each polyline's vertices before its first Fit or Spline, which Decurve restores.
    pub(super) morig: HashMap<Handle, Vec<PolyVertex>>,
    /// Multiple: keeps `mundo` from taking back an edit made outside the command.
    pub(super) mwatch: Watch,
}

/// A Yes/No answer: Enter is Yes, anything but Y/Yes/N/No is refused so the question is asked again.
pub(super) fn yes_no(i: &Input) -> Result<bool> {
    match i {
        Input::Enter => Ok(true),
        Input::Keyword(k) | Input::Text(k) => match k.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => Ok(true),
            "n" | "no" => Ok(false),
            _ => Err(other("Enter Yes or No.")),
        },
        _ => Err(other("Enter Yes or No.")),
    }
}

/// Precision for replacing a spline with straight segments: a whole number from 0 to 99, as typed
/// (AutoCAD 2024 takes `+5` and `05` and refuses `5.0`). Enter keeps 10, the prompt's default.
/// The same rule as SPLINEDIT's "convert to Polyline".
pub(super) fn spline_precision(i: &Input) -> Result<usize> {
    let n = match i {
        Input::Text(t) => t.trim().parse::<u64>().ok().filter(|n| *n <= 99),
        Input::Enter => Some(10),
        _ => None,
    }
    .ok_or_else(|| other("Requires an integer between 0 and 99."))?;
    Ok(n as usize)
}

/// Width sets one width for the whole polyline, so the vertices Decurve gives back take it too.
pub(super) fn clear_widths(vs: &mut [PolyVertex]) {
    for v in vs {
        v.start_width = 0.0;
        v.end_width = 0.0;
    }
}

impl PeditM {
    pub(super) fn poly(&self, s: &Session) -> Option<LwPolyline> {
        let e = s.try_doc()?.entity(self.h?)?.clone();
        match &e.kind {
            EntityKind::LwPolyline(p) => Some(p.clone()),
            _ => None,
        }
    }
    /// Keep what this input leaves. A polyline that is gone keeps its last state: brought back as
    /// it was, its steps still fit.
    fn leave(&mut self, s: &Session) {
        if let Some(e) = self.h.and_then(|h| s.try_doc()?.entity(h)) {
            self.left = Some(e.clone());
        }
    }
    /// After an edit of the polyline from outside, the steps and the vertices saved before it no
    /// longer fit: Undo and Decurve would write them over that edit.
    fn drop_outdated(&mut self, s: &Session) {
        let (Some(left), Some(now)) = (&self.left, self.h.and_then(|h| s.try_doc()?.entity(h))) else { return };
        if left.handle != now.handle || left.kind == now.kind {
            return;
        }
        self.outdated |= !self.history.is_empty();
        // Undo compares the polyline itself before it puts back a converted spline.
        self.history.retain(|(k, _, _)| matches!(k, EntityKind::Spline(_)));
        self.split_off.clear();
        self.joined.clear();
        let vertices = |k: &EntityKind| match k {
            EntityKind::LwPolyline(p) => Some(p.vertices.clone()),
            _ => None,
        };
        let (was, is) = (vertices(&left.kind), vertices(&now.kind));
        // Decurve puts back only vertices: after an edit of those it loses any saved Fit/Spline frame.
        if was != is {
            self.lost_original |= self.original.is_some();
            self.original = None;
        }
    }
    pub(super) fn snapshot(&mut self, s: &Session) {
        self.snapshot_joining(s, &[]);
    }
    /// [`PeditM::snapshot`] before a Join of `others`, whose dimensions the step may change too.
    fn snapshot_joining(&mut self, s: &Session, others: &[Handle]) {
        if let Some(h) = self.h
            && let Some(d) = s.try_doc()
            && let Some(e) = d.entity(h)
        {
            let on: HashSet<Handle> = others.iter().copied().chain([h]).collect();
            self.history.push((e.kind.clone(), crate::assoc::arc_links(d, &on), self.original.clone()));
        }
    }
    /// The step of the last [`PeditM::snapshot`] is made: keep what it left the dimensions with.
    pub(super) fn step_made(&mut self, s: &Session) {
        if let Some((_, links, _)) = self.history.last_mut()
            && let Some(d) = s.try_doc()
        {
            crate::assoc::links_left(d, links);
        }
    }
    pub(super) fn apply(&mut self, s: &mut Session, opt: &str, p: Value) -> Result<()> {
        let h = self.h.ok_or_else(|| other("No polyline."))?;
        // The polyline may be gone, and then no step is added: a `pop` would take the one before.
        let before = self.history.len();
        self.snapshot(s);
        if let Err(e) = pedit_each(s, &[h], opt, &p) {
            self.history.truncate(before);
            return Err(e);
        }
        self.step_made(s);
        Ok(())
    }
}

impl Interactive for PeditM {
    fn group_named(&mut self, old: &str, new: Option<&str>) {
        for (_, _, ties) in &mut self.joined {
            match new {
                Some(new) => ties.groups.iter_mut().filter(|g| g.name.eq_ignore_ascii_case(old)).for_each(|g| g.name = new.to_string()),
                None => ties.groups.retain(|g| !g.name.eq_ignore_ascii_case(old)),
            }
        }
    }
    fn parameter_named(&mut self, was: &Drawing, old: &str, new: &str) {
        self.pending.parameter_named(was, old, new);
    }
    fn cancelled(&mut self, s: &mut Session) {
        self.pending.report(s);
    }
    fn name(&self) -> &'static str {
        "PEDIT"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let sel = s.selection();
        // Several objects selected first: straight into Multiple, as in AutoCAD.
        if sel.len() > 1 && s.settings.pickfirst {
            return self.start_multi(s);
        }
        if let [h] = sel.as_slice() {
            let k = curves::entity(s, *h)?.kind;
            match k {
                EntityKind::LwPolyline(_) => {
                    self.h = Some(*h);
                    self.phase = PPhase::Main;
                }
                EntityKind::Line(_) | EntityKind::Arc(_) | EntityKind::Spline(_) => {
                    self.h = Some(*h);
                    self.phase = PPhase::Convert;
                }
                _ => {}
            }
            self.leave(s);
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        match self.phase {
            PPhase::MSelect | PPhase::MConvert | PPhase::MPrecision | PPhase::MMain | PPhase::MWidth | PPhase::MFuzz | PPhase::MJoinType => {
                self.multi_prompt()
            }
            PPhase::Select => Prompt::new("Select polyline", Accept::POINT).kw(&["Multiple"]),
            PPhase::Convert => {
                Prompt::new("Object selected is not a polyline. Do you want to turn it into one?", curves::KW).kw(&["Yes", "No"]).default("Y")
            }
            PPhase::SPrecision => Prompt::new("Specify a precision", Accept::NUMBER).default("10"),
            PPhase::Main => {
                let closed = self.poly(s).is_some_and(|p| p.closed);
                let first = if closed { "Open" } else { "Close" };
                Prompt::new("Enter an option", curves::KW).kw(&[
                    first,
                    "Join",
                    "Width",
                    "Edit vertex",
                    "Fit",
                    "Spline",
                    "Decurve",
                    "Ltype gen",
                    "Reverse",
                    "Undo",
                ])
            }
            PPhase::Width => Prompt::new("Specify new width for all segments", Accept::NUMBER),
            PPhase::Join => self.join.prompt(),
            PPhase::Vertex => Prompt::new("Enter a vertex editing option", curves::KW)
                .kw(&["Next", "Previous", "Break", "Insert", "Move", "Regen", "Straighten", "Tangent", "Width", "eXit"])
                .default("N"),
            PPhase::VMove => Prompt::new("Specify new location for marked vertex", Accept::POINT),
            PPhase::VInsert => Prompt::new("Specify location for new vertex", Accept::POINT),
            PPhase::VWidthStart => Prompt::new("Specify starting width for next segment", Accept::NUMBER),
            PPhase::VWidthEnd => Prompt::new("Specify ending width for next segment", Accept::NUMBER).default(format!("{:.4}", self.vwidth)),
            PPhase::VMark => Prompt::new("Enter an option", curves::KW).kw(&["Next", "Previous", "Go", "eXit"]).default("N"),
            PPhase::VTangent => Prompt::new("Specify direction of vertex tangent", Accept::POINT_OR_NUMBER)
                .base_opt(self.poly(s).and_then(|p| p.vertices.get(self.vertex).map(|v| v.p))),
        }
    }
    fn before_input(&mut self, s: &Session) {
        self.drop_outdated(s);
        // Decurve must not write old vertices over a polyline that was edited outside.
        if let (Some(left), Ok(st)) = (self.mwatch.left(), s.state()) {
            self.morig.retain(|h, _| left.entity(*h).map(|e| &e.kind) == st.doc.entity(*h).map(|e| &e.kind));
        }
        if self.mwatch.enter(s, !self.mundo.is_empty()) {
            self.mundo.clear();
        }
    }
    fn after_input(&mut self, s: &Session) {
        self.leave(s);
        // Holding the drawing makes the next edit copy it: only when there is something to guard.
        if !self.mundo.is_empty() || !self.morig.is_empty() {
            self.mwatch.leave(s);
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let kw = |i: &Input| match i {
            Input::Keyword(k) | Input::Text(k) => Some(k.trim().to_ascii_lowercase()),
            _ => None,
        };
        match self.phase {
            PPhase::MSelect | PPhase::MConvert | PPhase::MPrecision | PPhase::MMain | PPhase::MWidth | PPhase::MFuzz | PPhase::MJoinType => {
                self.multi_input(s, i)
            }
            PPhase::Select => match i {
                Input::Point(p) => {
                    let h = curves::pick_at(s, p).ok_or_else(|| other("*Invalid selection*"))?;
                    let k = curves::entity(s, h)?.kind;
                    self.h = Some(h);
                    match k {
                        EntityKind::LwPolyline(_) => {
                            self.phase = PPhase::Main;
                        }
                        EntityKind::Line(_) | EntityKind::Arc(_) | EntityKind::Spline(_) => self.phase = PPhase::Convert,
                        _ => {
                            self.h = None;
                            return Err(other("Object selected is not a polyline."));
                        }
                    }
                    s.set_selection(vec![h]);
                    Ok(Step::Continue)
                }
                Input::Keyword(k) if k.eq_ignore_ascii_case("multiple") || k.eq_ignore_ascii_case("m") => self.start_multi(s),
                Input::Keyword(_) => Err(other("Invalid option keyword.")),
                Input::Enter => Ok(Step::Cancel),
                _ => Ok(Step::Continue),
            },
            PPhase::Convert => {
                if !yes_no(&i)? {
                    self.pending.report(s);
                    return Ok(Step::Done);
                }
                let h = self.h.ok_or_else(|| other("No object."))?;
                let e = curves::entity(s, h)?;
                if matches!(e.kind, EntityKind::Spline(_)) {
                    self.phase = PPhase::SPrecision;
                    return Ok(Step::Continue);
                }
                let (pl, normal) = polyline_of(&e).ok_or_else(|| other("Cannot convert."))?;
                set_polyline(s, h, pl, normal)?;
                self.phase = PPhase::Main;
                Ok(Step::Continue)
            }
            PPhase::SPrecision => {
                let h = self.h.ok_or_else(|| other("No object."))?;
                // Same refusal as later polyline edits and as SPLINEDIT: do not sample or replace a
                // spline on a locked layer.
                if curves::is_locked(s, h) {
                    return Err(other("The object is on a locked layer."));
                }
                let precision = spline_precision(&i)?;
                let e = curves::entity(s, h)?;
                let EntityKind::Spline(sp) = &e.kind else { return Err(other("Object selected is not a spline.")) };
                let pl = super::splinedit::spline_to_poly(sp, precision);
                // The menu's Undo restores this kind, including the spline the conversion replaced.
                self.snapshot(s);
                if let Err(err) = set_polyline(s, h, pl.clone(), e.common.extrusion) {
                    self.history.pop();
                    return Err(err);
                }
                self.converted = Some(pl);
                self.phase = PPhase::Main;
                Ok(Step::Continue)
            }
            PPhase::Main => {
                let Some(k) = kw(&i) else {
                    if i == Input::Enter {
                        self.pending.report(s);
                        s.set_selection(Vec::new());
                        return Ok(Step::Done);
                    }
                    return Ok(Step::Continue);
                };
                match k.as_str() {
                    "open" | "o" => self.apply(s, "open", json!({}))?,
                    "close" | "c" => self.apply(s, "close", json!({}))?,
                    "join" | "j" => {
                        self.join = SelectPhase::default();
                        self.phase = PPhase::Join;
                    }
                    "width" | "w" => self.phase = PPhase::Width,
                    "edit vertex" | "e" => {
                        self.vertex = 0;
                        self.phase = PPhase::Vertex;
                    }
                    "fit" | "f" => {
                        let pre = self.original.is_none().then(|| self.poly(s).map(|p| p.vertices)).flatten();
                        self.apply(s, "fit", json!({ "tangents": self.tangents_json(s) }))?;
                        if self.original.is_none() {
                            self.original = pre;
                        }
                    }
                    "spline" | "s" => {
                        let pre = self.original.is_none().then(|| self.poly(s).map(|p| p.vertices)).flatten();
                        self.apply(s, "spline", json!({}))?;
                        if self.original.is_none() {
                            self.original = pre;
                        }
                    }
                    "decurve" | "d" => {
                        // Within the session, Decurve restores the frame before Fit/Spline.
                        let h = self.h.ok_or_else(|| other("No polyline."))?;
                        // Only the spline this command converted: other polylines keep the old path.
                        if self.converted.is_some() && curves::is_locked(s, h) {
                            return Err(other("The object is on a locked layer."));
                        }
                        let before = self.history.len();
                        self.snapshot(s);
                        match (self.poly(s), self.original.clone()) {
                            (Some(mut pl), Some(orig)) => {
                                pl.vertices = orig.into_iter().map(|v| PolyVertex { bulge: 0.0, ..v }).collect();
                                if let Err(e) = set_kind(s, h, EntityKind::LwPolyline(pl)) {
                                    self.history.truncate(before);
                                    return Err(e);
                                }
                                self.original = None;
                            }
                            _ => {
                                self.history.truncate(before);
                                self.apply(s, "decurve", json!({}))?;
                            }
                        }
                        if std::mem::take(&mut self.lost_original) {
                            s.echo("The vertices from before this command's edits are not put back: the polyline was changed outside this command.");
                        }
                    }
                    "ltype gen" | "l" => self.apply(s, "ltypegen", json!({}))?,
                    "reverse" | "r" => {
                        self.apply(s, "reverse", json!({}))?;
                        if let Some(closed) = self.poly(s).map(|p| p.closed)
                            && let Some(o) = &mut self.original
                        {
                            *o = curves::reverse_vertices(o, closed);
                        }
                    }
                    "undo" | "u" => {
                        if self.converted.is_some()
                            && let Some(h) = self.h
                            && curves::is_locked(s, h)
                        {
                            return Err(other("The object is on a locked layer."));
                        }
                        // Refused before any step is taken off, so Undo still fits the polyline later.
                        if let Some(h) = self.h {
                            curves::entity(s, h)?;
                        }
                        let at = self.history.len();
                        if let Some((_, joined, _)) = self.joined.last().filter(|j| j.0 == at)
                            && !joined.can_all_return(s)?
                        {
                            return Err(other("An object that was joined cannot come back, so the Join is kept."));
                        }
                        // Every step was given up because of an outside edit. A refused input
                        // changes nothing: the command stays open, the caller is told, and a LISP
                        // routine asks again instead of going on as if Undo had happened. Constraints
                        // that wait for an Undo are not tried either.
                        if at == 0 && self.outdated {
                            return Err(other(REFUSED));
                        }
                        // Erasing a piece that was edited since would take that edit away too.
                        if self.split_changed(s)? {
                            return Err(other(REFUSED));
                        }
                        self.undo_split(s)?;
                        if let (Some(h), Some((k, links, orig))) = (self.h, self.history.pop()) {
                            let spline = matches!(k, EntityKind::Spline(_));
                            if spline && !self.converted.as_ref().is_some_and(|pl| matches!(&curves::entity(s, h).ok().as_ref().map(|e| &e.kind), Some(EntityKind::LwPolyline(cur)) if cur == pl))
                            {
                                self.history.push((k, links, orig));
                                s.echo("Nothing to undo.");
                                // Nothing was undone: the drawing stays as it is, constraints that wait for an Undo too.
                                return Ok(Step::Continue);
                            } else {
                                set_kind(s, h, k)?;
                                self.original = orig;
                                crate::assoc::undo_links(s.doc_mut()?, links);
                                if let Some((_, joined, ties)) = self.joined.pop_if(|j| j.0 == at) {
                                    let d = s.doc_mut()?;
                                    joined.bring_back(d);
                                    ties.bring_back(d);
                                }
                                // A restored spline is not a polyline; the convert question can run again.
                                // A restored polyline stays on the option menu.
                                if spline {
                                    self.converted = None;
                                    self.phase = PPhase::Convert;
                                }
                            }
                        }
                        // With no step left to undo too: another command may have put back what they need.
                        if !self.pending.0.is_empty() {
                            self.pending.bring_back(s.doc_mut()?);
                        }
                    }
                    _ => return Err(other("Invalid option keyword.")),
                }
                Ok(Step::Continue)
            }
            PPhase::Width => {
                if let Input::Text(t) = &i {
                    let w = number(t).filter(|w| *w >= 0.0).ok_or_else(|| other("Requires a non-negative width."))?;
                    self.apply(s, "width", json!({ "width": w }))?;
                    if let Some(o) = &mut self.original {
                        clear_widths(o);
                    }
                }
                self.phase = PPhase::Main;
                Ok(Step::Continue)
            }
            PPhase::Join => match self.join.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Empty => {
                    self.phase = PPhase::Main;
                    Ok(Step::Continue)
                }
                SelOutcome::Done(hs) => {
                    let h = self.h.ok_or_else(|| other("No polyline."))?;
                    let hs = match join_selection(s.doc()?, h, &hs) {
                        Ok(hs) => hs,
                        Err(err) => {
                            self.join = SelectPhase::default();
                            self.phase = PPhase::Main;
                            s.set_selection(vec![h]);
                            return Err(err);
                        }
                    };
                    let before = self.history.len();
                    self.snapshot_joining(s, &hs);
                    let joined = match pedit_join(s, h, &hs, 0.0, JoinType::default(), true) {
                        Ok(joined) => joined,
                        Err(e) => {
                            self.history.truncate(before);
                            // Back to the options: the same picks would only be refused again.
                            self.join = SelectPhase::default();
                            self.phase = PPhase::Main;
                            s.set_selection(vec![h]);
                            return Err(e);
                        }
                    };
                    let n = joined.len();
                    if n > 0 {
                        // A polyline that took on segments no longer goes back past the Join on Decurve.
                        self.original = None;
                        // The dimensions of the objects that went into it come back with them.
                        self.step_made(s);
                        let d = s.doc()?;
                        let ties = Ties::of(d, &joined);
                        self.pending.take(d, &joined);
                        self.joined.push((self.history.len(), joined, ties));
                    } else {
                        // Nothing changed, so there is no step to undo.
                        self.history.truncate(before);
                    }
                    s.echo(format!("{n} segments added to polyline"));
                    s.set_selection(vec![h]);
                    self.phase = PPhase::Main;
                    Ok(Step::Continue)
                }
            },
            PPhase::Vertex => {
                let n = self.poly(s).map(|p| p.vertices.len()).unwrap_or(0).max(1);
                let k = kw(&i).unwrap_or_else(|| if i == Input::Enter { "n".into() } else { String::new() });
                match k.as_str() {
                    "next" | "n" => self.vertex = (self.vertex + 1) % n,
                    "previous" | "p" => self.vertex = (self.vertex + n - 1) % n,
                    "move" | "m" => self.phase = PPhase::VMove,
                    "insert" | "i" => self.phase = PPhase::VInsert,
                    "straighten" | "s" | "break" | "b" => {
                        self.breaking = k.starts_with('b');
                        self.mark2 = self.vertex;
                        self.phase = PPhase::VMark;
                    }
                    "tangent" | "t" => self.phase = PPhase::VTangent,
                    // The display is always current.
                    "regen" | "r" => {}
                    "width" | "w" => self.phase = PPhase::VWidthStart,
                    "exit" | "x" => self.phase = PPhase::Main,
                    "" => {}
                    _ => return Err(other("Invalid option keyword.")),
                }
                Ok(Step::Continue)
            }
            PPhase::VMove | PPhase::VInsert => {
                if let Input::Point(p) = i {
                    let action = if self.phase == PPhase::VMove { "move" } else { "insert" };
                    self.apply(s, "vertex", json!({ "action": action, "index": self.vertex, "to": [p.x, p.y] }))?;
                    self.original = None;
                    if action == "insert" {
                        self.vertex += 1;
                    }
                }
                self.phase = PPhase::Vertex;
                Ok(Step::Continue)
            }
            PPhase::VWidthStart => {
                if let Input::Text(t) = &i {
                    self.vwidth = number(t).filter(|w| *w >= 0.0).ok_or_else(|| other("Requires a non-negative width."))?;
                    self.phase = PPhase::VWidthEnd;
                } else {
                    self.phase = PPhase::Vertex;
                }
                Ok(Step::Continue)
            }
            PPhase::VMark => {
                let k = kw(&i).unwrap_or_else(|| if i == Input::Enter { "n".into() } else { String::new() });
                self.mark_input(s, &k)?;
                Ok(Step::Continue)
            }
            PPhase::VTangent => {
                self.tangent_input(s, &i)?;
                Ok(Step::Continue)
            }
            PPhase::VWidthEnd => {
                let ew = match &i {
                    Input::Text(t) => number(t).filter(|w| *w >= 0.0).ok_or_else(|| other("Requires a non-negative width."))?,
                    _ => self.vwidth,
                };
                self.apply(s, "vertex", json!({ "action": "width", "index": self.vertex, "startWidth": self.vwidth, "endWidth": ew }))?;
                self.original = None;
                self.phase = PPhase::Vertex;
                Ok(Step::Continue)
            }
        }
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        if !matches!(
            self.phase,
            PPhase::Vertex | PPhase::VMove | PPhase::VInsert | PPhase::VWidthStart | PPhase::VWidthEnd | PPhase::VMark | PPhase::VTangent
        ) {
            return Vec::new();
        }
        let Some(v) = self.poly(s).and_then(|p| p.vertices.get(self.vertex).copied()) else { return Vec::new() };
        let k = s.pixel_size() * 8.0;
        let mut out = vec![line(v.p - Vec2::new(k, k), v.p + Vec2::new(k, k)), line(v.p - Vec2::new(k, -k), v.p + Vec2::new(k, -k))];
        if matches!(self.phase, PPhase::VMove | PPhase::VInsert | PPhase::VTangent) {
            out.push(line(v.p, c));
        }
        if let (PPhase::VMark, Some(m)) = (self.phase, self.poly(s).and_then(|p| p.vertices.get(self.mark2).copied())) {
            out.extend([line(m.p - Vec2::new(k, k), m.p + Vec2::new(k, k)), line(m.p - Vec2::new(k, -k), m.p + Vec2::new(k, -k))]);
        }
        out
    }
}
