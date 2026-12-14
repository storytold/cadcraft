//! Exact 2D planar booleans (`UNION`, `SUBTRACT`, `INTERSECT`) and exact point-in-loop queries
//! over closed line+arc loops (`Polyline` with bulges).

use std::collections::HashMap;

use crate::{Arc, Bounds2, Line, PI, PolyVertex, Polyline, Segment, TAU, Vec2, arc_to_bulge, bulge_to_arc, intersect_segments, norm_angle};

/// Upper bounds keeping planar arrangement construction predictable on hostile inputs.
pub const MAX_INPUT_SEGMENTS: usize = 20_000;
const MAX_PAIR_TESTS: usize = 10_000_000;
const MAX_SUB_SEGMENTS: usize = 100_000;
pub const MAX_OUTPUT_LOOPS: usize = 10_000;

/// Supported 2D region boolean operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolOp {
    Union,
    Subtract,
    Intersect,
}

/// Errors returned by [`boolean_regions`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolError {
    TooComplex,
    NonFinite,
}

fn all_finite(loops: &[Polyline]) -> bool {
    loops.iter().all(|l| l.vertices.iter().all(|v| v.p.is_finite() && v.bulge.is_finite()))
}

fn shift_loops(loops: &[Polyline], delta: Vec2) -> Vec<Polyline> {
    loops.iter().map(|l| Polyline { vertices: l.vertices.iter().map(|v| PolyVertex { p: v.p + delta, ..*v }).collect(), closed: l.closed }).collect()
}

fn split_arc_by_ts(arc: Arc, ccw: bool, ts_ccw: &[f64]) -> Vec<Segment> {
    let sweep = arc.sweep();
    let mut out = Vec::with_capacity(ts_ccw.len().saturating_sub(1));
    for w in ts_ccw.windows(2) {
        let (Some(&t0), Some(&t1)) = (w.first(), w.get(1)) else { continue };
        if t1 - t0 <= 1e-12 {
            continue;
        }
        let a0 = arc.start + sweep * t0;
        let a1 = arc.start + sweep * t1;
        out.push(Segment::Arc { arc: Arc::new(arc.center, arc.radius, a0, a1), ccw });
    }
    if !ccw {
        out.reverse();
    }
    out
}

fn monotone_arc_pieces(seg: Segment) -> Vec<Segment> {
    match seg {
        Segment::Line(_) => vec![seg],
        Segment::Arc { arc, ccw } => {
            let sweep = arc.sweep();
            let mut ts = vec![0.0_f64, 1.0];
            for k in 0..4 {
                let a = f64::from(k) * std::f64::consts::FRAC_PI_2;
                let d = norm_angle(a - arc.start);
                if d > 1e-12 && d < sweep - 1e-12 {
                    ts.push(d / sweep);
                }
            }
            ts.sort_by(f64::total_cmp);
            ts.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);
            split_arc_by_ts(arc, ccw, &ts)
        }
    }
}

fn build_query_loops(loops: &[Polyline]) -> Vec<(Bounds2, Vec<Segment>)> {
    let mut out = Vec::with_capacity(loops.len());
    for poly in loops {
        let closed_poly = Polyline { vertices: poly.vertices.clone(), closed: true };
        let mut segs = Vec::new();
        let mut bb = Bounds2::EMPTY;
        for seg in closed_poly.segments() {
            for piece in monotone_arc_pieces(seg) {
                bb = bb.union(&piece.bounds());
                segs.push(piece);
            }
        }
        if !segs.is_empty() {
            out.push((bb, segs));
        }
    }
    out
}

fn point_in_query_loops(qloops: &[(Bounds2, Vec<Segment>)], p: Vec2) -> bool {
    if !p.is_finite() {
        return false;
    }
    let mut inside = false;
    for (bb, segs) in qloops {
        if !bb.contains(p) {
            continue;
        }
        for seg in segs {
            let p0 = seg.start();
            let p1 = seg.end();
            let crosses_y = (p0.y <= p.y && p1.y > p.y) || (p1.y <= p.y && p0.y > p.y);
            if !crosses_y {
                continue;
            }
            let x_hit = match seg {
                Segment::Line(l) => {
                    let dy = l.b.y - l.a.y;
                    if dy.abs() <= 1e-300 {
                        continue;
                    }
                    l.a.x + (p.y - l.a.y) * (l.b.x - l.a.x) / dy
                }
                Segment::Arc { arc, .. } => {
                    let dy = p.y - arc.center.y;
                    let dx = (arc.radius * arc.radius - dy * dy).max(0.0).sqrt();
                    let right = (p0.x - arc.center.x) + (p1.x - arc.center.x) >= 0.0;
                    if right { arc.center.x + dx } else { arc.center.x - dx }
                }
            };
            if x_hit > p.x {
                inside = !inside;
            }
        }
    }
    inside
}

