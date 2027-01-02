use super::trim::{param_on, replace_with_pieces, sub_polyline};
use super::{
    Accept, Arc, EngineError, Entity, EntityKind, Handle, Input, Interactive, Line, PolyVertex, Polyline, Prompt, Result, Segment, Session, Step,
    Value, Vec2, arc, bad, json, lwpoly, norm_angle, point_param, point_req, targets,
};
use crate::cmd::curves;

/// What a break left: the object (kept, reshaped) then the new pieces, and those of them that are
/// splines without fit points though the one split at a point had them.
pub(crate) struct Broken {
    handles: Vec<Handle>,
    without_fit: Vec<Handle>,
}

impl Broken {
    fn json(&self) -> Value {
        let hex = |hs: &[Handle]| hs.iter().map(|h| h.hex()).collect::<Vec<_>>();
        let mut r = json!({ "handles": hex(&self.handles) });
        if !self.without_fit.is_empty() {
            r["withoutFitPoints"] = json!(hex(&self.without_fit));
        }
        r
    }
}

/// Break `h` between two points (or at one point when p1 == p2).
pub(crate) fn break_entity(s: &mut Session, h: Handle, p1: Vec2, p2: Vec2) -> Result<Broken> {
    if crate::cmd::curves::is_locked(s, h) {
        return Err(EngineError::Other("The object is on a locked layer.".into()));
    }
    let e = s.doc()?.entity(h).map(|e| (**e).clone()).ok_or_else(|| EngineError::Other("no such object".into()))?;
    // Which pieces (by place in `pieces`) lost the spline's fit points.
    let mut lost_fit: Vec<usize> = Vec::new();
    let pieces: Vec<EntityKind> = match &e.kind {
        EntityKind::Line(l) => {
            let ln = Line::new(l.a.xy(), l.b.xy());
            let (mut t1, mut t2) = (ln.param_of(p1).clamp(0.0, 1.0), ln.param_of(p2).clamp(0.0, 1.0));
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            let at3 = |t: f64| ln.at(t).to3(l.a.z + (l.b.z - l.a.z) * t);
            let mut v = Vec::new();
            if t1 > 1e-12 {
                v.push(EntityKind::Line(cadcraft_doc::Line { a: l.a, b: at3(t1) }));
            }
            if t2 < 1.0 - 1e-12 {
                v.push(EntityKind::Line(cadcraft_doc::Line { a: at3(t2), b: l.b }));
            }
            v
        }
        EntityKind::Circle(c) => {
            if p1.near(p2, 1e-12) {
                return Err(EngineError::Other("Arc cannot be full 360 degrees".into()));
            }
            let a1 = c.center.xy().angle_to(p1);
            let a2 = c.center.xy().angle_to(p2);
            // AutoCAD removes the CCW portion from the first to the second point.
            vec![arc(&Arc::new(c.center.xy(), c.radius, a2, a1))]
        }
        EntityKind::Arc(a) => {
            let ga = Arc::new(a.center.xy(), a.radius, a.start, a.end);
            let par = |p: Vec2| norm_angle(ga.center.angle_to(p) - ga.start).min(ga.sweep());
            let (mut t1, mut t2) = (par(p1), par(p2));
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            let mut v = Vec::new();
            if t1 > 1e-12 {
                v.push(arc(&Arc::new(ga.center, ga.radius, ga.start, ga.start + t1)));
            }
            if t2 < ga.sweep() - 1e-12 {
                v.push(arc(&Arc::new(ga.center, ga.radius, ga.start + t2, ga.end)));
            }
            v
        }
        EntityKind::LwPolyline(p) => {
            let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
            let segs = pl.segments();
            let widths = pl.segment_widths();
            let total: f64 = segs.iter().map(Segment::len).sum();
            let lp = |q: Vec2| {
                let mut acc = 0.0;
                let mut best = (f64::INFINITY, 0.0);
                for s in &segs {
                    let c = s.closest(q);
                    let dd = c.dist(q);
                    if dd < best.0 {
                        best = (dd, acc + param_on(s, c) * s.len());
                    }
                    acc += s.len();
                }
                best.1
            };
            let (mut t1, mut t2) = (lp(p1), lp(p2));
            if p.closed {
                let (lo, hi) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
                let tol = 1e-9 * (1.0 + total);
                if hi - lo < tol {
                    // One point: the outline opens at its start vertex and splits at the point;
                    // at the start vertex itself it stays whole and closed.
                    if lo < tol || lo > total - tol {
                        return Ok(Broken { handles: vec![h], without_fit: Vec::new() });
                    }
                    vec![lwpoly(sub_polyline(&segs, &widths, 0.0, lo), false), lwpoly(sub_polyline(&segs, &widths, lo, total), false)]
                } else {
                    // The stretch between the points that doesn't run through the start vertex
                    // goes, whichever point came first; what is left runs from the later point
                    // round through the start vertex to the earlier one.
                    let doubled: Vec<Segment> = segs.iter().chain(segs.iter()).copied().collect();
                    vec![lwpoly(sub_polyline(&doubled, &widths, hi, lo + total), false)]
                }
            } else {
                if t1 > t2 {
                    std::mem::swap(&mut t1, &mut t2);
                }
                let mut v = Vec::new();
                if t1 > 1e-12 {
                    v.push(lwpoly(sub_polyline(&segs, &widths, 0.0, t1), false));
                }
                if t2 < total - 1e-12 {
                    v.push(lwpoly(sub_polyline(&segs, &widths, t2, total), false));
                }
                v
            }
        }
        // An open spline is cut by knot insertion, so each piece follows the original exactly. Split
        // at one point, a piece keeps fit points where they give that same curve; otherwise the
        // pieces are control-point splines, without fit data (as TRIM leaves them). A closed
        // spline, or one that is invalid or has weights that aren't positive, is left alone.
        EntityKind::Spline(sp) if !sp.closed && sp.is_valid() && weights_positive(sp) => match break_spline(sp, p1, p2) {
            Some(mut v) => {
                if let [a, b] = v.as_mut_slice()
                    && a.domain().1 == b.domain().0
                    && !sp.fit.is_empty()
                {
                    // The original is checked against its own fit data once, for both pieces.
                    let kept = sp.pieces_with_fit(&[(*a).clone(), (*b).clone()]);
                    for (i, (piece, with_fit)) in [a, b].into_iter().zip(kept).enumerate() {
                        match with_fit {
                            Some(with_fit) => *piece = with_fit,
                            None => lost_fit.push(i),
                        }
                    }
                }
                v.into_iter().map(EntityKind::Spline).collect()
            }
            None => return Err(EngineError::Other("Cannot break that object.".into())),
        },
        _ => return Err(EngineError::Other("Cannot break that object.".into())),
    };
    let handles = replace_with_pieces(s, h, pieces)?;
    let without_fit: Vec<Handle> = lost_fit.iter().filter_map(|i| handles.get(*i).copied()).collect();
    if !without_fit.is_empty() {
        s.echo(format!("{} of {} pieces left without fit points: they would change the curve.", without_fit.len(), handles.len()));
    }
    Ok(Broken { handles, without_fit })
}

