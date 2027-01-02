use cadcraft_doc::{Drawing, RayLine};
use cadcraft_geom::Bounds2;

use super::{
    Arc, EngineError, Entity, EntityKind, Handle, Line, Mat3, PolyVertex, Polyline, Prim, Result, Segment, Session, TAU, Vec2, angle_in_sweep, arc,
    ccw_sweep, intersect_ext, line, lwpoly, norm_angle,
};

// ---------------- trim / extend ----------------

/// The cutting (TRIM) or boundary (EXTEND) edges.
#[derive(Clone, Copy, Default)]
pub(crate) struct Edges<'a> {
    /// Only these objects; `None`: every visible object.
    pub only: Option<&'a [Handle]>,
    /// Implied edges (EDGEMODE 1): lines and the end segments of open polylines count as running
    /// on without end, arcs as whole circles.
    pub implied: bool,
}

/// All primitives of the cutting edges (excluding `exclude`).
pub(crate) fn edge_segments(s: &Session, edges: Edges, exclude: Handle) -> Result<Vec<Segment>> {
    Ok(EdgeSet::gather(s, edges, Some(exclude))?.segs)
}

/// The cutting (TRIM) or boundary (EXTEND) edges of a run of picks, by the object that gives
/// them. TRIM's Fence and Crossing gather them once and [`Self::replace`] an object when a pick
/// changes it, on the drawing or, in the preview, without changing it: gathered again at every
/// pick, a fence across a plan of 30,000 objects took half a minute.
pub(crate) struct EdgeSet<'a> {
    edges: Edges<'a>,
    objects: Vec<EdgeObject>,
    segs: Vec<Segment>,
    /// One bound for the objects visited inside all the references together: Quick mode looks at
    /// every reference of the space on every preview, so a bound for each reference alone would
    /// leave the whole look unbounded. References past the bound give no edges inside them.
    budget: crate::snap::Budget,
    /// The layers the viewport worked through leaves out of what a reference draws.
    frozen: Vec<String>,
}

/// An object that is an edge: its part of [`EdgeSet::segs`] and the box round their [`reach`].
struct EdgeObject {
    handle: Handle,
    reach: Bounds2,
    segs: std::ops::Range<usize>,
}

/// The box within which `seg` can meet anything: wider than its own by a millionth of its size, far
/// more than `intersect_ext` lets a crossing lie past an end (a billionth of a line's length, less on
/// an arc) or lets two curves that touch miss each other by. That second gap also grows with the
/// coordinates (`touch_tol` in `modify2/trimext.rs`), so far from the origin the box does too.
fn reach(seg: &Segment) -> Bounds2 {
    let b = seg.bounds();
    let size = match seg {
        Segment::Line(l) => l.len(),
        Segment::Arc { arc, .. } => arc.radius,
    };
    let far = [b.min.x, b.min.y, b.max.x, b.max.y].into_iter().map(f64::abs).fold(0.0, f64::max);
    b.expand(size * 1e-6 + far * 1e-14)
}

#[cfg(test)]
thread_local! {
    /// Walks over the drawing for its edges ([`EdgeSet::gather`]) on this thread.
    pub(crate) static GATHERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl<'a> EdgeSet<'a> {
    /// The edges as the drawing is now, without those of `exclude`.
    pub(crate) fn gather(s: &Session, edges: Edges<'a>, exclude: Option<Handle>) -> Result<Self> {
        #[cfg(test)]
        GATHERED.set(GATHERED.get() + 1);
        let d = s.doc()?;
        let store = d.space(&s.space()).ok_or(EngineError::NoDocument)?;
        let frozen = s.state()?.viewport_frozen().to_vec();
        let budget = crate::snap::Budget::new(crate::snap::MAX_BLOCK_LEAVES);
        let mut set = EdgeSet { edges, objects: Vec::new(), segs: Vec::new(), budget, frozen: frozen.clone() };
        let shown = crate::select::Shown::new(d, &frozen);
        let mut visit = |e: &Entity| {
            // The viewport draws nothing of a reference on a layer frozen in it.
            let frozen_reference = matches!(e.kind, EntityKind::Insert(_)) && crate::select::on_frozen_layer(&frozen, e);
            if Some(e.handle) != exclude && shown.shows(e) && !frozen_reference {
                set.add(d, e.handle, &e.kind, &e.common.layer);
            }
        };
        match edges.only {
            // Only the given edges: look them up rather than scan the whole space for them.
            Some(es) => {
                let mut seen = std::collections::HashSet::new();
                for e in es.iter().filter(|h| seen.insert(**h) && store.contains(**h)).filter_map(|h| d.entity(*h)) {
                    visit(e);
                }
            }
            // Every object is an edge (Quick mode, run on every preview): walk the space as it is.
            None => {
                for e in store.iter() {
                    visit(e);
                }
            }
        }
        Ok(set)
    }

    /// Adds the edges of object `handle`, of shape `kind`, on `layer`.
    fn add(&mut self, d: &Drawing, handle: Handle, kind: &EntityKind, layer: &str) {
        let (start, implied) = (self.segs.len(), self.edges.implied);
        push_edge(&mut self.segs, d, kind, &self.frozen, implied, None);
        // A block reference is an edge by what it draws: the objects inside it that are drawn,
        // nested references expanded, each placed by the reference and giving the edges the same
        // object gives outside a block. The reference's own attributes are not among them.
        if let EntityKind::Insert(ins) = kind {
            let (segs, frozen) = (&mut self.segs, &self.frozen);
            crate::snap::reference_leaves(d, ins, layer, frozen, &mut self.budget, &mut |part, place| {
                push_edge(segs, d, part, frozen, implied, Some(place))
            });
        }
        let reach = self.segs.iter().skip(start).fold(Bounds2::EMPTY, |b, sg| b.union(&reach(sg)));
        if self.segs.len() > start {
            self.objects.push(EdgeObject { handle, reach, segs: start..self.segs.len() });
        }
    }

    /// Puts `pieces` in the place of object `h`, a visible one, as [`replace_with_pieces`] does in
    /// the drawing. A trim leaves its first piece under the object's handle and the others under
    /// new ones, so only the first stays one of the picked edges ([`Edges::only`]).
    pub(crate) fn replace<'k>(&mut self, d: &Drawing, h: Handle, pieces: impl IntoIterator<Item = (Handle, &'k EntityKind)>) {
        self.objects.retain(|o| o.handle != h);
        // The edges of replaced objects stay in the list until they are most of it.
        if self.segs.len() > 2 * self.objects.iter().map(|o| o.segs.len()).sum::<usize>() + 1024 {
            let old = std::mem::take(&mut self.segs);
            for o in &mut self.objects {
                let start = self.segs.len();
                self.segs.extend_from_slice(old.get(o.segs.clone()).unwrap_or_default());
                o.segs = start..self.segs.len();
            }
        }
        // A piece is on the layer of the object it was cut from.
        let layer = d.entity(h).map_or_else(|| "0".to_string(), |e| e.common.layer.clone());
        for (ph, kind) in pieces {
            if self.edges.only.is_none_or(|es| es.contains(&ph)) {
                self.add(d, ph, kind, &layer);
            }
        }
    }

    /// The edges a trim of object `h`, of shape `kind`, can meet: all but its own that come near it.
    pub(crate) fn cutting(&self, h: Handle, kind: &EntityKind) -> Vec<Segment> {
        let prims = kind.prims();
        // With a weight that is not positive the curve can leave the box of its control points.
        if prims.iter().any(|p| matches!(p, Prim::Spline(sp) if !sp.weights.iter().all(|w| *w > 0.0))) {
            return self.bounding(h);
        }
        let own = prims.iter().flat_map(prim_to_segments).fold(Bounds2::EMPTY, |b, sg| b.union(&reach(&sg)));
        // Splines and ellipses are flattened here and cut as the curves they are: with room to spare.
        // The box takes in what flattening steps over: a span of a spline with thousands, which its
        // control points hold, and the tip of a thin ellipse.
        let own = prims.iter().fold(own, |b, p| match p {
            Prim::Spline(sp) => b.union(&Bounds2::from_points(sp.control.iter().copied())),
            Prim::Ellipse(e) => b.union(&e.bounds()),
            _ => b,
        });
        let near = own.expand((own.width() + own.height()) * 0.01 + 1e-3);
        self.but(h, |o| o.reach.intersects(&near)).filter(|sg| reach(sg).intersects(&near)).copied().collect()
    }

    /// The edges an extend of object `h` can meet: all but its own.
    pub(crate) fn bounding(&self, h: Handle) -> Vec<Segment> {
        self.but(h, |_| true).copied().collect()
    }

    fn but(&self, h: Handle, wanted: impl Fn(&EdgeObject) -> bool) -> impl Iterator<Item = &Segment> {
        self.objects.iter().filter(move |o| o.handle != h && wanted(o)).flat_map(|o| self.segs.get(o.segs.clone()).unwrap_or_default())
    }
}