/// Exact even-odd containment test for a point inside closed line+arc loops.
pub fn point_in_loops(loops: &[Polyline], p: Vec2) -> bool {
    if !p.is_finite() || !all_finite(loops) {
        return false;
    }
    let qloops = build_query_loops(loops);
    point_in_query_loops(&qloops, p)
}

fn extract_presplit_segments(loops: &[Polyline], tol: f64, out: &mut Vec<Segment>) -> Result<(), BoolError> {
    for poly in loops {
        let closed_poly = Polyline { vertices: poly.vertices.clone(), closed: true };
        for seg in closed_poly.segments() {
            if seg.len() <= tol {
                continue;
            }
            match seg {
                Segment::Line(_) => {
                    if out.len() >= MAX_INPUT_SEGMENTS {
                        return Err(BoolError::TooComplex);
                    }
                    out.push(seg);
                }
                Segment::Arc { arc, ccw } => {
                    let sweep = arc.sweep();
                    let parts = if sweep > 1.5 * PI {
                        3
                    } else if sweep > 0.98 * PI {
                        2
                    } else {
                        1
                    };
                    if out.len() + parts > MAX_INPUT_SEGMENTS {
                        return Err(BoolError::TooComplex);
                    }
                    if parts == 1 {
                        out.push(seg);
                    } else {
                        let pf = f64::from(u32::try_from(parts).unwrap_or(2));
                        let ts: Vec<f64> = (0..=parts).map(|i| f64::from(u32::try_from(i).unwrap_or(0)) / pf).collect();
                        out.extend(split_arc_by_ts(arc, ccw, &ts));
                    }
                }
            }
        }
    }
    Ok(())
}

fn param_on_segment(seg: &Segment, p: Vec2, tol: f64) -> Option<f64> {
    match seg {
        Segment::Line(l) => {
            let len = l.len();
            if len <= tol {
                return None;
            }
            let t = l.param_of(p);
            let pad = (tol / len).min(0.25);
            if t < -pad || t > 1.0 + pad {
                return None;
            }
            let tc = t.clamp(0.0, 1.0);
            (l.at(tc).dist(p) <= tol).then_some(tc)
        }
        Segment::Arc { arc, ccw } => {
            if (p.dist(arc.center) - arc.radius).abs() > tol || arc.radius <= tol {
                return None;
            }
            let sweep = arc.sweep();
            let ang_pad = (tol / arc.radius).min(0.25);
            let d = norm_angle(arc.center.angle_to(p) - arc.start);
            let t_ccw = if d <= sweep {
                d / sweep
            } else if d >= TAU - ang_pad {
                0.0
            } else if d - sweep <= ang_pad {
                1.0
            } else {
                return None;
            };
            let tc = t_ccw.clamp(0.0, 1.0);
            Some(if *ccw { tc } else { 1.0 - tc })
        }
    }
}

fn split_segment_interval(seg: &Segment, t0: f64, t1: f64, tol: f64) -> Option<Segment> {
    if t1 - t0 <= 1e-11 {
        return None;
    }
    let piece = match *seg {
        Segment::Line(l) => Segment::Line(Line::new(l.at(t0), l.at(t1))),
        Segment::Arc { arc, ccw } => {
            let sweep = arc.sweep();
            let (u0, u1) = if ccw { (t0, t1) } else { (1.0 - t1, 1.0 - t0) };
            let a0 = arc.start + sweep * u0;
            let a1 = arc.start + sweep * u1;
            let sub_sweep = ccw_diff(a0, a1);
            if sub_sweep <= 1e-12 || sub_sweep * arc.radius <= tol {
                return None;
            }
            Segment::Arc { arc: Arc::new(arc.center, arc.radius, a0, a1), ccw }
        }
    };
    (piece.len() > tol).then_some(piece)
}