/// A finite positive weight for every control point (or no weights: a plain B-spline).
fn weights_positive(sp: &cadcraft_geom::Spline) -> bool {
    (sp.weights.is_empty() || sp.weights.len() == sp.control.len()) && sp.weights_positive()
}

/// The pieces of an open spline left by a break from `p1` to `p2`: what lies before the first
/// point and after the second, each cut exactly where the point is ([`cut_between`]). The two
/// may be one point, which splits the spline there. `None` when the break can't be made: a cut
/// the spline can't take, or one point at or beyond an end, where nothing is split off.
///
/// Nothing is decided by how far apart two parameters are: a knot span can be as short as
/// wanted in parameter and long on the drawing. A piece is left out only when it is one place
/// on the drawing, with all its control points there.
fn break_spline(sp: &cadcraft_geom::Spline, p1: Vec2, p2: Vec2) -> Option<Vec<cadcraft_geom::Spline>> {
    let (lo, hi) = sp.domain();
    if !(lo.is_finite() && hi.is_finite() && hi > lo) {
        return None;
    }
    // Cut the clamped form of the curve, the same curve and domain. An unclamped spline's cut
    // makes no cut at the range end, so a piece from there would keep control points far from
    // the curve, and neither `is_point` nor `on_knot` could measure what the piece is. It is
    // clamped exactly: `Spline::clamped` takes knots within 1e-12 for one, and nothing has
    // scaled them apart here as `cut_between` does.
    let sp = &sp.clamped_exactly()?;
    // One place on the drawing is measured by the size of the curve, wherever it lies, with
    // room for the rounding of coordinates that far from the origin.
    let frame = cadcraft_geom::Bounds2::from_points(sp.control.iter().copied());
    let reach = frame.corners().iter().fold(0.0_f64, |m, c| m.max(c.x.abs()).max(c.y.abs()));
    let same_place = 1e-9 * frame.width().max(frame.height()) + 8.0 * f64::EPSILON * reach;
    // The curve lies within its control points (the weights are positive).
    let is_point = |piece: &cadcraft_geom::Spline| {
        let frame = cadcraft_geom::Bounds2::from_points(piece.control.iter().copied());
        frame.width().max(frame.height()) <= same_place
    };
    // A point that is one place with a knot beside it is cut on the knot, so no piece gets a
    // sliver of a knot span at its end. What counts is the stretch of the curve from the point
    // to the knot on the drawing, never how close the two are in parameter.
    let on_knot = |t: f64| {
        let after = sp.knots.partition_point(|k| *k < t);
        let beside = [after.checked_sub(1).and_then(|i| sp.knots.get(i)), sp.knots.get(after)];
        if beside.contains(&Some(&t)) {
            return t;
        }
        let one_place = |k: &f64| cut_between(sp, k.min(t), k.max(t)).is_some_and(|stretch| is_point(&stretch));
        beside.into_iter().flatten().copied().find(one_place).unwrap_or(t)
    };
    let (mut t1, mut t2) = (on_knot(crate::cmd::curves::spline_param_of(sp, p1)), on_knot(crate::cmd::curves::spline_param_of(sp, p2)));
    if t1 > t2 {
        std::mem::swap(&mut t1, &mut t2);
    }
    let mut v = Vec::new();
    for (from, to) in [(lo, t1), (t2, hi)] {
        if to <= from {
            continue;
        }
        let piece = cut_between(sp, from, to)?;
        if !is_point(&piece) {
            v.push(piece);
        }
    }
    if v.len() == 2 {
        return Some(v);
    }
    // With nothing taken away between the two points and nothing split off, the point is an end
    // of the curve. A stretch between them that can't be cut out can't be measured either: the
    // break is then refused, not taken for one that removes something.
    if t2 <= t1 {
        return None;
    }
    (!is_point(&cut_between(sp, t1, t2)?)).then_some(v)
}