/// Adds to `out` the segments `kind` gives as a cutting or boundary edge (`implied`: EDGEMODE 1,
/// [`implied_edge`]). `place`: the transform of the block reference that draws `kind`, for an
/// object inside one; a circle or an arc under a non-uniform scale is then the ellipse it is
/// drawn as. A proxy gives the graphics drawing `d` draws of it ([`drawn_prims`]).
fn push_edge(out: &mut Vec<Segment>, d: &Drawing, kind: &EntityKind, frozen: &[String], implied: bool, place: Option<&Mat3>) {
    let prims = match implied.then(|| implied_edge(kind, place)).flatten() {
        Some(prims) => prims,
        None => drawn_prims(d, kind, frozen).iter().map(|p| placed(p, place)).collect(),
    };
    for p in &prims {
        out.extend(prim_to_segments(p));
    }
}

/// The primitives `kind` gives as an edge. A proxy (a record kept as read) gives those of the
/// graphics it draws in drawing `d`: a graphic that is hidden or on a layer that is off or frozen,
/// for the drawing or in the active viewport (`frozen`), is not drawn and is no edge, in a block
/// reference and in the drawing itself.
fn drawn_prims(d: &Drawing, kind: &EntityKind, frozen: &[String]) -> Vec<Prim> {
    match kind {
        EntityKind::Unknown(u) => crate::snap::drawn_graphics(d, u, frozen).flat_map(|g| g.kind.prims()).collect(),
        k => k.prims(),
    }
}

/// `p` where the block reference with transform `place` draws it (`None`: as it is).
fn placed(p: &Prim, place: Option<&Mat3>) -> Prim {
    match place {
        Some(m) => crate::snap::xform_prim(p, m),
        None => p.clone(),
    }
}

/// `k` as an implied edge (EDGEMODE 1), for lines, arcs and open polylines. `place`: the transform
/// of the block reference that draws `k`, for an object inside one. A line is placed first and
/// run on after, so it runs on as far in drawing units as outside a block whatever the scale of
/// the references above it; an arc is made whole and then placed.
fn implied_edge(k: &EntityKind, place: Option<&Mat3>) -> Option<Vec<Prim>> {
    const FAR: f64 = 1e8;
    let whole = |a: &Arc| placed(&Prim::Seg(Segment::Arc { arc: Arc { start: 0.0, end: TAU - 1e-12, ..*a }, ccw: true }), place);
    // Run a segment on past its start and/or its end.
    let run_on = |sg: Segment, back: bool, fwd: bool| match sg {
        Segment::Line(l) => {
            let (a, b, d) = match place {
                // The direction is taken once the line is placed, and only a line with no length
                // at all has none: a line very short in its block or drawn very short by a small
                // scale still runs on along itself.
                Some(m) => (m.apply(l.a), m.apply(l.b), crate::snap::placed_dir(l.b - l.a, m)),
                None => (l.a, l.b, (l.b - l.a).normalized()),
            };
            Prim::Seg(Segment::Line(Line::new(if back { a - d * FAR } else { a }, if fwd { b + d * FAR } else { b })))
        }
        Segment::Arc { arc, .. } => whole(&arc),
    };
    match k {
        EntityKind::Line(l) => Some(vec![run_on(Segment::Line(Line::new(l.a.xy(), l.b.xy())), true, true)]),
        EntityKind::Arc(a) => Some(vec![whole(&Arc::new(a.center.xy(), a.radius, a.start, a.end))]),
        EntityKind::LwPolyline(p) if !p.closed => {
            let segs = Polyline { vertices: p.vertices.clone(), closed: false }.segments();
            let last = segs.len().checked_sub(1)?;
            Some(
                segs.iter()
                    .enumerate()
                    .map(|(i, sg)| if i == 0 || i == last { run_on(*sg, i == 0, i == last) } else { placed(&Prim::Seg(*sg), place) })
                    .collect(),
            )
        }
        _ => None,
    }
}