fn ccw_diff(start: f64, end: f64) -> f64 {
    let d = norm_angle(end - start);
    if d >= TAU - 1e-12 { 0.0 } else { d }
}

fn collect_split_params(segs: &[Segment], tol: f64) -> Result<Vec<Vec<f64>>, BoolError> {
    let n = segs.len();
    let boxes: Vec<Bounds2> = segs.iter().map(|s| s.bounds().expand(tol * 2.0)).collect();
    let mut splits = vec![vec![0.0_f64, 1.0_f64]; n];
    let mut tests = 0usize;

    let mut test_pair = |i: usize, j: usize| -> Result<(), BoolError> {
        let (Some(si), Some(sj)) = (segs.get(i), segs.get(j)) else { return Ok(()) };
        let (Some(bi), Some(bj)) = (boxes.get(i), boxes.get(j)) else { return Ok(()) };
        if !bi.intersects(bj) {
            return Ok(());
        }
        tests += 1;
        if tests > MAX_PAIR_TESTS {
            return Err(BoolError::TooComplex);
        }
        for hit in intersect_segments(si, sj) {
            if let Some(ti) = param_on_segment(si, hit, tol * 4.0)
                && let Some(v) = splits.get_mut(i)
            {
                v.push(ti);
            }
            if let Some(tj) = param_on_segment(sj, hit, tol * 4.0)
                && let Some(v) = splits.get_mut(j)
            {
                v.push(tj);
            }
        }
        for pt in [si.start(), si.end()] {
            if let Some(tj) = param_on_segment(sj, pt, tol * 2.0)
                && let Some(v) = splits.get_mut(j)
            {
                v.push(tj);
            }
        }
        for pt in [sj.start(), sj.end()] {
            if let Some(ti) = param_on_segment(si, pt, tol * 2.0)
                && let Some(v) = splits.get_mut(i)
            {
                v.push(ti);
            }
        }
        Ok(())
    };

    if n <= 96 {
        for i in 0..n {
            for j in (i + 1)..n {
                test_pair(i, j)?;
            }
        }
    } else {
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| {
            let ma = boxes.get(a).map_or(0.0, |r| r.min.x);
            let mb = boxes.get(b).map_or(0.0, |r| r.min.x);
            ma.total_cmp(&mb)
        });
        for pos in 0..n {
            let Some(&i) = order.get(pos) else { continue };
            let Some(bi) = boxes.get(i) else { continue };
            for &j in order.iter().skip(pos + 1) {
                let Some(bj) = boxes.get(j) else { continue };
                if bj.min.x > bi.max.x {
                    break;
                }
                test_pair(i, j)?;
            }
        }
    }

    for (seg, ts) in segs.iter().zip(&mut splits) {
        ts.sort_by(f64::total_cmp);
        let len = seg.len().max(tol);
        let t_eps = (tol / len).max(1e-11);
        let mut dedup: Vec<f64> = Vec::with_capacity(ts.len());
        for &t in ts.iter() {
            if dedup.last().is_none_or(|&prev| (t - prev) > t_eps && seg.at(t).dist(seg.at(prev)) > tol) {
                dedup.push(t);
            }
        }
        if dedup.last().is_none_or(|&last| (1.0 - last) > 1e-12) {
            if dedup.len() >= 2 && seg.at(1.0).dist(seg.at(*dedup.last().unwrap_or(&0.0))) <= tol {
                if let Some(last) = dedup.last_mut() {
                    *last = 1.0;
                }
            } else {
                dedup.push(1.0);
            }
        }
        *ts = dedup;
    }
    Ok(splits)
}

#[expect(clippy::cast_possible_truncation, reason = "Quantized vertex bin coordinates are centered on a bounded drawing region.")]
fn cell_bin(p: Vec2, q: f64) -> (i64, i64) {
    ((p.x / q).round() as i64, (p.y / q).round() as i64)
}

struct VertexWelder {
    verts: Vec<Vec2>,
    bins: HashMap<(i64, i64), Vec<usize>>,
    q: f64,
    tol: f64,
}

