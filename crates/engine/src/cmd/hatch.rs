//! HATCH, GRADIENT, BOUNDARY, REGION: boundaries from pick points or selected objects.
//! HATCHGENERATEBOUNDARY: polylines around existing hatches.

mod capture;
mod patfile;
pub(super) use edit::{set_pattern, takes_pattern};
pub(super) use patfile::run_patterns;
pub use patfile::{PatternChoice, pattern_choices, pattern_choices_in, register_drawing_patterns};
pub(crate) use patfile::{copy_changed_mark, drawing_lines, end_left_mark, mark_changed_lines, take_back_lines, user_pattern};

use cadcraft_color::Color;
use cadcraft_doc::library::{MIN_HATCH_PATTERN_SCALE, is_supported_hatch_pattern_scale};
use cadcraft_doc::{Drawing, Entity, EntityKind, Gradient, Handle, Hatch, HatchLoop, Space, ViewportBounds, entity_bounds};
use cadcraft_geom::{Bounds2, PolyVertex, Polyline, Vec2, point_in_polygon};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

use super::helpers::lwpoly;
use super::machines::{SelOutcome, SelectPhase, SelectRun};
use super::{CommandSpec, bad, bool_or, f64_or, point_param, points_param, size_param, str_param, targets};

use crate::{Accept, EngineError, Input, Interactive, Picker, Prompt, Result, Session, Step};

mod arcs;
mod assoc;
pub(crate) use assoc::{
    MAX_NEW_CHECKED, changes_record, detach, fits_objects, reconcile_traced_layers, refill_erased_boundaries, refill_scaled, rename_traced_layers,
    retrace_copy, traced_without,
};
mod edit;
mod pick;
mod window;
use super::has_doc;
pub(crate) use assoc::{remap_sources as remap_copied_sources, update as refill_associative};
pub use pick::{HatchPicks, PickMode};

/// HATCH's parameters, for its JSON form and its catalog entry (the same for -HATCH).
const HATCH_PARAMS: &str = "{points?: [[x,y]] (internal points) and/or handles?: [hex] (closed objects, or curves such as LINEs that close a boundary together), pattern?: \"ANSI31\" (built in, or defined by patternFile | patternText), patternFile?: path to a .pat file | patternText?: its contents (loads the patterns it defines), patternFrom?: hex of a hatch (its pattern, with the line definition it carries, instead of `pattern`), scale?, angle? (degrees), associative? (HPASSOC), separate? (HPSEPARATE: a hatch per point/object), origin?: [x,y] (HPORIGIN) | originMode?: \"current\"|\"bottomLeft\"|\"bottomRight\"|\"topLeft\"|\"topRight\"|\"center\" (HPORIGINMODE), style?: \"normal\"|\"outer\"|\"ignore\" (HPISLANDDETECTION)} — gaps up to HPGAPTOL close";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        // An AutoLISP routine's `(command …)` call answers HATCH's published command-line questions
        // (pattern, how it is drawn, then the boundary). A person, and a script's own HATCH line,
        // get the interface's dialog, or the prompts of AutoCAD's -HATCH when it is off: a script
        // keeps picking the boundary first as it always has.
        CommandSpec::new("hatch", "Hatch...", run_hatch)
            .menu(&["Draw", "Hatch..."])
            .alias(&["h", "bh"])
            .params(HATCH_PARAMS)
            .interactive(|s| Ok(Box::new(HatchM::new(s, false, s.lisp_program_input())))),
        // -HATCH: the command-line form, a script's too. Its own id, so a dashed start takes its
        // prompts and never the HATCH sequence above.
        CommandSpec::new("-hatch", "Hatch", run_hatch)
            .alias(&["-h", "-bh"])
            .params(HATCH_PARAMS)
            .interactive(|s| Ok(Box::new(HatchM::new(s, false, false)))),
        CommandSpec::new("gradient", "Gradient...", run_gradient).menu(&["Draw", "Gradient..."]).alias(&["gd"]).params("{points? and/or handles?, name?: \"LINEAR\"|\"CYLINDER\"|\"CURVED\"|\"SPHERICAL\"|\"HEMISPHERICAL\" or INV… (colours swapped), color1?, color2?, angle? (degrees), centered? (default true)}").interactive(|s| Ok(Box::new(HatchM::new(s, true, false)))),
        CommandSpec::new("boundary", "Boundary...", run_boundary).menu(&["Draw", "Boundary..."]).alias(&["bo", "bpoly", "-boundary"]).params("{points: [[x,y]]}").interactive(|_| Ok(Box::new(BoundaryM::default()))),
        CommandSpec::new("region", "Region", run_region)
            .menu(&["Draw", "Region"])
            .alias(&["reg"])
            .params("{handles?}")
            // Typed with nothing selected it asks for objects, as in AutoCAD, rather than converting none.
            .interactive(|_| Ok(Box::new(SelectRun::new("region", "REGION")))),
        CommandSpec::new("hatchedit", "Hatch Edit", edit::run_hatchedit).menu(&["Modify", "Object", "Hatch..."]).alias(&["he", "-hatchedit"]).params("{handles?, pattern? | patternFrom?: hex of a hatch (its pattern, with the line definition it carries), scale?, angle?, gradient?: {name?, color1?, color2?, angle? (degrees), centered?} (makes or changes a gradient fill; `pattern` turns it back), associative?: bool (false unlinks; true links each loop to a closed object of the same shape, or to `boundary` objects), boundary?: [hex], addPoints?: [[x,y]], addBoundary?: [hex], removeLoops?: [zero-based index] (geometry edits require one hatch), style?, origin? | originMode?, separate?: true, recreate?: \"polyline\"|\"region\" (every hatch must be in the current space), associate?: bool (link to the recreated boundary)}").interactive(|s| Ok(Box::new(edit::HatchEditM::new(s)))),
        CommandSpec::new("hatchgenerateboundary", "Generate Boundary", edit::run_hatchgenerateboundary)
            .params("{handles?} (a closed polyline around each boundary loop of the hatches, which stay as they are) → handles")
            .interactive(|_| Ok(Box::new(SelectRun::new("hatchgenerateboundary", "HATCHGENERATEBOUNDARY")))),
        CommandSpec::new("hatch.capture", "Capture hatch tile", capture::run)
            .params("{first:[x,y], second:[x,y], name?:string} → {pattern, patternText}; capture line segments inside the tile in the active space")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("hatchpick", "Hatch Pick", pick::run_hatchpick)
            .params("{points?: [[x,y]] (internal points), handles?: [hex] (closed objects, or curves that close a boundary together)} (typed: Points, Objects, oRigin or Hatch, then the picks): the Hatch and Gradient dialog's picks, kept in the session; changes nothing")
            .enabled(has_doc)
            .noundo()
            .interactive(|_| Ok(Box::new(pick::HatchPickM::default()))),
    ]
}

/// The tolerance curves are flattened with for boundary tracing, in a space with extents `ext`.
pub(super) fn outline_tol(ext: Bounds2) -> f64 {
    (ext.width() + ext.height()).max(1e-9) / 20000.0
}

/// Whether `e` can bound a hatch or be an island in it: it is in the boundary set `only`, if there
/// is one, and shown, also by the active MSPACE viewport, which does not draw the layers in `frozen`.
fn candidate(d: &Drawing, frozen: &[String], only: Option<&HashSet<Handle>>, e: &Entity) -> bool {
    d.is_visible(e) && !crate::select::on_frozen_layer(frozen, e) && only.is_none_or(|hs| hs.contains(&e.handle))
}

/// Tessellated outlines of every visible curve in the space (hatch boundary candidates), each
/// with the handle of the object it came from and its exact piece ([`arcs::pieces_of`]), and
/// the flattening tolerance. `ext` is the candidates' extents ([`candidate_extents`]), which the
/// caller measured once for its own tolerances too. When `only` is `Some`, only those handles are used.
/// `frozen`: the layers frozen in the active viewport ([`Session::viewport_frozen`]).
fn outlines(d: &Drawing, space: &Space, frozen: &[String], only: Option<&HashSet<Handle>>, ext: Bounds2) -> window::Outlines {
    let ftol = outline_tol(ext);
    let mut o = window::Outlines { polys: Vec::new(), owners: Vec::new(), pieces: Vec::new(), ftol };
    let Some(store) = d.space(space) else { return o };
    let mut view = ViewportBounds::new(frozen);
    for e in store.iter() {
        if !candidate(d, frozen, only, e)
            || matches!(e.kind, EntityKind::Hatch(_) | EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::Dimension(_))
        {
            continue;
        }
        let polys = object_polys(d, e, &mut view, ftol, ext);
        o.owners.extend(std::iter::repeat_n(e.handle, polys.len()));
        o.pieces.extend(arcs::pieces_of(e, polys.len()));
        o.polys.extend(polys);
    }
    o
}

/// The extents of the boundary candidates: the space, or only the objects that are a [`candidate`]
/// when there is a boundary set or the active viewport freezes layers, so the objects left out
/// don't coarsen the tolerances the loops are traced with.
/// Construction lines and rays have empty `entity_bounds`, so their base points and `pick` are
/// included when no finite geometry sets the extent or when a boundary set contains them.
fn candidate_extents(d: &Drawing, space: &Space, frozen: &[String], only: Option<&HashSet<Handle>>, pick: Option<Vec2>) -> Bounds2 {
    let mut b = if only.is_none() && frozen.is_empty() {
        d.extents(space)
    } else {
        let Some(store) = d.space(space) else { return Bounds2::EMPTY };
        let mut view = ViewportBounds::new(frozen);
        store.iter().filter(|e| candidate(d, frozen, only, e)).fold(Bounds2::EMPTY, |b, e| b.union(&view.entity_bounds(d, e)))
    };
    if let Some(store) = d.space(space) {
        let include_infinite = b.is_empty()
            || only.is_some() && store.iter().any(|e| candidate(d, frozen, only, e) && matches!(e.kind, EntityKind::XLine(_) | EntityKind::Ray(_)));
        if include_infinite {
            for e in store.iter() {
                if candidate(d, frozen, only, e)
                    && let EntityKind::XLine(x) | EntityKind::Ray(x) = &e.kind
                {
                    b.add(x.base.xy());
                }
            }
            if let Some(p) = pick {
                b.add(p);
            }
        }
    }
    b
}

/// An object's outline as polylines (tolerance `tol`), infinite lines clipped to a generous
/// box around the extents `ext`, without the parts of a block that `view` does not draw.
fn object_polys<'a>(d: &'a Drawing, e: &Entity, view: &mut ViewportBounds<'a>, tol: f64, ext: Bounds2) -> Vec<Vec<Vec2>> {
    match &e.kind {
        EntityKind::XLine(x) => {
            let v = x.dir.xy();
            let base = x.base.xy();
            if !(base.is_finite() && v.is_finite() && v.len2() > 1e-24) {
                return Vec::new();
            }
            let dir = v.normalized();
            let r = (ext.width() + ext.height()).max(1.0) * 4.0;
            let center = if ext.is_empty() { base } else { ext.center() };
            let m = base + dir * (center - base).dot(dir);
            vec![vec![m - dir * r, m + dir * r]]
        }
        EntityKind::Ray(x) => {
            let v = x.dir.xy();
            let base = x.base.xy();
            if !(base.is_finite() && v.is_finite() && v.len2() > 1e-24) {
                return Vec::new();
            }
            let dir = v.normalized();
            let r = (ext.width() + ext.height()).max(1.0) * 4.0;
            let center = if ext.is_empty() { base } else { ext.center() };
            let reach = base.dist(center) + r;
            vec![vec![base, base + dir * reach]]
        }
        kind @ (EntityKind::Arc(_) | EntityKind::LwPolyline(_) | EntityKind::MLine(_)) => kind
            .prims()
            .into_iter()
            .filter_map(|p| {
                let cadcraft_doc::Prim::Seg(seg) = p else { return None };
                let mut pts = Vec::new();
                if let cadcraft_geom::Segment::Arc { arc, .. } = seg {
                    // A chord can coincide with another boundary edge. Keep an interior sample
                    // and limit the flattening error even when the drawing is large.
                    seg.tessellate(tol.min(arc.radius * 0.25), &mut pts);
                    if pts.len() == 2 {
                        pts.insert(1, seg.mid());
                    }
                } else {
                    seg.tessellate(tol, &mut pts);
                }
                Some(pts)
            })
            .collect(),
        _ => crate::select::hit_polylines_in(d, e, view, tol),
    }
}

/// The objects behind input polylines (indices into `owners`), without repeats.
fn handles_of(owners: &[Handle], idx: &[usize]) -> Vec<Handle> {
    let mut hs: Vec<Handle> = idx.iter().filter_map(|&i| owners.get(i).copied()).collect();
    hs.sort_unstable();
    hs.dedup();
    hs
}

/// Closed loops of entities that are closed curves (for islands and "select objects").
fn closed_loop(d: &Drawing, e: &Entity) -> Option<Vec<PolyVertex>> {
    match &e.kind {
        EntityKind::Circle(c) => {
            let ctr = c.center.xy();
            Some(vec![PolyVertex::with_bulge(ctr - Vec2::X * c.radius, 1.0), PolyVertex::with_bulge(ctr + Vec2::X * c.radius, 1.0)])
        }
        EntityKind::LwPolyline(p) if p.closed || p.vertices.first().zip(p.vertices.last()).is_some_and(|(a, b)| a.p.near(b.p, 1e-9)) => {
            Some(p.vertices.clone())
        }
        EntityKind::Ellipse(el) => {
            let ge = cadcraft_geom::Ellipse { center: el.center.xy(), major: el.major.xy(), ratio: el.ratio, start: el.start, end: el.end };
            if !ge.is_full() {
                return None;
            }
            let mut pts = Vec::new();
            ge.tessellate(el.major.xy().len() * 1e-3, &mut pts);
            pts.pop();
            Some(pts.into_iter().map(PolyVertex::new).collect())
        }
        EntityKind::Spline(sp) if sp.closed => Some(sp.tessellate(1e-3).into_iter().map(PolyVertex::new).collect()),
        _ => {
            let _ = d;
            None
        }
    }
}

/// Open curves that can make up an island together (a square drawn as four LINEs, two ARCs
/// forming a circle, the inner lines of multiline walls around a room). Closed objects are
/// islands on their own (see `closed_loop`).
fn island_curve(d: &Drawing, e: &Entity) -> bool {
    matches!(
        e.kind,
        EntityKind::Line(_)
            | EntityKind::Arc(_)
            | EntityKind::Ellipse(_)
            | EntityKind::LwPolyline(_)
            | EntityKind::Polyline3d(_)
            | EntityKind::Spline(_)
            | EntityKind::MLine(_)
    ) && closed_loop(d, e).is_none()
}

/// A closed 3D polyline's loop as seen from above, for a selection: it closes a boundary on its
/// own, so it is not traced with the open curves. (`closed_loop` leaves it out: REGION and point
/// picks don't take 3D polylines.)
fn closed_3d_loop(e: &Entity) -> Option<Vec<PolyVertex>> {
    match &e.kind {
        EntityKind::Polyline3d(p) if p.closed && p.points.len() >= 3 => Some(p.points.iter().map(|q| PolyVertex::new(q.xy())).collect()),
        _ => None,
    }
}

/// An open curve as the limit on tracing counts it: a closed 3D polyline closes a boundary on its
/// own ([`closed_3d_loop`]), so it doesn't count.
pub(crate) fn counts_as_open(d: &Drawing, e: &Entity) -> bool {
    closed_loop(d, e).is_none() && closed_3d_loop(e).is_none()
}

/// HPGAPTOL: the widest gap between curve ends that still closes a boundary (0–5000).
fn gap_tolerance(d: &Drawing) -> f64 {
    let g = d.header.f64("HPGAPTOL", 0.0);
    if g.is_finite() { g.clamp(0.0, 5000.0) } else { 0.0 }
}

/// Where a pattern starts (HPORIGINMODE): the stored origin, or a corner or the centre of the
/// hatch's extents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OriginMode {
    #[default]
    Current,
    BottomLeft,
    BottomRight,
    TopRight,
    TopLeft,
    Center,
}

impl OriginMode {
    pub(crate) fn from_index(i: i64) -> Self {
        match i {
            1 => OriginMode::BottomLeft,
            2 => OriginMode::BottomRight,
            3 => OriginMode::TopRight,
            4 => OriginMode::TopLeft,
            5 => OriginMode::Center,
            _ => OriginMode::Current,
        }
    }
    pub(crate) fn index(self) -> i64 {
        self as i64
    }
    pub(crate) fn parse(t: &str) -> Option<Self> {
        Some(match t.trim().to_ascii_lowercase().replace([' ', '_', '-'], "").as_str() {
            "current" | "usecurrent" => OriginMode::Current,
            "bottomleft" => OriginMode::BottomLeft,
            "bottomright" => OriginMode::BottomRight,
            "topright" => OriginMode::TopRight,
            "topleft" => OriginMode::TopLeft,
            "center" | "centre" => OriginMode::Center,
            _ => return None,
        })
    }
    /// The origin for loops: `current` when the mode keeps it.
    pub(crate) fn origin(self, loops: &[HatchLoop], current: Vec2) -> Vec2 {
        let b = loops_bounds(loops);
        if b.is_empty() {
            return current;
        }
        match self {
            OriginMode::Current => current,
            OriginMode::BottomLeft => b.min,
            OriginMode::BottomRight => Vec2::new(b.max.x, b.min.y),
            OriginMode::TopRight => b.max,
            OriginMode::TopLeft => Vec2::new(b.min.x, b.max.y),
            OriginMode::Center => b.center(),
        }
    }
}

/// The extents of hatch loops with their arcs: a bulged edge reaches past its vertices (a circle
/// kept as two half-circle vertices spans its whole height).
fn loops_bounds(loops: &[HatchLoop]) -> Bounds2 {
    let mut b = Bounds2::from_points(loops.iter().flat_map(|l| l.vertices.iter().map(|v| v.p)).filter(|p| p.is_finite()));
    for l in loops {
        let vs = &l.vertices;
        for (i, v) in vs.iter().enumerate() {
            let Some(next) = vs.get((i + 1) % vs.len()) else { continue };
            if let Some((arc, _)) = cadcraft_geom::bulge_to_arc(v.p, next.p, v.bulge) {
                let ab = arc.bounds();
                if ab.min.is_finite() && ab.max.is_finite() {
                    b = b.union(&ab);
                }
            }
        }
    }
    b
}

/// Island detection style by name (HPISLANDDETECTION 0 normal, 1 outer, 2 ignore).
pub(crate) fn island_style(t: &str) -> Option<u8> {
    match t.trim().to_ascii_lowercase().as_str() {
        "normal" | "n" | "0" => Some(0),
        "outer" | "o" | "1" => Some(1),
        "ignore" | "i" | "2" => Some(2),
        _ => None,
    }
}

/// Boundary loops (outer + islands) around an internal point.
pub(crate) fn loops_at(s: &Session, p: Vec2) -> Result<Vec<HatchLoop>> {
    loops_at_in(s, p, None, true, false)
}

/// True when `q` is within `eps` of an edge of the closed outline `poly`.
fn on_outline(poly: &[Vec2], q: Vec2, eps: f64) -> bool {
    let n = poly.len();
    (0..n).any(|i| {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let ab = b - a;
        let t = if ab.len2() > 0.0 { ((q - a).dot(ab) / ab.len2()).clamp(0.0, 1.0) } else { 0.0 };
        q.dist(a + ab * t) <= eps
    })
}

/// How close points must be to meet when a boundary is traced, in a space with extents `ext`.
fn trace_tol(ext: Bounds2) -> f64 {
    ((ext.width() + ext.height()) * 1e-9).max(1e-9)
}

enum IslandCurve {
    None,
    Circle(cadcraft_geom::Circle),
    Ellipse(cadcraft_geom::Ellipse),
    Spline(cadcraft_geom::Spline),
}

struct IslandCandidate {
    loop_: HatchLoop,
    /// The loop's vertices without those that only split a straight edge, joined once for the
    /// comparisons against the other candidates.
    joined: Vec<PolyVertex>,
    curve: IslandCurve,
    from_region: bool,
}

impl IslandCandidate {
    fn new(loop_: HatchLoop, curve: IslandCurve, from_region: bool, tol: f64) -> Self {
        let joined = join_collinear(&loop_.vertices, tol);
        IslandCandidate { loop_, joined, curve, from_region }
    }
}

fn entity_island_curve(e: &Entity) -> IslandCurve {
    match &e.kind {
        EntityKind::Circle(c) => IslandCurve::Circle(cadcraft_geom::Circle::new(c.center.xy(), c.radius)),
        EntityKind::Ellipse(el) => {
            let ge = cadcraft_geom::Ellipse { center: el.center.xy(), major: el.major.xy(), ratio: el.ratio, start: el.start, end: el.end };
            if ge.is_full() { IslandCurve::Ellipse(ge) } else { IslandCurve::None }
        }
        EntityKind::Spline(sp) if sp.closed => IslandCurve::Spline(sp.clone()),
        _ => IslandCurve::None,
    }
}

/// If every segment of `vs` is a circular arc on the same circle forming one full turn, returns
/// that circle.
fn loop_circle(vs: &[PolyVertex], tol: f64) -> Option<cadcraft_geom::Circle> {
    if vs.len() < 2 || vs.iter().any(|v| v.bulge == 0.0 || !v.p.is_finite() || !v.bulge.is_finite()) {
        return None;
    }
    let n = vs.len();
    let mut center = Vec2::ZERO;
    let mut radius = 0.0;
    let mut ccw = false;
    let mut total_sweep = 0.0;
    for i in 0..n {
        let a = vs.get(i)?;
        let b = vs.get((i + 1) % n)?;
        let (arc, arc_ccw) = cadcraft_geom::bulge_to_arc(a.p, b.p, a.bulge)?;
        if !arc.center.is_finite() || !arc.radius.is_finite() || arc.radius <= tol {
            return None;
        }
        if i == 0 {
            center = arc.center;
            radius = arc.radius;
            ccw = arc_ccw;
        } else if arc_ccw != ccw || !arc.center.near(center, tol * 4.0) || (arc.radius - radius).abs() > tol * 4.0 {
            return None;
        }
        total_sweep += arc.sweep();
    }
    ((total_sweep - std::f64::consts::TAU).abs() <= 1e-4).then(|| cadcraft_geom::Circle::new(center, radius))
}

fn same_circle(a: &cadcraft_geom::Circle, b: &cadcraft_geom::Circle, eps: f64) -> bool {
    a.center.near(b.center, eps) && (a.radius - b.radius).abs() <= eps
}

/// Shortest Euclidean distance from `q` to the full ellipse `el`.
fn ellipse_dist(el: &cadcraft_geom::Ellipse, q: Vec2) -> f64 {
    let ma = el.major.len();
    let mb = ma * el.ratio;
    if !q.is_finite() || !el.center.is_finite() || !el.major.is_finite() || !el.ratio.is_finite() || ma <= 1e-12 || mb <= 1e-12 {
        return f64::INFINITY;
    }
    let ux = el.major / ma;
    let uy = ux.perp();
    let d = q - el.center;
    let (px, py) = (d.dot(ux), d.dot(uy));
    if px == 0.0 && py == 0.0 {
        return ma.min(mb);
    }
    let mut t = (py / mb).atan2(px / ma);
    let dist2 = |angle: f64| {
        let (s, c) = angle.sin_cos();
        let ex = ma * c - px;
        let ey = mb * s - py;
        ex * ex + ey * ey
    };
    let mut best = dist2(t);
    for _ in 0..3 {
        let (s, c) = t.sin_cos();
        let ex = ma * c - px;
        let ey = mb * s - py;
        let g1 = -ma * s * ex + mb * c * ey;
        let g2 = ma * ma * s * s + mb * mb * c * c - ma * c * ex - mb * s * ey;
        if g2 <= 1e-24 {
            break;
        }
        let nt = t - g1 / g2;
        let nd2 = dist2(nt);
        if nd2 < best {
            t = nt;
            best = nd2;
        } else {
            break;
        }
    }
    best.sqrt()
}

fn same_ellipse(a: &cadcraft_geom::Ellipse, b: &cadcraft_geom::Ellipse, eps: f64) -> bool {
    let ma_a = a.major.len();
    let mb_a = ma_a * a.ratio;
    let ma_b = b.major.len();
    let mb_b = ma_b * b.ratio;
    if !a.center.near(b.center, eps) || (ma_a - ma_b).abs() > eps || (mb_a - mb_b).abs() > eps {
        return false;
    }
    [0.0, std::f64::consts::FRAC_PI_2, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2]
        .into_iter()
        .all(|t| ellipse_dist(b, a.at_param(t)) <= eps && ellipse_dist(a, b.at_param(t)) <= eps)
}

fn wrap_pi(mut a: f64) -> f64 {
    while a <= -std::f64::consts::PI {
        a += std::f64::consts::TAU;
    }
    while a > std::f64::consts::PI {
        a -= std::f64::consts::TAU;
    }
    a
}