fn prim_to_segments(p: &Prim) -> Vec<Segment> {
    match p {
        Prim::Seg(s) => vec![*s],
        Prim::Circle(c) => vec![Segment::Arc { arc: Arc { center: c.center, radius: c.radius, start: 0.0, end: TAU - 1e-12 }, ccw: true }],
        Prim::Infinite { base, dir, ray } => {
            let start = if *ray { *base } else { *base - *dir * 1e8 };
            vec![Segment::Line(Line::new(start, *base + *dir * 1e8))]
        }
        Prim::Ellipse(e) => {
            let mut pts = Vec::new();
            e.tessellate(e.major.len() * 1e-4, &mut pts);
            pts.windows(2).filter_map(|w| Some(Segment::Line(Line::new(*w.first()?, *w.get(1)?)))).collect()
        }
        Prim::Spline(sp) => sp.tessellate(1e-4).windows(2).filter_map(|w| Some(Segment::Line(Line::new(*w.first()?, *w.get(1)?)))).collect(),
        Prim::Fill(f) => {
            let n = f.len();
            (0..n).filter_map(|i| Some(Segment::Line(Line::new(*f.get(i)?, *f.get((i + 1) % n)?)))).collect()
        }
        Prim::Point(_) => Vec::new(),
    }
}

/// Explain the generic line failures for JSON handle+pick calls, and a line TRIM picked on its
/// only cuts ([`ON_THE_CUT`]). Other curves retain their own diagnostics: their nearest-parameter
/// rules do not prove that a pick is invalid.
pub(crate) fn json_pick_error(s: &Session, h: Handle, pick: Vec2, edges: Edges, extending: bool, error: EngineError) -> EngineError {
    let generic = if extending { "Object does not intersect an edge." } else { NO_CUT };
    if !matches!(&error, EngineError::Other(message) if message == generic || (!extending && message == ON_THE_CUT)) {
        return error;
    }
    let Ok(d) = s.doc() else { return error };
    let Some(e) = d.entity(h) else { return error };
    let EntityKind::Line(l) = &e.kind else { return error };
    let Ok(cut) = edge_segments(s, edges, h) else { return error };
    let ln = Line::new(l.a.xy(), l.b.xy());
    let message = if extending {
        // The selected end already failed. Check the opposite end with the same ray and
        // forward-intersection rules before attributing the failure to the pick's end choice.
        let (fixed, end) = if pick.dist(ln.b) < pick.dist(ln.a) { (ln.b, ln.a) } else { (ln.a, ln.b) };
        let dir = (end - fixed).normalized();
        let ray = Segment::Line(Line::new(end, end + dir * 1e8));
        let opposite_hit = cut.iter().flat_map(|c| intersect_ext(&ray, c, false)).any(|x| (x - end).dot(dir) > 1e-9);
        if opposite_hit {
            "The `pick` point selects an end with no boundary ahead; choose `pick` toward the boundary to extend to."
        } else {
            "No usable boundary intersection was found for either end of the object to extend."
        }
    } else {
        let pick_param = ln.param_of(pick).clamp(0.0, 1.0);
        let has_cut = cut.iter().flat_map(|c| intersect_ext(&Segment::Line(ln), c, false)).any(|x| {
            let t = ln.param_of(x);
            t > 1e-9 && t < 1.0 - 1e-9
        });
        if !has_cut {
            "No usable cutting-edge intersection in the interior of the object to trim."
        } else if pick_param.is_nan() {
            return error;
        } else if !ln.at(pick_param).near(pick, 1e-9_f64.max(64.0 * f64::EPSILON * (1.0 + pick.len().max(ln.a.len()).max(ln.b.len())))) {
            "The `pick` point is off the line and projects onto a cutting intersection; pick away from that intersection."
        } else {
            "The `pick` point is at a cutting intersection; pick a portion of the object away from that intersection."
        }
    };
    EngineError::Other(message.into())
}

/// Trim `h` at the piece containing `pick`. Returns what it became: its pieces, `h` first
/// ([`replace_with_pieces`]).
pub(crate) fn trim(s: &mut Session, h: Handle, pick: Vec2, edges: Edges) -> Result<Vec<Handle>> {
    let cut = edge_segments(s, edges, h)?;
    trim_against(s, h, pick, edges, &cut)
}

/// [`trim`] against `cut`, its cutting edges.
pub(crate) fn trim_against(s: &mut Session, h: Handle, pick: Vec2, edges: Edges, cut: &[Segment]) -> Result<Vec<Handle>> {
    match trimmed(s, h, pick, edges, cut)? {
        Some(pieces) => replace_with_pieces(s, h, pieces),
        None => Ok(vec![h]),
    }
}