/// The stretch of `sp` from parameter `from` to `to`, cut exactly there; `None` when it can't be.
///
/// [`cadcraft_geom::Spline::sub_between`] takes parameters closer than 1e-12 for one: it then
/// leaves a cut out, can't make it, or takes a knot close by for the cut and leaves the curve.
/// So the knots are scaled up for the cut by a power of two, which is exact and leaves the curve
/// as it is, until each cut is well clear of the other and of every knot it is not on, and the
/// piece gets its knots scaled back. A cut that can't be brought clear is refused, and so is a
/// piece that still does not start and end where asked.
fn cut_between(sp: &cadcraft_geom::Spline, from: f64, to: f64) -> Option<cadcraft_geom::Spline> {
    let (lo, hi) = sp.domain();
    let largest = sp.knots.iter().fold(0.0_f64, |m, k| m.max(k.abs()));
    if !(hi > lo && largest.is_finite()) {
        return None;
    }
    // How near a cut comes to the other cut or to a knot it is not on. Near zero that can be far
    // less than the 1e-12 above while the whole range is long. A range end is no cut:
    // `sub_between` makes none there, so it needs no room from the knots.
    let cuts: Vec<f64> = [(from, lo), (to, hi)].into_iter().filter(|(c, end)| c != end).map(|(c, _)| c).collect();
    let nearest =
        sp.knots.iter().chain(&cuts).flat_map(|k| cuts.iter().map(move |c| (k - c).abs())).filter(|d| *d > 0.0).fold(f64::INFINITY, f64::min);
    // That gets at least 1 long, as far as the knots stay well inside f64 (under 2^900). It can
    // need a factor past what one f64 holds (2^1030 for a range of 2^-970), so the doublings are
    // counted and applied as two factors, each well inside f64.
    let (clear, too_large) = (1.0, 2.0_f64.powi(900));
    let (mut nearest, mut top, mut doublings) = (nearest, largest, 0_i32);
    while nearest < clear && top < too_large {
        nearest *= 2.0;
        top *= 2.0;
        doublings += 1;
    }
    if nearest < clear {
        return None;
    }
    let (first, second) = (2.0_f64.powi(doublings / 2), 2.0_f64.powi(doublings - doublings / 2));
    let (up, down) = (|k: f64| k * first * second, |k: f64| k / first / second);
    let mut scaled = sp.clone();
    for k in &mut scaled.knots {
        *k = up(*k);
    }
    let mut piece = scaled.sub_between(up(from), up(to))?;
    if piece.domain() != (up(from), up(to)) {
        return None;
    }
    for k in &mut piece.knots {
        *k = down(*k);
    }
    Some(piece)
}

pub(super) fn run_break(s: &mut Session, p: &Value) -> Result<Value> {
    let h = targets(s, p)?.first().copied().ok_or_else(|| bad("break", "`handle` is required"))?;
    let p1 = point_req("break", p, "p1")?;
    let p2 = point_param(p, "p2").unwrap_or(p1);
    Ok(break_entity(s, h, p1, p2)?.json())
}

pub(super) fn run_breakat(s: &mut Session, p: &Value) -> Result<Value> {
    let h = targets(s, p)?.first().copied().ok_or_else(|| bad("breakatpoint", "`handle` is required"))?;
    let at = point_req("breakatpoint", p, "at")?;
    Ok(break_entity(s, h, at, at)?.json())
}

/// A saved selection can span layouts. JOIN can work in a space other than the current
/// one, but must never erase objects in one space to extend a source in another.
fn spans_spaces<'a>(d: &cadcraft_doc::Drawing, hs: impl IntoIterator<Item = &'a Handle>) -> bool {
    let mut spaces = hs.into_iter().filter_map(|h| d.space_of(*h));
    spaces.next().is_some_and(|first| spaces.any(|space| space != first))
}

pub(crate) fn check_join_space<'a>(d: &cadcraft_doc::Drawing, hs: impl IntoIterator<Item = &'a Handle>) -> Result<()> {
    if spans_spaces(d, hs) {
        return Err(EngineError::Other("The objects are not in the same space.".into()));
    }
    Ok(())
}