fn poly_approximates_circle(poly: &[PolyVertex], c: &cadcraft_geom::Circle, vertex_eps: f64, chord_eps: f64) -> bool {
    if poly.len() < 8
        || !c.center.is_finite()
        || !c.radius.is_finite()
        || c.radius <= vertex_eps
        || poly.iter().any(|v| v.bulge != 0.0 || !v.p.is_finite())
    {
        return false;
    }
    let n = poly.len();
    let mut dir = 0.0_f64;
    let mut sum = 0.0;
    let mut edges = 0usize;
    for i in 0..n {
        let (Some(va), Some(vb)) = (poly.get(i), poly.get((i + 1) % n)) else { return false };
        let (a, b) = (va.p, vb.p);
        if (a.dist(c.center) - c.radius).abs() > vertex_eps {
            return false;
        }
        if a.near(b, vertex_eps) {
            continue;
        }
        if (a.mid(b).dist(c.center) - c.radius).abs() > chord_eps {
            return false;
        }
        let (ra, rb) = (a - c.center, b - c.center);
        let dt = ra.cross(rb).atan2(ra.dot(rb));
        if dt.abs() > std::f64::consts::FRAC_PI_4 + 1e-3 || (dir != 0.0 && dt * dir <= 0.0) {
            return false;
        }
        if dir == 0.0 && dt != 0.0 {
            dir = dt.signum();
        }
        sum += dt;
        edges += 1;
    }
    edges >= 8 && (sum.abs() - std::f64::consts::TAU).abs() <= 1e-3
}

fn poly_approximates_ellipse(poly: &[PolyVertex], el: &cadcraft_geom::Ellipse, vertex_eps: f64, chord_eps: f64) -> bool {
    let ma = el.major.len();
    if poly.len() < 8
        || !el.center.is_finite()
        || !el.major.is_finite()
        || !el.ratio.is_finite()
        || ma <= 1e-12
        || el.ratio <= 1e-12
        || poly.iter().any(|v| v.bulge != 0.0 || !v.p.is_finite())
    {
        return false;
    }
    let n = poly.len();
    let mut dir = 0.0_f64;
    let mut sum = 0.0;
    let mut edges = 0usize;
    for i in 0..n {
        let (Some(va), Some(vb)) = (poly.get(i), poly.get((i + 1) % n)) else { return false };
        let (a, b) = (va.p, vb.p);
        if ellipse_dist(el, a) > vertex_eps {
            return false;
        }
        if a.near(b, vertex_eps) {
            continue;
        }
        if ellipse_dist(el, a.mid(b)) > chord_eps {
            return false;
        }
        let dt = wrap_pi(el.param_of(b) - el.param_of(a));
        if dt.abs() > std::f64::consts::FRAC_PI_4 + 1e-3 || (dir != 0.0 && dt * dir <= 0.0) {
            return false;
        }
        if dir == 0.0 && dt != 0.0 {
            dir = dt.signum();
        }
        sum += dt;
        edges += 1;
    }
    edges >= 8 && (sum.abs() - std::f64::consts::TAU).abs() <= 1e-3
}

fn spline_samples(sp: &cadcraft_geom::Spline) -> Vec<(f64, Vec2)> {
    let Some(knots) = sp.knots.get(sp.degree..=sp.control.len()) else { return Vec::new() };
    let spans: Vec<(f64, f64)> = knots.windows(2).filter_map(|w| (w[1] > w[0]).then_some((w[0], w[1]))).collect();
    if spans.is_empty() {
        return Vec::new();
    }
    let sub = (256 / spans.len().max(1)).clamp(4, 32);
    let mut out = Vec::with_capacity(spans.len().saturating_mul(sub).min(2048) + 1);
    for (a, b) in spans {
        if out.len() + sub > 2048 {
            break;
        }
        for k in 0..sub {
            let t = a + (b - a) * (k as f64 / sub as f64);
            out.push((t, sp.eval(t)));
        }
    }
    let (_, hi) = sp.domain();
    out.push((hi, sp.eval(hi)));
    out
}

fn spline_dist(sp: &cadcraft_geom::Spline, samples: &[(f64, Vec2)], q: Vec2) -> f64 {
    let mut best_i = 0usize;
    let mut best_d2 = f64::INFINITY;
    for (i, w) in samples.windows(2).enumerate() {
        let [(_, a), (_, b)] = w else { continue };
        let ab = *b - *a;
        let t = if ab.len2() > 0.0 { ((q - *a).dot(ab) / ab.len2()).clamp(0.0, 1.0) } else { 0.0 };
        let d2 = (q - (*a + ab * t)).len2();
        if d2 < best_d2 {
            best_d2 = d2;
            best_i = i;
        }
    }
    let (Some(&(mut lo, _)), Some(&(mut hi, _))) = (samples.get(best_i.saturating_sub(1)), samples.get((best_i + 2).min(samples.len() - 1))) else {
        return best_d2.sqrt();
    };
    let phi = 0.5 * (5.0_f64.sqrt() - 1.0);
    let mut x1 = hi - phi * (hi - lo);
    let mut x2 = lo + phi * (hi - lo);
    let mut f1 = (sp.eval(x1) - q).len2();
    let mut f2 = (sp.eval(x2) - q).len2();
    let mut min_d2 = best_d2.min(f1).min(f2);
    for _ in 0..36 {
        if f1 < f2 {
            hi = x2;
            x2 = x1;
            f2 = f1;
            x1 = hi - phi * (hi - lo);
            f1 = (sp.eval(x1) - q).len2();
            min_d2 = min_d2.min(f1);
        } else {
            lo = x1;
            x1 = x2;
            f1 = f2;
            x2 = lo + phi * (hi - lo);
            f2 = (sp.eval(x2) - q).len2();
            min_d2 = min_d2.min(f2);
        }
    }
    min_d2.sqrt()
}

fn poly_approximates_spline(poly: &[PolyVertex], sp: &cadcraft_geom::Spline, vertex_eps: f64, chord_eps: f64) -> bool {
    if !sp.is_valid() || poly.len() < 3 || poly.iter().any(|v| v.bulge != 0.0 || !v.p.is_finite()) {
        return false;
    }
    let poly_pts: Vec<Vec2> = poly.iter().map(|v| v.p).collect();
    let pb = Bounds2::from_points(poly_pts.iter().copied());
    let sb = sp.bounds();
    if pb.is_empty() || sb.is_empty() || pb.min.dist(sb.min) > chord_eps || pb.max.dist(sb.max) > chord_eps {
        return false;
    }
    let samples = spline_samples(sp);
    if samples.len() < 2 || poly_pts.len().saturating_mul(samples.len()) > 4_000_000 {
        return false;
    }
    let n = poly_pts.len();
    for i in 0..n {
        let (Some(&a), Some(&b)) = (poly_pts.get(i), poly_pts.get((i + 1) % n)) else { return false };
        if spline_dist(sp, &samples, a) > vertex_eps || spline_dist(sp, &samples, a.mid(b)) > chord_eps {
            return false;
        }
    }
    samples.iter().all(|&(_, p)| on_outline(&poly_pts, p, chord_eps))
}

fn same_island(a: &IslandCandidate, b: &IslandCandidate, tol: f64, ftol: f64) -> bool {
    let (ja, jb) = (&a.joined, &b.joined);
    if same_vertices_within(ja, jb, tol) {
        return true;
    }
    let vertex_eps = tol * 4.0;
    match (&a.curve, &b.curve) {
        (IslandCurve::Circle(ca), IslandCurve::Circle(cb)) => same_circle(ca, cb, vertex_eps),
        (IslandCurve::Ellipse(ea), IslandCurve::Ellipse(eb)) => same_ellipse(ea, eb, vertex_eps),
        (IslandCurve::Ellipse(el), IslandCurve::Circle(c)) | (IslandCurve::Circle(c), IslandCurve::Ellipse(el)) => {
            let ma = el.major.len();
            let mb = ma * el.ratio;
            el.center.near(c.center, vertex_eps) && (ma - c.radius).abs() <= vertex_eps && (mb - c.radius).abs() <= vertex_eps
        }
        (IslandCurve::Circle(c), IslandCurve::None) => poly_approximates_circle(jb, c, vertex_eps, (c.radius * 1e-3).max(ftol) * 2.0),
        (IslandCurve::None, IslandCurve::Circle(c)) => poly_approximates_circle(ja, c, vertex_eps, (c.radius * 1e-3).max(ftol) * 2.0),
        (IslandCurve::Ellipse(el), IslandCurve::None) => poly_approximates_ellipse(jb, el, vertex_eps, (el.major.len() * 1e-3).max(ftol) * 2.0),
        (IslandCurve::None, IslandCurve::Ellipse(el)) => poly_approximates_ellipse(ja, el, vertex_eps, (el.major.len() * 1e-3).max(ftol) * 2.0),
        (IslandCurve::Spline(sp), IslandCurve::None) => poly_approximates_spline(jb, sp, vertex_eps, 1e-3_f64.max(ftol) * 2.0),
        (IslandCurve::None, IslandCurve::Spline(sp)) => poly_approximates_spline(ja, sp, vertex_eps, 1e-3_f64.max(ftol) * 2.0),
        _ => false,
    }
}

fn dedup_islands(candidates: Vec<IslandCandidate>, tol: f64, ftol: f64) -> Vec<HatchLoop> {
    let mut unique: Vec<IslandCandidate> = Vec::with_capacity(candidates.len());
    for c in candidates {
        if let Some(existing) = unique.iter_mut().find(|u| same_island(u, &c, tol, ftol)) {
            for s in c.loop_.sources {
                if !existing.loop_.sources.contains(&s) {
                    existing.loop_.sources.push(s);
                }
            }
            if matches!(existing.curve, IslandCurve::None) && !matches!(c.curve, IslandCurve::None) {
                existing.curve = c.curve;
            }
            if existing.from_region && !c.from_region {
                existing.loop_.vertices = c.loop_.vertices;
                existing.joined = c.joined;
                existing.from_region = false;
            }
        } else {
            unique.push(c);
        }
    }
    unique.into_iter().map(|c| c.loop_).collect()
}

fn loops_at_in(s: &Session, p: Vec2, only: Option<&HashSet<Handle>>, islands: bool, merge_crossing: bool) -> Result<Vec<HatchLoop>> {
    let d = s.doc()?;
    let space = s.space();
    let frozen = s.viewport_frozen();
    let ext = candidate_extents(d, &space, frozen, only, Some(p));
    let tol = trace_tol(ext);
    let outlines = outlines(d, &space, frozen, only, ext);
    let ftol = outlines.ftol;
    // Only the curves around the point are searched (#1014).
    let near = window::boundary_near(&outlines, p, tol, gap_tolerance(d), window::radii(ext.width() + ext.height()))?;
    let (owners, pieces) = (near.owners(&outlines), near.pieces(&outlines));
    let found = near.boundary;
    let outer = found.outer;
    let ob = Bounds2::from_points(outer.iter().copied());
    let sources = handles_of(&owners, &found.outer_sources);
    // The traced outline is flattened: circular runs become arcs again (#1167).
    let mut loops =
        vec![HatchLoop { vertices: arcs::with_arcs(&outer, &found.outer_edges, &pieces, ftol), outer: true, boundary_flags: None, sources }];
    if !islands {
        return Ok(loops);
    }
    // Islands: closed objects entirely inside the outer loop that don't contain the pick point.
    // A region's own loops are candidates too, so a boundary set holding a region keeps its holes
    // (its outer loop is the traced boundary itself, and is dropped as the same loop).
    let mut island_candidates: Vec<IslandCandidate> = Vec::new();
    if let Some(store) = d.space(&space) {
        for e in store.iter() {
            if !candidate(d, frozen, only, e) {
                continue;
            }
            let (candidates, mut entity_curve, from_region): (Vec<Vec<PolyVertex>>, Option<IslandCurve>, bool) = match &e.kind {
                // A region's loops are tested one by one: its own outer loop is the traced
                // boundary itself, and its other loops can reach past a boundary traced in one
                // of its faces. The entity-wide box is the shortcut for single-loop objects.
                EntityKind::Region(r) => (r.loops.iter().map(|l| l.vertices.clone()).collect(), None, true),
                _ => {
                    if !ob.contains_box(&entity_bounds(d, e, 0)) {
                        continue;
                    }
                    (closed_loop(d, e).into_iter().collect(), Some(entity_island_curve(e)), false)
                }
            };
            for vs in candidates {
                let lb = Bounds2::from_points(vs.iter().map(|v| v.p));
                if !ob.contains_box(&lb) {
                    continue;
                }
                let pts = Polyline { vertices: vs.clone(), closed: true }.tessellate(tol.max(lb.width() * 1e-3));
                let inside = pts.iter().all(|q| point_in_polygon(&outer, *q) || outer.iter().any(|o| o.near(*q, tol * 10.0)));
                // A copy of the outer loop lies on it: a loop just inside it (a thin strip
                // between them) has nearly the same area but is still an island. Straight edges
                // compare at tracing precision; curves also within the flattening of the outer.
                let eps = if vs.iter().any(|v| v.bulge != 0.0) { (tol * 10.0).max(ftol * 2.0) } else { tol * 10.0 };
                let same_as_outer = (cadcraft_geom::shoelace(&pts).abs() - cadcraft_geom::shoelace(&outer).abs()).abs() < tol.max(1e-6) * 1000.0
                    && pts.iter().all(|q| on_outline(&outer, *q, eps));
                if inside && !same_as_outer && !point_in_polygon(&pts, p) {
                    let curve = entity_curve
                        .take()
                        .filter(|c| !matches!(c, IslandCurve::None))
                        .unwrap_or_else(|| loop_circle(&vs, tol).map_or(IslandCurve::None, IslandCurve::Circle));
                    island_candidates.push(IslandCandidate::new(
                        HatchLoop { vertices: vs, outer: false, boundary_flags: None, sources: vec![e.handle] },
                        curve,
                        from_region,
                        tol,
                    ));
                }
            }
        }
    }
    // Islands made of separate open curves (four LINEs around a square). Groups that include a
    // closed object were handled above, object by object.
    let mut crossing_islands = Vec::new();
    for island in &found.islands {
        let open_curves = !island.sources.is_empty()
            && island.sources.iter().all(|&i| owners.get(i).and_then(|h| d.entity(*h)).is_some_and(|e| island_curve(d, e)));
        if open_curves {
            let sources = handles_of(&owners, &island.sources);
            let vs = arcs::with_arcs(&island.outline, &island.edges, &pieces, ftol);
            let curve = loop_circle(&vs, tol).map_or(IslandCurve::None, IslandCurve::Circle);
            island_candidates.push(IslandCandidate::new(HatchLoop { vertices: vs, outer: false, boundary_flags: None, sources }, curve, false, tol));
        } else if merge_crossing {
            crossing_islands.push(island);
        }
    }
    let mut island_loops = dedup_islands(island_candidates, tol, ftol);
    if merge_crossing && !crossing_islands.is_empty() {
        let pad = ftol * 4.0 + tol * 10.0;
        let mut merged = vec![false; island_loops.len()];
        let mut replacements = Vec::new();
        for island in crossing_islands {
            let ih: HashSet<Handle> = handles_of(&owners, &island.sources).into_iter().collect();
            if ih.is_empty() {
                continue;
            }
            let ib = Bounds2::from_points(island.outline.iter().copied()).expand(pad);
            let matched: Vec<usize> = island_loops
                .iter()
                .enumerate()
                .filter(|(idx, l)| {
                    if merged[*idx] || !l.sources.iter().any(|h| ih.contains(h)) {
                        return false;
                    }
                    let poly = Polyline { vertices: l.vertices.clone(), closed: true };
                    // Part of the island only when it lies on the island's traced outline: a loop
                    // strictly inside it (the hole of a region) is its own island, nested.
                    ib.contains_box(&poly.bounds()) && poly.tessellate(ftol).iter().any(|q| on_outline(&island.outline, *q, pad))
                })
                .map(|(idx, _)| idx)
                .collect();
            if matched.len() >= 2 {
                for idx in matched {
                    merged[idx] = true;
                }
                replacements.push(HatchLoop {
                    vertices: arcs::with_arcs(&island.outline, &island.edges, &pieces, ftol),
                    outer: false,
                    boundary_flags: None,
                    sources: handles_of(&owners, &island.sources),
                });
            }
        }
        if !replacements.is_empty() {
            let mut idx = 0;
            island_loops.retain(|_| {
                let keep = !merged[idx];
                idx += 1;
                keep
            });
            island_loops.extend(replacements);
        }
    }
    loops.extend(island_loops);
    Ok(loops)
}

/// Whether a selected object can bound a hatch: a closed object on its own, or an open curve
/// that may close a boundary with others (a figure drawn as separate LINEs).
pub(crate) fn boundary_object(d: &Drawing, e: &Entity) -> bool {
    closed_loop(d, e).is_some() || island_curve(d, e)
}

/// Most open curves traced together into boundaries: each outline is traced again to check its
/// link, so a whole drawing of lines selected at once would keep the command busy.
pub(crate) const MAX_OPEN_CURVES: usize = pick::MAX_PICKS;

/// The boundary loops of selected objects: each closed object's own loop, then the outline of
/// each group of open curves that closes an area together (four LINEs around a square, an arc
/// and a line), gaps up to HPGAPTOL closed. Also the objects that are part of a loop. More than
/// [`MAX_OPEN_CURVES`] open curves, open curves in more than one space, or more groups than the
/// tracer can report are refused. An
/// outline that is a selected closed object's loop again (LINEs drawn over a closed polyline)
/// is left to that object. A loop is an island when it lies inside an odd number of the others,
/// whatever order the objects were selected in.
pub(crate) fn boundary_loops(d: &Drawing, hs: &[Handle]) -> Result<(Vec<HatchLoop>, HashSet<Handle>)> {
    let mut loops = Vec::new();
    let mut used = HashSet::new();
    let mut open = Vec::new();
    let mut seen = HashSet::new();
    // An object selected twice is one boundary.
    for (h, e) in hs.iter().filter(|h| seen.insert(**h)).filter_map(|h| Some((*h, d.entity(*h)?))) {
        if let Some(vs) = closed_loop(d, e).or_else(|| closed_3d_loop(e)) {
            loops.push(HatchLoop { vertices: vs, outer: true, boundary_flags: None, sources: vec![h] });
            used.insert(h);
        } else if island_curve(d, e) {
            open.push(e);
        }
    }
    let counted = open.iter().filter(|e| counts_as_open(d, e)).count();
    if counted > MAX_OPEN_CURVES {
        return Err(EngineError::Other(format!(
            "{counted} open curves selected: at most {MAX_OPEN_CURVES} can close boundaries together. Select fewer."
        )));
    }
    // One space's coordinates: Model and a layout don't make one outline.
    let space = open.first().and_then(|e| d.space_of(e.handle));
    if open.iter().any(|e| d.space_of(e.handle) != space) {
        return Err(EngineError::Other("The open curves of a boundary must all be in one space.".into()));
    }
    let closed = loops.len();
    // The tracing precision comes from the drawing's extents, as for a picked point, not from
    // the objects selected: a stray object in the selection must not close a gap that stays
    // open once it is left out.
    let ext = match space {
        Some(space) => d.extents(&space),
        None => Bounds2::EMPTY,
    };
    let ext = if ext.is_empty() { open.iter().fold(Bounds2::EMPTY, |b, e| b.union(&entity_bounds(d, e, 0))) } else { ext };
    if !open.is_empty() && !ext.is_empty() {
        let ftol = outline_tol(ext);
        let tol = ((ext.width() + ext.height()) * 1e-9).max(1e-9);
        let (mut polys, mut owners, mut pieces) = (Vec::new(), Vec::new(), Vec::new());
        // Selected objects are traced whole: no viewport's frozen layers apply to a selection.
        let mut view = ViewportBounds::new(&[]);
        for e in open {
            let ps = object_polys(d, e, &mut view, ftol, ext);
            owners.extend(std::iter::repeat_n(e.handle, ps.len()));
            pieces.extend(arcs::pieces_of(e, ps.len()));
            polys.extend(ps);
        }
        // A line that ends on a flattened curve can stop short of its chords.
        let polys = cadcraft_geom::region::snap_ends(&polys, ftol, tol);
        let outlines = cadcraft_geom::region::outlines_edges(&polys, tol, gap_tolerance(d)).ok_or_else(|| {
            let max = cadcraft_geom::region::MAX_OUTLINES;
            EngineError::Other(format!("The selected curves enclose more than {max} separate boundary groups. Select fewer."))
        })?;
        for (outline, edges) in outlines {
            let idx: Vec<usize> = edges.iter().flatten().copied().collect();
            let sources = handles_of(&owners, &idx);
            // Traced from flattened curves: circular runs become arcs again (#1167).
            let vertices = arcs::with_arcs(&outline, &edges, &pieces, ftol);
            let joined = joined_vertices(&HatchLoop { vertices: vertices.clone(), outer: true, boundary_flags: None, sources: Vec::new() });
            if loops[..closed].iter().any(|c| same_joined(&joined_vertices(c), &joined)) {
                continue;
            }
            used.extend(sources.iter().copied());
            let mut l = HatchLoop { vertices, outer: true, boundary_flags: None, sources };
            // Linked only when tracing its objects again gives it back (two squares joined by a
            // line trace again as one square): otherwise the hatch keeps its shape, unlinked.
            if !assoc::reproduces(d, &l) {
                l.sources.clear();
            }
            loops.push(l);
        }
    }
    dedup_loops(&mut loops);
    nest_roles(&mut loops);
    Ok((loops, used))
}

/// Mark each loop outer or island by how many of the others it lies inside (even: outer), as
/// HATCHEDIT's separate does. A loop counts as inside another only when that one is larger, its
/// extents hold it, a vertex lies inside it and no edges of the two cross: loops that share an
/// edge or a corner stay side by side, and one that crosses a notch isn't taken for an island.
fn nest_roles(loops: &mut [HatchLoop]) {
    let polys: Vec<Vec<Vec2>> = loops.iter().map(|l| Polyline { vertices: l.vertices.clone(), closed: true }.tessellate(1e-3)).collect();
    let bounds: Vec<Bounds2> = polys.iter().map(|p| Bounds2::from_points(p.iter().copied())).collect();
    let area: Vec<f64> = polys.iter().map(|p| cadcraft_geom::shoelace(p).abs()).collect();
    for (i, l) in loops.iter_mut().enumerate() {
        let Some(q) = l.vertices.first().map(|v| v.p) else { continue };
        let depth = (0..polys.len())
            .filter(|&j| {
                j != i
                    && area[j] > area[i]
                    && bounds[j].contains_box(&bounds[i])
                    && point_in_polygon(&polys[j], q)
                    && !edges_cross(&polys[i], &polys[j])
            })
            .count();
        l.outer = depth % 2 == 0;
    }
}

/// Whether an edge of closed polygon `a` properly crosses one of `b` (touching doesn't count).
/// Polygons too long to compare edge by edge are taken as not crossing.
fn edges_cross(a: &[Vec2], b: &[Vec2]) -> bool {
    if a.len().saturating_mul(b.len()) > 4_000_000 {
        return false;
    }
    let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    let edges = |poly: &[Vec2]| -> Vec<(Vec2, Vec2)> { poly.iter().zip(poly.iter().cycle().skip(1)).map(|(p, q)| (*p, *q)).collect() };
    let eb = edges(b);
    edges(a).iter().any(|&(p, q)| eb.iter().any(|&(r, t)| side(p, q, r) * side(p, q, t) < 0.0 && side(r, t, p) * side(r, t, q) < 0.0))
}

/// The selected objects to keep for a later HATCH: those part of a loop, so a stray line is left
/// out. When the kept ones alone trace other loops (a curve left out can take an end's HPGAPTOL
/// partner, so the ends pair differently without it), every boundary object is kept instead, so
/// the hatch is the boundary that was shown.
pub(crate) fn boundary_objects_kept(d: &Drawing, hs: &[Handle]) -> Result<Vec<Handle>> {
    let (loops, used) = boundary_loops(d, hs)?;
    let mut seen = HashSet::new();
    let all: Vec<Handle> = hs.iter().copied().filter(|h| seen.insert(*h) && d.entity(*h).is_some_and(|e| boundary_object(d, e))).collect();
    let kept: Vec<Handle> = all.iter().copied().filter(|h| used.contains(h)).collect();
    if kept.len() == all.len() || kept.is_empty() {
        return Ok(kept);
    }
    let same = boundary_loops(d, &kept)
        .is_ok_and(|(again, _)| again.len() == loops.len() && again.iter().zip(&loops).all(|(a, b)| a.vertices == b.vertices));
    Ok(if same { kept } else { all })
}

/// Check the combined object picks against the outlines shown over their separate pick runs.
/// Nesting is assigned from the combined loops, and picking the same outline twice is allowed.
fn same_picked_outlines(actual: &[HatchLoop], shown: &[HatchLoop]) -> bool {
    let actual: Vec<_> = actual.iter().map(joined_vertices).collect();
    let shown: Vec<_> = shown.iter().map(joined_vertices).collect();
    let contains_all = |a: &[Vec<PolyVertex>], b: &[Vec<PolyVertex>]| a.iter().all(|l| b.iter().any(|other| same_joined(l, other)));
    contains_all(&actual, &shown) && contains_all(&shown, &actual)
}