/// What a trim of `h` at `pick` against `cut` (its cutting edges, [`edge_segments`]) leaves of
/// it, without changing the drawing: the pieces that stay, in [`replace_with_pieces`]'s order
/// (none: the object goes). `None`: the pick is on one of a polyline's own cuts, which trims
/// nothing. TRIM's preview and the trim itself both come from here, so they can't disagree.
pub(crate) fn trimmed(s: &Session, h: Handle, pick: Vec2, edges: Edges, cut: &[Segment]) -> Result<Option<Vec<EntityKind>>> {
    if crate::cmd::curves::is_locked(s, h) {
        return Err(EngineError::Other("The object is on a locked layer.".into()));
    }
    let d = s.doc()?;
    let e = d.entity(h).ok_or_else(|| EngineError::Other("no such object".into()))?;
    // A polyline that is one of the edges (picked, or with every object in either mode) cuts
    // itself too.
    let itself = edges.only.is_none_or(|o| o.contains(&h));
    trim_kind(&e.kind, pick, itself, cut)
}

/// [`trimmed`] for an object of shape `kind` (not on a locked layer); `itself`: it is one of the
/// cutting edges, so a polyline cuts itself too.
pub(crate) fn trim_kind(kind: &EntityKind, pick: Vec2, itself: bool, cut: &[Segment]) -> Result<Option<Vec<EntityKind>>> {
    let pieces: Vec<EntityKind> = match kind {
        EntityKind::Line(l) => {
            let ln = Line::new(l.a.xy(), l.b.xy());
            let mut ts: Vec<f64> = cut
                .iter()
                .flat_map(|c| intersect_ext(&Segment::Line(ln), c, false))
                .map(|x| ln.param_of(x))
                .filter(|t| *t > 1e-9 && *t < 1.0 - 1e-9)
                .collect();
            ts.sort_by(f64::total_cmp);
            let tp = ln.param_of(pick).clamp(0.0, 1.0);
            let found = ts.len();
            ts.retain(|t| (t - tp).abs() * ln.len() > ON_CUT);
            let lo = ts.iter().copied().filter(|t| *t < tp).fold(0.0, f64::max);
            let hi = ts.iter().copied().filter(|t| *t > tp).fold(1.0, f64::min);
            if lo == 0.0 && hi == 1.0 {
                return Err(EngineError::Other(if ts.len() < found { ON_THE_CUT } else { NO_CUT }.into()));
            }
            let mut v = Vec::new();
            if lo > 0.0 {
                v.push(line(ln.a, ln.at(lo)));
            }
            if hi < 1.0 {
                v.push(line(ln.at(hi), ln.b));
            }
            v
        }
        EntityKind::Arc(a) => {
            let ga = Arc::new(a.center.xy(), a.radius, a.start, a.end);
            let seg = Segment::Arc { arc: ga, ccw: true };
            let sweep = ga.sweep();
            let param = |p: Vec2| norm_angle(ga.center.angle_to(p) - ga.start);
            let mut ts: Vec<f64> =
                cut.iter().flat_map(|c| intersect_ext(&seg, c, false)).map(param).filter(|t| *t > 1e-9 && *t < sweep - 1e-9).collect();
            ts.sort_by(f64::total_cmp);
            // A pick off the arc is at the end it is nearer, round the circle.
            let tp = crate::cmd::curves::seg_param(&seg, pick) * sweep;
            let found = ts.len();
            ts.retain(|t| (t - tp).abs() * ga.radius > ON_CUT);
            let lo = ts.iter().copied().filter(|t| *t < tp).fold(0.0, f64::max);
            let hi = ts.iter().copied().filter(|t| *t > tp).fold(sweep, f64::min);
            if lo == 0.0 && hi == sweep {
                return Err(EngineError::Other(if ts.len() < found { ON_THE_CUT } else { NO_CUT }.into()));
            }
            let mut v = Vec::new();
            if lo > 0.0 {
                v.push(arc(&Arc::new(ga.center, ga.radius, ga.start, ga.start + lo)));
            }
            if hi < sweep {
                v.push(arc(&Arc::new(ga.center, ga.radius, ga.start + hi, ga.end)));
            }
            v
        }
        EntityKind::Circle(c) => {
            let full = Segment::Arc { arc: Arc { center: c.center.xy(), radius: c.radius, start: 0.0, end: TAU - 1e-12 }, ccw: true };
            let mut angs: Vec<f64> = cut.iter().flat_map(|x| intersect_ext(&full, x, false)).map(|p| c.center.xy().angle_to(p)).collect();
            angs.sort_by(f64::total_cmp);
            angs.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
            let ap = c.center.xy().angle_to(pick);
            let found = angs.len();
            angs.retain(|a| {
                let d = norm_angle(a - ap);
                d.min(TAU - d) * c.radius > ON_CUT
            });
            if angs.len() < 2 {
                let why = match found {
                    0 => NO_CUT,
                    1 => "Circle must intersect cutting edges at two or more points.",
                    _ => ON_THE_CUT,
                };
                return Err(EngineError::Other(why.into()));
            }
            // The removed arc runs between the two intersections around the pick.
            let n = angs.len();
            let mut keep = None;
            for i in 0..n {
                let a0 = angs[i];
                let a1 = angs[(i + 1) % n];
                if angle_in_sweep(ap, a0, a1) {
                    keep = Some(arc(&Arc::new(c.center.xy(), c.radius, a1, a0)));
                }
            }
            keep.into_iter().collect()
        }
        EntityKind::LwPolyline(p) => match trim_polyline(p, cut, pick, itself)? {
            Some(pieces) => pieces,
            None => return Ok(None),
        },
        k => crate::cmd::modify2::trim_other(k, cut, pick)?,
    };
    Ok(Some(pieces))
}