/// Join lines/arcs/polylines that share endpoints into one polyline (or merge collinear lines).
pub(crate) fn join(s: &mut Session, hs: &[Handle]) -> Result<Option<Handle>> {
    check_join_space(s.doc()?, hs)?;
    if let Some(h) = crate::cmd::modify2::join_curves(s, hs)? {
        return Ok(Some(h));
    }
    if hs.iter().any(|h| crate::cmd::curves::is_locked(s, *h)) {
        return Err(EngineError::Other("An object is on a locked layer.".into()));
    }
    let hs = joinable_picks(s.doc()?, hs);
    let hs = &hs[..];
    if let Some(h) = join_on_source(s, hs)? {
        return Ok(Some(h));
    }
    let d = s.doc()?;
    // Each object JOIN can take, as the pieces it is made of: a line or an arc is one piece, an
    // open polyline its segments in order, each keeping its vertices, bulge and widths exactly.
    // Each also with whether it faces down: an arc or a polyline whose normal points down Z
    // (measured with 0,0,-1; a tilted one is taken the same way). A line faces up whatever its
    // normal (AutoCAD 2024 joins one with normal 0,0,-1 to a polyline facing up, and no line to a
    // polyline facing down; measured).
    let mut units: Vec<(bool, Vec<Piece>)> = Vec::new();
    for h in hs {
        let Some(e) = d.entity(*h) else { continue };
        let piece =
            |ends: (Vec2, Vec2), heights: (f64, f64), bulge: f64, widths: Option<(f64, f64)>| Piece { owner: *h, ends, heights, bulge, widths };
        // A line's own Z, an arc's centre Z, a polyline's elevation (negated for one facing down).
        let (h0, h1) = curves::end_heights(e);
        let unit: Vec<Piece> = match &e.kind {
            // A line of no length joins as AutoCAD 2024 joins it, a repeated vertex.
            EntityKind::Line(l) => vec![piece((l.a.xy(), l.b.xy()), (h0, h1), 0.0, None)],
            EntityKind::Arc(a) => {
                let arc = Arc::new(a.center.xy(), a.radius, a.start, a.end);
                vec![piece((arc.start_point(), arc.end_point()), (h0, h1), cadcraft_geom::arc_to_bulge(arc.sweep()), None)]
            }
            // Repeated vertices included: AutoCAD 2024 keeps them.
            EntityKind::LwPolyline(p) if !p.closed => p
                .vertices
                .windows(2)
                .map(|w| {
                    let widths = if p.const_width > 0.0 { (p.const_width, p.const_width) } else { (w[0].start_width, w[0].end_width) };
                    piece((w[0].p, w[1].p), (h0, h1), w[0].bulge, Some(widths))
                })
                .collect(),
            _ => Vec::new(),
        };
        if !unit.is_empty() {
            units.push((curves::faces_down(e), unit));
        }
    }
    if units.iter().map(|u| u.1.len()).sum::<usize>() < 2 {
        return Err(EngineError::Other("Select at least two objects to join.".into()));
    }
    // An object facing the other way from a polyline source stays out (AutoCAD 2024, measured: one
    // facing up takes no arc facing down, and one facing down no arc or polyline facing up). Onto a
    // line or an arc it wasn't measured (the core console's JOIN takes only collinear lines or arcs
    // on one circle onto those), so objects facing either way still join there.
    let polyline_source = units.first().filter(|u| u.1.first().is_some_and(|p| p.widths.is_some())).map(|u| u.0);
    let units: Vec<Vec<Piece>> = units.into_iter().filter(|u| polyline_source.is_none_or(|down| u.0 == down)).map(|u| u.1).collect();
    // A new polyline takes the source's properties.
    let first = units.first().and_then(|u| u.first()).map(|p| p.owner);
    let common = first.and_then(|h| d.entity(h)).map(|e| e.common.clone());
    let tol = 1e-6;
    let links = chain_units(units, tol);
    // One object alone joins nothing, even a polyline whose ends meet: AutoCAD 2024 leaves it open
    // ("0 segments added to polyline").
    let closed = links.first().zip(links.last()).is_some_and(|(a, b)| curves::ends_meet(a.start(), b.end(), tol, Some(tol)));
    let one_object = links.first().is_some_and(|f| links.iter().all(|l| l.owner == f.owner));
    if links.len() < 2 || one_object {
        return Err(EngineError::Other("Objects are not connected.".into()));
    }
    let used = |h: &Handle| links.iter().any(|l| l.owner == *h);
    // A polyline's own segments keep their widths.
    let mut vs: Vec<PolyVertex> = links
        .iter()
        .map(|l| {
            let (start_width, end_width) = l.widths.unwrap_or_default();
            PolyVertex { p: l.ends.0, bulge: l.bulge, start_width, end_width }
        })
        .collect();
    if !closed && let Some(l) = links.last() {
        vs.push(PolyVertex::new(l.ends.1));
    }
    // A new polyline goes in the source's space, whichever space is current.
    let space = first.and_then(|h| d.space_of(h)).unwrap_or_else(|| s.space());
    // The dimensions on the arcs of the polylines go along to the joined one.
    let was = crate::cmd::modify2::polylines(s, &hs.iter().copied().filter(|h| used(h)).collect::<Vec<_>>());
    let doc = s.doc_mut()?;
    // A polyline source takes the other pieces and keeps its handle (AutoCAD 2024: "1 segments
    // added to polyline").
    if let Some(src) = first
        && let Some(EntityKind::LwPolyline(sp)) = doc.entity(src).map(|e| &e.kind)
        && let Some(onto) = onto_polyline(sp, src, &links, closed)
    {
        for h in hs.iter().filter(|h| **h != src && used(h)) {
            doc.remove_entity(*h);
        }
        doc.modify_entity(src, |e| e.kind = EntityKind::LwPolyline(onto))?;
        crate::assoc::follow_join(doc, &was, src);
        s.set_selection(Vec::new());
        return Ok(Some(src));
    }
    for h in hs.iter().filter(|h| used(h)) {
        doc.remove_entity(*h);
    }
    // A new polyline stays at the source's height, as a polyline source keeps its elevation. The
    // elevation runs along its normal: negated for one facing down. Not measured: the core
    // console's JOIN makes no new polyline.
    let height = links.iter().find(|l| Some(l.owner) == first).map_or(0.0, |l| l.heights.0);
    let common = common.unwrap_or_default();
    let elevation = if common.extrusion.z < 0.0 { -height } else { height };
    let mut kind = lwpoly(vs, closed);
    if let EntityKind::LwPolyline(p) = &mut kind {
        p.elevation = elevation;
    }
    let nh = doc.new_handle();
    if let Some(st) = doc.space_mut(&space) {
        st.push(Entity { handle: nh, common, kind });
    }
    crate::assoc::follow_join(doc, &was, nh);
    s.set_selection(Vec::new());
    Ok(Some(nh))
}