fn check_picked_outlines(actual: &[HatchLoop], shown: &[HatchLoop]) -> Result<()> {
    if same_picked_outlines(actual, shown) {
        Ok(())
    } else {
        Err(EngineError::Other("The selected objects now trace different outlines. Clear the picks and select the boundary objects together.".into()))
    }
}

/// Check the Hatch and Gradient dialog's staged object picks before accepting them or applying
/// the command. Creation must match the shown geometry, and editing also checks the hatch's
/// space, available loop room and the ability to keep its links.
pub fn check_hatch_dialog_picks(s: &Session, p: &Value, editing: bool, shown: &[HatchLoop]) -> Result<()> {
    if editing {
        return edit::check_dialog_picks(s, p, shown);
    }
    let (actual, _) = boundary_loops(s.doc()?, &targets(s, p)?)?;
    check_picked_outlines(&actual, shown)
}

/// The loops of HATCH's and GRADIENT's `handles`. If open curves exceed a tracing limit or span
/// multiple spaces, closed objects still hatch on their own and the second value explains the
/// omission. Without a closed object the tracing error is returned.
fn loops_from_handles(d: &Drawing, hs: &[Handle]) -> Result<(Vec<HatchLoop>, Option<String>)> {
    let (loops, left_out) = match boundary_loops(d, hs) {
        Ok((loops, _)) => (loops, None),
        Err(e) => {
            let closed: Vec<Handle> = hs.iter().copied().filter(|h| d.entity(*h).is_some_and(|e| !counts_as_open(d, e))).collect();
            if closed.is_empty() {
                return Err(e);
            }
            (boundary_loops(d, &closed)?.0, Some(format!("Only the closed objects are hatched. {e}")))
        }
    };
    if loops.is_empty() {
        return Err(EngineError::Other("No closed boundary objects selected.".into()));
    }
    Ok((loops, left_out))
}

/// Gradient fills by name: the shapes the renderer draws (`render/src/hatch.rs`); the INV forms
/// swap the two colours.
pub(crate) const GRADIENT_NAMES: [&str; 10] =
    ["LINEAR", "CYLINDER", "CURVED", "SPHERICAL", "HEMISPHERICAL", "INVLINEAR", "INVCYLINDER", "INVCURVED", "INVSPHERICAL", "INVHEMISPHERICAL"];

/// A gradient name as stored (upper case), or None when it isn't one of [`GRADIENT_NAMES`].
pub(crate) fn gradient_name(t: &str) -> Option<&'static str> {
    let up = t.trim().to_ascii_uppercase();
    GRADIENT_NAMES.iter().copied().find(|n| *n == up)
}

#[derive(Clone)]
struct HatchSettings {
    lines: Vec<cadcraft_doc::library::PatternLine>,
    pattern: String,
    scale: f64,
    /// HPSPACE for user-defined patterns. The entity stores it as its scale.
    user_spacing: f64,
    angle: f64,
    /// A user-defined pattern is doubled ("Double hatch area?", DXF group 77): a second family of
    /// lines at right angles to the first.
    double: bool,
    gradient: Option<Gradient>,
    associative: bool,
    /// HPSEPARATE: one hatch per picked point or selected object.
    separate: bool,
    origin: Vec2,
    origin_mode: OriginMode,
    style: u8,
}

impl HatchSettings {
    fn from(s: &Session, p: &Value, gradient: bool) -> Self {
        let hdr = s.try_doc().map(|d| (d.header.str("HPNAME", "ANSI31"), d.header.f64("HPSCALE", 1.0), d.header.f64("HPANG", 0.0))).unwrap_or((
            "ANSI31".into(),
            1.0,
            0.0,
        ));
        let pattern = str_param(p, "pattern").map(str::to_ascii_uppercase).unwrap_or(hdr.0);
        let g = gradient.then(|| Gradient {
            name: str_param(p, "name").and_then(gradient_name).unwrap_or("LINEAR").to_string(),
            color1: str_param(p, "color1").and_then(Color::parse).unwrap_or(Color::Index(5)),
            color2: str_param(p, "color2").and_then(Color::parse).unwrap_or(Color::Index(7)),
            angle: f64_or(p, "angle", 0.0).to_radians(),
            centered: bool_or(p, "centered", true),
        });
        let lines = s.try_doc().and_then(|d| drawing_lines(d, &pattern)).unwrap_or_else(|| patfile::lines_for(&pattern));
        let scale = f64_or(p, "scale", hdr.1).max(1e-9);
        HatchSettings {
            lines,
            pattern,
            scale,
            user_spacing: scale,
            angle: p.get("angle").and_then(Value::as_f64).map(f64::to_radians).unwrap_or(hdr.2),
            double: false,
            gradient: g,
            associative: bool_or(p, "associative", s.try_doc().is_none_or(|d| d.header.i64("HPASSOC", 1) != 0)),
            separate: bool_or(p, "separate", s.doc().is_ok_and(|d| d.header.i64("HPSEPARATE", 0) != 0)),
            origin: point_param(p, "origin").filter(|o| o.is_finite()).unwrap_or_else(|| {
                s.try_doc().and_then(|d| d.header.point("HPORIGIN")).map(|o| o.xy()).filter(|o| o.is_finite()).unwrap_or(Vec2::ZERO)
            }),
            origin_mode: if point_param(p, "origin").is_some() {
                OriginMode::Current
            } else {
                str_param(p, "originMode")
                    .and_then(OriginMode::parse)
                    .unwrap_or_else(|| OriginMode::from_index(s.try_doc().map_or(0, |d| d.header.i64("HPORIGINMODE", 0))))
            },
            style: str_param(p, "style")
                .and_then(island_style)
                .unwrap_or_else(|| s.try_doc().map_or(0, |d| d.header.i64("HPISLANDDETECTION", 0).clamp(0, 2) as u8)),
        }
    }
    /// The hatch of `loops`, at the height of the objects they come from.
    fn hatch(&self, s: &Session, mut loops: Vec<HatchLoop>) -> EntityKind {
        let sources = loops.iter().flat_map(|l| l.sources.iter().copied());
        let elevation = s.try_doc().and_then(|d| super::props::common_elevation(d, sources)).unwrap_or(0.0);
        let associative = self.associative && loops.iter().any(|l| !l.sources.is_empty());
        if !self.associative {
            loops.iter_mut().for_each(|l| l.sources.clear());
        }
        let solid = self.gradient.is_some() || self.pattern == "SOLID";
        let user_defined = cadcraft_doc::library::is_user_pattern(&self.pattern);
        EntityKind::Hatch(Hatch {
            pattern: if self.gradient.is_some() { "SOLID".into() } else { self.pattern.clone() },
            solid,
            origin: self.origin_mode.origin(&loops, self.origin),
            loops,
            scale: if user_defined { self.user_spacing } else { self.scale },
            angle: self.angle,
            associative,
            style: self.style,
            elevation,
            gradient: self.gradient.clone(),
            background: None,
            // A user-defined hatch's families come from its angle, spacing and double flag, not
            // from a pattern definition; any other hatch takes the loaded pattern's, if any.
            pattern_lines: if user_defined { cadcraft_doc::library::user_defined_lines(self.double) } else { self.lines.clone() },
            pixel_size: None,
        })
    }
}

/// The pattern of the hatch `patternFrom` names, with the line definition that hatch carries: two
/// hatches of a drawing can have different ones under one name.
fn pattern_from(s: &Session, cmd: &str, p: &Value) -> Result<Option<(String, Vec<cadcraft_doc::library::PatternLine>)>> {
    let Some(v) = p.get("patternFrom").filter(|v| !v.is_null()) else { return Ok(None) };
    let h = v.as_str().and_then(Handle::parse_hex);
    let Some(EntityKind::Hatch(h)) = h.and_then(|h| s.try_doc()?.entity(h)).map(|e| &e.kind) else {
        return Err(bad(cmd, "`patternFrom` is the handle of a hatch"));
    };
    if h.gradient.is_some() || cadcraft_doc::library::is_user_pattern(&h.pattern) {
        return Err(bad(cmd, "`patternFrom` needs a hatch with a named pattern"));
    }
    Ok(Some((h.pattern.to_ascii_uppercase(), h.pattern_lines.clone())))
}

fn make(s: &mut Session, p: &Value, gradient: bool, loaded: &[String]) -> Result<Value> {
    // A zero or negative pattern scale would be clamped to a near-zero spacing.
    size_param(if gradient { "gradient" } else { "hatch" }, p, "scale", false)?;
    let cmd = if gradient { "gradient" } else { "hatch" };
    if str_param(p, "style").is_some_and(|t| island_style(t).is_none()) {
        return Err(bad(cmd, "`style` is \"normal\", \"outer\" or \"ignore\""));
    }
    if str_param(p, "originMode").is_some_and(|t| OriginMode::parse(t).is_none()) {
        return Err(bad(cmd, "unknown `originMode`"));
    }
    if gradient && str_param(p, "name").is_some_and(|t| gradient_name(t).is_none()) {
        return Err(bad(cmd, format!("unknown gradient `name`; use one of {}", GRADIENT_NAMES.join(", "))));
    }
    let mut st = HatchSettings::from(s, p, gradient);
    if loaded.iter().any(|n| n.eq_ignore_ascii_case(&st.pattern)) {
        st.lines = patfile::lines_for(&st.pattern);
    }
    if !gradient && let Some((pattern, lines)) = pattern_from(s, cmd, p)? {
        (st.pattern, st.lines) = (pattern, lines);
    }
    // Loops by picked point or selected object: one hatch each when separate.
    let mut groups: Vec<Vec<HatchLoop>> = Vec::new();
    // Internal points and boundary objects can come together (the dialog's Pick points and
    // Select objects); points alone don't fall back to the selection.
    let pts = points_param(p, "points");
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let objects = pts.is_none() || given("handles") || given("handle");
    for q in pts.into_iter().flatten() {
        groups.push(loops_at(s, q)?);
    }
    let mut left_out = None;
    if objects {
        let hs = targets(s, p)?;
        let (loops, why) = loops_from_handles(s.doc()?, &hs)?;
        left_out = why;
        if st.separate {
            groups.extend(loops.into_iter().map(|l| vec![HatchLoop { outer: true, ..l }]));
        } else {
            groups.push(loops);
        }
    }
    if groups.iter().all(Vec::is_empty) {
        return Err(bad("hatch", "give internal `points` or boundary `handles`"));
    }
    let hs = add_hatches(s, &st, groups)?;
    let hex: Vec<String> = hs.iter().map(|h| h.hex()).collect();
    let mut r = json!({ "handle": hex.first(), "handles": hex });
    if let Some(why) = left_out {
        if let Some(o) = r.as_object_mut() {
            o.insert("note".into(), json!(why));
        }
        s.echo(why);
    }
    Ok(r)
}

/// How closely two boundary loops must match to be the same loop.
const LOOP_EPS: f64 = 1e-6;

/// The loop's vertices without those that only split a straight edge: what [`same_joined`]
/// compares. Join each loop once, then compare the results pair by pair.
fn joined_vertices(l: &HatchLoop) -> Vec<PolyVertex> {
    join_collinear(&l.vertices, LOOP_EPS)
}

/// True when two loops joined by [`joined_vertices`] have the same vertex sequence (ignoring
/// cyclic shift and winding order). Loops with different vertex counts differ at once.
fn same_joined(a: &[PolyVertex], b: &[PolyVertex]) -> bool {
    same_vertices_within(a, b, LOOP_EPS)
}

/// True when two vertex loops match within `eps` (ignoring cyclic shift and winding order).
fn same_vertices_within(a: &[PolyVertex], b: &[PolyVertex], eps: f64) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let n = a.len();
    if n == 0 {
        return true;
    }
    let near = |v1: &PolyVertex, v2: &PolyVertex| v1.p.near(v2.p, eps) && (v1.bulge - v2.bulge).abs() < 1e-6;
    (0..n).any(|k| (0..n).all(|i| near(&a[i], &b[(i + k) % n])))
        || (0..n).any(|k| {
            (0..n).all(|i| {
                let j = (k + n - (i % n)) % n;
                let prev_j = (j + n - 1) % n;
                a[i].p.near(b[j].p, eps) && (a[i].bulge + b[prev_j].bulge).abs() < 1e-6
            })
        })
}

/// Deduplicate boundary loops that describe the same boundary in the same role. A loop that is
/// one pick's outer loop and another's island (a pick inside a circle and one around it) stays
/// twice: merged, the island would be gone and the even-odd fill would leave the circle empty.
fn dedup_loops(loops: &mut Vec<HatchLoop>) {
    let mut unique: Vec<HatchLoop> = Vec::with_capacity(loops.len());
    let mut joined: Vec<Vec<PolyVertex>> = Vec::with_capacity(loops.len());
    for l in loops.drain(..) {
        let jl = joined_vertices(&l);
        if let Some(i) = unique.iter().zip(&joined).position(|(u, ju)| u.outer == l.outer && same_joined(ju, &jl)) {
            for s in l.sources {
                if !unique[i].sources.contains(&s) {
                    unique[i].sources.push(s);
                }
            }
        } else {
            unique.push(l);
            joined.push(jl);
        }
    }
    *loops = unique;
}

/// The closed loop `vs` without vertices that only split a straight edge (within `eps` of
/// the line between their neighbours, and between them). Checks each vertex against its
/// current neighbours, going back to the one before after a removal, in linear time.
fn join_collinear(vs: &[PolyVertex], eps: f64) -> Vec<PolyVertex> {
    let n = vs.len();
    if n <= 3 {
        return vs.to_vec();
    }
    let mut prev: Vec<usize> = (0..n).map(|i| (i + n - 1) % n).collect();
    let mut next: Vec<usize> = (0..n).map(|i| (i + 1) % n).collect();
    let mut gone = vec![false; n];
    let mut alive = n;
    let mut i = 0;
    while i < n && alive > 3 {
        if gone[i] {
            i += 1;
            continue;
        }
        let (p, q) = (prev[i], next[i]);
        let (before, cur, after) = (vs[p], vs[i], vs[q]);
        let ab = after.p - before.p;
        let t = if ab.len2() > 0.0 { (cur.p - before.p).dot(ab) / ab.len2() } else { -1.0 };
        if before.bulge == 0.0 && cur.bulge == 0.0 && (0.0..=1.0).contains(&t) && cur.p.dist(before.p + ab * t) <= eps {
            gone[i] = true;
            alive -= 1;
            next[p] = q;
            prev[q] = p;
            // The vertex before it has a new neighbour: look at it again.
            i = if p < i { p } else { i + 1 };
        } else {
            i += 1;
        }
    }
    vs.iter().zip(&gone).filter(|(_, g)| !**g).map(|(v, _)| *v).collect()
}

/// Add the hatches for groups of loops: one per group when separate, otherwise one for all.
fn add_hatches(s: &mut Session, st: &HatchSettings, groups: Vec<Vec<HatchLoop>>) -> Result<Vec<Handle>> {
    let groups: Vec<Vec<HatchLoop>> = if st.separate {
        let mut unique_groups: Vec<Vec<HatchLoop>> = Vec::new();
        let mut unique_joined: Vec<Vec<Vec<PolyVertex>>> = Vec::new();
        for mut g in groups {
            dedup_loops(&mut g);
            if g.is_empty() {
                continue;
            }
            let jg: Vec<Vec<PolyVertex>> = g.iter().map(joined_vertices).collect();
            if !unique_joined.iter().any(|u| u.len() == jg.len() && u.iter().zip(&jg).all(|(a, b)| same_joined(a, b))) {
                unique_groups.push(g);
                unique_joined.push(jg);
            }
        }
        unique_groups
    } else {
        let mut all: Vec<HatchLoop> = groups.into_iter().flatten().collect();
        dedup_loops(&mut all);
        vec![all]
    };
    // Read once: new hatches don't change the order of the other objects.
    let space = s.space();
    let order = DrawOrder::of(s.doc()?, &space, s.viewport_frozen());
    let mut out = Vec::new();
    for loops in groups.into_iter().filter(|g| !g.is_empty()) {
        // Read before the hatch is made: one that is not associative keeps no sources.
        let kind = st.hatch(s, loops.clone());
        let (place, unlinked) = match &kind {
            EntityKind::Hatch(h) => (order.hatch_place(&loops, h), st.associative && !h.associative),
            _ => (None, false),
        };
        let h = s.add_entity(kind)?;
        if unlinked {
            s.echo(format!("Hatch {}: its boundary could not be linked to objects. It is non-associative.", h.hex()));
        }
        if let Some(store) = s.doc_mut()?.space_mut(&space) {
            match place {
                Some(backdrop) => store.move_next_to(h, backdrop, true),
                None => store.send_to_back(h),
            };
        }
        out.push(h);
    }
    Ok(out)
}

/// What decides the place of new hatches in the draw order of a space.
struct DrawOrder {
    /// The place of each object.
    index: HashMap<Handle, usize>,
    /// What is displayed and would hide a hatch under it (images, wipeouts, solid, gradient and
    /// background fills), from the back.
    backdrops: Vec<(usize, Handle, Bounds2)>,
    /// Images and wipeouts: where their frame closes a boundary, they are no outline.
    framed: HashSet<Handle>,
}

impl DrawOrder {
    /// `frozen`: the layers frozen in the active viewport ([`Session::viewport_frozen`]).
    fn of(d: &Drawing, space: &Space, frozen: &[String]) -> Self {
        let mut order = Self { index: HashMap::new(), backdrops: Vec::new(), framed: HashSet::new() };
        for (i, e) in d.space(space).into_iter().flat_map(|st| st.iter()).enumerate() {
            order.index.insert(e.handle, i);
            let hides = match &e.kind {
                EntityKind::Image(_) | EntityKind::Wipeout(_) => order.framed.insert(e.handle),
                EntityKind::Hatch(h) => h.solid || h.gradient.is_some() || h.background.is_some(),
                _ => false,
            };
            if hides && candidate(d, frozen, None, e) {
                order.backdrops.push((i, e.handle, entity_bounds(d, e, 0)));
            }
        }
        order
    }

    /// The object the new hatch `h` goes directly above: the highest backdrop that lies under the
    /// lowest object of its boundary `loops` (islands included) and under its fill. `None` for the
    /// back, where the hatch hides no text or line drawn before its boundary. An image or a wipeout
    /// whose frame closes the boundary is a backdrop, not an outline.
    fn hatch_place(&self, loops: &[HatchLoop], h: &Hatch) -> Option<Handle> {
        let sources = || loops.iter().flat_map(|l| &l.sources).filter_map(|h| Some((*self.index.get(h)?, h)));
        sources().next()?;
        let lowest = sources().filter(|(_, h)| !self.framed.contains(h)).map(|(i, _)| i).min().unwrap_or(usize::MAX);
        let mut below = self.backdrops.iter().rev().filter(|(i, _, _)| *i < lowest).peekable();
        below.peek()?;
        let fill = FillArea::of(h);
        below.find(|(_, _, b)| fill.reaches(b)).map(|(_, h, _)| *h)
    }
}

/// Edge visits the parity tests of one [`FillArea`] may make before it counts every box that
/// overlaps the bounds of the fill as filled.
const MAX_FILL_TEST_WORK: usize = 50_000_000;

/// How many times the tolerance of a [`FillArea`] may grow (fourfold each time) to keep the
/// tessellation of its loops within the shared point budget, and coarse enough for the island style
/// to be applied.
const MAX_TOL_GROWTHS: usize = 4;

/// Retry when a curved boundary cannot be sampled within the point budget. Each arc limits its
/// own tolerance. The style work limit alone leaves all the boundaries for the usual nesting pass.
pub(super) fn area_loops(h: &Hatch, mut tol: f64) -> Option<(Vec<(usize, Vec<Vec2>)>, bool)> {
    if !matches!(h.style, 1 | 2) {
        return Some((cadcraft_render::hatch_fill_loop_indices(h, tol), true));
    }
    for _ in 0..=MAX_TOL_GROWTHS {
        if let Some(loops) = cadcraft_render::hatch_styled_loops_preserving_arcs(h, tol) {
            return Some(loops);
        }
        tol *= 4.0;
    }
    None
}

/// The area a hatch fills, without the islands its style leaves empty.
struct FillArea {
    /// The edges of all the loops, curved ones as they are.
    edges: Vec<FillEdge>,
    bounds: Bounds2,
    /// Overlaps up to this wide and high are a touch.
    gap: Vec2,
    /// Whether the loops the style keeps were told from loops tessellated as the tolerance asks. Not
    /// when even the coarsest tolerance tried spends the point budget, which turns the later arcs
    /// into chords, or leaves the loops too many to apply the island style.
    exact: bool,
    /// How far from an edge the fill is sampled, and how far a vertex may lie from an edge to count
    /// as on it: what float rounding of the coordinates leaves.
    side: f64,
    /// What the parity tests may still visit.
    work: std::cell::Cell<usize>,
}

impl FillArea {
    fn of(h: &Hatch) -> Self {
        let boxes: Vec<Bounds2> = h.loops.iter().map(|l| Polyline { vertices: l.vertices.clone(), closed: true }.bounds()).collect();
        let bounds = boxes.iter().fold(Bounds2::EMPTY, |b, l| b.union(l));
        // By the smallest loop: next to a large or distant one, a small circle must stay round.
        let least = |size: fn(&Bounds2) -> f64| boxes.iter().map(size).filter(|v| *v > 0.0).fold(f64::INFINITY, f64::min);
        let or_zero = |v: f64| if v.is_finite() { v } else { 0.0 };
        let mut tol = 1e-4 * or_zero(least(|b| b.width().max(b.height())));
        let gap = Vec2::new(or_zero(least(Bounds2::width)), or_zero(least(Bounds2::height))) * 1e-6;
        // Many large curves next to a small loop could spend the budget the loops share: a coarser
        // tolerance keeps the arcs that come later round enough to tell the loops apart. Many curved
        // islands could be too many points to apply the island style to: coarser ones are fewer.
        let mut growths = 0;
        let (kept, exact) = loop {
            let last = growths == MAX_TOL_GROWTHS || tol == 0.;
            let (kept, styled, spent) = cadcraft_render::hatch_styled_loops_with_budget(h, tol, last);
            if (styled && !spent) || last {
                break (kept, styled && !spent);
            }
            growths += 1;
            tol *= 4.0;
        };
        let edges = kept
            .into_iter()
            .filter_map(|(i, _)| h.loops.get(i))
            .flat_map(|l| l.vertices.iter().zip(l.vertices.iter().cycle().skip(1)))
            .filter(|(v, w)| v.p != w.p)
            .map(|(v, w)| {
                let curved = cadcraft_geom::bulge_to_arc(v.p, w.p, v.bulge).is_some();
                FillEdge { a: v.p, b: w.p, bulge: if curved { v.bulge } else { 0.0 } }
            })
            .collect();
        let scale = [bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y].into_iter().map(|v| or_zero(v.abs())).fold(0.0, f64::max);
        // Not more than a quarter of the touch `gap`, which a loop of the hatch may be as small as.
        let side = (1e-9 * scale).min(gap.x.min(gap.y) * 0.25);
        Self { edges, bounds, gap, exact, side, work: std::cell::Cell::new(MAX_FILL_TEST_WORK) }
    }

    /// Whether `p` is in the filled area (odd parity), or `None` when the work left is spent.
    fn filled(&self, p: Vec2) -> Option<bool> {
        self.work.set(self.work.get().checked_sub(self.edges.len())?);
        Some(self.edges.iter().filter(|e| e.crosses_ray(p)).count() % 2 == 1)
    }