/// Put `pieces` in place of object `h` as AutoCAD 2024's BREAK and TRIM leave them: the first
/// piece (the one holding the object's start, or the only piece of a circle or closed polyline)
/// is the object itself, keeping its handle, its place in the drawing order, its groups and its
/// extended data; the others are new objects with its properties, added at the end of its space
/// (`entlast`); with no pieces the object is erased. Returns the pieces' handles. (A line broken
/// in its middle keeps its handle on the piece from its start point, the piece to its end point is
/// new; a circle broken or trimmed becomes an arc with the circle's handle.)
///
/// Each piece keeps what the object had beyond its outline ([`inherit`]). Dimensions attached to
/// the object follow [`crate::assoc::follow_pieces`]. Its parametric constraints are removed: its
/// new shape no longer meets them, and solving them again would move the objects they tie it to.
pub(super) fn replace_with_pieces(s: &mut Session, h: Handle, pieces: Vec<EntityKind>) -> Result<Vec<Handle>> {
    let d = s.doc_mut()?;
    if pieces.is_empty() {
        d.remove_entity(h);
        return Ok(Vec::new());
    }
    let (Some(space), Some(old)) = (d.space_of(h), d.entity(h).cloned()) else {
        return Err(EngineError::Other("no such object".into()));
    };
    let mut pieces = pieces.into_iter().map(|k| inherit(&old.kind, k));
    let Some(first) = pieces.next() else { return Ok(Vec::new()) };
    d.modify_entity(h, |e| e.kind = first)?;
    let mut out = vec![h];
    for kind in pieces {
        let handle = d.new_handle();
        if let Some(st) = d.space_mut(&space) {
            st.push(Entity { handle, common: old.common.clone(), kind });
            out.push(handle);
        }
    }
    crate::assoc::follow_pieces(d, &old.kind, &out);
    let n = d.constraints.len();
    d.constraints.retain(|c| c.refs.iter().all(|r| r.handle != h));
    let removed = n - d.constraints.len();
    if removed > 0 {
        s.echo(format!("{removed} constraint(s) of the broken or trimmed object removed."));
    }
    Ok(out)
}

/// The signed distance along the ray in plan gives the height, even behind its base
/// (EXTEND, or the other half of an xline). A vertical ray has no run in plan.
fn ray_height(r: &RayLine, at: Vec2) -> f64 {
    let dir = r.dir.xy();
    let run = dir.len();
    if run <= cadcraft_geom::EPS || r.dir.z == 0.0 {
        return r.base.z;
    }
    r.base.z + (at - r.base.xy()).dot(dir / run) * (r.dir.z / run)
}

/// `piece`, cut from `source` (or extended or lengthened from it), with what it keeps of it: a
/// line's Z along it, an arc's (or a circle's) centre Z, and a polyline's elevation, constant width
/// and linetype generation. That is how AutoCAD 2024's BREAK and TRIM were observed to leave pieces
/// (measured by 2ez4gcx for #2548; not from a published source).
///
/// The rest follows the same rule without having been compared with AutoCAD: an elliptical arc's
/// centre Z (LENGTHEN's too), the slope of a ray or xline, and every EXTEND, a sloped line's included.
pub(crate) fn inherit(source: &EntityKind, mut piece: EntityKind) -> EntityKind {
    match (source, &mut piece) {
        (EntityKind::Line(s), EntityKind::Line(p)) => {
            let ln = Line::new(s.a.xy(), s.b.xy());
            if ln.len() > 0.0 {
                let z = |t: f64| s.a.z + (s.b.z - s.a.z) * t;
                p.a.z = z(ln.param_of(p.a.xy()));
                p.b.z = z(ln.param_of(p.b.xy()));
            }
        }
        (EntityKind::Arc(s), EntityKind::Arc(p)) => p.center.z = s.center.z,
        (EntityKind::Circle(s), EntityKind::Arc(p)) => p.center.z = s.center.z,
        (EntityKind::Ellipse(s), EntityKind::Ellipse(p)) => p.center.z = s.center.z,
        (EntityKind::Ray(s) | EntityKind::XLine(s), EntityKind::Ray(p)) => {
            p.base.z = ray_height(s, p.base.xy());
            // The backward half of an xline reverses the whole direction, including Z.
            p.dir = if p.dir.xy().dot(s.dir.xy()) < 0.0 { -s.dir } else { s.dir };
        }
        (EntityKind::Ray(s) | EntityKind::XLine(s), EntityKind::Line(p)) => {
            p.a.z = ray_height(s, p.a.xy());
            p.b.z = ray_height(s, p.b.xy());
        }
        (EntityKind::LwPolyline(s), EntityKind::LwPolyline(p)) => {
            p.elevation = s.elevation;
            p.const_width = s.const_width;
            p.plinegen = s.plinegen;
        }
        _ => {}
    }
    piece
}

/// Sub-polyline between length parameters `a` and `b` (open polylines). `widths` holds the start
/// and end width of each segment, repeated when `segs` goes round a closed polyline again; a
/// segment that is cut takes the widths its taper has at the cuts.
pub(super) fn sub_polyline(segs: &[Segment], widths: &[(f64, f64)], a: f64, b: f64) -> Vec<PolyVertex> {
    let mut out: Vec<PolyVertex> = Vec::new();
    let mut acc = 0.0;
    for (s, &(w0, w1)) in segs.iter().zip(widths.iter().cycle()) {
        let len = s.len();
        let s0 = acc;
        let s1 = acc + len;
        acc = s1;
        if s1 <= a + 1e-12 || s0 >= b - 1e-12 || len <= 1e-15 {
            continue;
        }
        let t0 = ((a - s0) / len).clamp(0.0, 1.0);
        let t1 = ((b - s0) / len).clamp(0.0, 1.0);
        let p0 = s.at(t0);
        let bulge = match s {
            Segment::Line(_) => 0.0,
            Segment::Arc { arc, ccw } => {
                let sw = arc.sweep() * (t1 - t0);
                cadcraft_geom::arc_to_bulge(if *ccw { sw } else { -sw })
            }
        };
        let width = |t: f64| w0 * (1.0 - t) + w1 * t;
        let start = PolyVertex { p: p0, bulge, start_width: width(t0), end_width: width(t1) };
        match out.last_mut() {
            Some(l) if l.p.near(p0, 1e-9) => *l = PolyVertex { p: l.p, ..start },
            _ => out.push(start),
        }
        out.push(PolyVertex::new(s.at(t1)));
    }
    out
}

/// Two line segments of a polyline within this sine of parallel run on as one, straight on or
/// doubling back: the vertex between them doesn't cut it, and they don't cut each other. AutoCAD
/// 2024 cuts at a bend of 1e-8 and not at one of 8e-9, whatever the lengths.
const STRAIGHT: f64 = 1e-8;