/// The picks JOIN can take, each once, in the order picked: lines, arcs and open polylines. The
/// first of them is the source (AutoCAD 2024 passes over a circle picked first and leaves it).
fn joinable_picks(d: &cadcraft_doc::Drawing, hs: &[Handle]) -> Vec<Handle> {
    let mut seen = std::collections::HashSet::new();
    let joinable = |h: &Handle| {
        d.entity(*h).is_some_and(|e| match &e.kind {
            EntityKind::Line(_) => true,
            EntityKind::Arc(a) => a.radius > cadcraft_geom::EPS,
            EntityKind::LwPolyline(p) => !p.closed,
            _ => false,
        })
    };
    hs.iter().copied().filter(|h| joinable(h) && seen.insert(*h)).collect()
}

/// Whether JOIN would make the picked arcs a circle. AutoCAD 2024 asks first ("Combined arc
/// segments form a circle.  Convert to circle? [Yes/No] <Yes>:"), and No leaves every arc as it
/// is (measured).
pub(crate) fn join_makes_circle(s: &Session, hs: &[Handle]) -> bool {
    let Ok(d) = s.doc() else { return false };
    // Elliptical arcs and splines join another way, and a locked object stops the join.
    let other_way = |h: &Handle| d.entity(*h).is_some_and(|e| matches!(e.kind, EntityKind::Ellipse(_) | EntityKind::Spline(_)));
    if spans_spaces(d, hs) || hs.iter().any(|h| other_way(h) || crate::cmd::curves::is_locked(s, *h)) {
        return false;
    }
    let picks = joinable_picks(d, hs);
    let arcs: Vec<&cadcraft_doc::Arc> = picks
        .iter()
        .filter_map(|h| match d.entity(*h).map(|e| &e.kind) {
            Some(EntityKind::Arc(a)) => Some(a),
            _ => None,
        })
        .collect();
    let tol = 1e-6;
    match &arcs[..] {
        [g, rest @ ..] if !rest.is_empty() && arcs.len() == picks.len() => arc_reach(g, rest, tol).is_some_and(|far| far > cadcraft_geom::TAU - tol),
        _ => false,
    }
}

/// How far round the source arc `g`'s circle, counterclockwise from its start, it and the
/// `others` reach; `None` when one of them isn't on that circle (less than `tol` off its centre
/// and radius). An arc that starts even a hair before the source's start reaches on round past
/// it: AutoCAD 2024 makes a circle of 7°-100° and an arc stored from 7° less 5e-16 rad, and
/// leaves 7°-100° with one from exactly 7° or 5e-7 rad after it.
fn arc_reach(g: &cadcraft_doc::Arc, others: &[&cadcraft_doc::Arc], tol: f64) -> Option<f64> {
    let same_circle =
        |o: &cadcraft_doc::Arc| o.center.xy().dist(g.center.xy()) < tol && (o.radius - g.radius).abs() < tol && (o.center.z - g.center.z).abs() < tol;
    let reach = |o: &cadcraft_doc::Arc| norm_angle(o.start - g.start) + cadcraft_geom::ccw_sweep(o.start, o.end);
    others.iter().all(|o| same_circle(o)).then(|| others.iter().map(|o| reach(o)).fold(reach(g), f64::max))
}