    /// Whether some of the box `b` is filled. A box that only touches the fill, such as that of the
    /// fill next to it, is not.
    fn reaches(&self, b: &Bounds2) -> bool {
        let (min, max) = (
            Vec2::new(b.min.x.max(self.bounds.min.x), b.min.y.max(self.bounds.min.y)),
            Vec2::new(b.max.x.min(self.bounds.max.x), b.max.y.min(self.bounds.max.y)),
        );
        let gap = self.gap;
        // Also false for a box that is empty or beside the fill.
        let overlap = max.x - min.x > gap.x && max.y - min.y > gap.y;
        if !overlap {
            return false;
        }
        // The loops kept may not be those of the fill: the best guess is the box of the fill.
        if !self.exact {
            return true;
        }
        let inner = Bounds2 { min: min + gap * 0.5, max: max - gap * 0.5 };
        let area = Bounds2 { min, max };
        let corners = [inner.min, Vec2::new(inner.max.x, inner.min.y), inner.max, Vec2::new(inner.min.x, inner.max.y)];
        let sides: Vec<FillEdge> = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(a, b)| FillEdge { a: *a, b: *b, bulge: 0.0 }).collect();
        for e in &self.edges {
            if e.bulge == 0.0 && cadcraft_render::clip::clip_segment(e.a, e.b, &inner).is_none() {
                continue;
            }
            // The pieces of the edge in the box: cut where it meets the lines of the box's sides.
            let mut ts = vec![0.0, 1.0];
            ts.extend(sides.iter().flat_map(|s| e.meets(s)).flatten().map(|p| e.place(p)));
            ts.retain(|t| (0.0..=1.0).contains(t));
            ts.sort_by(f64::total_cmp);
            for w in ts.windows(2) {
                // Filled next to it, or the work is spent: count it.
                if let [t0, t1] = *w
                    && inner.contains(e.point((t0 + t1) / 2.0))
                    && self.borders_fill(e, t0, t1, &area).unwrap_or(true)
                {
                    return true;
                }
            }
        }
        // No edge in the box has filled area beside it, so the box is filled as a whole or not at
        // all.
        self.filled(inner.center()).unwrap_or(true)
    }

    /// Whether the piece from `t0` to `t1` of the edge `e`, in the box `area`, has filled area beside
    /// it, or `None` when the work is spent. Sampled at the middle of the piece first. An edge that
    /// cancels with others under odd parity (it is shared with another loop) borders no fill where it
    /// is shared, but may elsewhere along it, so then each stretch between the points where other
    /// edges meet or leave it is sampled in the middle.
    fn borders_fill(&self, e: &FillEdge, t0: f64, t1: f64, area: &Bounds2) -> Option<bool> {
        let len = e.len();
        // A point of an edge only, such as one that touches the box.
        if ((t1 - t0) * len).partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return Some(false);
        }
        let side = self.side;
        if side.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return Some(true);
        }
        // Filled beside the edge at `t` of it, on a side inside the box.
        let at = |t: f64| -> Option<bool> {
            let (m, n) = (e.point(t), e.normal(t) * side);
            for p in [m + n, m - n] {
                if area.contains(p) && self.filled(p)? {
                    return Some(true);
                }
            }
            Some(false)
        };
        if at((t0 + t1) / 2.0)? {
            return Some(true);
        }
        self.work.set(self.work.get().checked_sub(self.edges.len())?);
        let mut ts = vec![t0, t1];
        for f in &self.edges {
            // Where the other edge crosses this one, and where it begins or ends on it.
            let crossings = e.meets(f).into_iter().flatten().filter(|p| (0.0..=1.0).contains(&f.place(*p)));
            let ends = [f.a, f.b].into_iter().filter(|p| e.point(e.place(*p).clamp(0.0, 1.0)).dist(*p) <= side);
            ts.extend(crossings.chain(ends).map(|p| e.place(p)));
        }
        ts.retain(|t| (t0..=t1).contains(t));
        ts.sort_by(f64::total_cmp);
        for w in ts.windows(2) {
            // Not the stretch that is shorter than the distance sampled at.
            if let [s0, s1] = *w
                && (s1 - s0) * len > 2.0 * side
                && at((s0 + s1) / 2.0)?
            {
                return Some(true);
            }
        }
        Some(false)
    }
}

/// An edge of a fill loop: the ends and the bulge of a polyline segment. A curved one is worked out
/// from its ends, not from its centre, which is far off and inexact for a flat arc.
#[derive(Clone, Copy)]
struct FillEdge {
    a: Vec2,
    b: Vec2,
    /// 0 for a straight edge.
    bulge: f64,
}

impl FillEdge {
    /// Half the angle the edge turns through, positive counter-clockwise.
    fn half_sweep(&self) -> f64 {
        2.0 * self.bulge.atan()
    }

    fn len(&self) -> f64 {
        let (chord, half) = (self.a.dist(self.b), self.half_sweep());
        if half == 0.0 { chord } else { chord * half / half.sin() }
    }

    /// The point `t` of the way along the edge.
    fn point(&self, t: f64) -> Vec2 {
        let (d, half) = (self.b - self.a, self.half_sweep());
        if half == 0.0 {
            return self.a + d * t;
        }
        let along = (half * (2.0 * t - 1.0)).sin() / (2.0 * half.sin());
        let out = (half * t).sin() * (half * (1.0 - t)).sin() / half.sin();
        self.a.mid(self.b) + d * along - d.perp() * out
    }

    /// The unit normal at `t`: that of the chord, turned as far as the edge has turned there.
    fn normal(&self, t: f64) -> Vec2 {
        let n = (self.b - self.a).perp().normalized();
        let (sin, cos) = (self.half_sweep() * (2.0 * t - 1.0)).sin_cos();
        n * cos + n.perp() * sin
    }

    /// How far along the edge `p` is, for a `p` on or next to its line or circle: below 0 or above 1
    /// when past its ends.
    fn place(&self, p: Vec2) -> f64 {
        let (d, half) = (self.b - self.a, self.half_sweep());
        if half == 0.0 {
            return (p - self.a).dot(d) / d.len2();
        }
        // By the angle at the farther end, between the chord and the line to `p`.
        if p.dist(self.a) < p.dist(self.b) {
            let (chord, to) = (self.a - self.b, p - self.b);
            chord.cross(to).atan2(chord.dot(to)) / half
        } else {
            let to = p - self.a;
            1.0 + d.cross(to).atan2(d.dot(to)) / half
        }
    }

    /// `(k, n, c)` of `k·|p|² + n·p + c = 0`, the circle or line the edge lies on, for `p` relative
    /// to `origin`.
    fn curve(&self, origin: Vec2) -> (f64, Vec2, f64) {
        let (a, b, d, bulge) = (self.a - origin, self.b - origin, self.b - self.a, self.bulge);
        let rest = 1.0 - bulge * bulge;
        (2.0 * bulge, (a + b) * (-2.0 * bulge) - d.perp() * rest, 2.0 * bulge * a.dot(b) + rest * d.cross(a))
    }

    /// Where the circles or lines the two edges lie on meet: up to two points.
    fn meets(&self, other: &Self) -> [Option<Vec2>; 2] {
        let origin = self.a;
        let ((k1, n1, c1), (k2, n2, c2)) = (self.curve(origin), other.curve(origin));
        if k1 == 0.0 && k2 == 0.0 {
            let det = n1.cross(n2);
            let apart = det.abs() > 1e-12 * n1.len() * n2.len();
            return [apart.then(|| origin + Vec2::new(c2 * n1.y - c1 * n2.y, c1 * n2.x - c2 * n1.x) * (1.0 / det)), None];
        }
        // A line through the points both are on, and a circle of the two.
        let (n, c) = if k1 == 0.0 {
            (n1, c1)
        } else if k2 == 0.0 {
            (n2, c2)
        } else {
            (n1 * k2 - n2 * k1, c1 * k2 - c2 * k1)
        };
        let (k, m, e) = if k1 == 0.0 { (k2, n2, c2) } else { (k1, n1, c1) };
        if n.len2().partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return [None, None];
        }
        let (foot, along) = (n * (-c / n.len2()), n.perp().normalized());
        // `k·s² + lin·s + rest = 0` for the points `foot + along·s`.
        let (lin, rest) = (m.dot(along), k * foot.len2() + m.dot(foot) + e);
        let disc = lin * lin - 4.0 * k * rest;
        if disc.partial_cmp(&0.0).is_none_or(std::cmp::Ordering::is_lt) {
            return [None, None];
        }
        let w = -0.5 * (lin + disc.sqrt().copysign(lin));
        let at = |s: f64| s.is_finite().then(|| origin + foot + along * s);
        [at(w / k), at(rest / w)]
    }

    /// Whether a ray from `p` towards +x crosses the edge an odd number of times. A curved edge is
    /// its chord with the circular segment between the two toggled. A `p` on the line of a chord
    /// counts as just beside it, the same side for the chord and the segment.
    fn crosses_ray(&self, p: Vec2) -> bool {
        let (a, b) = (self.a, self.b);
        // From the lower end, so that two edges of one chord agree to the bit.
        let flipped = (a.y, a.x) > (b.y, b.x);
        let (lo, hi) = if flipped { (b, a) } else { (a, b) };
        let turn = (hi - lo).cross(p - lo);
        // Of `lo` to `hi`: on the line is +x of a sloped one, and +y of a level one.
        let left = if turn == 0.0 { lo.y == hi.y } else { turn > 0.0 };
        let chord = (lo.y > p.y) != (hi.y > p.y) && left;
        if self.bulge == 0.0 {
            return chord;
        }
        // The arc is right of `a` to `b` when counter-clockwise; inside its circle, the chord is seen
        // at a wider angle than from the arc.
        let arc_side = (left != flipped) == (self.bulge < 0.0);
        let (u, v) = (a - p, b - p);
        let (cross, dot, both) = (u.cross(v).abs(), u.dot(v), u.len() * v.len());
        let bulge = self.bulge.abs();
        let within = if dot > 0.0 { both + dot < bulge * cross } else { cross < bulge * (both - dot) };
        chord != (arc_side && within)
    }
}

fn run_hatch(s: &mut Session, p: &Value) -> Result<Value> {
    let loaded = patfile::load_param(p)?;
    if p.get("patternFrom").is_some_and(|v| !v.is_null()) {
        return make(s, p, false, &loaded);
    }
    // Like the prompt: a name without a definition would be drawn as ANSI31.
    if let Some(up) = str_param(p, "pattern").map(str::to_ascii_uppercase)
        && cadcraft_doc::library::pattern(&up).is_none()
        && patfile::user_pattern(&up).is_none()
        && drawing_lines(s.doc()?, &up).is_none()
    {
        return Err(bad("hatch", format!("unknown pattern {up}: not built in; load it with patternFile or patternText (a .pat file)")));
    }
    make(s, p, false, &loaded)
}
fn run_gradient(s: &mut Session, p: &Value) -> Result<Value> {
    make(s, p, true, &[])
}

fn boundary_at(s: &mut Session, q: Vec2) -> Result<Vec<Handle>> {
    boundary_at_with(s, q, None, true, false)
}

fn boundary_at_with(s: &mut Session, q: Vec2, only: Option<&HashSet<Handle>>, islands: bool, region: bool) -> Result<Vec<Handle>> {
    let mut loops = loops_at_in(s, q, only, islands, region)?;
    if region {
        // The island pass only knows the depth of the loop it traced: a loop inside an island
        // (a square in a square in a square) is an outer loop again. Nest by depth, and make no
        // region at all rather than one whose area is wrong.
        // The same cap UNION and SUBTRACT keep; checked before the nesting work.
        if loops.len() > cadcraft_doc::MAX_REGION_LOOPS {
            return Err(EngineError::Other(format!(
                "The boundary has {} loops; a region has at most {}.",
                loops.len(),
                cadcraft_doc::MAX_REGION_LOOPS
            )));
        }
        // The loops remember the objects they were traced from for a hatch; a region's loops
        // have no sources (as REGION and the DXF reader make them).
        loops.iter_mut().for_each(|l| l.sources.clear());
        let mut r = cadcraft_doc::Region { loops };
        if !r.renest() {
            return Err(EngineError::Other("The boundary has too many nested loops to make a region.".into()));
        }
        let h = s.add_entity(EntityKind::Region(r))?;
        return Ok(vec![h]);
    }
    let mut out = Vec::new();
    for l in loops {
        out.push(s.add_entity(lwpoly(l.vertices, true))?);
    }
    Ok(out)
}

/// Most internal points one BOUNDARY call accepts (checked before the list is copied).
const MAX_BOUNDARY_POINTS: usize = 256;
/// Most polylines one BOUNDARY call may create. Each pick adds polylines the next pick traces
/// against, so this bounds the aggregate tracing work of the batch.
const MAX_BOUNDARY_OUTPUT: usize = 1024;

fn run_boundary(s: &mut Session, p: &Value) -> Result<Value> {
    let raw = p.get("points").and_then(Value::as_array).ok_or_else(|| bad("boundary", "`points` is required"))?;
    if raw.len() > MAX_BOUNDARY_POINTS {
        return Err(bad("boundary", format!("at most {MAX_BOUNDARY_POINTS} points per call (got {})", raw.len())));
    }
    let pts = points_param(p, "points").ok_or_else(|| bad("boundary", "`points` is required"))?;
    let before = s.state()?.doc.clone();
    let mut out = Vec::new();
    for q in pts {
        out.extend(boundary_at(s, q)?.into_iter().map(|h| h.hex()));
        if out.len() > MAX_BOUNDARY_OUTPUT {
            // The refused call leaves no partial result behind. Handles it gave out can
            // be given again, so names of INSERT records end.
            s.state_mut()?.restore_drawing(before);
            return Err(bad("boundary", format!("more than {MAX_BOUNDARY_OUTPUT} boundary polylines in one call; split the work")));
        }
    }
    Ok(json!({ "handles": out, "message": format!("BOUNDARY created {} polyline(s)", out.len()) }))
}

/// REGION: each closed object becomes a region bounded by it (and replaces it). One on a locked
/// layer is left as it is, and the message says so.
fn run_region(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let (mut n, mut locked) = (0, 0);
    for h in hs {
        let vs = {
            let d = s.doc()?;
            d.entity(h).and_then(|e| closed_loop(d, e).map(|v| (v, e.common.clone())))
        };
        if let Some((vs, common)) = vs {
            if crate::cmd::curves::on_locked_layer(s, h) {
                locked += 1;
                continue;
            }
            let d = s.doc_mut()?;
            d.modify_entity(h, |e| {
                e.kind = EntityKind::Region(cadcraft_doc::Region::from_loop(vs));
                e.common = common;
            })?;
            n += 1;
        }
    }
    let left = match locked {
        0 => String::new(),
        1 => " 1 object was on a locked layer.".into(),
        k => format!(" {k} objects were on a locked layer."),
    };
    Ok(json!({ "message": format!("{n} Region(s) created.{left}") }))
}

/// Whether the upper-case `name` is a pattern: a standard one or a loaded one.
fn pattern_exists(name: &str) -> bool {
    cadcraft_doc::library::pattern(name).is_some() || patfile::user_pattern(name).is_some()
}

/// Whether `t` answers the pattern prompt with the user-defined form (U, User, User defined), as
/// AutoCAD's HATCH takes it from an AutoLISP routine.
fn user_pattern_keyword(t: &str) -> bool {
    matches!(t.trim().to_ascii_lowercase().replace([' ', '-', '_'], "").as_str(), "u" | "user" | "userdefined")
}

/// The existing pattern `name` means, typed at the pattern prompt: read upper-cased, else a loaded
/// pattern's own name when only its Greek spelling differs in case or accent (σολιδ for ΣΟΛΙΔ).
pub(crate) fn pattern_named(name: &str) -> Option<String> {
    let name = name.trim();
    let up = name.to_ascii_uppercase();
    if pattern_exists(&up) { Some(up) } else { patfile::user_pattern_name(name) }
}

/// The existing pattern a name with the Turkish İ or ı means, typed at the pattern prompt: read
/// upper-cased, as HATCH looks it up, among the patterns the hatches in `d` carry, the library's
/// and the loaded ones.
pub(crate) fn turkish_pattern_named(d: &Drawing, name: &str) -> Option<String> {
    let up = name.trim().to_ascii_uppercase();
    (crate::keyboard::has_turkish_i(name) && (drawing_lines(d, &up).is_some() || pattern_exists(&up))).then_some(up)
}

/// The origin sub-prompt's keywords (a point sets a new origin).
const ORIGIN_KW: [&str; 6] = ["Bottom left", "bottom Right", "Top left", "top riGht", "Center", "Use current"];

/// What a HATCH sub-prompt asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HatchAsk {
    Pattern,
    Scale,
    Angle,
    /// The user-defined pattern's line angle: the same answer as [`HatchAsk::Angle`], asked as
    /// AutoCAD's user-defined hatch asks it.
    UserAngle,
    /// The user-defined pattern's spacing between its lines (stored as the hatch's scale).
    Spacing,
    /// "Double hatch area?": a second family of lines at right angles.
    Double,
    Origin,
}

struct HatchM {
    gradient: bool,
    /// An AutoLISP routine's `(command …)` call started HATCH ([`Session::lisp_program_input`]): the
    /// published command-line sequence (the pattern or the user-defined form, then its values, then the
    /// objects) rather than a boundary picked first, as a person and a script's own HATCH line do.
    legacy: bool,
    settings: HatchSettings,
    /// Loops by picked point (one hatch each when separate).
    loops: Vec<Vec<HatchLoop>>,
    /// Boundary objects selected so far, in pick order: separate LINEs close a boundary only
    /// together, so their loops are traced from all of them.
    objects: Vec<Handle>,
    /// The same objects, to find one picked again.
    object_set: HashSet<Handle>,
    /// How many of them are open curves (at most [`MAX_OPEN_CURVES`]).
    open_curves: usize,
    /// The loops of `objects` ([`boundary_loops`]).
    object_loops: Vec<HatchLoop>,
    /// The Origin option was given a point.
    origin_given: bool,
    asking: Option<HatchAsk>,
    /// The pattern was asked by the Pattern option: its scale and angle follow, as at AutoCAD's
    /// -HATCH Properties.
    properties: bool,
    /// "Select objects" mode instead of "Pick internal point". A person's next HATCH starts in it
    /// again; one a routine or script runs always starts at "Pick internal point" (#4310).
    selecting: bool,
}

impl HatchM {
    fn new(s: &Session, gradient: bool, legacy: bool) -> Self {
        HatchM {
            gradient,
            legacy: legacy && !gradient,
            settings: HatchSettings::from(s, &Value::Null, gradient),
            loops: Vec::new(),
            objects: Vec::new(),
            object_set: HashSet::new(),
            open_curves: 0,
            object_loops: Vec::new(),
            origin_given: false,
            asking: None,
            properties: false,
            selecting: s.person_input() && s.last_used.hatch_select,
        }
    }
    /// Switch the boundary mode. Only a person's choice is remembered: a routine's would change
    /// where the person's next HATCH starts.
    fn set_mode(&mut self, s: &mut Session, selecting: bool) {
        self.selecting = selecting;
        if s.person_input() {
            s.last_used.hatch_select = selecting;
        }
    }
    /// Add selected objects to the boundary objects: every closed one, and open curves up to
    /// [`MAX_OPEN_CURVES`] in all. The number of them taken, and how many open curves were left
    /// out at the limit.
    fn add_objects(&mut self, s: &Session, hs: &[Handle]) -> Result<(usize, usize)> {
        let d = s.doc()?;
        let before = self.objects.len();
        let open_before = self.open_curves;
        let (mut taken, mut left_out) = (0, 0);
        for h in hs {
            let Some(e) = d.entity(*h).filter(|e| boundary_object(d, e)) else { continue };
            let open = counts_as_open(d, e);
            if self.object_set.contains(h) {
                taken += 1;
            } else if !open || self.open_curves < MAX_OPEN_CURVES {
                taken += 1;
                self.open_curves += usize::from(open);
                self.object_set.insert(*h);
                self.objects.push(*h);
            } else {
                left_out += 1;
            }
        }
        match boundary_loops(d, &self.objects) {
            Ok((loops, _)) => self.object_loops = loops,
            Err(e) => {
                for h in self.objects.drain(before..) {
                    self.object_set.remove(&h);
                }
                self.open_curves = open_before;
                return Err(e);
            }
        }
        Ok((taken, left_out))
    }
    fn finish(&mut self, s: &mut Session) -> Result<Step> {
        let mut groups = std::mem::take(&mut self.loops);
        let object_loops = std::mem::take(&mut self.object_loops);
        if self.settings.separate {
            groups.extend(object_loops.into_iter().map(|l| vec![HatchLoop { outer: true, ..l }]));
        } else if !object_loops.is_empty() {
            groups.push(object_loops);
        }
        let made = add_hatches(s, &self.settings, groups)?;
        // Objects were selected but close no boundary: say so rather than end in silence.
        if !self.objects.is_empty() && made.is_empty() {
            s.echo("No closed boundary objects selected.");
        }
        Ok(Step::Done)
    }
    fn set_origin(&mut self, s: &mut Session, origin: Option<Vec2>, mode: OriginMode) -> Result<()> {
        let h = &mut s.doc_mut()?.header;
        if let Some(o) = origin.filter(|o| o.is_finite()) {
            self.settings.origin = o;
            self.origin_given = true;
            h.set("HPORIGIN", cadcraft_doc::HVal::Point(o.to3(0.0)));
        }
        self.settings.origin_mode = mode;
        h.set_i64("HPORIGINMODE", mode.index());
        Ok(())
    }
    /// Take an answer to sub-prompt `a`; false when it was refused.
    fn answer(&mut self, s: &mut Session, a: HatchAsk, t: &str) -> Result<bool> {
        match a {
            HatchAsk::Pattern => {
                let t = t.trim();
                // "?": the patterns there are, as AutoCAD lists them; the pattern is asked again.
                if t == "?" {
                    s.echo(format!("Available patterns: {}", patfile::names().join(", ")));
                    return Ok(false);
                }
                // The user-defined form asks for its lines next, not a named pattern's scale and angle.
                if self.legacy && user_pattern_keyword(t) {
                    self.settings.pattern = cadcraft_doc::library::USER_PATTERN.to_string();
                    self.settings.user_spacing = s.last_used.hatch_spacing;
                    self.settings.double = s.last_used.hatch_double;
                    return Ok(true);
                }
                let file = patfile::typed_file(s, t);
                let explicit = file.is_some();
                let up = match file {
                    // Nothing loaded from it: the pattern is asked again.
                    Some(n) if n.is_empty() => return Ok(false),
                    Some(n) => n,
                    None => t.to_ascii_uppercase(),
                };
                let local = if explicit { None } else { drawing_lines(s.doc()?, &up) };
                if local.is_some() || pattern_exists(&up) {
                    self.settings.lines = local.unwrap_or_else(|| patfile::lines_for(&up));
                    self.settings.pattern = up.clone();
                    // A named pattern, SOLID included, is not the user-defined one.
                    self.settings.double = false;
                    s.doc_mut()?.header.set_str("HPNAME", &up);
                } else {
                    s.echo(format!("Unknown pattern {up}. Available: {}", patfile::names().join(", ")));
                    return Ok(false);
                }
            }
            HatchAsk::Scale => {
                let Some(v) = super::machines::number(t).filter(|v| v.is_finite() && *v > 0.0) else {
                    s.echo("Value must be positive and nonzero.");
                    return Ok(false);
                };
                s.doc_mut()?.header.set_f64("HPSCALE", v);
                self.settings.scale = v;
            }
            HatchAsk::Spacing => {
                let Some(spacing) = super::machines::number(t).filter(|v| is_supported_hatch_pattern_scale(*v)) else {
                    s.echo(format!("Hatch spacing must be greater than {MIN_HATCH_PATTERN_SCALE:e} drawing units."));
                    return Ok(false);
                };
                self.settings.user_spacing = spacing;
                s.last_used.hatch_spacing = spacing;
            }
            HatchAsk::Angle | HatchAsk::UserAngle => {
                // Turns the pattern from the X axis (not from ANGBASE), clockwise when ANGDIR is 1.
                let Some(a) = s.angle_settings().rotation(t).filter(|a| a.is_finite()) else { return Ok(false) };
                self.settings.angle = a;
                s.doc_mut()?.header.set_f64("HPANG", a);
            }
            HatchAsk::Double => {
                self.settings.double = match t.trim().to_ascii_lowercase().as_str() {
                    "y" | "yes" => true,
                    "n" | "no" => false,
                    _ => return Ok(false),
                };
                s.last_used.hatch_double = self.settings.double;
            }
            HatchAsk::Origin => {
                let mode = match t {
                    "Bottom left" => OriginMode::BottomLeft,
                    "bottom Right" => OriginMode::BottomRight,
                    "Top left" => OriginMode::TopLeft,
                    "top riGht" => OriginMode::TopRight,
                    "Center" => OriginMode::Center,
                    _ => OriginMode::Current,
                };
                self.set_origin(s, None, mode)?;
            }
        }
        Ok(true)
    }

    /// The angle prompt `msg` with the current angle as its default, offered as it would be typed.
    fn angle_prompt(&self, s: &Session, msg: &str) -> Prompt {
        let (au, ap) = s.try_doc().map(|d| (d.header.i64("AUNITS", 0), d.header.i64("AUPREC", 0))).unwrap_or((0, 0));
        // Offered as it would be typed: clockwise is positive when ANGDIR is 1.
        let a = if s.angle_settings().clockwise { -self.settings.angle } else { self.settings.angle };
        Prompt::new(msg, Accept::NUMBER).default(crate::units::format_angle(a, au, ap))
    }

    /// The sub-prompt that follows `a` (`taken`: its answer was taken). The Pattern option goes
    /// on, as AutoCAD 2024's -HATCH Properties does, from the pattern name to its scale and then
    /// its angle (a solid fill has neither), and asks again for a pattern or a value it refused.
    /// The user-defined form goes instead to its lines' angle, their spacing and the double answer.
    fn after(&self, a: HatchAsk, taken: bool) -> Option<HatchAsk> {
        if !self.properties {
            return None;
        }
        match a {
            _ if !taken => Some(a),
            HatchAsk::Pattern if cadcraft_doc::library::is_user_pattern(&self.settings.pattern) => Some(HatchAsk::UserAngle),
            HatchAsk::UserAngle => Some(HatchAsk::Spacing),
            HatchAsk::Spacing => Some(HatchAsk::Double),
            HatchAsk::Pattern if self.settings.pattern != "SOLID" => Some(HatchAsk::Scale),
            HatchAsk::Scale => Some(HatchAsk::Angle),
            _ => None,
        }
    }
}