/// Upper bounds on one trim's search for where a polyline crosses itself (hostile files): the pairs
/// of segments searched (those the piece picked can reach, times those near them) and the
/// crossings found. Past either the trim is refused, rather than made at some of its cuts.
const MAX_SELF_PAIRS: usize = 1 << 24;
const MAX_SELF_CROSSINGS: usize = 1 << 16;

/// How near a cut a pick is on it, along the object. AutoCAD 2024 trims nothing for a pick that
/// near one of a polyline's own cuts, and passes over a cut by another edge, the trim running on
/// across it, on lines, arcs and circles too. On open polylines from 1e-3 to 1e9 long it was within
/// 5e-7, and 5.1e-7 away trimmed at the cut (around a closed rectangle it reached a little further,
/// to 1e-6; on a line, further still, to 5e-4 on one 10 long).
pub(crate) const ON_CUT: f64 = 5e-7;

/// The refusal when every cut was passed over ([`ON_CUT`]): the object meets an edge, at the pick,
/// so Quick mode leaves it in place rather than erasing it as one no edge crosses.
const ON_THE_CUT: &str = "The pick is on the cut: nothing to trim.";

/// The refusal when no edge cuts the object. Quick mode erases an object on this answer, and on no
/// other: a closed curve that an edge meets at one point only is refused in other words, and stays.
pub(crate) const NO_CUT: &str = "Object does not intersect a cutting edge.";

/// AutoCAD 2024's refusal to trim a closed polyline cut at one point only.
const CUT_ONCE: &str = "Curve must intersect cutting edges at least twice.";

/// Whether segments `a` and `b` of a polyline run on as one ([`STRAIGHT`]).
fn runs_on(a: &Segment, b: &Segment) -> bool {
    let (Segment::Line(a), Segment::Line(b)) = (a, b) else { return false };
    let (u, v) = (a.b - a.a, b.b - b.a);
    u.cross(v).abs() < STRAIGHT * u.len() * v.len()
}

/// Where a polyline that is one of the cutting edges cuts itself around segment `k`, the one
/// picked, as lengths along it: at its vertices (every vertex of a closed one, its start included)
/// but those it runs straight on through ([`runs_on`]), and, on `k` and the segments it runs
/// straight on into, where another of its segments crosses them or a vertex of it (an end
/// included) touches them. The piece picked lies within those segments, so crossings elsewhere
/// don't bound it. AutoCAD 2024 trims a polyline that is one of the cutting edges at these.
fn self_cuts(segs: &[Segment], closed: bool, k: usize) -> Result<Vec<f64>> {
    let n = segs.len();
    let mut starts = Vec::with_capacity(n);
    let mut acc = 0.0;
    for s in segs {
        starts.push(acc);
        acc += s.len();
    }
    let before = |i: usize| {
        if i > 0 {
            Some(i - 1)
        } else if closed {
            n.checked_sub(1)
        } else {
            None
        }
    };
    let after = |i: usize| {
        if i + 1 < n {
            Some(i + 1)
        } else if closed {
            Some(0)
        } else {
            None
        }
    };
    // Whether the polyline runs straight on through the vertex segment `i` starts at.
    let straight = |i: usize| matches!((before(i).and_then(|j| segs.get(j)), segs.get(i)), (Some(a), Some(b)) if runs_on(a, b));
    let mut ts: Vec<f64> = (usize::from(!closed)..n).filter(|i| !straight(*i)).filter_map(|i| starts.get(i).copied()).collect();
    let mut run = vec![k];
    let mut i = k;
    while let Some(j) = before(i).filter(|_| straight(i) && run.len() < n) {
        run.push(j);
        i = j;
    }
    let mut i = k;
    while let Some(j) = after(i).filter(|j| straight(*j) && run.len() < n) {
        run.push(j);
        i = j;
    }
    let boxes: Vec<_> = segs.iter().map(Segment::bounds).collect();
    let reach = run.iter().filter_map(|i| boxes.get(*i)).fold(Bounds2::EMPTY, |r, b| r.union(b));
    let near: Vec<usize> = (0..n).filter(|j| boxes.get(*j).is_some_and(|b| b.intersects(&reach))).collect();
    if run.len().saturating_mul(near.len()) > MAX_SELF_PAIRS {
        return Err(EngineError::Other("Too many segments to trim the polyline where it crosses itself.".into()));
    }
    // A crossing, or a vertex of another segment touching this one, cuts it; so does a crossing
    // where it runs straight on into the next. Two segments meeting at a vertex cut nothing more.
    // An open polyline's ends are no cuts, so a crossing that near one, in parameter, still cuts
    // it (those within 1e-9 of the ends along it are dropped later).
    let open_before = |i: usize| before(i).is_none() || straight(i);
    let open_after = |i: usize| after(i).is_none_or(straight);
    let cuts = |t: f64, i: usize| (t > 1e-9 && t < 1.0 - 1e-9) || (t <= 1e-9 && open_before(i)) || (t >= 1.0 - 1e-9 && open_after(i));
    let vertices = ts.len();
    for &i in &run {
        let (Some(a), Some(box_a), Some(a0)) = (segs.get(i), boxes.get(i), starts.get(i)) else { continue };
        for &j in &near {
            let (Some(b), Some(box_b)) = (segs.get(j), boxes.get(j)) else { continue };
            if j == i || runs_on(a, b) || !box_a.intersects(box_b) {
                continue;
            }
            for x in intersect_ext(a, b, false) {
                let t = param_on(a, x);
                if cuts(t, i) {
                    ts.push(a0 + t * a.len());
                    if ts.len() - vertices > MAX_SELF_CROSSINGS {
                        return Err(EngineError::Other("Too many crossings to trim the polyline where it crosses itself.".into()));
                    }
                }
            }
        }
    }
    Ok(ts)
}