/// The chain JOIN builds from the first object: each next object with an end on one of the
/// chain's ends joins whole, turned round where needed, as AutoCAD 2024 joins them, until a join
/// closes the chain; one that the chain meets only at an inner vertex of a polyline stays out.
/// Ends are compared at the objects' own end points, not ones worked out again from arcs, and at
/// their heights.
fn chain_units(mut units: Vec<Vec<Piece>>, tol: f64) -> Vec<Piece> {
    let ends = |u: &[Piece]| u.first().zip(u.last()).map(|(a, b)| (a.start(), b.end()));
    let near = |p, q| curves::ends_meet(p, q, tol, Some(tol));
    if units.is_empty() {
        return Vec::new();
    }
    // A source that already ends where it starts still takes more, unless it has no length at all
    // (AutoCAD 2024, measured with a polyline that ends where it starts and with a line of no
    // length).
    let mut chain: std::collections::VecDeque<Piece> = units.remove(0).into();
    if chain.iter().all(|p| p.ends.0.near(p.ends.1, tol)) {
        return chain.into();
    }
    while let (Some(start), Some(end)) = (chain.front().map(Piece::start), chain.back().map(Piece::end)) {
        let meets = |u: &Vec<Piece>| ends(u).is_some_and(|(a, b)| near(a, end) || near(b, end) || near(a, start) || near(b, start));
        let Some(i) = units.iter().position(meets) else { break };
        let unit = units.remove(i);
        let Some((a, b)) = ends(&unit) else { break };
        // Where an object that meets the chain at more than one place goes, as AutoCAD 2024 puts
        // it (measured): a polyline by its first vertex if it can, and before the chain rather
        // than after it; a line or an arc turned round if it can, its end on the chain's end
        // before its start on the chain's start.
        let polyline = unit.first().is_some_and(|p| p.widths.is_some());
        let (before, turned) = if polyline {
            if near(a, start) {
                (true, true)
            } else if near(a, end) {
                (false, false)
            } else {
                (near(b, start), !near(b, start))
            }
        } else if near(b, end) {
            (false, true)
        } else if near(a, start) {
            (true, true)
        } else {
            (!near(a, end), false)
        };
        match (before, turned) {
            (false, false) => chain.extend(unit),
            (false, true) => chain.extend(unit.into_iter().rev().map(Piece::flipped)),
            (true, false) => unit.into_iter().rev().for_each(|p| chain.push_front(p)),
            (true, true) => unit.into_iter().for_each(|p| chain.push_front(p.flipped())),
        }
        // A chain that a join closes takes nothing more.
        if chain.front().zip(chain.back()).is_some_and(|(f, l)| near(f.start(), l.end())) {
            break;
        }
    }
    chain.into()
}

/// A segment in the chain JOIN builds: the object it came from, its end points as the object has
/// them (turned round when it runs backwards in the chain) and their world heights (a line's own
/// Z, an arc's centre Z, a polyline's elevation, negated for one facing down), its bulge and, for a
/// polyline's own segment, its widths.
#[derive(Clone, Copy)]
struct Piece {
    owner: Handle,
    ends: (Vec2, Vec2),
    heights: (f64, f64),
    bulge: f64,
    widths: Option<(f64, f64)>,
}

impl Piece {
    fn flipped(self) -> Self {
        Piece {
            ends: (self.ends.1, self.ends.0),
            heights: (self.heights.1, self.heights.0),
            bulge: -self.bulge,
            widths: self.widths.map(|(a, b)| (b, a)),
            ..self
        }
    }

    fn start(&self) -> (Vec2, f64) {
        (self.ends.0, self.heights.0)
    }

    fn end(&self) -> (Vec2, f64) {
        (self.ends.1, self.heights.1)
    }
}

/// The open polyline `sp` (handle `src`) with the chain's other pieces added before and after
/// it, as AutoCAD 2024 JOIN makes it (measured with `entget`): its own vertices stay exactly as
/// they are, and so do its elevation, linetype generation and, when only lines and arcs join,
/// its constant width; another polyline's segments keep their bulges and widths; a line or arc
/// takes the widths of the source's vertex at the end it joins (first or last); and when another
/// polyline joins, the end vertex's widths are cleared.
///
/// `None` when the source's segments aren't one run of the chain (they always are: the chain
/// starts from the source and takes its segments in order).
fn onto_polyline(sp: &cadcraft_doc::LwPolyline, src: Handle, links: &[Piece], closed: bool) -> Option<cadcraft_doc::LwPolyline> {
    let run: Vec<usize> = (0..links.len()).filter(|i| links[*i].owner == src).collect();
    let (&first, &last) = (run.first()?, run.last()?);
    if sp.closed || run.len() != last - first + 1 {
        return None;
    }
    let other_polyline = links.iter().any(|l| l.owner != src && l.widths.is_some());
    let mut own = sp.vertices.clone();
    if other_polyline && sp.const_width > 0.0 {
        // The constant width goes, so spell it out on the source's own segments.
        for v in &mut own {
            (v.start_width, v.end_width) = (sp.const_width, sp.const_width);
        }
    }
    let widths = |v: &PolyVertex| (v.start_width, v.end_width);
    let (head, tail) = (widths(own.first()?), widths(own.last()?));
    let vertex = |i: usize, fill: (f64, f64)| {
        let (start_width, end_width) = links[i].widths.unwrap_or(fill);
        PolyVertex { p: links[i].ends.0, bulge: links[i].bulge, start_width, end_width }
    };
    let mut vs: Vec<PolyVertex> = (0..first).map(|i| vertex(i, head)).collect();
    vs.extend(own);
    if last + 1 < links.len() {
        // The source's end vertex starts the first piece after it.
        let v = vertex(last + 1, tail);
        if let Some(end) = vs.last_mut() {
            (end.bulge, end.start_width, end.end_width) = (v.bulge, v.start_width, v.end_width);
        }
        vs.extend((last + 2..links.len()).map(|i| vertex(i, tail)));
        vs.push(PolyVertex { p: links.last()?.ends.1, start_width: tail.0, end_width: tail.1, ..Default::default() });
    }
    if other_polyline && let Some(end) = vs.last_mut() {
        (end.start_width, end.end_width) = (0.0, 0.0);
    }
    if closed {
        // The last vertex is the first one again.
        vs.pop();
    }
    Some(cadcraft_doc::LwPolyline { vertices: vs, closed, const_width: if other_polyline { 0.0 } else { sp.const_width }, ..sp.clone() })
}