impl Interactive for HatchM {
    fn holds_point(&self) -> bool {
        // The origin point stays the command's whichever mode is chosen: "Use current" brings it back.
        self.holds_object() || self.origin_given
    }
    fn holds_object(&self) -> bool {
        // Objects count before they close a boundary: open curves wait for the rest of theirs.
        !self.loops.is_empty() || !self.objects.is_empty()
    }
    fn name(&self) -> &'static str {
        if self.gradient { "GRADIENT" } else { "HATCH" }
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        s.echo(format!(
            "Current pattern: {}  Scale: {:.4}  Angle: {:.0}",
            self.settings.pattern,
            self.settings.scale,
            self.settings.angle.to_degrees()
        ));
        if self.legacy {
            // A routine answers the published questions first: the pattern, how it is drawn, then the
            // boundary objects. A person picks the boundary first, and so does a script's own line.
            self.asking = Some(HatchAsk::Pattern);
            self.properties = true;
            self.selecting = true;
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, s: &Session) -> Prompt {
        // The sub-prompts offer the current value: Enter keeps it.
        match self.asking {
            Some(HatchAsk::Pattern) => {
                let p = Prompt::new("Enter a pattern name", Accept::TEXT)
                    .default(self.settings.pattern.clone())
                    .picker(Picker::HatchPattern(self.settings.pattern.clone()));
                return if self.gradient {
                    p
                } else if self.legacy {
                    // The published command-line answers: a pattern, a solid fill, the user-defined
                    // form, or the pattern list.
                    p.kw(&["?", "Solid", "User defined"])
                } else {
                    p.kw(&["Solid"])
                };
            }
            Some(HatchAsk::Scale) => {
                return Prompt::new("Specify a scale for the hatch pattern", Accept::NUMBER).default(format!("{:.4}", self.settings.scale));
            }
            Some(HatchAsk::Angle) => return self.angle_prompt(s, "Specify an angle for the hatch pattern"),
            Some(HatchAsk::UserAngle) => return self.angle_prompt(s, "Specify an angle for the hatch lines"),
            Some(HatchAsk::Spacing) => {
                return Prompt::new("Specify a spacing between the lines", Accept::NUMBER).default(self.settings.user_spacing.to_string());
            }
            Some(HatchAsk::Double) => {
                return Prompt::new("Double hatch area?", Accept::TEXT).kw(&["Yes", "No"]).default(if self.settings.double { "Y" } else { "N" });
            }
            Some(HatchAsk::Origin) => return Prompt::new("Specify the pattern origin", Accept::POINT).kw(&ORIGIN_KW).default("Use current"),
            None => {}
        }
        // The pattern picker stays offered while boundaries are picked: a choice sets the pattern.
        let picker = |p: Prompt| if self.gradient { p } else { p.picker(Picker::HatchPattern(self.settings.pattern.clone())) };
        if self.selecting {
            return picker(Prompt::new("Select objects", Accept::SELECT).kw(&[
                "picK internal point",
                "Undo",
                "seTtings",
                "sCale",
                "Angle",
                "Origin",
                "sEparate",
            ]));
        }
        picker(Prompt::new("Pick internal point", Accept::POINT).kw(&[
            "Select objects",
            "Undo",
            "seTtings",
            "Pattern",
            "sCale",
            "Angle",
            "Origin",
            "sEparate",
        ]))
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let Some(a) = self.asking.take() {
            let taken = match &i {
                Input::Point(p) if a == HatchAsk::Origin => {
                    self.set_origin(s, Some(*p), OriginMode::Current)?;
                    true
                }
                Input::Keyword(k) if a == HatchAsk::Pattern && k == "Solid" => self.answer(s, a, "SOLID")?,
                Input::Text(t) | Input::Keyword(t) => self.answer(s, a, t)?,
                // Enter keeps the current value; a point or a pick answers none of these prompts.
                Input::Enter => true,
                _ => false,
            };
            self.asking = self.after(a, taken);
            self.properties &= self.asking.is_some();
            return Ok(Step::Continue);
        }
        match i {
            Input::Point(p) if !self.selecting => {
                match loops_at(s, p) {
                    Ok(l) => {
                        s.echo(format!("Analyzing the selected data... {} loop(s)", l.len()));
                        self.loops.push(l);
                    }
                    Err(e) => s.echo(e.to_string()),
                }
                Ok(Step::Continue)
            }
            Input::Pick(hs) => {
                // Loops are traced from every object selected so far: the four LINEs of a
                // rectangle are picked one at a time and close the boundary together.
                let (taken, left_out) = match self.add_objects(s, &hs) {
                    Ok(counts) => counts,
                    Err(e) => {
                        s.echo(e.to_string());
                        return Ok(Step::Continue);
                    }
                };
                if left_out > 0 {
                    s.echo(format!("At most {MAX_OPEN_CURVES} open curves trace boundaries together; {left_out} more are left out."));
                }
                s.echo(match (taken, self.object_loops.len()) {
                    (0, _) => "No closed boundary objects selected.".to_string(),
                    (n, 0) => format!("{n} found; they close no boundary yet"),
                    (n, l) => format!("{n} found, {l} boundary loop(s)"),
                });
                Ok(Step::Continue)
            }
            Input::Keyword(k) => {
                match k.as_str() {
                    "Select objects" => self.set_mode(s, true),
                    "picK internal point" => self.set_mode(s, false),
                    "Undo" => {
                        self.loops.clear();
                        self.objects.clear();
                        self.object_set.clear();
                        self.open_curves = 0;
                        self.object_loops.clear();
                    }
                    "Pattern" | "seTtings" => {
                        self.asking = Some(HatchAsk::Pattern);
                        self.properties = !self.gradient;
                    }
                    "sCale" => {
                        let ask = if cadcraft_doc::library::is_user_pattern(&self.settings.pattern) { HatchAsk::Spacing } else { HatchAsk::Scale };
                        self.asking = Some(ask);
                    }
                    "Angle" => self.asking = Some(HatchAsk::Angle),
                    "Origin" => self.asking = Some(HatchAsk::Origin),
                    "sEparate" => {
                        self.settings.separate = !self.settings.separate;
                        s.doc_mut()?.header.set_i64("HPSEPARATE", i64::from(self.settings.separate));
                        s.echo(if self.settings.separate { "Separate hatches: on" } else { "Separate hatches: off" });
                    }
                    _ => {}
                }
                Ok(Step::Continue)
            }
            // A pattern chosen in the picker while boundaries are picked.
            Input::Text(t) if !self.gradient => {
                let _ = self.answer(s, HatchAsk::Pattern, &t)?;
                Ok(Step::Continue)
            }
            // Enter ends boundary picking in either mode and creates the hatch.
            Input::Enter => self.finish(s),
            _ => Ok(Step::Continue),
        }
    }
    fn preview(&self, s: &Session, _c: Vec2) -> Vec<EntityKind> {
        if self.loops.is_empty() && self.object_loops.is_empty() {
            return Vec::new();
        }
        if self.settings.separate {
            // As `finish` makes them: a hatch for each picked point and one for each object loop.
            let objects = self.object_loops.iter().map(|l| vec![HatchLoop { outer: true, ..l.clone() }]);
            return self.loops.iter().filter(|g| !g.is_empty()).cloned().chain(objects).map(|g| self.settings.hatch(s, g)).collect();
        }
        vec![self.settings.hatch(s, self.loops.iter().flatten().chain(&self.object_loops).cloned().collect())]
    }
}

/// What a -BOUNDARY / BOUNDARY Advanced options sub-prompt asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoundaryAsk {
    Advanced,
    BoundarySet,
    SelectSet,
    Island,
    ObjectType,
}

struct BoundaryM {
    region: bool,
    islands: bool,
    boundary_set: Option<HashSet<Handle>>,
    asking: Option<BoundaryAsk>,
    sel: SelectPhase,
}

impl Default for BoundaryM {
    fn default() -> Self {
        BoundaryM { region: false, islands: true, boundary_set: None, asking: None, sel: SelectPhase::default() }
    }
}