impl VertexWelder {
    fn new(tol: f64) -> Self {
        Self { verts: Vec::new(), bins: HashMap::new(), q: (tol * 2.0).max(1e-12), tol }
    }

    fn snap(&mut self, p: Vec2) -> usize {
        let (bx, by) = cell_bin(p, self.q);
        let mut best: Option<(f64, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                let Some(list) = self.bins.get(&(bx + dx, by + dy)) else { continue };
                for &idx in list {
                    let Some(&vp) = self.verts.get(idx) else { continue };
                    let d = vp.dist(p);
                    if d <= self.tol && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, idx));
                    }
                }
            }
        }
        if let Some((_, idx)) = best {
            return idx;
        }
        let idx = self.verts.len();
        self.verts.push(p);
        self.bins.entry((bx, by)).or_default().push(idx);
        idx
    }
}

fn reanchor_segment(u_pt: Vec2, v_pt: Vec2, seg: &Segment, tol: f64) -> Option<Segment> {
    if u_pt.near(v_pt, tol) {
        return None;
    }
    match *seg {
        Segment::Line(_) => Some(Segment::Line(Line::new(u_pt, v_pt))),
        Segment::Arc { arc, ccw } => {
            let signed_sweep = if ccw { arc.sweep() } else { -arc.sweep() };
            let bulge = arc_to_bulge(signed_sweep);
            if let Some((new_arc, new_ccw)) = bulge_to_arc(u_pt, v_pt, bulge) {
                Some(Segment::Arc { arc: new_arc, ccw: new_ccw })
            } else {
                Some(Segment::Line(Line::new(u_pt, v_pt)))
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ArrEdge {
    u: usize,
    v: usize,
    seg: Segment, // oriented u -> v
    bb: Bounds2,
}

#[derive(Clone, Copy)]
struct HalfEdge {
    from: usize,
    to: usize,
    seg: Segment, // oriented from -> to
    used: bool,
}

impl HalfEdge {
    fn curvature_start(&self) -> f64 {
        match self.seg {
            Segment::Line(_) => 0.0,
            Segment::Arc { arc, ccw } => {
                if arc.radius <= 1e-12 {
                    0.0
                } else if ccw {
                    1.0 / arc.radius
                } else {
                    -1.0 / arc.radius
                }
            }
        }
    }

    fn curvature_end(&self) -> f64 {
        self.curvature_start()
    }
}

fn point_seg_dist(p: Vec2, seg: &Segment) -> f64 {
    seg.closest(p).dist(p)
}

fn eval_op(in_a: bool, in_b: bool, op: BoolOp) -> bool {
    match op {
        BoolOp::Union => in_a || in_b,
        BoolOp::Subtract => in_a && !in_b,
        BoolOp::Intersect => in_a && in_b,
    }
}

fn rank_cw(dir: Vec2, curv: f64, d_ref: Vec2, c_ref: f64) -> (u8, f64, f64) {
    if dir.dist(d_ref) <= 1e-7 {
        if curv <= c_ref { (0, 0.0, -curv) } else { (2, 0.0, -curv) }
    } else {
        let cw = norm_angle(dir.cross(d_ref).atan2(dir.dot(d_ref)));
        (1, cw, -curv)
    }
}

fn closer_cw(a_dir: Vec2, a_curv: f64, b_dir: Vec2, b_curv: f64, d_ref: Vec2, c_ref: f64) -> bool {
    let (ra, cwa, ka) = rank_cw(a_dir, a_curv, d_ref, c_ref);
    let (rb, cwb, kb) = rank_cw(b_dir, b_curv, d_ref, c_ref);
    if ra != rb {
        return ra < rb;
    }
    if ra == 1 && (a_dir.cross(b_dir).abs() > 1e-7 || a_dir.dot(b_dir) < 0.0) {
        return cwa < cwb;
    }
    ka < kb
}

fn merge_pair(prev: Segment, seg: Segment, tol: f64) -> Option<Segment> {
    match (prev, seg) {
        (Segment::Line(l1), Segment::Line(l2)) => {
            let d1 = l1.dir();
            let d2 = l2.dir();
            (d1.cross(d2).abs() <= 1e-9 && d1.dot(d2) > 0.0 && l1.b.near(l2.a, tol * 4.0)).then(|| Segment::Line(Line::new(l1.a, l2.b)))
        }
        (Segment::Arc { arc: a1, ccw: c1 }, Segment::Arc { arc: a2, ccw: c2 }) if c1 == c2 => {
            let same_circle = a1.center.near(a2.center, tol * 8.0) && (a1.radius - a2.radius).abs() <= tol * 8.0;
            let s_sum = a1.sweep() + a2.sweep();
            if same_circle && s_sum <= PI + 1e-6 && prev.end().near(seg.start(), tol * 4.0) {
                let (start_ang, end_ang) = if c1 { (a1.start, a1.start + s_sum) } else { (a2.start, a2.start + s_sum) };
                Some(Segment::Arc { arc: Arc::new(a1.center, a1.radius, start_ang, end_ang), ccw: c1 })
            } else {
                None
            }
        }
        _ => None,
    }
}

fn simplify_loop(segs: Vec<Segment>, tol: f64) -> Polyline {
    if segs.is_empty() {
        return Polyline::default();
    }
    let mut merged: Vec<Segment> = Vec::with_capacity(segs.len());
    for seg in segs {
        match merged.last_mut().and_then(|prev| merge_pair(*prev, seg, tol).map(|m| (prev, m))) {
            Some((prev, m)) => *prev = m,
            None => merged.push(seg),
        }
    }
    if merged.len() >= 2
        && let (Some(&last), Some(&first)) = (merged.last(), merged.first())
        && let Some(m) = merge_pair(last, first, tol)
    {
        if let Some(f) = merged.first_mut() {
            *f = m;
        }
        merged.pop();
    }

    let vertices = merged
        .iter()
        .map(|s| match *s {
            Segment::Line(l) => PolyVertex::new(l.a),
            Segment::Arc { arc, ccw } => {
                let signed = if ccw { arc.sweep() } else { -arc.sweep() };
                PolyVertex::with_bulge(s.start(), arc_to_bulge(signed))
            }
        })
        .collect();
    Polyline { vertices, closed: true }
}

fn build_arrangement(a_shifted: &[Polyline], b_shifted: &[Polyline], tol: f64) -> Result<(Vec<ArrEdge>, usize), BoolError> {
    let mut segs = Vec::new();
    extract_presplit_segments(a_shifted, tol, &mut segs)?;
    extract_presplit_segments(b_shifted, tol, &mut segs)?;
    if segs.is_empty() {
        return Ok((Vec::new(), 0));
    }

    let split_params = collect_split_params(&segs, tol)?;
    let mut raw_pieces = Vec::new();
    for (seg, ts) in segs.iter().zip(&split_params) {
        for w in ts.windows(2) {
            let (Some(&t0), Some(&t1)) = (w.first(), w.get(1)) else { continue };
            if let Some(piece) = split_segment_interval(seg, t0, t1, tol) {
                if raw_pieces.len() >= MAX_SUB_SEGMENTS {
                    return Err(BoolError::TooComplex);
                }
                raw_pieces.push(piece);
            }
        }
    }

    let mut welder = VertexWelder::new(tol);
    let mut bucket_map: HashMap<(usize, usize), Vec<ArrEdge>> = HashMap::new();
    let mut arr_edges: Vec<ArrEdge> = Vec::new();

    for piece in raw_pieces {
        let u = welder.snap(piece.start());
        let v = welder.snap(piece.end());
        if u == v {
            continue;
        }
        let (Some(&pu), Some(&pv)) = (welder.verts.get(u), welder.verts.get(v)) else { continue };
        let Some(snapped) = reanchor_segment(pu, pv, &piece, tol) else { continue };
        let canon = if u < v {
            ArrEdge { u, v, seg: snapped, bb: snapped.bounds() }
        } else {
            let rev = snapped.reversed();
            ArrEdge { u: v, v: u, seg: rev, bb: rev.bounds() }
        };
        let mid = canon.seg.at(0.5);
        let list = bucket_map.entry((canon.u, canon.v)).or_default();
        if list.iter().any(|existing| existing.seg.at(0.5).dist(mid) <= tol * 4.0) {
            continue;
        }
        list.push(canon);
        arr_edges.push(canon);
    }

    Ok((arr_edges, welder.verts.len()))
}

fn classify_half_edges(
    arr_edges: &[ArrEdge],
    vertex_count: usize,
    a_shifted: &[Polyline],
    b_shifted: &[Polyline],
    op: BoolOp,
    scale: f64,
) -> (Vec<HalfEdge>, Vec<Vec<usize>>) {
    let q_a = build_query_loops(a_shifted);
    let q_b = build_query_loops(b_shifted);
    let mut half_edges: Vec<HalfEdge> = Vec::new();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); vertex_count];

    for (idx, edge) in arr_edges.iter().enumerate() {
        let m = edge.seg.at(0.5);
        let mut d_min = f64::INFINITY;
        for (other_idx, other) in arr_edges.iter().enumerate() {
            if other_idx != idx && other.bb.expand(d_min.min(scale)).contains(m) {
                d_min = d_min.min(point_seg_dist(m, &other.seg));
            }
        }
        let mut cap = (0.1 * edge.seg.len()).min(scale * 1e-4);
        if let Segment::Arc { arc, .. } = edge.seg {
            cap = cap.min(0.1 * arc.radius);
        }
        let eps_probe = if d_min.is_finite() { (0.25 * d_min).min(cap) } else { cap };
        if !(eps_probe > 0.0 && eps_probe.is_finite()) {
            continue;
        }
        let n_left = edge.seg.tangent(0.5).perp();
        let p_left = m + n_left * eps_probe;
        let p_right = m - n_left * eps_probe;
        let keep_left = eval_op(point_in_query_loops(&q_a, p_left), point_in_query_loops(&q_b, p_left), op);
        let keep_right = eval_op(point_in_query_loops(&q_a, p_right), point_in_query_loops(&q_b, p_right), op);

        if keep_left && !keep_right {
            let hid = half_edges.len();
            half_edges.push(HalfEdge { from: edge.u, to: edge.v, seg: edge.seg, used: false });
            if let Some(list) = adj.get_mut(edge.u) {
                list.push(hid);
            }
        } else if !keep_left && keep_right {
            let hid = half_edges.len();
            half_edges.push(HalfEdge { from: edge.v, to: edge.u, seg: edge.seg.reversed(), used: false });
            if let Some(list) = adj.get_mut(edge.v) {
                list.push(hid);
            }
        }
    }

    (half_edges, adj)
}

fn trace_kept_loops(mut half_edges: Vec<HalfEdge>, adj: &[Vec<usize>], origin: Vec2, tol: f64) -> Result<Vec<Polyline>, BoolError> {
    let mut out_loops = Vec::new();
    let max_walk = half_edges.len().saturating_add(2);

    for start_id in 0..half_edges.len() {
        let Some(first) = half_edges.get(start_id) else { continue };
        if first.used {
            continue;
        }
        let start_v = first.from;
        let mut chain: Vec<Segment> = Vec::new();
        let mut cur_id = start_id;
        let mut closed_ok = false;

        for _ in 0..max_walk {
            let (cur_to, cur_seg, cur_c_end) = {
                let Some(he) = half_edges.get_mut(cur_id) else { break };
                if he.used {
                    break;
                }
                he.used = true;
                (he.to, he.seg, he.curvature_end())
            };
            chain.push(cur_seg);
            if cur_to == start_v {
                closed_ok = true;
                break;
            }
            let d_in_rev = -cur_seg.tangent(1.0);
            let c_in_rev = -cur_c_end;
            let Some(cands) = adj.get(cur_to) else { break };
            let mut best_next: Option<usize> = None;
            for &cand_id in cands {
                let Some(cand) = half_edges.get(cand_id) else { continue };
                if cand.used {
                    continue;
                }
                let cand_dir = cand.seg.tangent(0.0);
                let cand_curv = cand.curvature_start();
                let replace = match best_next.and_then(|id| half_edges.get(id)) {
                    None => true,
                    Some(prev) => closer_cw(cand_dir, cand_curv, prev.seg.tangent(0.0), prev.curvature_start(), d_in_rev, c_in_rev),
                };
                if replace {
                    best_next = Some(cand_id);
                }
            }
            let Some(next_id) = best_next else { break };
            cur_id = next_id;
        }

        if closed_ok && !chain.is_empty() {
            let poly = simplify_loop(chain, tol);
            if poly.vertices.len() >= 2 && poly.area().abs() > tol * tol {
                if out_loops.len() >= MAX_OUTPUT_LOOPS {
                    return Err(BoolError::TooComplex);
                }
                out_loops.push(Polyline { vertices: poly.vertices.into_iter().map(|v| PolyVertex { p: v.p + origin, ..v }).collect(), closed: true });
            }
        }
    }

    Ok(out_loops)
}

/// Compute exact 2D boolean combination of two line+arc closed loop sets.
pub fn boolean_regions(a: &[Polyline], b: &[Polyline], op: BoolOp) -> Result<Vec<Polyline>, BoolError> {
    if !all_finite(a) || !all_finite(b) {
        return Err(BoolError::NonFinite);
    }
    if a.is_empty() && b.is_empty() {
        return Ok(Vec::new());
    }
    if a.is_empty() {
        return Ok(match op {
            BoolOp::Union => b.to_vec(),
            BoolOp::Subtract | BoolOp::Intersect => Vec::new(),
        });
    }
    if b.is_empty() {
        return Ok(match op {
            BoolOp::Union | BoolOp::Subtract => a.to_vec(),
            BoolOp::Intersect => Vec::new(),
        });
    }

    let mut overall = Bounds2::EMPTY;
    for l in a.iter().chain(b.iter()) {
        overall = overall.union(&l.bounds());
    }
    if overall.is_empty() {
        return Ok(Vec::new());
    }
    let origin = overall.min;
    let scale = overall.width().max(overall.height()).max(1.0);
    let tol = (scale * 1e-9).max(1e-10);

    let a_shifted = shift_loops(a, -origin);
    let b_shifted = shift_loops(b, -origin);
    let (arr_edges, vertex_count) = build_arrangement(&a_shifted, &b_shifted, tol)?;
    if arr_edges.is_empty() {
        return Ok(Vec::new());
    }
    let (half_edges, adj) = classify_half_edges(&arr_edges, vertex_count, &a_shifted, &b_shifted, op, scale);
    trace_kept_loops(half_edges, &adj, origin, tol)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Polyline {
        Polyline::from_points(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)], true)
    }

    fn circle_poly(c: Vec2, r: f64) -> Polyline {
        let p0 = c + Vec2::new(r, 0.0);
        let p1 = c + Vec2::new(-r, 0.0);
        Polyline { vertices: vec![PolyVertex::with_bulge(p0, 1.0), PolyVertex::with_bulge(p1, 1.0)], closed: true }
    }

    fn total_area(loops: &[Polyline]) -> f64 {
        loops.iter().map(Polyline::area).sum()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6 * b.abs().max(1.0)
    }

    #[test]
    fn overlapping_squares_union_subtract_intersect() {
        let a = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let b = vec![rect(5.0, 5.0, 15.0, 15.0)];

        let u = boolean_regions(&a, &b, BoolOp::Union).unwrap();
        assert_eq!(u.len(), 1);
        assert!(near(total_area(&u), 175.0), "union area={}", total_area(&u));

        let s = boolean_regions(&a, &b, BoolOp::Subtract).unwrap();
        assert_eq!(s.len(), 1);
        assert!(near(total_area(&s), 75.0), "subtract area={}", total_area(&s));
        assert!(point_in_loops(&s, Vec2::new(2.0, 2.0)));
        assert!(!point_in_loops(&s, Vec2::new(7.0, 7.0)));

        let i = boolean_regions(&a, &b, BoolOp::Intersect).unwrap();
        assert_eq!(i.len(), 1);
        assert!(near(total_area(&i), 25.0), "intersect area={}", total_area(&i));
    }

    #[test]
    fn shared_edge_and_corner_touching_squares() {
        let a = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let adj = vec![rect(10.0, 0.0, 20.0, 10.0)];

        let u = boolean_regions(&a, &adj, BoolOp::Union).unwrap();
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].vertices.len(), 4, "collinear edges should merge: {:?}", u[0].vertices);
        assert!(near(total_area(&u), 200.0));

        assert!(boolean_regions(&a, &adj, BoolOp::Intersect).unwrap().is_empty());
        let s = boolean_regions(&a, &adj, BoolOp::Subtract).unwrap();
        assert!(near(total_area(&s), 100.0));

        // Corner-to-corner pinch at (10, 10).
        let diag = vec![rect(10.0, 10.0, 15.0, 15.0)];
        let uc = boolean_regions(&a, &diag, BoolOp::Union).unwrap();
        assert_eq!(uc.len(), 2);
        assert!(near(total_area(&uc), 125.0));
        assert!(boolean_regions(&a, &diag, BoolOp::Intersect).unwrap().is_empty());
    }

    #[test]
    fn overlapping_and_tangent_circles_preserve_arcs() {
        let r = 5.0_f64;
        let d = 6.0_f64;
        let a = vec![circle_poly(Vec2::ZERO, r)];
        let b = vec![circle_poly(Vec2::new(d, 0.0), r)];
        let lens = 2.0 * r * r * (d / (2.0 * r)).acos() - 0.5 * d * (4.0 * r * r - d * d).sqrt();

        let i = boolean_regions(&a, &b, BoolOp::Intersect).unwrap();
        assert_eq!(i.len(), 1);
        assert!(near(total_area(&i), lens), "lens={lens}, got={}", total_area(&i));
        assert!(i[0].vertices.iter().all(|v| v.bulge.abs() > 1e-3), "arcs must stay arcs");

        let u = boolean_regions(&a, &b, BoolOp::Union).unwrap();
        assert_eq!(u.len(), 1);
        assert!(near(total_area(&u), 2.0 * PI * r * r - lens));

        let s = boolean_regions(&a, &b, BoolOp::Subtract).unwrap();
        assert_eq!(s.len(), 1);
        assert!(near(total_area(&s), PI * r * r - lens));

        // Externally tangent circles at (5, 0).
        let tan_ext = vec![circle_poly(Vec2::new(10.0, 0.0), r)];
        assert!(boolean_regions(&a, &tan_ext, BoolOp::Intersect).unwrap().is_empty());
        let ut = boolean_regions(&a, &tan_ext, BoolOp::Union).unwrap();
        assert_eq!(ut.len(), 2);
        assert!(near(total_area(&ut), 2.0 * PI * r * r));
    }

    #[test]
    fn mixed_rect_circle_split_and_large_coords_and_non_finite() {
        // Subtracting a wide vertical rectangle from a circle splits it into two caps.
        let circ = vec![circle_poly(Vec2::ZERO, 5.0)];
        let strip = vec![rect(-2.0, -10.0, 2.0, 10.0)];
        let caps = boolean_regions(&circ, &strip, BoolOp::Subtract).unwrap();
        assert_eq!(caps.len(), 2, "expected 2 disconnected caps, got {}", caps.len());
        assert!(point_in_loops(&caps, Vec2::new(-3.5, 0.0)));
        assert!(point_in_loops(&caps, Vec2::new(3.5, 0.0)));
        assert!(!point_in_loops(&caps, Vec2::ZERO));

        // Rectangle minus overlapping circle.
        let r = vec![rect(0.0, 0.0, 10.0, 10.0)];
        let c = vec![circle_poly(Vec2::new(10.0, 5.0), 3.0)];
        let cutout = boolean_regions(&r, &c, BoolOp::Subtract).unwrap();
        assert!(near(total_area(&cutout), 100.0 - 0.5 * PI * 9.0));

        // Large survey coordinates (~1e6).
        let off = Vec2::new(1_000_000.0, 2_000_000.0);
        let far_a = vec![rect(off.x, off.y, off.x + 10.0, off.y + 10.0)];
        let far_b = vec![rect(off.x + 4.0, off.y + 4.0, off.x + 14.0, off.y + 14.0)];
        let far_i = boolean_regions(&far_a, &far_b, BoolOp::Intersect).unwrap();
        assert_eq!(far_i.len(), 1);
        assert!(near(total_area(&far_i), 36.0));
        assert!(point_in_loops(&far_i, off + Vec2::new(7.0, 7.0)));

        // Non-finite inputs fail cleanly.
        let bad = vec![Polyline::from_points(&[Vec2::new(f64::NAN, 0.0), Vec2::X, Vec2::Y], true)];
        assert_eq!(boolean_regions(&bad, &r, BoolOp::Union), Err(BoolError::NonFinite));
    }
}