/// JOIN onto the first object (the source): gaps and overlaps are bridged and the source keeps
/// its handle.
///
/// - Lines on the source's line, level or sloped, make one line, from the source's start end to
///   the farthest point the way it runs (and back past its start if one reaches behind it).
/// - Arcs on the source's circle join counterclockwise from the source's start to the farthest
///   end; arcs that reach all the way round make a circle, a new object in their place.
///
/// With a sloped line source, leave everything picked that isn't a line on it alone if at least
/// one other line is. Otherwise return `None` if the picks do not fit this join.
fn join_on_source(s: &mut Session, hs: &[Handle]) -> Result<Option<Handle>> {
    let d = s.doc()?;
    let ents: Vec<std::sync::Arc<Entity>> = hs.iter().filter_map(|h| d.entity(*h).cloned()).collect();
    let [src, rest @ ..] = &ents[..] else { return Ok(None) };
    if rest.is_empty() || ents.len() != hs.len() {
        return Ok(None);
    }
    // AutoCAD 2024 takes lines less than 1e-6 off the source's line, and arcs less than 1e-6
    // off its centre and radius, at any size of coordinates (measured at 0, 1000 and 2.4e6), and
    // makes a circle of arcs that come round to less than 1e-6 radians from the source's start.
    let tol = 1e-6;
    let (kind, joined) = match &src.kind {
        EntityKind::Line(l) => {
            // Compared in space, so sloped lines join too (AutoCAD 2025, #4483). A source whose ends
            // are less than `tol` apart in height counts as level: there a line may be off by up to
            // `tol` in plan and in height, each on its own.
            let run = l.b - l.a;
            let level = run.z.abs() < tol;
            let run = if level { run.xy().to3(0.0) } else { run };
            let len = run.len();
            let mut lines: Vec<_> = rest
                .iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::Line(o) => Some((e.handle, o)),
                    _ => None,
                })
                .collect();
            if len <= 0.0 || !len.is_finite() {
                return Ok(None);
            }
            let u = run * (1.0 / len);
            let on_line = |p: cadcraft_geom::Vec3| {
                let off = (p - l.a).cross(u);
                if level { off.z.abs() < tol && (p.z - l.a.z).abs() < tol } else { off.len() < tol }
            };
            // Nothing else picked may force a sloped source and its collinear lines through the
            // polyline fallback, which would flatten them. Keep the existing level-line path.
            lines.retain(|(_, o)| on_line(o.a) && on_line(o.b));
            if lines.is_empty() || (level && lines.len() != rest.len()) {
                return Ok(None);
            }
            let ts = lines.iter().flat_map(|(_, o)| [o.a, o.b]).map(|p| (p - l.a).dot(u)).chain([0.0, len]);
            let (t0, t1) = ts.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| (lo.min(t), hi.max(t)));
            let at = |t: f64| l.a + u * t;
            let kind = EntityKind::Line(cadcraft_doc::Line { a: at(t0), b: if t1 == len { l.b } else { at(t1) } });
            (kind, lines.into_iter().map(|(h, _)| h).collect::<Vec<_>>())
        }
        EntityKind::Arc(g) => {
            let arcs: Vec<&cadcraft_doc::Arc> = rest
                .iter()
                .filter_map(|e| match &e.kind {
                    EntityKind::Arc(o) => Some(o),
                    _ => None,
                })
                .collect();
            let Some(far) = arc_reach(g, &arcs, tol).filter(|_| arcs.len() == rest.len()) else { return Ok(None) };
            if far > cadcraft_geom::TAU - tol {
                let circle = Entity {
                    handle: Handle(0),
                    common: src.common.clone(),
                    kind: EntityKind::Circle(cadcraft_doc::Circle { center: g.center, radius: g.radius }),
                };
                // In the source's space, whichever space is current.
                let space = d.space_of(src.handle).unwrap_or_else(|| s.space());
                let doc = s.doc_mut()?;
                for h in hs {
                    doc.remove_entity(*h);
                }
                let nh = doc.new_handle();
                if let Some(st) = doc.space_mut(&space) {
                    st.push(Entity { handle: nh, ..circle });
                }
                s.set_selection(Vec::new());
                return Ok(Some(nh));
            }
            let end = if far > cadcraft_geom::ccw_sweep(g.start, g.end) { norm_angle(g.start + far) } else { g.end };
            (EntityKind::Arc(cadcraft_doc::Arc { end, ..g.clone() }), hs[1..].to_vec())
        }
        _ => return Ok(None),
    };
    let src_h = src.handle;
    let doc = s.doc_mut()?;
    for h in &joined {
        doc.remove_entity(*h);
    }
    doc.modify_entity(src_h, |e| e.kind = kind)?;
    let skipped = rest.len() - joined.len();
    if skipped != 0 {
        s.echo(format!("JOIN: {} joined to source; {skipped} left unchanged.", joined.len()));
    }
    s.set_selection(Vec::new());
    Ok(Some(src_h))
}

/// Leave only the objects of the current editing space in the selection set `hs`: it can cover the
/// whole drawing, and JOIN has no source yet that would tell the space. True when some were left out.
pub(super) fn retain_current_space(s: &Session, hs: &mut Vec<Handle>) -> Result<bool> {
    let store = s.doc()?.space(&s.space());
    let before = hs.len();
    hs.retain(|h| store.is_some_and(|st| st.contains(*h)));
    Ok(hs.len() < before)
}