impl Interactive for BoundaryM {
    fn holds_point(&self) -> bool {
        self.boundary_set.is_some() || matches!(self.asking, Some(BoundaryAsk::SelectSet))
    }
    fn name(&self) -> &'static str {
        if self.region { "REGION" } else { "BOUNDARY" }
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.asking {
            None => Prompt::new("Pick internal point", Accept::POINT).kw(&["Advanced options"]),
            Some(BoundaryAsk::Advanced) => Prompt::new("Enter an option", Accept::TEXT).kw(&["Boundary set", "Island detection", "Object type"]),
            Some(BoundaryAsk::BoundarySet) => {
                let cur = if self.boundary_set.is_some() { "Current" } else { "Everything" };
                Prompt::new("Specify candidate set for boundary", Accept::TEXT).kw(&["New", "Everything"]).default(cur)
            }
            Some(BoundaryAsk::SelectSet) => self.sel.prompt(),
            Some(BoundaryAsk::Island) => {
                Prompt::new("Do you want island detection?", Accept::TEXT).kw(&["Yes", "No"]).default(if self.islands { "Yes" } else { "No" })
            }
            Some(BoundaryAsk::ObjectType) => Prompt::new("Enter type of boundary object", Accept::TEXT)
                .kw(&["Region", "Polyline"])
                .default(if self.region { "Region" } else { "Polyline" }),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.asking {
            None => match i {
                Input::Point(p) => {
                    match boundary_at_with(s, p, self.boundary_set.as_ref(), self.islands, self.region) {
                        Ok(hs) => {
                            let what = if self.region { "region" } else { "polyline" };
                            s.echo(format!("BOUNDARY created {} {what}(s)", hs.len()));
                        }
                        Err(e) => s.echo(e.to_string()),
                    }
                    Ok(Step::Continue)
                }
                Input::Keyword(k) if k == "Advanced options" => {
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Enter => Ok(Step::Done),
                Input::Text(_) => {
                    s.echo("Point or option keyword required.");
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
            Some(BoundaryAsk::Advanced) => match i {
                Input::Keyword(k) => {
                    match k.as_str() {
                        "Boundary set" => self.asking = Some(BoundaryAsk::BoundarySet),
                        "Island detection" => self.asking = Some(BoundaryAsk::Island),
                        "Object type" => self.asking = Some(BoundaryAsk::ObjectType),
                        _ => {}
                    }
                    Ok(Step::Continue)
                }
                Input::Enter => {
                    self.asking = None;
                    Ok(Step::Continue)
                }
                Input::Text(_) => {
                    s.echo("Invalid option keyword.");
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
            Some(BoundaryAsk::BoundarySet) => match i {
                Input::Keyword(k) if k == "New" => {
                    self.sel = SelectPhase::default();
                    self.asking = Some(BoundaryAsk::SelectSet);
                    Ok(Step::Continue)
                }
                Input::Keyword(k) if k == "Everything" => {
                    self.boundary_set = None;
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Enter => {
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Text(_) => {
                    s.echo("Invalid option keyword.");
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
            Some(BoundaryAsk::SelectSet) => match self.sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Done(hs) => {
                    self.boundary_set = Some(hs.into_iter().collect());
                    s.set_selection(Vec::new());
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                SelOutcome::Empty => {
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
            },
            Some(BoundaryAsk::Island) => match i {
                Input::Keyword(k) if k == "Yes" => {
                    self.islands = true;
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Keyword(k) if k == "No" => {
                    self.islands = false;
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Enter => {
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Text(_) => {
                    s.echo("Invalid option keyword.");
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
            Some(BoundaryAsk::ObjectType) => match i {
                Input::Keyword(k) if k == "Region" => {
                    self.region = true;
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Keyword(k) if k == "Polyline" => {
                    self.region = false;
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Enter => {
                    self.asking = Some(BoundaryAsk::Advanced);
                    Ok(Step::Continue)
                }
                Input::Text(_) => {
                    s.echo("Invalid option keyword.");
                    Ok(Step::Continue)
                }
                _ => Ok(Step::Continue),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The drawing's only hatch and its handle (hatches go behind other objects in the draw order, so not the last entity).
    fn only_hatch(s: &Session) -> (String, Hatch) {
        let d = s.doc().unwrap();
        d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some((e.handle.hex(), h.clone())) } else { None }).unwrap()
    }

    /// How many hatches the drawing has.
    fn hatch_count(s: &Session) -> usize {
        s.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Hatch(_))).count()
    }

    /// The closed 4000 × 2000 polyline the older LISP routines draw before they hatch it.
    fn lisp_rectangle(s: &mut Session) {
        s.cmdline("(command \"_.pline\" '(0 0) '(4000 0) '(4000 2000) '(0 2000) \"_c\")").unwrap();
    }

    /// A hatch whose loops (all outer) have these vertices, in this order.
    fn hatch_of_loops(loops: Vec<Vec<PolyVertex>>) -> Hatch {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.execute("hatch", &json!({ "points": [[5, 5]] })).unwrap();
        let mut h = only_hatch(&s).1;
        h.loops = loops.into_iter().map(|vertices| HatchLoop { vertices, outer: true, boundary_flags: None, sources: Vec::new() }).collect();
        h
    }

    /// A hatch whose loops are the circles `(centre, radius)`, in this order.
    fn hatch_of_circles(circles: &[(Vec2, f64)]) -> Hatch {
        let at = |x: f64, y: f64| PolyVertex { p: Vec2::new(x, y), bulge: 1.0, ..PolyVertex::default() };
        hatch_of_loops(circles.iter().map(|(c, r)| vec![at(c.x - r, c.y), at(c.x + r, c.y)]).collect())
    }

    /// Two loops that share part of a circle cut it at other points: the sliver between their chords
    /// is no fill.
    #[test]
    fn fill_area_ignores_the_sliver_between_the_chords_of_a_shared_arc() {
        let at = |x: f64, y: f64, bulge: f64| PolyVertex { p: Vec2::new(x, y), bulge, ..PolyVertex::default() };
        let (c, s) = (50.0, 100.0 * 60f64.to_radians().sin());
        // The circle, and its arc from -60 to 60 degrees closed by the chord at x = 50: the fill is
        // the circle at x <= 50.
        let fill = FillArea::of(&hatch_of_loops(vec![
            vec![at(-100.0, 0.0, 1.0), at(100.0, 0.0, 1.0)],
            vec![at(c, -s, 30f64.to_radians().tan()), at(c, s, 0.0)],
        ]));
        let over = |x0: f64, x1: f64| Bounds2 { min: Vec2::new(x0, -10.0), max: Vec2::new(x1, 10.0) };
        assert!(!fill.reaches(&over(60.0, 110.0)));
        // The chord has the fill beside it, and so has the middle of the circle.
        assert!(fill.reaches(&over(40.0, 60.0)));
        assert!(fill.reaches(&over(-10.0, 10.0)));
    }

    /// Curved edges are tested where they are, not where their tessellation puts them: fill far
    /// narrower than the tolerance is found.
    #[test]
    fn fill_area_finds_a_narrow_ring_and_a_small_box_across_an_arc() {
        let fill = FillArea::of(&hatch_of_circles(&[(Vec2::ZERO, 10_000.0), (Vec2::ZERO, 9998.0)]));
        let around = |radius: f64, angle: f64, half: f64| {
            let (c, h) = (Vec2::polar(Vec2::ZERO, radius, angle), Vec2::new(half, half));
            Bounds2 { min: c - h, max: c + h }
        };
        for angle in [0.0, 0.3, 2.0, 4.5] {
            assert!(fill.reaches(&around(10_000.0, angle, 50.0)), "over the ring at {angle}");
            // Small, centred outside the fill and across one of its circles.
            assert!(fill.reaches(&around(10_000.02, angle, 0.1)), "across the outer circle at {angle}");
            assert!(fill.reaches(&around(9997.98, angle, 0.1)), "across the inner circle at {angle}");
            assert!(!fill.reaches(&around(10_000.5, angle, 0.1)), "outside at {angle}");
            assert!(!fill.reaches(&around(9997.5, angle, 0.1)), "in the hole at {angle}");
        }
    }

    #[test]
    fn fill_area_keeps_a_small_circle_round_after_many_large_ones() {
        let mut circles: Vec<(Vec2, f64)> = (0..800).map(|i| (Vec2::new(10_000.0 + 2100.0 * f64::from(i), 0.0), 1000.0)).collect();
        circles.push((Vec2::ZERO, 0.5));
        let fill = FillArea::of(&hatch_of_circles(&circles));
        assert!(fill.exact);
        let inside = |c: f64| Bounds2 { min: Vec2::new(-c, -c), max: Vec2::new(c, c) };
        // In the small circle, and in its box corner, which the circle does not reach.
        assert!(fill.reaches(&inside(0.25)));
        assert!(!fill.reaches(&Bounds2 { min: Vec2::new(0.4, 0.4), max: Vec2::new(0.5, 0.5) }));
    }

    fn ignored_round_islands(count: i32) -> Hatch {
        let at = |x: f64, y: f64| PolyVertex::new(Vec2::new(x, y));
        let end = 3.0 * f64::from(count);
        let mut h = hatch_of_circles(&(0..count).map(|i| (Vec2::new(3.0 * f64::from(i), 0.0), 1.0)).collect::<Vec<_>>());
        let outline = vec![at(-5.0, -5.0), at(end, -5.0), at(end, 5.0), at(-5.0, 5.0)];
        h.loops.push(HatchLoop { vertices: outline, outer: true, boundary_flags: None, sources: Vec::new() });
        h.style = 2;
        h
    }

    #[test]
    fn area_ignores_many_round_islands() {
        let mut h = ignored_round_islands(550);
        let measured = crate::cmd::hatch_area(&h, usize::MAX).unwrap();
        h.loops.retain(|l| l.vertices.len() > 2);
        assert_eq!(measured, crate::cmd::hatch_area(&h, usize::MAX).unwrap());
    }

    #[test]
    fn area_filters_many_nested_islands() {
        let mut h = ignored_round_islands(2500);
        for square in [false, true] {
            if square {
                for l in &mut h.loops[..2500] {
                    let x = l.vertices[0].p.x;
                    l.vertices = [(x, -1.), (x + 2., -1.), (x + 2., 1.), (x, 1.)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
                }
            }
            h.loops.extend(hatch_of_circles(&[(Vec2::ZERO, 0.25)]).loops);
            let (area, length) = if square { (4., 8.) } else { (std::f64::consts::PI, std::f64::consts::TAU) };
            for style in [1, 2] {
                h.style = style;
                let (a, p) = crate::cmd::hatch_area(&h, usize::MAX).unwrap();
                let holes = if style == 1 { 2500. } else { 0. };
                assert!((a - (75050. - holes * area)).abs() < 1e-6);
                assert!((p - (15030. + holes * length)).abs() < 1e-6);
            }
            h.loops.pop();
        }
    }

    #[test]
    fn area_counts_a_repeated_boundary_once() {
        let mut h = hatch_of_circles(&[(Vec2::ZERO, 1e6)]);
        let expected = crate::cmd::hatch_area(&h, usize::MAX).unwrap();
        h.loops.resize(3000, h.loops[0].clone());
        for style in [1, 2] {
            h.style = style;
            assert_eq!(crate::cmd::hatch_area(&h, usize::MAX), Some(expected));
        }
    }

    #[test]
    fn area_checks_work_before_filtering_islands() {
        let h = ignored_round_islands(2500);
        assert!(crate::cmd::hatch_area(&h, 100_000_000).is_none());
    }

    #[test]
    fn area_preserves_even_odd_fill_for_a_double_wound_circle() {
        let mut h = ignored_round_islands(600);
        h.loops.pop();
        let mut circle = hatch_of_circles(&[(Vec2::new(-30., 0.), 10.)]).loops.remove(0);
        circle.vertices.extend_from_within(..);
        h.loops.push(circle);
        let (a, _) = crate::cmd::hatch_area(&h, usize::MAX).unwrap();
        h.style = 0;
        assert_eq!(a, crate::cmd::hatch_area(&h, usize::MAX).unwrap().0);
    }

    #[test]
    fn area_does_not_count_collapsed_round_islands() {
        for (count, radius) in [(2000, 1000.0), (2500, 0.2)] {
            let mut h = ignored_round_islands(count);
            for l in &mut h.loops {
                for v in &mut l.vertices {
                    v.p = v.p * radius + Vec2::Y * 10.0;
                }
            }
            if radius > 1.0 {
                assert!(cadcraft_render::hatch_styled_loops_preserving_arcs(&h, 1e-3).is_none());
                h.loops.extend(hatch_of_circles(&[(Vec2::new(1500.0, 10.0), 0.2)]).loops);
            }
            let measured = crate::cmd::hatch_area(&h, usize::MAX).unwrap();
            h.loops.retain(|l| l.vertices.len() > 2);
            assert_eq!(measured, crate::cmd::hatch_area(&h, usize::MAX).unwrap());
        }
    }

    /// Flat arcs collapse at a tolerance far below their radius.
    #[test]
    fn area_does_not_count_collapsed_flat_islands() {
        let mut h = ignored_round_islands(500);
        for v in h.loops.iter_mut().flat_map(|l| &mut l.vertices) {
            v.p = v.p * 100.0;
        }
        let lens = [-10.0, 10.0].map(|x| PolyVertex { bulge: 0.01, ..PolyVertex::new(Vec2::new(150.0 + x, 0.0)) });
        h.loops.push(HatchLoop { vertices: lens.to_vec(), outer: false, boundary_flags: None, sources: Vec::new() });
        let measured = crate::cmd::hatch_area(&h, usize::MAX).unwrap();
        h.loops.retain(|l| l.vertices.len() > 2);
        assert_eq!(measured, crate::cmd::hatch_area(&h, usize::MAX).unwrap());
    }

    #[test]
    fn area_ignores_a_shallow_lens_when_using_fallback_depths() {
        let mut h = ignored_round_islands(550);
        let expected = crate::cmd::hatch_area(&h, usize::MAX).unwrap();
        let vertices = [300.0, 1300.0].map(|x| PolyVertex::with_bulge(Vec2::new(x, 2.0), 1e-6)).to_vec();
        h.loops.push(HatchLoop { vertices, outer: false, boundary_flags: None, sources: Vec::new() });
        assert!(!area_loops(&h, 1e-3).unwrap().1);
        assert_eq!(crate::cmd::hatch_area(&h, usize::MAX), Some(expected));
    }

    #[test]
    fn area_measures_a_straight_outline_over_the_point_budget() {
        let width = u32::try_from(cadcraft_geom::MAX_TESSELLATED_POINTS / 2).unwrap();
        let mut vertices: Vec<_> = (0..=width).map(|x| PolyVertex::new(Vec2::new(f64::from(x), 0.0))).collect();
        let width = f64::from(width);
        vertices.extend([PolyVertex::new(Vec2::new(width, 2.0)), PolyVertex::new(Vec2::new(0.0, 2.0))]);
        let mut h = hatch_of_circles(&[]);
        h.style = 1;
        h.loops.push(HatchLoop { vertices, outer: true, boundary_flags: None, sources: Vec::new() });
        assert_eq!(crate::cmd::hatch_area(&h, usize::MAX), Some((2.0 * width, 2.0 * width + 4.0)));
    }

    fn large_islands() -> Hatch {
        let mut h = ignored_round_islands(2000);
        for v in h.loops.iter_mut().flat_map(|l| &mut l.vertices) {
            v.p = v.p * 1000.0;
        }
        h
    }

    #[test]
    fn area_measures_large_outer_islands_with_a_tiny_circle() {
        let mut h = large_islands();
        h.style = 1;
        let tiny_radius = 0.001;
        h.loops.extend(hatch_of_circles(&[(Vec2::new(1500., 0.), tiny_radius)]).loops);
        assert!(cadcraft_render::hatch_styled_loops_preserving_arcs(&h, 1e-3).is_none());
        let (area, perimeter) = crate::cmd::hatch_area(&h, usize::MAX).unwrap();
        let expected_area = 60_050_000_000.0 - std::f64::consts::PI * (2000.0 * 1000.0_f64.powi(2) + tiny_radius.powi(2));
        let expected_perimeter = 12_030_000.0 + std::f64::consts::TAU * (2000.0 * 1000.0 + tiny_radius);
        assert!((area - expected_area).abs() < 0.01);
        assert!((perimeter - expected_perimeter).abs() < 1e-4);
    }

    #[test]
    fn area_measures_an_outline_with_a_tiny_fillet() {
        let mut h = ignored_round_islands(550);
        h.style = 1;
        let outline = &mut h.loops.last_mut().unwrap().vertices;
        let corner = outline[0].p;
        outline[0] = PolyVertex { bulge: 0.4, ..PolyVertex::new(corner + Vec2::Y * 1e-3) };
        outline.insert(1, PolyVertex::new(corner + Vec2::X * 1e-3));
        let (area, _) = crate::cmd::hatch_area(&h, usize::MAX).unwrap();
        assert!((area - (16550.0 - 550.0 * std::f64::consts::PI)).abs() < 1e-6);
    }

    #[test]
    fn area_object_reports_unclassified_islands() {
        for commands in [&["area"][..], &["measuregeom", "ar"]] {
            let mut s = Session::new();
            let mut h = large_islands();
            // Even the coarsest retry spends the arc budget at this scale.
            for v in h.loops.iter_mut().flat_map(|l| &mut l.vertices) {
                v.p = v.p * 1000.0;
            }
            s.doc_mut().unwrap().add(&Space::Model, Default::default(), EntityKind::Hatch(h)).unwrap();
            for cmd in commands.iter().copied().chain(["o", "-5000000,-5000000"]) {
                s.cmdline(cmd).unwrap();
            }
            assert!(s.log.iter().any(|line| line.contains("Too many hatch islands")), "{:?}", s.log);
        }
    }

    /// Ignore leaves one outline with many round islands filled whole. At the first tolerance they
    /// are too many points to apply the style to.
    #[test]
    fn fill_area_applies_the_island_style_to_many_round_islands() {
        // (islands, the style can be applied at a coarser tolerance)
        for (count, applied) in [(400, true), (2000, false)] {
            let h = ignored_round_islands(count);
            let fill = FillArea::of(&h);
            assert_eq!(fill.exact, applied, "{count} islands");
            // In the first island.
            assert!(fill.reaches(&Bounds2 { min: Vec2::new(-0.5, -0.5), max: Vec2::new(0.5, 0.5) }), "{count} islands");
        }
    }

    #[test]
    fn fill_area_takes_the_box_of_the_fill_when_the_arcs_spend_the_budget_at_any_tolerance() {
        let mut circles: Vec<(Vec2, f64)> = (0..12_000).map(|i| (Vec2::new(10_000.0 + 2100.0 * f64::from(i), 0.0), 1000.0)).collect();
        circles.push((Vec2::ZERO, 0.5));
        let fill = FillArea::of(&hatch_of_circles(&circles));
        assert!(!fill.exact);
        assert!(fill.reaches(&Bounds2 { min: Vec2::new(0.4, 0.4), max: Vec2::new(0.5, 0.5) }));
        // Still not a box outside the fill.
        assert!(!fill.reaches(&Bounds2 { min: Vec2::new(-10.0, 5000.0), max: Vec2::new(-5.0, 5010.0) }));
    }

    #[test]
    fn hatchedit_pattern_replaces_gradient() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.execute("gradient", &json!({ "points": [[5, 5]], "color1": "1", "color2": "3" })).unwrap();
        let (h, hatch) = only_hatch(&s);
        assert!(hatch.gradient.is_some());
        // Scale-only and angle-only edits keep the gradient.
        s.execute("hatchedit", &json!({ "handles": [h.clone()], "scale": 2, "angle": 30 })).unwrap();
        assert!(only_hatch(&s).1.gradient.is_some());
        s.execute("hatchedit", &json!({ "handles": [h], "pattern": "ANSI31" })).unwrap();
        let hatch = only_hatch(&s).1;
        assert_eq!(hatch.pattern, "ANSI31");
        assert!(!hatch.solid);
        assert!(hatch.gradient.is_none());
    }

    #[test]
    fn hatchedit_solid_replaces_gradient() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.execute("gradient", &json!({ "points": [[5, 5]], "color1": "1", "color2": "3" })).unwrap();
        let (h, before) = only_hatch(&s);
        assert!(before.gradient.is_some());
        s.execute("hatchedit", &json!({ "handles": [h.clone()], "pattern": "SOLID" })).unwrap();
        let (h2, hatch) = only_hatch(&s);
        assert_eq!(h2, h);
        assert!(hatch.solid);
        assert!(hatch.gradient.is_none(), "SOLID is a plain fill, not the gradient");
        assert_eq!(hatch.loops, before.loops);
    }

    #[test]
    fn the_pattern_picker_is_offered_and_its_choice_sets_the_pattern() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.start("hatch").unwrap();
        let picker = s.current_prompt().and_then(|p| p.picker);
        assert_eq!(picker, Some(Picker::HatchPattern(HatchSettings::from(&s, &Value::Null, false).pattern)));
        // A choice made in the picker while boundaries are picked.
        s.input(Input::Text("AR-CONC".into())).unwrap();
        assert_eq!(s.current_prompt().and_then(|p| p.picker), Some(Picker::HatchPattern("AR-CONC".into())));
        // And at the pattern prompt.
        s.input(Input::Keyword("Pattern".into())).unwrap();
        assert!(s.current_prompt().unwrap().picker.is_some());
        s.input(Input::Text("BRICK".into())).unwrap();
        // Its scale and angle follow; Enter keeps them.
        s.input(Input::Enter).unwrap();
        s.input(Input::Enter).unwrap();
        s.input(Input::Point(Vec2::new(5.0, 5.0))).unwrap();
        s.input(Input::Enter).unwrap();
        assert_eq!(only_hatch(&s).1.pattern, "BRICK");
        // An unknown name keeps the pattern.
        s.start("hatch").unwrap();
        s.input(Input::Text("NO-SUCH".into())).unwrap();
        assert_eq!(s.current_prompt().and_then(|p| p.picker), Some(Picker::HatchPattern("BRICK".into())));
        // GRADIENT offers no pattern picker.
        s.cancel();
        s.start("gradient").unwrap();
        assert!(s.current_prompt().unwrap().picker.is_none());
    }

    /// -HATCH's Properties as AutoCAD 2024 takes them from AutoLISP's `command` (accoreconsole, the
    /// hatch read back with `entget`): a pattern name, then its scale and angle (Enter keeps them);
    /// Solid (`S`, `_S` or SOLID) asks neither; an unknown name is asked again.
    #[test]
    fn hatch_properties_ask_pattern_scale_and_angle_as_autocad() {
        // (properties given, pattern, solid, scale, angle in degrees)
        let cases: [(&str, &str, bool, f64, f64); 7] = [
            ("\"ANSI31\" 2 45 \"_S\" (entlast) \"\"", "ANSI31", false, 2.0, 45.0),
            ("\"_S\" \"_S\" (entlast) \"\"", "SOLID", true, 1.0, 0.0),
            ("\"ANSI37\" 0.5 30 '(5.0 5.0)", "ANSI37", false, 0.5, 30.0),
            ("\"ANSI31\" \"\" \"\" '(5.0 5.0)", "ANSI31", false, 1.0, 0.0),
            ("\"S\" '(5.0 5.0)", "SOLID", true, 1.0, 0.0),
            ("\"SOLID\" '(5.0 5.0)", "SOLID", true, 1.0, 0.0),
            ("\"XYZ\" \"ANSI31\" 1 0 '(5.0 5.0)", "ANSI31", false, 1.0, 0.0),
        ];
        for (props, pattern, solid, scale, angle) in cases {
            let mut s = Session::new();
            s.execute("circle", &json!({ "center": [20, 15], "radius": 8 })).unwrap();
            s.execute("rectang", &json!({ "p1": [0, 0], "p2": [40, 30] })).unwrap();
            s.cmdline("(setvar \"HPNAME\" \"ANSI31\")").unwrap();
            s.cmdline("(setvar \"HPSCALE\" 1.0)").unwrap();
            s.cmdline("(setvar \"HPANG\" 0.0)").unwrap();
            s.cmdline(&format!("(command \"_.-HATCH\" \"_P\" {props} \"\")")).unwrap();
            assert!(s.running.is_none(), "{props}: {}", s.prompt_text());
            let h = only_hatch(&s).1;
            assert!(
                h.pattern == pattern && h.solid == solid && (h.scale - scale).abs() < 1e-12 && (h.angle - angle.to_radians()).abs() < 1e-12,
                "{props}: {} {} {} {}",
                h.pattern,
                h.solid,
                h.scale,
                h.angle.to_degrees()
            );
        }
        // An object (an entity name from LISP) answers none of these prompts: each is asked again.
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [40, 30] })).unwrap();
        let h = s.doc().unwrap().model.handles()[0];
        s.cmdline("(command \"_.-HATCH\" \"_P\")").unwrap();
        s.input(crate::Input::Pick(vec![h])).unwrap();
        assert!(s.prompt_text().contains("Enter a pattern name"), "{}", s.prompt_text());
        s.cmdline("ANSI31").unwrap();
        s.input(crate::Input::Pick(vec![h])).unwrap();
        assert!(s.prompt_text().contains("Specify a scale for the hatch pattern"), "{}", s.prompt_text());
        s.cancel();
    }

    /// HATCH started by a LISP routine takes the published command-line answers in order: the
    /// pattern name, its scale and angle, then the boundary objects (issue #3498).
    #[test]
    fn lisp_hatch_takes_pattern_scale_and_angle_then_the_objects() {
        let mut s = Session::new();
        lisp_rectangle(&mut s);
        s.cmdline("(command \"_.hatch\" \"dots\" 50 0 \"_l\" \"\")").unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        assert_eq!(hatch_count(&s), 1);
        let h = only_hatch(&s).1;
        assert_eq!((h.pattern.as_str(), h.loops.len()), ("DOTS", 1));
        assert!((h.scale - 50.0).abs() < 1e-9, "{}", h.scale);
        assert!(h.angle.abs() < 1e-12, "{}", h.angle);
    }

    /// The user-defined answer (U) asks for the lines' angle, their spacing and whether to double
    /// them, as AutoCAD's HATCH does, and makes one hatch of the selection.
    #[test]
    fn lisp_user_defined_hatch_takes_angle_spacing_and_double() {
        let mut s = Session::new();
        lisp_rectangle(&mut s);
        s.cmdline("(command \"_.hatch\" \"_u\" 45 100 \"_n\" \"_l\" \"\")").unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        assert_eq!(hatch_count(&s), 1);
        let h = only_hatch(&s).1;
        assert_eq!(h.pattern, cadcraft_doc::library::USER_PATTERN);
        assert!(!h.solid);
        assert!((h.angle - 45f64.to_radians()).abs() < 1e-12, "{}", h.angle);
        assert!((h.scale - 100.0).abs() < 1e-9, "{}", h.scale);
        assert_eq!(h.pattern_lines.len(), 1, "not doubled");
        let absolute = h.pattern_lines[0].angle + h.angle.to_degrees();
        assert!((absolute - 45.0).abs() < 1e-9, "lines at {absolute} degrees");
    }

    /// A doubled user-defined hatch has a second family of lines at right angles to the first.
    #[test]
    fn a_doubled_user_defined_hatch_has_a_second_family_at_right_angles() {
        let mut s = Session::new();
        lisp_rectangle(&mut s);
        s.cmdline("(command \"_.hatch\" \"_u\" 45 100 \"_y\" \"_l\" \"\")").unwrap();
        let h = only_hatch(&s).1;
        assert_eq!(h.pattern_lines.len(), 2, "double hatch area: two families");
        let absolute = |i: usize| h.pattern_lines[i].angle + h.angle.to_degrees();
        assert!((absolute(1) - absolute(0) - 90.0).abs() < 1e-9, "{} and {}", absolute(0), absolute(1));
    }

    /// Enter at each question takes its default: the current pattern, scale and angle (the
    /// user-defined form's angle, spacing and double flag too).
    #[test]
    fn lisp_hatch_enter_takes_the_current_values() {
        let mut s = Session::new();
        lisp_rectangle(&mut s);
        s.cmdline("(command \"_.hatch\" \"\" \"\" \"\" \"_l\" \"\")").unwrap();
        let h = only_hatch(&s).1;
        assert_eq!((h.pattern.as_str(), h.scale, h.angle), ("ANSI31", 1.0, 0.0));

        // The user-defined questions too: ANSI31 is replaced, the current angle and spacing kept,
        // and "Double hatch area?" defaults to No.
        s.cmdline("(command \"_.hatch\" \"_u\" \"\" \"\" \"\" \"_l\" \"\")").unwrap();
        let h = s
            .doc()
            .unwrap()
            .model
            .iter()
            .filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None })
            .find(|h| h.pattern == cadcraft_doc::library::USER_PATTERN)
            .unwrap();
        assert_eq!(h.pattern, cadcraft_doc::library::USER_PATTERN);
        assert!((h.scale - 1.0).abs() < 1e-12 && h.angle.abs() < 1e-12, "{} {}", h.scale, h.angle);
        assert_eq!(h.pattern_lines.len(), 1, "not doubled");
    }

    #[test]
    fn lisp_user_hatch_reads_spacing_and_double_across_drawings() {
        let mut s = Session::new();
        s.cmdline("(setvar \"HPSPACE\" 12.5)").unwrap();
        s.cmdline("(setvar \"HPDOUBLE\" 1.0)").unwrap();
        s.new_drawing(false);
        lisp_rectangle(&mut s);

        s.cmdline("(command \"_.hatch\" \"_u\" \"\" \"\")").unwrap();
        assert!(s.prompt_text().ends_with("<Y>:"), "{}", s.prompt_text());
        for answer in ["", "_l", ""] {
            s.cmdline(answer).unwrap();
        }
        let h = only_hatch(&s).1;
        assert_eq!((h.scale, h.pattern_lines.len()), (12.5, 2));
    }

    #[test]
    fn lisp_user_hatch_answers_leave_named_scale_unchanged() {
        let mut s = Session::new();
        lisp_rectangle(&mut s);
        s.cmdline("(setvar \"HPSCALE\" 2.0)").unwrap();
        s.cmdline("(command \"_.hatch\" \"_u\" 45 10 \"_y\" \"_l\" \"\")").unwrap();

        assert_eq!(crate::sysvars::get(&s, "HPSCALE"), Some(json!(2.0)));
        assert_eq!(crate::sysvars::get(&s, "HPSPACE"), Some(json!(10.0)));
        assert_eq!(crate::sysvars::get(&s, "HPDOUBLE"), Some(json!(1)));
    }

    /// Solid asks neither a scale nor an angle, as it never has.
    #[test]
    fn lisp_hatch_solid_takes_no_scale_or_angle() {
        let mut s = Session::new();
        lisp_rectangle(&mut s);
        s.cmdline("(command \"_.hatch\" \"_s\" \"_l\" \"\")").unwrap();
        let h = only_hatch(&s).1;
        assert!(h.solid);
        assert_eq!(h.pattern, "SOLID");
    }

    /// "?" lists the patterns and asks again, as AutoCAD does.
    #[test]
    fn lisp_hatch_question_mark_lists_patterns_and_asks_again() {
        let mut s = Session::new();
        lisp_rectangle(&mut s);
        s.cmdline("(command \"_.hatch\" \"?\")").unwrap();
        assert!(s.log.iter().any(|l| l.contains("Available patterns") && l.contains("ANSI31")), "{:?}", s.log);
        assert!(s.prompt_text().contains("Enter a pattern name"), "{}", s.prompt_text());
        for answer in ["ansi31", "", "", "_l", ""] {
            s.cmdline(answer).unwrap();
        }
        assert_eq!(only_hatch(&s).1.pattern, "ANSI31");
    }

    /// A zero, a negative number, NaN or text answers a scale or spacing question again, changing
    /// nothing; the answers after it are read as the values they are, and nothing panics.
    #[test]
    fn a_refused_hatch_scale_or_spacing_changes_nothing() {
        let mut s = Session::new();
        lisp_rectangle(&mut s);
        s.cmdline("(command \"_.hatch\" \"ansi31\" \"0\" \"-5\" \"nan\" \"x\" 2 30 \"_l\" \"\")").unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        let h = only_hatch(&s).1;
        assert_eq!(h.pattern, "ANSI31");
        assert!((h.scale - 2.0).abs() < 1e-9, "{}", h.scale);
        assert!((h.angle - 30f64.to_radians()).abs() < 1e-12, "{}", h.angle);
        assert!(s.log.iter().any(|l| l.contains("Value must be positive and nonzero.")), "{:?}", s.log);

        // A spacing refused and then cancelled leaves no hatch behind.
        let before = hatch_count(&s);
        s.cmdline("(command \"_.hatch\" \"_u\" 45 \"0\")").unwrap();
        assert!(s.running.is_some(), "still asking for the spacing");
        assert!(s.prompt_text().contains("spacing"), "{}", s.prompt_text());
        s.cancel();
        assert_eq!(hatch_count(&s), before);
    }

    #[test]
    fn user_hatch_spacing_at_the_limit_is_refused_and_just_above_it_draws_and_saves() {
        let limit = MIN_HATCH_PATTERN_SCALE;
        let spacing = limit.next_up();
        let mut s = Session::new();
        lisp_rectangle(&mut s);
        s.execute("setvar", &json!({ "name": "HPSPACE", "value": spacing })).unwrap();
        for value in [limit / 2.0, limit] {
            let result = s.execute("setvar", &json!({ "name": "HPSPACE", "value": value }));
            assert!(result.unwrap_err().to_string().contains("greater than"));
        }

        s.cmdline("(command \"_.hatch\" \"_u\" 0)").unwrap();
        for value in [limit / 2.0, limit] {
            s.cmdline(&value.to_string()).unwrap();
            assert!(s.prompt_text().contains("Specify a spacing"), "{}", s.prompt_text());
        }
        assert!(s.log.iter().any(|line| line.contains("Hatch spacing must be greater than")), "{:?}", s.log);
        let default = s.current_prompt().unwrap().default.unwrap().parse::<f64>().unwrap();
        assert_eq!(default, spacing);
        assert_eq!(crate::sysvars::get(&s, "HPSPACE"), Some(json!(spacing)));
        for answer in ["", "_n", "_l", ""] {
            s.cmdline(answer).unwrap();
        }

        // Draw a strip with room for a few lines so the sweep stays within its line budget.
        let opts = cadcraft_render::Options { view: Some(Bounds2::from_points([Vec2::ZERO, Vec2::new(1.0, spacing * 5.0)])), ..Default::default() };
        let original = s.doc().unwrap();
        let reopened = cadcraft_io::read_dxf(cadcraft_io::write_dxf(original).as_bytes()).unwrap();
        for drawing in [original, &reopened] {
            let hatch = drawing.model.iter().find(|e| matches!(e.kind, EntityKind::Hatch(_))).unwrap();
            let display = cadcraft_render::build(drawing, &Space::Model, &opts);
            let lines: Vec<_> = display
                .prims
                .iter()
                .filter(|p| p.handle == hatch.handle && p.kind == cadcraft_render::Kind::Polyline)
                .map(|p| display.points(p)[0].y)
                .collect();
            assert!(lines.len() >= 2, "expected multiple hatch lines, got {lines:?}");
            for pair in lines.windows(2) {
                let measured = (pair[1] - pair[0]).abs();
                assert!((measured / spacing - 1.0).abs() < 1e-12, "drawn spacing {measured}, requested {spacing}");
            }
        }
    }

    /// A script's own HATCH line is not a routine's call: it keeps the interface's prompts and picks
    /// the boundary first, as it did before a routine's answers were published.
    #[test]
    fn a_script_hatch_keeps_the_interface_prompts() {
        let mut s = Session::new();
        s.script("pline 0,0 4000,0 4000,2000 0,2000 c\nhatch\n").unwrap();
        // The boundary question comes first: no pattern, scale or angle is asked.
        assert!(s.prompt_text().contains("Pick internal point"), "{}", s.prompt_text());
        s.cmdline("2000,1000").unwrap();
        s.cmdline("").unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        let h = only_hatch(&s).1;
        assert_eq!((h.pattern.as_str(), h.scale), ("ANSI31", 1.0));
    }

    /// A routine's `(command …)` inside a script is still a routine's call: it takes the published
    /// order, though the script's own HATCH line above does not.
    #[test]
    fn a_lisp_hatch_call_from_a_script_takes_the_published_order() {
        let mut s = Session::new();
        s.script("pline 0,0 4000,0 4000,2000 0,2000 c\n(command \"_.hatch\" \"dots\" 50 0 \"_l\" \"\")\n").unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        let h = only_hatch(&s).1;
        assert_eq!(h.pattern, "DOTS");
        assert!((h.scale - 50.0).abs() < 1e-9, "{}", h.scale);
    }

    /// A script that a routine starts with `(command "_.script" …)` runs its lines as a script: its
    /// HATCH line takes the interface's options (A for the angle), not the routine's order.
    #[test]
    fn a_script_a_routine_starts_keeps_the_interface_prompts() {
        let dir = std::env::temp_dir().join(format!("cadcraft-hatch-script-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("angle.scr");
        std::fs::write(&file, "hatch A 45\n\n").unwrap();
        let mut s = Session::new();
        let path = file.to_string_lossy().replace('\\', "/");
        s.cmdline(&format!("(command \"_.script\" \"{path}\")")).unwrap();
        let a = s.doc().unwrap().header.f64("HPANG", 0.0);
        let _ = std::fs::remove_dir_all(&dir);
        assert!((a - std::f64::consts::FRAC_PI_4).abs() < 1e-9, "HPANG {a}; {}", s.prompt_text());
        assert!(!s.lisp_program_input(), "the routine's flag is restored after the script");
    }

    /// -HATCH keeps its own questions, a routine's included: it picks the boundary first, and the
    /// Properties option takes the pattern, scale and angle as before.
    #[test]
    fn dash_hatch_keeps_its_pick_boundary_prompts() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        for name in ["-hatch", "-h", "-bh"] {
            s.cmdline(&format!("(command \"_.{name}\")")).unwrap();
            assert!(s.prompt_text().starts_with("-HATCH Pick internal point"), "{name}: {}", s.prompt_text());
            s.cancel();
        }
        // Typed by a person (the interface's dialog off) it is the same command line.
        s.start("hatch").unwrap();
        assert!(s.prompt_text().contains("Pick internal point"), "{}", s.prompt_text());
        s.cancel();
    }

    /// A routine's answers reach the same prompts whatever mode a HATCH before it used (#4310):
    /// the ring between two circles is hatched at the scale given, not the inner circle.
    #[test]
    fn a_routines_hatch_starts_at_the_internal_point_after_select_objects() {
        let circle = |s: &mut Session, x: f64, r: f64| s.execute("circle", &json!({ "center": [x, 0], "radius": r })).unwrap();
        // "Select objects" used before by a routine, then by a person.
        for person in [false, true] {
            let mut s = Session::new();
            circle(&mut s, 20.0, 1.0);
            if person {
                for answer in ["-hatch", "s"] {
                    s.cmdline(answer).unwrap();
                }
                s.cancel();
            } else {
                s.cmdline("(command \"-HATCH\" \"S\" (entlast) \"\" \"\")").unwrap();
            }
            let before: Vec<Handle> = s.doc().unwrap().model.iter().map(|e| e.handle).collect();
            circle(&mut s, 0.0, 3.3);
            circle(&mut s, 0.0, 3.1);
            s.cmdline("(command \"-HATCH\" \"P\" \"ANSI31\" 0.02 0.0 '(3.2 0.0) \"\")").unwrap();
            assert!(s.running.is_none(), "person {person}: {}", s.prompt_text());
            let d = s.doc().unwrap();
            let new = d.model.iter().filter(|e| !before.contains(&e.handle));
            let hatches: Vec<&Hatch> = new.filter_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h) } else { None }).collect();
            assert_eq!(hatches.len(), 1, "person {person}: {:?}", s.log);
            assert_eq!((hatches[0].loops.len(), hatches[0].scale), (2, 0.02), "person {person}");
        }
    }

    /// A script's -HATCH line starts at "Pick internal point" too. A person's starts in the mode
    /// they chose last, which a routine's choice doesn't change.
    #[test]
    fn only_a_person_is_offered_the_hatch_mode_they_used_last() {
        let mut s = Session::new();
        s.execute("circle", &json!({ "center": [20, 0], "radius": 1 })).unwrap();
        s.cmdline("(command \"-HATCH\" \"S\" (entlast) \"\" \"\")").unwrap();
        s.cmdline("-hatch").unwrap();
        assert!(s.prompt_text().starts_with("-HATCH Pick internal point"), "{}", s.prompt_text());
        s.cmdline("s").unwrap();
        s.cancel();
        s.script("-hatch\n").unwrap();
        assert!(s.prompt_text().starts_with("-HATCH Pick internal point"), "{}", s.prompt_text());
        s.cancel();
        s.cmdline("-hatch").unwrap();
        assert!(s.prompt_text().starts_with("-HATCH Select objects"), "{}", s.prompt_text());
    }

    /// A user-defined hatch is saved as one (pattern `_USER`, pattern type 0, its double flag) and
    /// read back with its angle, spacing and families.
    #[test]
    fn a_user_defined_hatch_survives_a_dxf_save_and_read() {
        let mut s = Session::new();
        lisp_rectangle(&mut s);
        s.cmdline("(command \"_.hatch\" \"_u\" 45 100 \"_y\" \"_l\" \"\")").unwrap();
        let text = cadcraft_io::write_dxf(s.doc().unwrap());
        let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
        let h = d.model.iter().find_map(|e| if let EntityKind::Hatch(h) = &e.kind { Some(h.clone()) } else { None }).unwrap();
        assert_eq!(h.pattern, cadcraft_doc::library::USER_PATTERN);
        assert!(!h.solid);
        assert!((h.scale - 100.0).abs() < 1e-9, "{}", h.scale);
        assert!((h.angle - 45f64.to_radians()).abs() < 1e-12, "{}", h.angle);
        assert_eq!(h.pattern_lines.len(), 2, "the doubled families are made again");
    }

    /// `patternFrom` needs a hatch with a named pattern, and HATCHEDIT takes one source of a fill.
    #[test]
    fn pattern_from_refuses_what_has_no_pattern_to_give() {
        let mut s = Session::new();
        let mut rect = |x: f64| s.execute("rectang", &json!({ "p1": [x, 0], "p2": [x + 10.0, 10] })).unwrap()["handle"].clone();
        let (a, b) = (rect(0.0), rect(20.0));
        let gradient = s.execute("gradient", &json!({ "handles": [a] })).unwrap()["handle"].clone();
        let hatch = s.execute("hatch", &json!({ "handles": [b], "pattern": "ANSI37" })).unwrap()["handle"].clone();
        for from in [a, gradient.clone(), json!("FFFFFF"), json!(5)] {
            s.execute("hatch", &json!({ "handles": [b], "patternFrom": from })).unwrap_err();
            s.execute("hatchedit", &json!({ "handles": [hatch], "patternFrom": from })).unwrap_err();
        }
        s.execute("hatchedit", &json!({ "handles": [gradient], "patternFrom": hatch, "pattern": "ANSI31" })).unwrap_err();
        s.execute("hatchedit", &json!({ "handles": [gradient], "patternFrom": hatch })).unwrap();
        let h = Handle::parse_hex(gradient.as_str().unwrap()).unwrap();
        let EntityKind::Hatch(h) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("not a hatch") };
        assert_eq!((h.pattern.as_str(), h.solid, h.gradient.is_none()), ("ANSI37", false, true));
    }

    #[test]
    fn unknown_pattern_error_and_catalog_name_the_pat_file_route() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let e = s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "GRAVEL" })).unwrap_err();
        assert!(e.to_string().contains("patternFile"), "{e}");
        let spec = specs().into_iter().find(|c| c.id == "hatch").unwrap();
        assert!(spec.params.contains("patternFile") && spec.params.contains("patternText"), "{}", spec.params);
    }

    #[test]
    fn json_hatch_refuses_an_undefined_pattern() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let e = s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "NOPE" })).unwrap_err();
        assert!(e.to_string().contains("unknown pattern NOPE"), "{e}");
        assert_eq!(s.doc().unwrap().model.len(), 1, "only the rectangle");
        for name in ["ansi31", "SOLID"] {
            s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": name })).unwrap();
        }
        assert_eq!(s.doc().unwrap().model.len(), 3);
    }

    #[test]
    fn pattern_choices_list_the_library_with_its_lines() {
        let all = pattern_choices();
        assert_eq!(all.first().map(|c| c.name.as_str()), Some("SOLID"));
        assert!(all[0].lines.is_empty());
        let ansi31 = all.iter().find(|c| c.name == "ANSI31").unwrap();
        assert_eq!(ansi31.lines.len(), 1);
        assert!(!ansi31.description.is_empty());
    }

    #[test]
    fn repeated_picks_and_handles_in_one_region_do_not_produce_duplicate_loops() {
        // One internal point
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.execute("hatch", &json!({ "points": [[5, 5]], "pattern": "SOLID" })).unwrap();
        let (_, h1) = only_hatch(&s);
        assert_eq!(h1.loops.len(), 1);

        // Two different points in the same rectangle
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.execute("hatch", &json!({ "points": [[2, 2], [8, 8]], "pattern": "SOLID" })).unwrap();
        let (_, h2) = only_hatch(&s);
        assert_eq!(h2.loops.len(), 1, "two points in same region must deduplicate loops");

        // The same point twice
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.execute("hatch", &json!({ "points": [[5, 5], [5, 5]], "pattern": "SOLID" })).unwrap();
        let (_, h3) = only_hatch(&s);
        assert_eq!(h3.loops.len(), 1, "identical points must deduplicate loops");

        // Three points in the same rectangle
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.execute("hatch", &json!({ "points": [[2, 2], [5, 5], [8, 8]], "pattern": "SOLID" })).unwrap();
        let (_, h4) = only_hatch(&s);
        assert_eq!(h4.loops.len(), 1);

        // Same boundary handle twice
        let mut s = Session::new();
        let r = s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let handle = r["handle"].as_str().unwrap();
        s.execute("hatch", &json!({ "handles": [handle, handle], "pattern": "SOLID" })).unwrap();
        let (_, h5) = only_hatch(&s);
        assert_eq!(h5.loops.len(), 1, "repeated boundary handle must deduplicate loops");

        // Two points in disjoint rectangles: both regions preserved
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.execute("rectang", &json!({ "p1": [20, 0], "p2": [30, 10] })).unwrap();
        s.execute("hatch", &json!({ "points": [[5, 5], [25, 5]], "pattern": "SOLID" })).unwrap();
        let (_, h6) = only_hatch(&s);
        assert_eq!(h6.loops.len(), 2, "disjoint rectangles must both be kept");

        // Gradient with duplicate points in the same rectangle
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.execute("gradient", &json!({ "points": [[2, 2], [8, 8]], "color1": "1", "color2": "3" })).unwrap();
        let (_, hg) = only_hatch(&s);
        assert_eq!(hg.loops.len(), 1, "gradient with repeated picks in same region must deduplicate loops");
    }

    /// A 10 × 10 square drawn as four separate LINEs, and their handles.
    fn line_square(s: &mut Session) -> Vec<Handle> {
        s.execute("line", &json!({ "points": [[0, 0], [10, 0], [10, 10], [0, 10], [0, 0]] })).unwrap();
        let hs = s.doc().unwrap().model.handles();
        assert_eq!(hs.len(), 4);
        hs
    }

    /// The area a hatch's loops cover (even-odd).
    fn hatched_area(h: &Hatch) -> f64 {
        h.loops.iter().map(|l| cadcraft_geom::shoelace(&l.vertices.iter().map(|v| v.p).collect::<Vec<_>>()).abs()).sum()
    }

    /// Picked one at a time at "Select objects", the four LINEs of a square close its boundary
    /// together; three of them close none and Enter says so.
    #[test]
    fn a_figure_drawn_as_lines_bounds_a_hatch_when_its_lines_are_selected() {
        let mut s = Session::new();
        let lines = line_square(&mut s);
        s.cmdline("-hatch").unwrap();
        s.cmdline("S").unwrap();
        for h in &lines {
            s.input(Input::Pick(vec![*h])).unwrap();
        }
        s.input(Input::Enter).unwrap();
        assert!(s.running.is_none(), "{}", s.prompt_text());
        let (_, h) = only_hatch(&s);
        assert!((hatched_area(&h) - 100.0).abs() < 1e-6, "{}", hatched_area(&h));
        let mut sources = h.loops[0].sources.clone();
        sources.sort_unstable();
        assert_eq!(sources, lines, "the hatch follows the lines it was traced from");

        let mut s = Session::new();
        let lines = line_square(&mut s);
        s.cmdline("-hatch").unwrap();
        s.cmdline("S").unwrap();
        s.input(Input::Pick(lines[..3].to_vec())).unwrap();
        s.input(Input::Enter).unwrap();
        assert_eq!(hatch_count(&s), 0);
        assert!(s.log.iter().any(|l| l.contains("No closed boundary objects selected")), "{:?}", s.log);

        // The JSON form and the dialog's picks take the lines too, and refuse a lone line.
        let mut s = Session::new();
        let lines = line_square(&mut s);
        let hex: Vec<String> = lines.iter().map(|h| h.hex()).collect();
        s.execute("hatchpick", &json!({ "handles": hex })).unwrap();
        assert!(s.execute("hatchpick", &json!({ "handles": [hex[0]] })).is_err());
        s.execute("hatch", &json!({ "handles": hex })).unwrap();
        assert!((hatched_area(&only_hatch(&s).1) - 100.0).abs() < 1e-6);
    }

    /// A rectangle drawn as four LINEs from `a` to `b`: their handles.
    fn line_rect(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Vec<Handle> {
        let before = s.doc().unwrap().model.handles();
        s.execute("line", &json!({ "points": [a, [b[0], a[1]], b, [a[0], b[1]], a] })).unwrap();
        s.doc().unwrap().model.handles().into_iter().filter(|h| !before.contains(h)).collect()
    }

    /// Review of #3916: two squares joined by a line are hatched as one outline; tracing their
    /// objects again gives a single square, so the loop is not linked rather than unlinked at once.
    /// A lone square stays linked.
    #[test]
    fn an_outline_its_objects_do_not_trace_again_is_not_linked() {
        let mut s = Session::new();
        let mut hs = line_rect(&mut s, [0.0, 0.0], [10.0, 10.0]);
        hs.extend(line_rect(&mut s, [20.0, 0.0], [30.0, 10.0]));
        let before = s.doc().unwrap().model.handles();
        s.execute("line", &json!({ "points": [[10, 5], [20, 5]] })).unwrap();
        hs.extend(s.doc().unwrap().model.handles().into_iter().filter(|h| !before.contains(h)));
        let made: Vec<HatchLoop> = boundary_loops(s.doc().unwrap(), &hs).unwrap().0;
        assert_eq!(made.len(), 1);
        assert!(made[0].sources.is_empty());
        let hex: Vec<_> = hs.iter().map(|h| h.hex()).collect();
        for cmd in ["hatch", "gradient"] {
            let made = s.execute(cmd, &json!({"handles": hex, "associative": true})).unwrap();
            let h = made["handle"].as_str().and_then(Handle::parse_hex).unwrap();
            let EntityKind::Hatch(h) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("expected a hatch") };
            assert!(!h.associative);
        }
        let rect = s.execute("rectang", &json!({ "p1": [-10, -10], "p2": [40, 20] })).unwrap();
        let made = s.execute("hatch", &json!({"handles": [rect["handle"]], "associative": true})).unwrap();
        let h = made["handle"].as_str().and_then(Handle::parse_hex).unwrap();
        let before = s.doc().unwrap().entity(h).unwrap().kind.clone();
        let mut edit = json!({"handles": [h.hex()], "addBoundary": hex});
        let error = s.execute("hatchedit", &edit).unwrap_err().to_string();
        assert!(error.contains("cannot be linked"), "{error}");
        assert_eq!(s.doc().unwrap().entity(h).unwrap().kind, before);
        edit["associative"] = json!(false);
        s.execute("hatchedit", &edit).unwrap();
        let EntityKind::Hatch(h) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("expected a hatch") };
        assert!(!h.associative && h.loops.len() == 2);

        let one = line_rect(&mut s, [40.0, 0.0], [50.0, 10.0]);
        assert_eq!(boundary_loops(s.doc().unwrap(), &one).unwrap().0[0].sources.len(), 4);
    }

    #[test]
    fn a_small_arc_and_its_chord_still_enclose_a_boundary_in_a_large_drawing() {
        let mut s = Session::new();
        let arc = s.execute("arc", &json!({ "center": [0, 0], "radius": 1, "start": 0, "end": 180 })).unwrap();
        let line = s.execute("line", &json!({ "points": [[-1, 0], [1, 0]] })).unwrap();
        s.execute("line", &json!({ "points": [[20000, 0], [20001, 0]] })).unwrap();
        for params in [json!({"handles": [arc["handle"], line["handles"][0]]}), json!({"points": [[0, 0.5]]})] {
            let made = s.execute("hatch", &params).unwrap();
            let h = made["handle"].as_str().and_then(Handle::parse_hex).unwrap();
            let EntityKind::Hatch(h) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("expected a hatch") };
            assert!(h.loops.iter().flat_map(|l| &l.vertices).any(|v| v.bulge != 0.0));
        }
    }

    /// Review of #3916: a stray far line in the selection doesn't change whether the figure's own
    /// lines close: what HATCHPICK keeps, HATCH hatches. The JSON picks leave the stray line out.
    #[test]
    fn what_hatchpick_keeps_hatch_hatches() {
        let mut s = Session::new();
        // A square whose last side stops 0.1 short of its start.
        s.execute("line", &json!({ "points": [[0, 0], [10, 0], [10, 10], [0, 10], [0, 0.1]] })).unwrap();
        let mut hs: Vec<String> = s.doc().unwrap().model.handles().iter().map(|h| h.hex()).collect();
        s.execute("line", &json!({ "points": [[1e9, 0], [1e9, 1]] })).unwrap();
        hs.push(s.doc().unwrap().model.handles().last().unwrap().hex());
        // The drawing's extents (the far line included) set a precision the 0.1 gap is within.
        let v = s.execute("hatchpick", &json!({ "handles": hs })).expect("the square's lines close at the drawing's precision");
        let kept = v["handles"].clone();
        assert_eq!((kept.as_array().map(Vec::len), v["leftOut"].as_u64()), (Some(4), Some(1)), "{v}");
        assert!(s.execute("hatch", &json!({ "handles": kept })).is_ok(), "the kept lines hatch");
        // A closed object and a lone line: the object is kept, the line counted.
        let mut s = Session::new();
        let r = s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap()["handle"].as_str().unwrap().to_string();
        s.execute("line", &json!({ "points": [[20, 0], [30, 0]] })).unwrap();
        let l = s.doc().unwrap().model.handles().last().unwrap().hex();
        let v = s.execute("hatchpick", &json!({ "handles": [r.clone(), l.clone()] })).unwrap();
        assert_eq!((v["handles"].clone(), v["leftOut"].as_u64()), (json!([r]), Some(1)));
        assert!(s.execute("hatchpick", &json!({ "handles": [l] })).is_err());
    }

    /// Review of #3916: with HPGAPTOL 1, a line that is part of no loop pairs with one square's
    /// tail, so the two tails don't pair. Without it they would, and the two squares would trace
    /// as one outline. HATCHPICK keeps the line, so its handles trace the loops it showed.
    #[test]
    fn a_curve_left_out_that_takes_a_gap_is_kept_so_the_hatch_is_what_was_shown() {
        let mut s = Session::new();
        s.doc_mut().unwrap().header.set_f64("HPGAPTOL", 1.0);
        s.execute("pline", &json!({ "vertices": [[0, 0], [10, 0], [10, -10], [0, -10], [0, 0], [-1, 0]] })).unwrap();
        s.execute("pline", &json!({ "vertices": [[0, 0.5], [10, 0.5], [10, 10.5], [0, 10.5], [0, 0.5], [-1, 0.5]] })).unwrap();
        s.execute("line", &json!({ "points": [[-100, -100], [-1.1, 0]] })).unwrap();
        let all = s.doc().unwrap().model.handles();
        let shown = boundary_loops(s.doc().unwrap(), &all).unwrap().0;
        let hex: Vec<String> = all.iter().map(|h| h.hex()).collect();
        let v = s.execute("hatchpick", &json!({ "handles": hex })).unwrap();
        let kept: Vec<Handle> = v["handles"].as_array().unwrap().iter().filter_map(|h| h.as_str().and_then(Handle::parse_hex)).collect();
        let traced = boundary_loops(s.doc().unwrap(), &kept).unwrap().0;
        assert_eq!(traced.len(), shown.len(), "{v}");
    }

    /// Review of #3916: a closed 3D polyline is traced with the open curves but, closed, doesn't
    /// count toward their limit.
    #[test]
    fn closed_3d_polylines_do_not_count_toward_the_open_curve_limit() {
        let mut s = Session::new();
        for i in 0..MAX_OPEN_CURVES {
            let x = 100.0 + 3.0 * i as f64;
            s.execute("3dpoly", &json!({ "points": [[x, 0, 0], [x + 1.0, 0, 0], [x + 1.0, 1, 0]], "closed": true })).unwrap();
        }
        let mut hs = s.doc().unwrap().model.handles();
        hs.extend(line_rect(&mut s, [-20.0, 0.0], [-10.0, 10.0]));
        let hex: Vec<String> = hs.iter().map(|h| h.hex()).collect();
        let r = s.execute("hatch", &json!({ "handles": hex }));
        assert!(r.is_ok(), "{r:?}");
    }

    /// Review of #3916: as many separate LINEs as HATCHPICK takes leave room for a closed object,
    /// picked with them or after them.
    #[test]
    fn hatchpick_keeps_a_closed_object_beside_as_many_lines_as_it_takes() {
        for together in [true, false] {
            let mut s = Session::new();
            for i in 0..MAX_OPEN_CURVES {
                let x = 100.0 + 3.0 * i as f64;
                s.execute("line", &json!({ "points": [[x, 0], [x + 1.0, 0]] })).unwrap();
            }
            let lines = s.doc().unwrap().model.handles();
            s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
            let rect = *s.doc().unwrap().model.handles().last().unwrap();
            s.start("hatchpick").unwrap();
            s.input(Input::Text("Objects".into())).unwrap();
            if together {
                s.input(Input::Pick(lines.iter().copied().chain([rect]).collect())).unwrap();
            } else {
                s.input(Input::Pick(lines)).unwrap();
                s.input(Input::Pick(vec![rect])).unwrap();
            }
            s.input(Input::Enter).unwrap();
            let kept = s.hatch_picks.as_ref().map(|p| p.handles.clone()).unwrap_or_default();
            assert_eq!(kept, [rect], "together: {together}");
        }
    }

    /// Review of #3916: open curves in Model and in a layout don't make one boundary.
    #[test]
    fn open_curves_in_two_spaces_are_refused() {
        let mut s = Session::new();
        let mut hs = line_rect(&mut s, [0.0, 0.0], [10.0, 10.0]);
        hs.pop();
        let layout = s.doc().unwrap().layouts[0].name.clone();
        s.execute("layout", &json!({ "option": "set", "name": layout })).unwrap();
        s.execute("line", &json!({ "points": [[0, 10], [0, 0]] })).unwrap();
        hs.extend(s.doc().unwrap().layouts[0].entities.handles());
        let err = boundary_loops(s.doc().unwrap(), &hs).unwrap_err().to_string();
        assert!(err.contains("one space"), "{err}");
    }

    /// Review of #3916: LINEs drawn over a closed polyline that is selected too add no second
    /// loop, so the square isn't cancelled out: it is hatched once, by the polyline.
    #[test]
    fn lines_over_a_selected_closed_object_add_no_second_loop() {
        let mut s = Session::new();
        let r = s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap()["handle"].as_str().and_then(Handle::parse_hex).unwrap();
        let mut hs = vec![r];
        hs.extend(line_rect(&mut s, [0.0, 0.0], [10.0, 10.0]));
        let (loops, used) = boundary_loops(s.doc().unwrap(), &hs).unwrap();
        assert_eq!(loops.len(), 1);
        assert!(loops[0].outer && loops[0].sources == vec![r]);
        assert_eq!(used, HashSet::from([r]));
    }

    /// Review of #3916: a loop's role follows nesting, not selection order. Squares side by side
    /// are both outer, and a circle selected before the square around it is its island; so a
    /// point picked in a square and the same square selected later make one loop, not a pair
    /// that cancels out.
    #[test]
    fn selected_loops_take_their_role_from_nesting() {
        let mut s = Session::new();
        let handle = |v: Value| v["handle"].as_str().and_then(Handle::parse_hex).unwrap();
        s.execute("circle", &json!({ "center": [5, 5], "radius": 2 })).unwrap();
        let c = s.doc().unwrap().model.handles()[0];
        let a = handle(s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap());
        let b = handle(s.execute("rectang", &json!({ "p1": [20, 0], "p2": [30, 10] })).unwrap());
        let (loops, _) = boundary_loops(s.doc().unwrap(), &[c, a, b]).unwrap();
        let role = |h: Handle| loops.iter().find(|l| l.sources == vec![h]).map(|l| l.outer);
        assert_eq!((role(c), role(a), role(b)), (Some(false), Some(true), Some(true)));

        s.cmdline("-hatch").unwrap();
        s.input(Input::Point(Vec2::new(25.0, 5.0))).unwrap();
        s.cmdline("S").unwrap();
        s.input(Input::Pick(vec![a])).unwrap();
        s.input(Input::Pick(vec![b])).unwrap();
        s.input(Input::Enter).unwrap();
        let d = s.doc().unwrap();
        let made = d.model.iter().find_map(|e| match &e.kind {
            EntityKind::Hatch(h) => Some(h.clone()),
            _ => None,
        });
        let made = made.expect("a hatch");
        assert!(made.loops.iter().all(|l| l.outer), "{:?}", made.loops);
        assert_eq!(made.loops.len(), 2, "the square picked twice is one loop: {:?}", made.loops);
    }

    /// Review of #3916: closed 3D polylines are loops of their own, not traced with the open
    /// curves, so more of them than tracing keeps all bound the hatch.
    #[test]
    fn closed_3d_polylines_are_loops_of_their_own() {
        let mut s = Session::new();
        let n = cadcraft_geom::region::MAX_OUTLINES + 1;
        for i in 0..n {
            let x = 3.0 * i as f64;
            s.execute("3dpoly", &json!({ "points": [[x, 0, 0], [x + 1.0, 0, 0], [x + 1.0, 1, 0]], "closed": true })).unwrap();
        }
        let hs = s.doc().unwrap().model.handles();
        let (loops, used) = boundary_loops(s.doc().unwrap(), &hs).unwrap();
        assert_eq!((loops.len(), used.len()), (n, n));
    }

    /// Review of #3916: a loop that crosses another's notch is not its island, though that one is
    /// larger, holds its extents and one of its vertices.
    #[test]
    fn a_loop_crossing_a_notch_is_not_an_island() {
        let mut s = Session::new();
        let notched = [[0, 0], [10, 0], [10, 10], [7, 10], [7, 3], [3, 3], [3, 10], [0, 10]];
        s.execute("pline", &json!({ "vertices": notched, "closed": true })).unwrap();
        s.execute("pline", &json!({ "vertices": [[1, 5], [9, 5], [9, 6], [1, 6]], "closed": true })).unwrap();
        let hs = s.doc().unwrap().model.handles();
        let (loops, _) = boundary_loops(s.doc().unwrap(), &hs).unwrap();
        assert!(loops.len() == 2 && loops.iter().all(|l| l.outer), "{loops:?}");
    }

    /// Review of #3916: internal points sent with an empty `handles` are kept, as before open
    /// curves were taken; nothing at all to bound a hatch is still refused.
    #[test]
    fn hatchpick_keeps_points_given_with_no_handles() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let v = s.execute("hatchpick", &json!({ "points": [[5, 5]], "handles": [] })).unwrap();
        assert_eq!(v["points"], json!([[5.0, 5.0]]));
        assert!(s.execute("hatchpick", &json!({ "handles": [] })).is_err());
    }

    /// Review of #3916: too many open curves at once are refused with the reason, at the JSON
    /// form and at Select objects, instead of tracing them all.
    #[test]
    fn too_many_open_curves_are_refused_with_the_reason() {
        let mut s = Session::new();
        let pts: Vec<[f64; 2]> = (0..=MAX_OPEN_CURVES + 1).map(|i| [i as f64, (i % 2) as f64]).collect();
        s.execute("line", &json!({ "points": pts })).unwrap();
        let lines = s.doc().unwrap().model.handles();
        assert!(lines.len() > MAX_OPEN_CURVES);
        let hex: Vec<String> = lines.iter().map(|h| h.hex()).collect();
        let err = s.execute("hatch", &json!({ "handles": hex })).unwrap_err().to_string();
        assert!(err.contains(&MAX_OPEN_CURVES.to_string()), "{err}");
        s.cmdline("-hatch").unwrap();
        s.cmdline("S").unwrap();
        s.input(Input::Pick(lines)).unwrap();
        assert!(s.log.iter().any(|l| l.contains("more are left out")), "{:?}", s.log);
    }

    /// Review of #3916: open curves that can't be traced together don't keep a closed object given
    /// with them from being hatched, and the result says they are left out.
    #[test]
    fn a_closed_object_is_hatched_beside_open_curves_that_cannot_be_traced() {
        let hatch = |s: &mut Session, detail: &str, check_selection: bool| {
            s.execute("rectang", &json!({ "p1": [0, 10], "p2": [5, 15] })).unwrap();
            let r = s.doc().unwrap().model.handles().last().copied().unwrap();
            let mut hs = s.doc().unwrap().model.handles();
            hs.extend(s.doc().unwrap().layouts.iter().flat_map(|l| l.entities.handles()));
            let hex: Vec<String> = hs.iter().map(|h| h.hex()).collect();
            let check = |s: &Session, v: &Value| {
                assert!(v["note"].as_str().is_some_and(|n| n.contains("closed objects") && n.contains(detail)), "{v}");
                let h = Handle::parse_hex(v["handle"].as_str().unwrap()).unwrap();
                let EntityKind::Hatch(h) = &s.doc().unwrap().entity(h).unwrap().kind else { panic!("expected a hatch") };
                assert_eq!(h.loops.len(), 1);
                assert_eq!(h.loops[0].sources, [r]);
            };
            let v = s.execute("hatch", &json!({ "handles": hex })).unwrap();
            check(s, &v);
            if check_selection {
                s.set_selection(hs);
                let v = s.execute("gradient", &json!({})).unwrap();
                check(s, &v);
            }
        };
        // More than the limit.
        let mut s = Session::new();
        let pts: Vec<[f64; 2]> = (0..=MAX_OPEN_CURVES + 1).map(|i| [i as f64, (i % 2) as f64]).collect();
        s.execute("line", &json!({ "points": pts })).unwrap();
        hatch(&mut s, &format!("{} open curves selected", MAX_OPEN_CURVES + 1), true);
        // In two spaces.
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[0, 0], [1, 0]] })).unwrap();
        let line = s.doc().unwrap().model.iter().next().cloned().unwrap();
        let d = s.doc_mut().unwrap();
        let h = d.new_handle();
        d.layouts[0].entities.push(Entity { handle: h, ..(*line).clone() });
        hatch(&mut s, "one space", false);
    }

    /// Review of #3916: closed objects don't count toward the open-curve limit at Select objects:
    /// with that many circles picked first, a square of LINEs still closes.
    #[test]
    fn closed_objects_do_not_count_toward_the_open_curve_limit() {
        let mut s = Session::new();
        for i in 0..MAX_OPEN_CURVES {
            s.execute("circle", &json!({ "center": [100.0 + 3.0 * i as f64, 0], "radius": 1 })).unwrap();
        }
        let circles = s.doc().unwrap().model.handles();
        let lines = line_rect(&mut s, [-20.0, 0.0], [-10.0, 10.0]);
        s.cmdline("-hatch").unwrap();
        s.cmdline("S").unwrap();
        s.input(Input::Pick(circles)).unwrap();
        s.input(Input::Pick(lines.clone())).unwrap();
        assert!(!s.log.iter().any(|l| l.contains("left out")), "{:?}", s.log);
        s.input(Input::Enter).unwrap();
        let (_, h) = only_hatch(&s);
        assert!(
            h.loops.iter().any(|l| {
                let mut src = l.sources.clone();
                src.sort_unstable();
                src == lines
            }),
            "the square is hatched"
        );
    }

    /// Review of #3916: HATCHEDIT's add Object takes a figure's lines picked one at a time, and its
    /// JSON form refuses a lone line instead of dropping it.
    #[test]
    fn hatchedit_adds_a_figure_of_lines_picked_one_at_a_time() {
        let mut s = Session::new();
        let r = s.execute("rectang", &json!({ "p1": [-10, -10], "p2": [20, 20] })).unwrap()["handle"].as_str().unwrap().to_string();
        let hx = s.execute("hatch", &json!({ "handles": [r.clone()] })).unwrap()["handle"].as_str().unwrap().to_string();
        let island = line_rect(&mut s, [0.0, 0.0], [10.0, 10.0]);
        let hatch_loops = |s: &Session| match &s.doc().unwrap().entity(Handle::parse_hex(&hx).unwrap()).unwrap().kind {
            EntityKind::Hatch(h) => h.loops.len(),
            _ => 0,
        };
        s.set_selection(vec![Handle::parse_hex(&hx).unwrap()]);
        s.start("hatchedit").unwrap();
        s.input(Input::Keyword("add Object".into())).unwrap();
        for h in &island {
            s.input(Input::Pick(vec![*h])).unwrap();
        }
        assert_eq!(hatch_loops(&s), 2, "{:?}", s.log);
        s.execute("line", &json!({ "points": [[30, 0], [40, 0]] })).unwrap();
        let lone = s.doc().unwrap().model.handles().last().unwrap().hex();
        let r2 = s.execute("rectang", &json!({ "p1": [2, 2], "p2": [3, 3] })).unwrap()["handle"].as_str().unwrap().to_string();
        assert!(s.execute("hatchedit", &json!({ "handles": [hx], "addBoundary": [r2, lone] })).is_err());
    }

    /// HATCHEDIT's add Object, picked with a stray line beside a closed object, counts the loop
    /// the closed object makes instead of saying nothing closes.
    #[test]
    fn hatchedit_add_object_counts_the_loop_beside_a_stray_line() {
        let mut s = Session::new();
        let r = s.execute("rectang", &json!({ "p1": [-10, -10], "p2": [20, 20] })).unwrap()["handle"].as_str().unwrap().to_string();
        let hx = s.execute("hatch", &json!({ "handles": [r] })).unwrap()["handle"].as_str().unwrap().to_string();
        let sq = s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap()["handle"].as_str().unwrap().to_string();
        s.execute("line", &json!({ "points": [[100, 0], [110, 0]] })).unwrap();
        let stray = *s.doc().unwrap().model.handles().last().unwrap();
        s.set_selection(vec![Handle::parse_hex(&hx).unwrap()]);
        s.start("hatchedit").unwrap();
        s.input(Input::Keyword("add Object".into())).unwrap();
        s.input(Input::Pick(vec![Handle::parse_hex(&sq).unwrap(), stray])).unwrap();
        let said = s.log.join("\n");
        assert!(said.contains("2 found, 1 boundary loop(s)"), "{said}");
        assert!(!said.contains("close no boundary yet"), "{said}");
    }

    /// HATCHPICK's Objects mode names the open-curve limit for the curves it leaves out for lack
    /// of room, instead of saying they cannot bound a hatch.
    #[test]
    fn hatchpick_names_the_open_curve_limit_for_the_curves_it_leaves_out() {
        let mut s = Session::new();
        for i in 0..=MAX_OPEN_CURVES {
            let x = 100.0 + 3.0 * i as f64;
            s.execute("line", &json!({ "points": [[x, 0], [x + 1.0, 0]] })).unwrap();
        }
        let lines = s.doc().unwrap().model.handles();
        s.start("hatchpick").unwrap();
        s.input(Input::Text("Objects".into())).unwrap();
        s.input(Input::Pick(lines)).unwrap();
        let said = s.log.join("\n");
        assert!(said.contains("1 more are left out"), "{said}");
        assert!(!said.contains("cannot bound a hatch"), "{said}");
    }

    #[test]
    fn dash_boundary_advanced_options() {
        // Repro from #2996: Advanced options -> Boundary set -> New takes selection,
        // Enter returns to Advanced, Enter returns to point prompt, internal point creates boundary.
        let mut s = Session::new();
        s.cmdline("(command \"_.rectang\" (list 0 0) (list 10 10))").unwrap();
        s.cmdline("(command \"_.rectang\" (list 20 0) (list 30 10))").unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" (ssget \"_L\") \"\" \"\" (list 25 5) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), 3, "boundary polyline should be created");

        // Boundary set excludes the first rectangle, so picking inside it makes nothing;
        // switching back to Everything includes it again.
        let mut s = Session::new();
        s.cmdline("(command \"_.rectang\" (list 0 0) (list 10 10))").unwrap();
        s.cmdline("(command \"_.rectang\" (list 20 0) (list 30 10))").unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" (ssget \"_L\") \"\" \"\" (list 5 5) \"_A\" \"_B\" \"_E\" \"\" (list 5 5) \"\")")
            .unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), 3, "only the Everything pick should create a boundary");

        // Island detection: No creates only outer loop, Yes creates outer + island.
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        s.execute("circle", &json!({ "center": [10, 10], "radius": 3 })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_I\" \"_N\" \"\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), 3, "island detection No creates 1 outer polyline");
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        s.execute("circle", &json!({ "center": [10, 10], "radius": 3 })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_I\" \"_Y\" \"\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), 4, "island detection Yes creates the outer polyline and the island's");

        // Object type: Region creates an EntityKind::Region.
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 5 5) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        let d = s.doc().unwrap();
        assert_eq!(d.model.len(), 2);
        assert!(matches!(d.model.iter().last().map(|e| &e.kind), Some(EntityKind::Region(_))));
    }

    #[test]
    fn boundary_region_nests_nested_loops() {
        // Three nested squares: the innermost is an outer loop again (depth 2), so the region's
        // area is 400 - 144 + 16 = 272, not 400 - 144 - 16 = 240.
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        s.execute("rectang", &json!({ "p1": [4, 4], "p2": [16, 16] })).unwrap();
        s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        let d = s.doc().unwrap();
        let r = d.model.iter().find_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).unwrap();
        assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false, true]);
        assert!((r.area() - 272.0).abs() < 1e-9, "area {}", r.area());
        assert!(r.loops.iter().all(|l| l.sources.is_empty()), "a region's loops keep no source handles");
    }

    #[test]
    fn boundary_prompts_answer_text_that_is_no_option() {
        let mut s = Session::new();
        s.cmdline("-boundary").unwrap();
        s.cmdline("zzz").unwrap();
        assert_eq!(s.log.last().map(String::as_str), Some("Point or option keyword required."));
        s.cmdline("_A").unwrap();
        for (kw, prompt_end) in
            [("", "[Boundary set/Island detection/Object type]"), ("_B", "[New/Everything]"), ("_I", "[Yes/No]"), ("_O", "[Region/Polyline]")]
        {
            if !kw.is_empty() {
                s.cmdline(kw).unwrap();
            }
            s.log.clear();
            s.cmdline("zzz").unwrap();
            assert_eq!(s.log.last().map(String::as_str), Some("Invalid option keyword."), "after {kw:?}");
            assert!(s.prompt_text().contains(prompt_end), "{}", s.prompt_text());
            if !kw.is_empty() {
                s.cmdline("").unwrap();
            }
        }
    }

    #[test]
    fn boundary_set_holding_only_a_region_keeps_its_holes() {
        // A region with a hole: a boundary traced inside it must have the hole loop too.
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        let before = s.doc().unwrap().model.len();
        let loops = {
            let d = s.doc().unwrap();
            let r = d.model.iter().find_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).unwrap();
            r.loops.len()
        };
        assert_eq!(loops, 2, "the region is a square with a square hole");
        // Boundary set -> New: only the region (the last object) is a candidate.
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" (ssget \"_L\") \"\" \"\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), before + 2, "the region's hole is a boundary too");
    }

    #[test]
    fn boundary_over_a_region_and_its_objects_makes_one_hole() {
        // A region with a hole, with the objects it was made from still in the drawing: both
        // supply the same hole, so a second boundary has one hole loop, not two.
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
        let before = s.doc().unwrap().model.len();
        // Polyline output: the outer loop and one hole.
        s.cmdline("(command \"_.-boundary\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), before + 2, "one outer polyline and one hole polyline");
        // Region output: the hole is stored once, so the area is 400 - 16.
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        let d = s.doc().unwrap();
        let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
        assert_eq!(r.loops.len(), 2, "the outer loop and one hole");
        assert!((r.area() - 384.0).abs() < 1e-9, "area {}", r.area());
    }

    #[test]
    fn boundary_keeps_nearly_coincident_but_distinct_loops() {
        // Two inner squares 5e-7 apart: tracing keeps them apart, so they are two boundaries.
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        s.execute("rectang", &json!({ "p1": [4, 4], "p2": [16, 16] })).unwrap();
        s.execute("rectang", &json!({ "p1": [4.0000005, 4.0000005], "p2": [15.9999995, 15.9999995] })).unwrap();
        let before = s.doc().unwrap().model.len();
        s.cmdline("(command \"_.-boundary\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), before + 3, "the outer loop and both inner squares");
        // As a region, the inner square is filled again: the area is nearly the whole square.
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        let d = s.doc().unwrap();
        let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
        assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false, true], "both inner squares stay, nested by depth");
        assert!(r.area() > 399.0, "area {}", r.area());
    }

    #[test]
    fn boundary_inside_a_nested_region_keeps_its_inner_island() {
        // The three-square region from boundary_region_nests_nested_loops, then a boundary traced
        // inside its middle loop with only the region as the boundary set. The region's bounds
        // reach past the traced boundary, but its innermost loop is still an island: 144 - 16.
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        s.execute("rectang", &json!({ "p1": [4, 4], "p2": [16, 16] })).unwrap();
        s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" (ssget \"_L\") \"\" \"_O\" \"_R\" \"\" (list 5 5) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        let d = s.doc().unwrap();
        let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
        assert_eq!(r.loops.len(), 2, "the traced outer loop and the innermost square as its island");
        assert!((r.area() - 128.0).abs() < 1e-9, "area {}", r.area());
    }

    #[test]
    fn boundary_set_ignores_distant_objects_left_out_of_it() {
        // A unit square in the boundary set, and a rectangle far away that is not: the far one
        // must not make the square's edges shorter than the tracing tolerance.
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [1e9, 0], "p2": [1e9 + 1.0, 1] })).unwrap();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [1, 1] })).unwrap();
        let before = s.doc().unwrap().model.len();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" (ssget \"_L\") \"\" \"\" (list 0.5 0.5) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), before + 1, "the unit square is traced");
    }

    #[test]
    fn boundary_keeps_a_loop_just_inside_the_outer_one() {
        // A square inset by 2^-17: picked in the thin strip, it is an island even though its
        // area is within the outer loop's area tolerance.
        let e = 2f64.powi(-17);
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        s.execute("rectang", &json!({ "p1": [e, e], "p2": [20.0 - e, 20.0 - e] })).unwrap();
        let before = s.doc().unwrap().model.len();
        s.execute("boundary", &json!({ "points": [[e / 2.0, 10]] })).unwrap();
        assert_eq!(s.doc().unwrap().model.len(), before + 2, "the outer loop and the inset hole");
    }

    #[test]
    fn boundary_merges_a_hole_whose_edge_has_an_extra_vertex() {
        // The region's hole has four corners; the polyline now in its place has a midpoint on
        // one side too. Both are the same hole, so it is made once.
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        let b = s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
        s.execute("erase", &json!({ "handles": [b["handle"]] })).unwrap();
        s.cmdline("(command \"_.pline\" (list 8 8) (list 10 8) (list 12 8) (list 12 12) (list 8 12) \"_C\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        let before = s.doc().unwrap().model.len();
        s.cmdline("(command \"_.-boundary\" (list 2 2) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), before + 2, "one outer polyline and one hole polyline");
    }

    #[test]
    fn hatch_merges_region_hole_and_polyline_with_extra_vertex() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        let inner = s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
        let region_h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Region(_))).unwrap().handle;
        s.execute("erase", &json!({ "handles": [inner["handle"]] })).unwrap();
        s.cmdline("(command \"_.pline\" (list 8 8) (list 10 8) (list 12 8) (list 12 12) (list 8 12) \"_C\")").unwrap();
        let pline_h = s.doc().unwrap().model.iter().last().unwrap().handle;
        let hatch_r = s.execute("hatch", &json!({ "points": [[2, 2]] })).unwrap();
        let hatch_h = Handle::parse_hex(hatch_r["handle"].as_str().unwrap()).unwrap();
        let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch_h).unwrap().kind else { panic!("expected hatch") };
        assert_eq!(h.loops.len(), 2, "one outer loop and one merged island");
        let island = h.loops.iter().find(|l| !l.outer).expect("island loop");
        assert!(island.sources.contains(&region_h) && island.sources.contains(&pline_h), "sources: {:?}", island.sources);
        assert_eq!(cadcraft_render::hatch_fill_loops(h, 1e-3).len(), 2, "islands must not cancel in even-odd fill");
    }

    #[test]
    fn hatch_and_boundary_merge_ellipse_and_its_region() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        let el = s.execute("ellipse", &json!({ "center": [10, 10], "major": [5, 0], "ratio": 0.5 })).unwrap();
        let ellipse_h = Handle::parse_hex(el["handle"].as_str().unwrap()).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 10 10) \"\")").unwrap();
        let region_h = s.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Region(_))).unwrap().handle;

        let hatch_r = s.execute("hatch", &json!({ "points": [[1, 1]] })).unwrap();
        let hatch_h = Handle::parse_hex(hatch_r["handle"].as_str().unwrap()).unwrap();
        let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch_h).unwrap().kind else { panic!("expected hatch") };
        assert_eq!(h.loops.len(), 2, "one outer loop and one merged ellipse island");
        assert!(h.associative, "hatch over ellipse and its region stays associative");
        let island = h.loops.iter().find(|l| !l.outer).expect("island loop");
        assert!(island.sources.contains(&ellipse_h) && island.sources.contains(&region_h), "sources: {:?}", island.sources);
        assert_eq!(cadcraft_render::hatch_fill_loops(h, 1e-3).len(), 2, "ellipse island must not cancel");

        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 1 1) \"\")").unwrap();
        let d = s.doc().unwrap();
        let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
        assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false]);
        let expected = 400.0 - std::f64::consts::PI * 12.5;
        assert!((r.area() - expected).abs() < 1.0, "area {} expected {expected}", r.area());
    }

    #[test]
    fn boundary_region_merges_overlapping_islands() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        s.execute("circle", &json!({ "center": [8, 10], "radius": 3 })).unwrap();
        s.execute("circle", &json!({ "center": [11, 10], "radius": 3 })).unwrap();
        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 1 1) \"\")").unwrap();
        let d = s.doc().unwrap();
        let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
        assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false]);
        // Two radius-3 circles with centres 3 apart: union area is 2*9*pi - (6*pi - 9*sqrt(3)/2) = 12*pi + 4.5*sqrt(3).
        let expected = 400.0 - (12.0 * std::f64::consts::PI + 4.5 * 3.0_f64.sqrt());
        assert!((r.area() - expected).abs() < 0.5, "area {} expected {expected}", r.area());
    }

    #[test]
    fn boundary_region_keeps_the_hole_of_a_holed_region_inside_the_picked_area() {
        // A 12 x 12 region with a 4 x 4 hole inside a 20 x 20 rectangle, picked outside the
        // region: the region's outer loop is an island and its hole is nested in it, so the
        // area is 400 - 144 + 16, whether or not the rectangles the region came from remain.
        for keep_sources in [false, true] {
            let mut s = Session::new();
            let a = s.execute("rectang", &json!({ "p1": [4, 4], "p2": [16, 16] })).unwrap();
            let b = s.execute("rectang", &json!({ "p1": [8, 8], "p2": [12, 12] })).unwrap();
            s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 6 6) \"\")").unwrap();
            assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
            if !keep_sources {
                s.execute("erase", &json!({ "handles": [a["handle"], b["handle"]] })).unwrap();
            }
            s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
            s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 2 2) \"\")").unwrap();
            assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
            let d = s.doc().unwrap();
            let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
            assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false, true], "keep_sources {keep_sources}");
            assert!((r.area() - 272.0).abs() < 1e-6, "keep_sources {keep_sources}: area {}", r.area());
        }
    }

    #[test]
    fn join_collinear_drops_split_vertices_and_keeps_corners() {
        let v = |x: f64, y: f64| PolyVertex::new(Vec2::new(x, y));
        // A square with midpoints on two sides, and a run of collinear points on the closing side.
        let sq = [v(0.0, 0.0), v(2.0, 0.0), v(4.0, 0.0), v(4.0, 4.0), v(0.0, 4.0), v(0.0, 3.0), v(0.0, 2.0), v(0.0, 1.0)];
        let j = join_collinear(&sq, 1e-9);
        assert_eq!(j.iter().map(|q| (q.p.x, q.p.y)).collect::<Vec<_>>(), [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)]);
        // Three vertices are never joined.
        assert_eq!(join_collinear(&sq[..3], 1e-9).len(), 3);
    }

    #[test]
    fn boundary_set_of_only_construction_lines_finds_boundary() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [1000, 1000], "p2": [1010, 1010] })).unwrap();
        let mut xhandles = Vec::new();
        for p in [
            json!({ "base": [0, 0], "ver": true }),
            json!({ "base": [10, 0], "ver": true }),
            json!({ "base": [0, 0], "hor": true }),
            json!({ "base": [0, 10], "hor": true }),
        ] {
            xhandles.push(s.execute("xline", &p).unwrap()["handle"].as_str().unwrap().to_string());
        }
        let ss = format!(
            "(ssadd (handent \"{}\") (ssadd (handent \"{}\") (ssadd (handent \"{}\") (ssadd (handent \"{}\")))))",
            xhandles[0], xhandles[1], xhandles[2], xhandles[3]
        );
        let before = s.doc().unwrap().model.len();
        s.cmdline(&format!("(command \"_.-boundary\" \"_A\" \"_B\" \"_N\" {ss} \"\" \"\" (list 5 5) \"\")")).unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        let d = s.doc().unwrap();
        assert_eq!(d.model.len(), before + 1, "one boundary polyline from construction lines");
        let EntityKind::LwPolyline(pl) = &d.model.iter().last().unwrap().kind else { panic!("expected polyline") };
        assert!(pl.closed);
        let area = Polyline { vertices: pl.vertices.clone(), closed: true }.area().abs();
        assert!((area - 100.0).abs() < 1e-6, "area {area}");
    }

    #[test]
    fn hatch_and_boundary_keep_close_independent_ellipses() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        s.execute("ellipse", &json!({ "center": [10, 10], "major": [5, 0], "ratio": 0.5 })).unwrap();
        s.execute("ellipse", &json!({ "center": [10, 10], "major": [4.995, 0], "ratio": 0.5 })).unwrap();

        let hatch_r = s.execute("hatch", &json!({ "points": [[1, 1]] })).unwrap();
        let hatch_h = Handle::parse_hex(hatch_r["handle"].as_str().unwrap()).unwrap();
        let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch_h).unwrap().kind else { panic!("expected hatch") };
        assert_eq!(h.loops.len(), 3, "outer rectangle and both close ellipses stay distinct");
        let fill_loops = cadcraft_render::hatch_fill_loops(h, 1e-3);
        assert_eq!(fill_loops.len(), 3, "both ellipses survive for even-odd fill");
        assert!(fill_loops.iter().all(|lp| point_in_polygon(lp, Vec2::new(10.0, 10.0))), "centre (10,10) is inside all 3 loops");

        let before = s.doc().unwrap().model.len();
        s.cmdline("(command \"_.-boundary\" (list 1 1) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), before + 3, "BOUNDARY polyline keeps outer and both ellipses");

        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 1 1) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        let d = s.doc().unwrap();
        let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
        assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, false, true]);
        assert!(r.area() > 399.0, "area {} should include refilled inner ellipse", r.area());

        // In a clean drawing with both ellipses, a region traced from the inner ellipse merges
        // with its source ellipse while staying distinct from the outer ellipse.
        let mut s2 = Session::new();
        s2.execute("rectang", &json!({ "p1": [0, 0], "p2": [20, 20] })).unwrap();
        let el_outer = s2.execute("ellipse", &json!({ "center": [10, 10], "major": [5, 0], "ratio": 0.5 })).unwrap();
        let el_inner = s2.execute("ellipse", &json!({ "center": [10, 10], "major": [4.995, 0], "ratio": 0.5 })).unwrap();
        let el_outer_h = Handle::parse_hex(el_outer["handle"].as_str().unwrap()).unwrap();
        let el_inner_h = Handle::parse_hex(el_inner["handle"].as_str().unwrap()).unwrap();
        s2.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 10 10) \"\")").unwrap();
        let region_h = s2.doc().unwrap().model.iter().find(|e| matches!(e.kind, EntityKind::Region(_))).unwrap().handle;
        let hatch2_r = s2.execute("hatch", &json!({ "points": [[1, 1]] })).unwrap();
        let hatch2_h = Handle::parse_hex(hatch2_r["handle"].as_str().unwrap()).unwrap();
        let EntityKind::Hatch(h2) = &s2.doc().unwrap().entity(hatch2_h).unwrap().kind else { panic!("expected hatch") };
        assert_eq!(h2.loops.len(), 3, "inner ellipse merges with its region while staying distinct from outer ellipse");
        let islands: Vec<&HatchLoop> = h2.loops.iter().filter(|l| !l.outer).collect();
        assert_eq!(islands.len(), 2);
        assert!(islands.iter().any(|l| l.sources.contains(&el_inner_h) && l.sources.contains(&region_h)), "inner ellipse merges with region");
        assert!(islands.iter().any(|l| l.sources.contains(&el_outer_h) && !l.sources.contains(&region_h)), "outer ellipse stays separate");
    }

    #[test]
    fn hatch_and_boundary_keep_close_concentric_circles() {
        let mut s = Session::new();
        s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10000, 10000] })).unwrap();
        s.execute("circle", &json!({ "center": [5000, 5000], "radius": 100 })).unwrap();
        s.execute("circle", &json!({ "center": [5000, 5000], "radius": 101 })).unwrap();

        let hatch_r = s.execute("hatch", &json!({ "points": [[100, 100]] })).unwrap();
        let hatch_h = Handle::parse_hex(hatch_r["handle"].as_str().unwrap()).unwrap();
        let EntityKind::Hatch(h) = &s.doc().unwrap().entity(hatch_h).unwrap().kind else { panic!("expected hatch") };
        assert_eq!(h.loops.len(), 3, "outer rectangle and both close circles stay distinct");

        let before = s.doc().unwrap().model.len();
        s.cmdline("(command \"_.-boundary\" (list 100 100) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        assert_eq!(s.doc().unwrap().model.len(), before + 3, "BOUNDARY polyline keeps outer and both circles");

        s.cmdline("(command \"_.-boundary\" \"_A\" \"_O\" \"_R\" \"\" (list 100 100) \"\")").unwrap();
        assert!(s.running.is_none(), "prompt: {}", s.prompt_text());
        let d = s.doc().unwrap();
        let r = d.model.iter().filter_map(|e| if let EntityKind::Region(r) = &e.kind { Some(r) } else { None }).last().unwrap();
        assert_eq!(r.loops.iter().map(|l| l.outer).collect::<Vec<_>>(), [true, true, false]);
        let expected = 10000.0 * 10000.0 - std::f64::consts::PI * (101.0 * 101.0 - 100.0 * 100.0);
        assert!((r.area() - expected).abs() < 1.0, "area {} expected {expected}", r.area());
    }
}