/// Trim a polyline at the piece containing `pick`, between the cuts by `cut` and, when it is one
/// of the cutting edges (`itself`), by its own ([`self_cuts`]). `None`: the pick is on one of its
/// own cuts ([`ON_CUT`]), which trims nothing.
fn trim_polyline(p: &cadcraft_doc::LwPolyline, cut: &[Segment], pick: Vec2, itself: bool) -> Result<Option<Vec<EntityKind>>> {
    let pl = Polyline { vertices: p.vertices.clone(), closed: p.closed };
    let segs = pl.segments();
    let widths = pl.segment_widths();
    let total: f64 = segs.iter().map(Segment::len).sum();
    let mut ts: Vec<f64> = Vec::new();
    let mut acc = 0.0;
    // The pick's length along the polyline and the segment it is on.
    let (mut tp, mut k) = (0.0, 0);
    let mut best = f64::INFINITY;
    for (i, s) in segs.iter().enumerate() {
        let len = s.len();
        for x in cut.iter().flat_map(|c| intersect_ext(s, c, false)) {
            ts.push(acc + param_on(s, x) * len);
        }
        let c = s.closest(pick);
        if c.dist(pick) < best {
            best = c.dist(pick);
            tp = acc + param_on(s, c) * len;
            k = i;
        }
        acc += len;
    }
    let mut own = if itself { self_cuts(&segs, p.closed, k)? } else { Vec::new() };
    // An open polyline's ends cut nothing; a closed one's start vertex cuts it like any other (a
    // cut there is at 0 or at its length, which the pieces below take as one).
    if !p.closed {
        ts.retain(|t| *t > 1e-9 && *t < total - 1e-9);
        own.retain(|t| *t > 1e-9 && *t < total - 1e-9);
    }
    // How far apart two lengths along the polyline are, round its start too when it is closed.
    let apart = |s: f64, t: f64| if p.closed { (s - t).abs().min(total - (s - t).abs()) } else { (s - t).abs() };
    // A pick on one of its own cuts trims nothing; a cut by another edge there is passed over, and
    // the piece runs on across it.
    if own.iter().any(|t| apart(*t, tp) <= ON_CUT) {
        return Ok(None);
    }
    let found = ts.len();
    ts.retain(|t| apart(*t, tp) > ON_CUT);
    let passed = ts.len() < found;
    ts.extend(own);
    ts.sort_by(f64::total_cmp);
    if ts.is_empty() {
        return Err(EngineError::Other(if passed { ON_THE_CUT } else { NO_CUT }.into()));
    }
    if p.closed && ts.first().is_some_and(|f| ts.iter().all(|t| apart(*f, *t) <= ON_CUT)) {
        return Err(EngineError::Other(CUT_ONCE.into()));
    }
    let lo = ts.iter().copied().filter(|t| *t < tp).fold(f64::NEG_INFINITY, f64::max);
    let hi = ts.iter().copied().filter(|t| *t > tp).fold(f64::INFINITY, f64::min);
    let mk = |vs: Vec<PolyVertex>| lwpoly(vs, false);
    let mut out = Vec::new();
    if p.closed {
        // Keep the complementary run from hi around to lo.
        // The pick lies before the first cut or after the last: the piece wraps past the start
        // vertex, so the run to keep is the stretch between the first and the last cut.
        let (lo, hi) = (
            if lo.is_finite() { lo } else { ts.last().copied().unwrap_or(0.0) - total },
            if hi.is_finite() { hi } else { ts.first().copied().unwrap_or(total) + total },
        );
        let doubled: Vec<Segment> = segs.iter().chain(segs.iter()).copied().collect();
        let (a, b) = if hi > total { (hi - total, lo) } else { (hi, lo + total) };
        out.push(mk(sub_polyline(&doubled, &widths, a, b)));
    } else {
        // A piece whose ends meet (the polyline touched itself there) is closed, without its
        // repeated vertex, as AutoCAD leaves it.
        let piece = |mut vs: Vec<PolyVertex>| {
            // Within rounding of the coordinates, however far from the origin, and no more. Two
            // spans close only when one is an arc: two lines there would run back on themselves.
            let spans = vs.len() >= 4 || (vs.len() == 3 && vs.iter().take(2).any(|v| v.bulge.abs() > 1e-12));
            let meets = spans
                && matches!((vs.first(), vs.last()), (Some(a), Some(b)) if a.p.near(b.p, 64.0 * f64::EPSILON * (1.0 + a.p.len().max(b.p.len()))));
            if meets {
                vs.pop();
            }
            lwpoly(vs, meets)
        };
        if lo.is_finite() {
            out.push(piece(sub_polyline(&segs, &widths, 0.0, lo)));
        }
        if hi.is_finite() {
            out.push(piece(sub_polyline(&segs, &widths, hi, total)));
        }
    }
    Ok(Some(out.into_iter().filter(|k| matches!(k, EntityKind::LwPolyline(l) if l.vertices.len() >= 2)).collect()))
}

pub(super) use crate::cmd::curves::seg_param as param_on;

/// A polyline arc segment on `ga`'s circle that ends at `end` after turning through `sweep`
/// (signed, positive counterclockwise), run on round the circle to the nearest boundary edge: the
/// new end point and the segment's new bulge. `None` when no edge crosses the rest of the circle.
fn extend_arc_segment(ga: &Arc, end: Vec2, sweep: f64, cut: &[Segment]) -> Option<(Vec2, f64)> {
    let full = Segment::Arc { arc: Arc { start: 0.0, end: TAU - 1e-12, ..*ga }, ccw: true };
    let a_end = ga.center.angle_to(end);
    let ccw = sweep > 0.0;
    // How far past `end` each crossing is, turning the way the segment turns; crossings on the
    // segment itself (the last |sweep| of a turn) are not ahead of it.
    let (x, more) = cut
        .iter()
        .flat_map(|c| intersect_ext(&full, c, false))
        .map(|x| {
            let a = ga.center.angle_to(x);
            (x, norm_angle(if ccw { a - a_end } else { a_end - a }))
        })
        .filter(|(_, more)| *more > 1e-9 && *more + sweep.abs() < TAU - 1e-9)
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    let total = sweep.abs() + more;
    Some((x, cadcraft_geom::arc_to_bulge(if ccw { total } else { -total })))
}