pub(super) fn run_join(s: &mut Session, p: &Value) -> Result<Value> {
    let mut hs = targets(s, p)?;
    let close = p.get("close").and_then(Value::as_bool) == Some(true);
    let from_selection = p.get("handles").is_none_or(Value::is_null) && p.get("handle").is_none_or(Value::is_null);
    if from_selection && retain_current_space(s, &mut hs)? {
        s.set_selection(hs.clone());
        if !close && hs.len() < 2 {
            return Err(EngineError::Other("Select at least two objects to join.".into()));
        }
    }
    if close {
        let h = crate::cmd::modify2::join_close(s, &hs)?;
        return Ok(json!({ "handle": h.hex() }));
    }
    let r = join(s, &hs)?;
    Ok(json!({ "handle": r.map(|h| h.hex()) }))
}

/// The object picked at `p` for BREAK and BREAKATPOINT ("*Invalid selection*" when there is none).
/// One on a locked layer is refused there, and the command asks for an object again, as AutoCAD
/// 2024 does; the pick doesn't fall through to an object under it.
fn pick_to_break(s: &mut Session, p: Vec2) -> Result<Option<Handle>> {
    let ap = s.pixel_size() * s.settings.pickbox.max(1.0) * 1.5;
    let space = s.space();
    match s.pick_object(&space, p, ap)? {
        Some(h) if crate::cmd::curves::is_locked(s, h) => {
            s.echo("The object is on a locked layer.");
            Ok(None)
        }
        Some(h) => {
            s.set_selection(vec![h]);
            Ok(Some(h))
        }
        None => {
            s.echo("*Invalid selection*");
            Ok(None)
        }
    }
}

/// Break `h` from `p1` to `p2` and end the command. As in AutoCAD 2024, a break that can't be made
/// (a whole circle at one point: "Arc cannot be full 360 degrees") is reported and ends the
/// command too, leaving the object as it was.
fn break_and_end(s: &mut Session, h: Handle, p1: Vec2, p2: Vec2) -> Result<Step> {
    match break_entity(s, h, p1, p2) {
        Ok(_) => {}
        Err(EngineError::Other(m)) => s.echo(m),
        Err(e) => return Err(e),
    }
    s.set_selection(Vec::new());
    Ok(Step::Done)
}

#[derive(Default)]
pub(super) struct BreakM {
    obj: Option<(Handle, Vec2)>,
    /// The `First point` option: the next point replaces the selection pick as the first break point.
    first_point: bool,
}

impl Interactive for BreakM {
    fn holds_point(&self) -> bool {
        self.obj.is_some()
    }
    fn name(&self) -> &'static str {
        "BREAK"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.obj {
            None => Prompt::new("Select object", Accept::POINT),
            Some(_) if self.first_point => Prompt::new("Specify first break point", Accept::POINT),
            Some(_) => Prompt::new("Specify second break point", Accept::POINT).kw(&["First point"]),
        }
    }
    /// Esc after the object is picked drops the selection the pick made, as Enter does.
    fn cancelled(&mut self, s: &mut Session) {
        if self.obj.is_some() {
            s.set_selection(Vec::new());
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match (self.obj, i) {
            (None, Input::Point(p)) => {
                if let Some(h) = pick_to_break(s, p)? {
                    self.obj = Some((h, p));
                }
                Ok(Step::Continue)
            }
            (Some(_), Input::Keyword(k)) if k == "First point" => {
                self.first_point = true;
                Ok(Step::Continue)
            }
            (Some((h, _)), Input::Point(p1)) if self.first_point => {
                self.obj = Some((h, p1));
                self.first_point = false;
                Ok(Step::Continue)
            }
            (Some((h, p1)), Input::Point(p2)) => break_and_end(s, h, p1, p2),
            (Some(_), Input::Enter) => {
                s.set_selection(Vec::new());
                Ok(Step::Done)
            }
            (None, Input::Enter) => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
}

/// BREAKATPOINT at the command line, with AutoCAD 2024's prompts: "Select object:", then "Specify
/// break point:"; the object is split there with no gap (the point projects onto it).
#[derive(Default)]
pub(super) struct BreakAtPointM {
    obj: Option<Handle>,
}

impl Interactive for BreakAtPointM {
    fn holds_point(&self) -> bool {
        self.obj.is_some()
    }
    fn name(&self) -> &'static str {
        "BREAKATPOINT"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.obj {
            None => Prompt::new("Select object", Accept::POINT),
            Some(_) => Prompt::new("Specify break point", Accept::POINT),
        }
    }
    /// Esc after the object is picked drops the selection the pick made, as Enter does.
    fn cancelled(&mut self, s: &mut Session) {
        if self.obj.is_some() {
            s.set_selection(Vec::new());
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match (self.obj, i) {
            (None, Input::Point(p)) => {
                self.obj = pick_to_break(s, p)?;
                Ok(Step::Continue)
            }
            (Some(h), Input::Point(p)) => break_and_end(s, h, p, p),
            (Some(_), Input::Enter) => {
                s.set_selection(Vec::new());
                Ok(Step::Done)
            }
            (None, Input::Enter) => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
}