/// Extend the end of `h` nearest `pick` to the nearest of `cut`, its boundary edges.
pub(crate) fn extend_against(s: &mut Session, h: Handle, pick: Vec2, cut: &[Segment]) -> Result<()> {
    let new_kind = extended(s, h, pick, cut)?;
    s.doc_mut()?.modify_entity(h, |e| e.kind = new_kind)?;
    Ok(())
}

/// The object `h` as an extend at `pick` to `cut` (its boundary edges, [`edge_segments`]) leaves
/// it, without changing the drawing. EXTEND's preview and the extend itself both come from here.
pub(crate) fn extended(s: &Session, h: Handle, pick: Vec2, cut: &[Segment]) -> Result<EntityKind> {
    if crate::cmd::curves::is_locked(s, h) {
        return Err(EngineError::Other("The object is on a locked layer.".into()));
    }
    let d = s.doc()?;
    let e = d.entity(h).ok_or_else(|| EngineError::Other("no such object".into()))?;
    extend_kind(&e.kind, pick, cut)
}

/// [`extended`] for an object of shape `kind` (not on a locked layer).
pub(crate) fn extend_kind(kind: &EntityKind, pick: Vec2, cut: &[Segment]) -> Result<EntityKind> {
    let new_kind = match kind {
        EntityKind::Line(l) => {
            let (a, b) = (l.a.xy(), l.b.xy());
            let from_b = pick.dist(b) < pick.dist(a);
            let (fixed, end) = if from_b { (a, b) } else { (b, a) };
            let dir = (end - fixed).normalized();
            let ray = Segment::Line(Line::new(end, end + dir * 1e8));
            let best = cut
                .iter()
                .flat_map(|c| intersect_ext(&ray, c, false))
                .filter(|x| (*x - end).dot(dir) > 1e-9)
                .min_by(|x, y| x.dist(end).total_cmp(&y.dist(end)));
            let np = best.ok_or_else(|| EngineError::Other("Object does not intersect an edge.".into()))?;
            if from_b { line(a, np) } else { line(np, b) }
        }
        EntityKind::Arc(a) => {
            let ga = Arc::new(a.center.xy(), a.radius, a.start, a.end);
            let from_end = pick.dist(ga.end_point()) < pick.dist(ga.start_point());
            let full = Segment::Arc { arc: Arc { start: 0.0, end: TAU - 1e-12, ..ga }, ccw: true };
            let hits: Vec<f64> =
                cut.iter().flat_map(|c| intersect_ext(&full, c, false)).map(|x| ga.center.angle_to(x)).filter(|t| !ga.contains_angle(*t)).collect();
            let pick_ang = if from_end {
                hits.iter().copied().min_by(|x, y| ccw_sweep(ga.end, *x).total_cmp(&ccw_sweep(ga.end, *y)))
            } else {
                hits.iter().copied().min_by(|x, y| ccw_sweep(*x, ga.start).total_cmp(&ccw_sweep(*y, ga.start)))
            };
            let t = pick_ang.ok_or_else(|| EngineError::Other("Object does not intersect an edge.".into()))?;
            if from_end { arc(&Arc::new(ga.center, ga.radius, ga.start, t)) } else { arc(&Arc::new(ga.center, ga.radius, t, ga.end)) }
        }
        EntityKind::LwPolyline(p) if !p.closed && p.vertices.len() >= 2 => {
            let mut vs = p.vertices.clone();
            let n = vs.len();
            // The pick's parameter: the segment it is nearest, plus how far along it. AutoCAD 2024
            // extends the end on that side of the polyline's middle parameter, the last from the
            // middle on, not the end nearer the pick. A repeated vertex counts as a segment, so
            // these come from the vertices, not `Polyline::segments`, which skips it.
            let spans: Vec<_> = vs.windows(2).filter_map(|w| Some((w.first()?.p, w.get(1)?.p, w.first()?.bulge))).collect();
            let at = crate::cmd::curves::vertex_param_of(&spans, pick);
            let from_end = 2.0 * at >= (n - 1) as f64;
            let (i_end, i_prev) = if from_end { (n - 1, n - 2) } else { (0, 1) };
            let end = vs.get(i_end).map(|v| v.p).unwrap_or_default();
            let prev = vs.get(i_prev).map(|v| v.p).unwrap_or_default();
            // The end segment's bulge, signed for travel from `prev` out to `end`.
            let i_seg = if from_end { i_prev } else { i_end };
            let bulge = vs.get(i_seg).map_or(0.0, |v| if from_end { v.bulge } else { -v.bulge });
            let none = || EngineError::Other("Object does not intersect an edge.".into());
            if let Some((ga, _)) = cadcraft_geom::bulge_to_arc(prev, end, bulge) {
                // An arc end segment runs on round its circle, as an arc does.
                let (np, b) = extend_arc_segment(&ga, end, 4.0 * bulge.atan(), cut).ok_or_else(none)?;
                if let Some(v) = vs.get_mut(i_end) {
                    v.p = np;
                }
                if let Some(v) = vs.get_mut(i_seg) {
                    v.bulge = if from_end { b } else { -b };
                }
            } else {
                let dir = (end - prev).normalized();
                let ray = Segment::Line(Line::new(end, end + dir * 1e8));
                let np = cut
                    .iter()
                    .flat_map(|c| intersect_ext(&ray, c, false))
                    .filter(|x| (*x - end).dot(dir) > 1e-9)
                    .min_by(|x, y| x.dist(end).total_cmp(&y.dist(end)))
                    .ok_or_else(none)?;
                if let Some(v) = vs.get_mut(i_end) {
                    v.p = np;
                }
            }
            // Width, elevation and linetype generation stay as they were.
            EntityKind::LwPolyline(cadcraft_doc::LwPolyline { vertices: vs, ..p.clone() })
        }
        k => crate::cmd::modify2::extend_other(k, cut, pick)?,
    };
    // The extended object keeps its Z, as a trimmed one does.
    Ok(inherit(kind, new_kind))
}
