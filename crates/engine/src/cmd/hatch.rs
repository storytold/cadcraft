//! HATCH, GRADIENT, BOUNDARY, REGION: boundaries from pick points or selected objects.
//! HATCHGENERATEBOUNDARY: polylines around existing hatches.

mod capture;
mod patfile;
pub(super) use edit::{set_pattern, takes_pattern};
pub use patfile::{PatternChoice, pattern_choices, pattern_choices_in, register_drawing_patterns};
pub(super) use patfile::{drawing_lines, run_patterns};

use cadcraft_color::Color;
use cadcraft_doc::library::{MIN_HATCH_PATTERN_SCALE, is_supported_hatch_pattern_scale};
use cadcraft_doc::{Drawing, Entity, EntityKind, Gradient, Handle, Hatch, HatchLoop, Space, entity_bounds};
use cadcraft_geom::{Bounds2, PolyVertex, Polyline, Vec2, point_in_polygon};
use serde_json::{Value, json};

use super::helpers::lwpoly;
use super::machines::SelectRun;
use super::{CommandSpec, bad, bool_or, f64_or, point_param, points_param, size_param, str_param, targets};

use crate::{Accept, EngineError, Input, Interactive, Picker, Prompt, Result, Session, Step};

mod arcs;
mod assoc;
pub(crate) use assoc::detach;
mod edit;
mod pick;
use super::has_doc;
pub(crate) use assoc::update as refill_associative;
pub use pick::{HatchPicks, PickMode};

/// HATCH's parameters, for its JSON form and its catalog entry (the same for -HATCH).
const HATCH_PARAMS: &str = "{points?: [[x,y]] (internal points) and/or handles?: [hex] (closed objects, or curves such as LINEs that close a boundary together) and/or corners?: [[[x,y], …]] (a boundary per polygon of three or more corners: the area of the drawing they outline, else the polygon), pattern?: \"ANSI31\" (built in, or defined by patternFile | patternText), patternFile?: path to a .pat file | patternText?: its contents (loads the patterns it defines), scale?, angle? (degrees), associative? (HPASSOC), separate? (HPSEPARATE: a hatch per point/object), origin?: [x,y] (HPORIGIN) | originMode?: \"current\"|\"bottomLeft\"|\"bottomRight\"|\"topLeft\"|\"topRight\"|\"center\" (HPORIGINMODE), style?: \"normal\"|\"outer\"|\"ignore\" (HPISLANDDETECTION)} — gaps up to HPGAPTOL close";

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
        CommandSpec::new("-hatch", "Hatch", run_hatch).params(HATCH_PARAMS).interactive(|s| Ok(Box::new(HatchM::new(s, false, false)))),
        CommandSpec::new("gradient", "Gradient...", run_gradient).menu(&["Draw", "Gradient..."]).alias(&["gd"]).params("{points? and/or handles?, name?: \"LINEAR\"|\"CYLINDER\"|\"CURVED\"|\"SPHERICAL\"|\"HEMISPHERICAL\" or INV… (colours swapped), color1?, color2?, angle? (degrees), centered? (default true)}").interactive(|s| Ok(Box::new(HatchM::new(s, true, false)))),
        CommandSpec::new("boundary", "Boundary...", run_boundary).menu(&["Draw", "Boundary..."]).alias(&["bo", "bpoly"]).params("{points: [[x,y]]}").interactive(|_| Ok(Box::new(BoundaryM { region: false }))),
        CommandSpec::new("region", "Region", run_region)
            .menu(&["Draw", "Region"])
            .alias(&["reg"])
            .params("{handles?}")
            // Typed with nothing selected it asks for objects, as in AutoCAD, rather than converting none.
            .interactive(|_| Ok(Box::new(SelectRun::new("region", "REGION")))),
        CommandSpec::new("hatchedit", "Hatch Edit", edit::run_hatchedit).menu(&["Modify", "Object", "Hatch..."]).alias(&["he", "-hatchedit"]).params("{handles?, pattern?, scale?, angle?, gradient?: {name?, color1?, color2?, angle? (degrees), centered?} (makes or changes a gradient fill; `pattern` turns it back), associative?: bool (false unlinks; true links each loop to a closed object of the same shape, or to `boundary` objects), boundary?: [hex], addPoints?: [[x,y]], addCorners?: [[[x,y], …]] (a boundary per polygon of three or more corners), addBoundary?: [hex], removeLoops?: [zero-based index] (geometry edits require one hatch), style?, origin? | originMode?, separate?: true, recreate?: \"polyline\"|\"region\", associate?: bool (link to the recreated boundary)}").interactive(|s| Ok(Box::new(edit::HatchEditM::new(s)))),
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

/// Tessellated outlines of every visible curve in the space (hatch boundary candidates), each
/// with the handle of the object it came from and its exact piece ([`arcs::pieces_of`]), and
/// the flattening tolerance.
fn outlines(d: &Drawing, space: &Space, near: Option<Bounds2>) -> (Vec<Vec<Vec2>>, Vec<Handle>, Vec<Option<arcs::Piece>>, f64) {
    let ext = d.extents(space);
    let tol = outline_tol(ext);
    let Some(store) = d.space(space) else { return (Vec::new(), Vec::new(), Vec::new(), tol) };
    let mut out = Vec::new();
    let mut owners = Vec::new();
    let mut pieces = Vec::new();
    for e in store.iter() {
        if !d.is_visible(e) || matches!(e.kind, EntityKind::Hatch(_) | EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::Dimension(_)) {
            continue;
        }
        if let Some(n) = near
            && !matches!(e.kind, EntityKind::XLine(_) | EntityKind::Ray(_))
            && !entity_bounds(d, e, 0).intersects(&n)
        {
            continue;
        }
        let polys = object_polys(d, e, tol, ext);
        owners.extend(std::iter::repeat_n(e.handle, polys.len()));
        pieces.extend(arcs::pieces_of(e, polys.len()));
        out.extend(polys);
    }
    (out, owners, pieces, tol)
}

/// An object's outline as polylines (tolerance `tol`), infinite lines clipped to a generous
/// box around the extents `ext`.
fn object_polys(d: &Drawing, e: &Entity, tol: f64, ext: Bounds2) -> Vec<Vec<Vec2>> {
    let mut polys = crate::select::hit_polylines(d, e, tol);
    if matches!(e.kind, EntityKind::XLine(_) | EntityKind::Ray(_)) {
        let r = (ext.width() + ext.height()).max(1.0) * 4.0;
        for pl in &mut polys {
            if let [a, b] = pl.as_slice() {
                let m = a.mid(*b);
                let dir = (*b - *a).normalized();
                *pl = vec![m - dir * r, m + dir * r];
            }
        }
    }
    polys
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
    let d = s.doc()?;
    let space = s.space();
    let ext = d.extents(&space);
    let tol = ((ext.width() + ext.height()) * 1e-9).max(1e-9);
    let (polys, owners, pieces, ftol) = outlines(d, &space, None);
    // A line that ends on a flattened curve (an ellipse) can stop short of its chords.
    let polys = cadcraft_geom::region::snap_ends(&polys, ftol, tol);
    let found = cadcraft_geom::region::boundary_at_gap(&polys, p, tol, gap_tolerance(d))
        .ok_or_else(|| EngineError::Other("Valid hatch boundary not found.".into()))?;
    let outer = found.outer;
    let ob = Bounds2::from_points(outer.iter().copied());
    let sources = handles_of(&owners, &found.outer_sources);
    // The traced outline is flattened: circular runs become arcs again (#1167).
    let mut loops =
        vec![HatchLoop { vertices: arcs::with_arcs(&outer, &found.outer_edges, &pieces, ftol), outer: true, boundary_flags: None, sources }];
    // Islands: closed objects entirely inside the outer loop that don't contain the pick point.
    if let Some(store) = d.space(&space) {
        for e in store.iter() {
            if !d.is_visible(e) {
                continue;
            }
            let eb = entity_bounds(d, e, 0);
            if !ob.contains_box(&eb) {
                continue;
            }
            if let Some(vs) = closed_loop(d, e) {
                let pts = Polyline { vertices: vs.clone(), closed: true }.tessellate(tol.max(eb.width() * 1e-3));
                let inside = pts.iter().all(|q| point_in_polygon(&outer, *q) || outer.iter().any(|o| o.near(*q, tol * 10.0)));
                let same_as_outer = (cadcraft_geom::shoelace(&pts).abs() - cadcraft_geom::shoelace(&outer).abs()).abs() < tol.max(1e-6) * 1000.0;
                if inside && !same_as_outer && !point_in_polygon(&pts, p) {
                    loops.push(HatchLoop { vertices: vs, outer: false, boundary_flags: None, sources: vec![e.handle] });
                }
            }
        }
    }
    // Islands made of separate open curves (four LINEs around a square). Groups that include a
    // closed object were handled above, object by object.
    for island in found.islands {
        let open_curves = !island.sources.is_empty()
            && island.sources.iter().all(|&i| owners.get(i).and_then(|h| d.entity(*h)).is_some_and(|e| island_curve(d, e)));
        if open_curves {
            let sources = handles_of(&owners, &island.sources);
            loops.push(HatchLoop {
                vertices: arcs::with_arcs(&island.outline, &island.edges, &pieces, ftol),
                outer: false,
                boundary_flags: None,
                sources,
            });
        }
    }
    Ok(loops)
}

/// Whether a selected object can bound a hatch: a closed object on its own, or an open curve
/// that may close a boundary with others (a figure drawn as separate LINEs).
pub(crate) fn boundary_object(d: &Drawing, e: &Entity) -> bool {
    closed_loop(d, e).is_some() || island_curve(d, e)
}

/// The boundary loops of selected objects: each closed object's own loop, then the outline of
/// each group of open curves that closes an area together (four LINEs around a square, an arc
/// and a line), gaps up to HPGAPTOL closed. Also the objects that are part of a loop.
pub(crate) fn boundary_loops(d: &Drawing, hs: &[Handle]) -> (Vec<HatchLoop>, Vec<Handle>) {
    let mut loops = Vec::new();
    let mut used = Vec::new();
    let mut open = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // An object selected twice is one boundary.
    for (h, e) in hs.iter().filter(|h| seen.insert(**h)).filter_map(|h| Some((*h, d.entity(*h)?))) {
        if let Some(vs) = closed_loop(d, e) {
            loops.push(HatchLoop { vertices: vs, outer: loops.is_empty(), boundary_flags: None, sources: vec![h] });
            used.push(h);
        } else if island_curve(d, e) {
            open.push(e);
        }
    }
    // The tracing precision comes from the drawing's extents, as for a picked point, not from
    // the objects selected: a stray object in the selection must not close a gap that stays
    // open once it is left out.
    let ext = match open.first().and_then(|e| d.space_of(e.handle)) {
        Some(space) => d.extents(&space),
        None => Bounds2::EMPTY,
    };
    let ext = if ext.is_empty() { open.iter().fold(Bounds2::EMPTY, |b, e| b.union(&entity_bounds(d, e, 0))) } else { ext };
    if !open.is_empty() && !ext.is_empty() {
        let ftol = outline_tol(ext);
        let tol = ((ext.width() + ext.height()) * 1e-9).max(1e-9);
        let (mut polys, mut owners, mut pieces) = (Vec::new(), Vec::new(), Vec::new());
        for e in open {
            let ps = object_polys(d, e, ftol, ext);
            owners.extend(std::iter::repeat_n(e.handle, ps.len()));
            pieces.extend(arcs::pieces_of(e, ps.len()));
            polys.extend(ps);
        }
        // A line that ends on a flattened curve can stop short of its chords.
        let polys = cadcraft_geom::region::snap_ends(&polys, ftol, tol);
        for (outline, edges) in cadcraft_geom::region::outlines_edges(&polys, tol, gap_tolerance(d)) {
            let idx: Vec<usize> = edges.iter().flatten().copied().collect();
            let sources = handles_of(&owners, &idx);
            used.extend(sources.iter().copied());
            // Traced from flattened curves: circular runs become arcs again (#1167).
            let vertices = arcs::with_arcs(&outline, &edges, &pieces, ftol);
            let mut l = HatchLoop { vertices, outer: loops.is_empty(), boundary_flags: None, sources };
            // Linked only when tracing its objects again gives it back (two squares joined by a
            // line trace again as one square): otherwise the hatch keeps its shape, unlinked.
            if !assoc::reproduces(d, &l) {
                l.sources.clear();
            }
            loops.push(l);
        }
    }
    (loops, used)
}

/// How near a pick must be to a curve's vertex to be taken as a boundary corner: about a pick
/// box at the current view, and at least the drawing's own precision (a snapped pick).
fn corner_reach(s: &Session, exact: f64) -> f64 {
    let h = s.state().map(|st| st.view().height).unwrap_or(0.0);
    if h.is_finite() && h > 0.0 { (h * 0.005).max(exact) } else { exact }
}

/// The curve vertex at a pick (a figure's corner, picked or snapped to), or `None` for a pick
/// away from every vertex: a pick there outlines the boundary corner by corner rather than
/// being an internal point, which a corner never is.
pub(crate) fn corner_at(s: &Session, p: Vec2) -> Option<Vec2> {
    let d = s.doc().ok()?;
    let space = s.space();
    let ext = d.extents(&space);
    let reach = corner_reach(s, ((ext.width() + ext.height()) * 1e-9).max(1e-9) * 10.0);
    let r = Vec2::new(reach, reach);
    let near = Bounds2::from_points([p - r, p + r]);
    let tol = outline_tol(ext);
    let mut best: Option<Vec2> = None;
    for e in d.space(&space)?.iter() {
        if !d.is_visible(e) || !entity_bounds(d, e, 0).intersects(&near) {
            continue;
        }
        for v in vertices_of(d, e, tol, ext) {
            if v.dist(p) <= reach && best.is_none_or(|b| v.dist(p) < b.dist(p)) {
                best = Some(v);
            }
        }
    }
    best
}

/// A curve's own vertices, where a pick is a boundary corner: line ends, polyline vertices, the
/// ends of an open arc, elliptical arc or spline. The points a curve is flattened at are not
/// vertices, and a circle has none, so a pick inside a small circle stays an internal point.
fn vertices_of(d: &Drawing, e: &Entity, tol: f64, ext: Bounds2) -> Vec<Vec2> {
    match &e.kind {
        EntityKind::Line(l) => vec![l.a.xy(), l.b.xy()],
        EntityKind::LwPolyline(p) => p.vertices.iter().map(|v| v.p).collect(),
        EntityKind::Polyline3d(p) => p.points.iter().map(|q| q.xy()).collect(),
        _ if island_curve(d, e) => object_polys(d, e, tol, ext).iter().flat_map(|pl| [pl.first(), pl.last()]).flatten().copied().collect(),
        _ => Vec::new(),
    }
}

/// Whether a closed polygon crosses itself (corners picked out of order make a bow tie). Long
/// polygons are taken as they are.
fn crosses_itself(poly: &[Vec2]) -> bool {
    let n = poly.len();
    if !(4..=256).contains(&n) {
        return false;
    }
    let side = |a: Vec2, b: Vec2, c: Vec2| (b - a).cross(c - a);
    let edge = |i: usize| (poly[i], poly[(i + 1) % n]);
    (0..n).any(|i| {
        ((i + 2)..n).filter(|&j| (j + 1) % n != i).any(|j| {
            let ((a, b), (c, e)) = (edge(i), edge(j));
            side(a, b, c) * side(a, b, e) < 0.0 && side(c, e, a) * side(c, e, b) < 0.0
        })
    })
}

/// Points just inside a polygon's edges, then its interior point: one of them lies in the area
/// the polygon outlines even when an island covers its middle.
fn inside_samples(poly: &[Vec2]) -> Vec<Vec2> {
    let b = Bounds2::from_points(poly.iter().copied());
    let ccw = cadcraft_geom::shoelace(poly) > 0.0;
    let mut out = Vec::new();
    for (a, c) in poly.iter().zip(poly.iter().cycle().skip(1)).take(8) {
        let d = *c - *a;
        let len = d.len();
        if len <= 0.0 {
            continue;
        }
        let step = ((b.width() + b.height()) * 1e-4).min(len * 0.1);
        let inward = if ccw { Vec2::new(-d.y, d.x) } else { Vec2::new(d.y, -d.x) } * (1.0 / len);
        let q = a.mid(*c) + inward * step;
        if point_in_polygon(poly, q) {
            out.push(q);
        }
    }
    out.extend(cadcraft_geom::region::interior_point(poly));
    out
}

/// Whether a loop runs along the polygon `corners` and nowhere else (within `tol`): the same
/// boundary, not only one of the same extents and area.
fn same_outline(vertices: &[PolyVertex], corners: &[Vec2], tol: f64) -> bool {
    let pts = Polyline { vertices: vertices.to_vec(), closed: true }.tessellate(tol);
    if pts.len().saturating_mul(corners.len()) > 4_000_000 {
        return false;
    }
    let on = |q: Vec2, poly: &[Vec2]| {
        poly.iter().zip(poly.iter().cycle().skip(1)).any(|(a, b)| cadcraft_geom::Line::new(*a, *b).closest(q).dist(q) <= tol)
    };
    corners.iter().all(|c| on(*c, &pts)) && pts.iter().all(|q| on(*q, corners))
}

/// The boundary through picked corners: the closed area of the drawing they outline, so the
/// hatch follows its objects (four LINEs, their islands too), or else the polygon itself.
pub(crate) fn corner_loops(s: &Session, corners: &[Vec2]) -> Result<Vec<HatchLoop>> {
    if corners.len() < 3 || corners.iter().any(|c| !c.is_finite()) {
        return Err(EngineError::Other("Pick at least three corners.".into()));
    }
    let polygon = |pts: &[Vec2]| pts.iter().map(|q| PolyVertex::new(*q)).collect::<Vec<_>>();
    let b = Bounds2::from_points(corners.iter().copied());
    let size = b.width() + b.height();
    // In pick order, or around their centre (corners picked out of order: a square's opposite
    // corners first make a bow tie of no area). Collinear corners enclose nothing either way.
    let c = b.center();
    let mut around = corners.to_vec();
    around.sort_by(|a, b| (*a - c).angle().total_cmp(&(*b - c).angle()));
    let mut orders: Vec<&[Vec2]> =
        [corners, around.as_slice()].into_iter().filter(|o| cadcraft_geom::shoelace(o).abs() > (size * 1e-9).powi(2)).collect();
    if orders.is_empty() {
        return Err(EngineError::Other("The corners enclose no area.".into()));
    }
    // A polygon that crosses itself is the last choice.
    orders.sort_by_key(|o| crosses_itself(o));
    let tol = (size * 1e-6).max(1e-9);
    for order in &orders {
        for q in inside_samples(order) {
            if let Ok(loops) = loops_at(s, q)
                && loops.first().is_some_and(|l| l.outer && same_outline(&l.vertices, order, tol))
            {
                return Ok(loops);
            }
        }
    }
    Ok(vec![HatchLoop { vertices: polygon(orders[0]), outer: true, boundary_flags: None, sources: Vec::new() }])
}

/// Most corner polygons, and corners in one, a JSON call takes.
const MAX_CORNER_POLYGONS: usize = 1000;
const MAX_CORNERS: usize = 10_000;

/// `key`: boundaries given by their corners, `[[[x, y], …], …]`.
pub(crate) fn corners_param(cmd: &str, p: &Value, key: &str) -> Result<Vec<Vec<Vec2>>> {
    let shape = || bad(cmd, format!("`{key}` is an array of polygons, each an array of three or more finite [x, y] corners"));
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let polys = v.as_array().ok_or_else(shape)?;
    if polys.len() > MAX_CORNER_POLYGONS {
        return Err(bad(cmd, format!("at most {MAX_CORNER_POLYGONS} corner polygons")));
    }
    polys
        .iter()
        .map(|poly| {
            let pts = poly.as_array().filter(|a| (3..=MAX_CORNERS).contains(&a.len())).ok_or_else(shape)?;
            pts.iter().map(|q| super::point_value(q).filter(|q| q.is_finite()).ok_or_else(shape)).collect()
        })
        .collect()
}

/// The objects among `hs` that bound a hatch: closed ones, and open curves (LINEs) that close a
/// boundary together. The Hatch and Gradient dialog takes a selection made before it opened.
pub fn hatch_boundary_objects(d: &Drawing, hs: &[Handle]) -> Vec<Handle> {
    let used = boundary_loops(d, hs).1;
    let mut seen = std::collections::HashSet::new();
    hs.iter().copied().filter(|h| used.contains(h) && seen.insert(*h)).collect()
}

pub(crate) fn loops_from_handles(s: &Session, hs: &[Handle]) -> Result<Vec<HatchLoop>> {
    let (loops, _) = boundary_loops(s.doc()?, hs);
    if loops.is_empty() {
        return Err(EngineError::Other("No closed boundary objects selected.".into()));
    }
    Ok(loops)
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
        let hdr = s.doc().map(|d| (d.header.str("HPNAME", "ANSI31"), d.header.f64("HPSCALE", 1.0), d.header.f64("HPANG", 0.0))).unwrap_or((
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
        let lines = s.doc().ok().and_then(|d| drawing_lines(d, &pattern)).unwrap_or_else(|| patfile::lines_for(&pattern));
        let scale = f64_or(p, "scale", hdr.1).max(1e-9);
        HatchSettings {
            lines,
            pattern,
            scale,
            user_spacing: scale,
            angle: p.get("angle").and_then(Value::as_f64).map(f64::to_radians).unwrap_or(hdr.2),
            double: false,
            gradient: g,
            associative: bool_or(p, "associative", s.doc().map_or(true, |d| d.header.i64("HPASSOC", 1) != 0)),
            separate: bool_or(p, "separate", s.doc().is_ok_and(|d| d.header.i64("HPSEPARATE", 0) != 0)),
            origin: point_param(p, "origin").filter(|o| o.is_finite()).unwrap_or_else(|| {
                s.doc().ok().and_then(|d| d.header.point("HPORIGIN")).map(|o| o.xy()).filter(|o| o.is_finite()).unwrap_or(Vec2::ZERO)
            }),
            origin_mode: if point_param(p, "origin").is_some() {
                OriginMode::Current
            } else {
                str_param(p, "originMode")
                    .and_then(OriginMode::parse)
                    .unwrap_or_else(|| OriginMode::from_index(s.doc().map_or(0, |d| d.header.i64("HPORIGINMODE", 0))))
            },
            style: str_param(p, "style")
                .and_then(island_style)
                .unwrap_or_else(|| s.doc().map_or(0, |d| d.header.i64("HPISLANDDETECTION", 0).clamp(0, 2) as u8)),
        }
    }
    fn hatch(&self, mut loops: Vec<HatchLoop>) -> EntityKind {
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
            associative: self.associative,
            style: self.style,
            elevation: 0.0,
            gradient: self.gradient.clone(),
            background: None,
            // A user-defined hatch's families come from its angle, spacing and double flag, not
            // from a pattern definition; any other hatch takes the loaded pattern's, if any.
            pattern_lines: if user_defined { cadcraft_doc::library::user_defined_lines(self.double) } else { self.lines.clone() },
        })
    }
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
    // Loops by picked point or selected object: one hatch each when separate.
    let mut groups: Vec<Vec<HatchLoop>> = Vec::new();
    // Internal points and boundary objects can come together (the dialog's Pick points and
    // Select objects); points alone don't fall back to the selection.
    let pts = points_param(p, "points");
    let corners = corners_param(cmd, p, "corners")?;
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let objects = (pts.is_none() && corners.is_empty()) || given("handles") || given("handle");
    for q in pts.into_iter().flatten() {
        groups.push(loops_at(s, q)?);
    }
    // Boundaries picked corner by corner.
    for c in &corners {
        groups.push(corner_loops(s, c)?);
    }
    if objects {
        let hs = targets(s, p)?;
        if st.separate {
            groups.extend(loops_from_handles(s, &hs)?.into_iter().map(|l| vec![HatchLoop { outer: true, ..l }]));
        } else {
            groups.push(loops_from_handles(s, &hs)?);
        }
    }
    if groups.iter().all(Vec::is_empty) {
        return Err(bad("hatch", "give internal `points`, boundary `handles` or `corners`"));
    }
    let hs = add_hatches(s, &st, groups)?;
    let hex: Vec<String> = hs.iter().map(|h| h.hex()).collect();
    Ok(json!({ "handle": hex.first(), "handles": hex }))
}

/// True when two loops have the same vertex sequence (ignoring cyclic shift and winding order).
fn same_loop(a: &HatchLoop, b: &HatchLoop) -> bool {
    if a.vertices.len() != b.vertices.len() {
        return false;
    }
    let n = a.vertices.len();
    if n == 0 {
        return true;
    }
    let near = |v1: &PolyVertex, v2: &PolyVertex| v1.p.near(v2.p, 1e-6) && (v1.bulge - v2.bulge).abs() < 1e-6;
    (0..n).any(|k| (0..n).all(|i| near(&a.vertices[i], &b.vertices[(i + k) % n])))
        || (0..n).any(|k| {
            (0..n).all(|i| {
                let j = (k + n - (i % n)) % n;
                let prev_j = (j + n - 1) % n;
                a.vertices[i].p.near(b.vertices[j].p, 1e-6) && (a.vertices[i].bulge + b.vertices[prev_j].bulge).abs() < 1e-6
            })
        })
}

/// Deduplicate boundary loops that describe the same boundary in the same role. A loop that is
/// one pick's outer loop and another's island (a pick inside a circle and one around it) stays
/// twice: merged, the island would be gone and the even-odd fill would leave the circle empty.
fn dedup_loops(loops: &mut Vec<HatchLoop>) {
    let mut unique: Vec<HatchLoop> = Vec::with_capacity(loops.len());
    for l in loops.drain(..) {
        if let Some(existing) = unique.iter_mut().find(|u| u.outer == l.outer && same_loop(u, &l)) {
            for s in l.sources {
                if !existing.sources.contains(&s) {
                    existing.sources.push(s);
                }
            }
        } else {
            unique.push(l);
        }
    }
    *loops = unique;
}

/// Add the hatches for groups of loops: one per group when separate, otherwise one for all.
fn add_hatches(s: &mut Session, st: &HatchSettings, groups: Vec<Vec<HatchLoop>>) -> Result<Vec<Handle>> {
    let groups: Vec<Vec<HatchLoop>> = if st.separate {
        let mut unique_groups: Vec<Vec<HatchLoop>> = Vec::new();
        for mut g in groups {
            dedup_loops(&mut g);
            if g.is_empty() {
                continue;
            }
            if !unique_groups.iter().any(|u| u.len() == g.len() && u.iter().zip(&g).all(|(a, b)| same_loop(a, b))) {
                unique_groups.push(g);
            }
        }
        unique_groups
    } else {
        let mut all: Vec<HatchLoop> = groups.into_iter().flatten().collect();
        dedup_loops(&mut all);
        vec![all]
    };
    let mut out = Vec::new();
    for loops in groups.into_iter().filter(|g| !g.is_empty()) {
        let h = s.add_entity(st.hatch(loops))?;
        // Hatches go under other objects (HPDRAWORDER = behind boundary).
        let space = s.space();
        if let Some(store) = s.doc_mut()?.space_mut(&space) {
            store.send_to_back(h);
        }
        out.push(h);
    }
    Ok(out)
}

fn run_hatch(s: &mut Session, p: &Value) -> Result<Value> {
    let loaded = patfile::load_param(p)?;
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
    let loops = loops_at(s, q)?;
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

/// REGION: each closed object becomes a region bounded by it (and replaces it).
fn run_region(s: &mut Session, p: &Value) -> Result<Value> {
    let hs = targets(s, p)?;
    let mut n = 0;
    for h in hs {
        let vs = {
            let d = s.doc()?;
            d.entity(h).and_then(|e| closed_loop(d, e).map(|v| (v, e.common.clone())))
        };
        if let Some((vs, common)) = vs {
            let d = s.doc_mut()?;
            d.modify_entity(h, |e| {
                e.kind = EntityKind::Region(cadcraft_doc::Region::from_loop(vs));
                e.common = common;
            })?;
            n += 1;
        }
    }
    Ok(json!({ "message": format!("{n} Region(s) created.") }))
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
    /// Boundary objects selected so far, the pickfirst selection included: separate LINEs close
    /// a boundary only together, so their loops are traced from all of them.
    objects: Vec<Handle>,
    /// The loops of `objects` ([`boundary_loops`]).
    object_loops: Vec<HatchLoop>,
    /// Corners picked at "Pick internal point" (a figure's vertices), in pick order.
    corners: Vec<Vec2>,
    /// The boundary through `corners` once there are three ([`corner_loops`]).
    corner_loops: Vec<HatchLoop>,
    asking: Option<HatchAsk>,
    /// The pattern was asked by the Pattern option: its scale and angle follow, as at AutoCAD's
    /// -HATCH Properties.
    properties: bool,
    /// "Select objects" mode instead of "Pick internal point"; the next HATCH starts in it again.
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
            object_loops: Vec::new(),
            corners: Vec::new(),
            corner_loops: Vec::new(),
            asking: None,
            properties: false,
            selecting: s.last_used.hatch_select,
        }
    }
    fn set_mode(&mut self, s: &mut Session, selecting: bool) {
        self.selecting = selecting;
        s.last_used.hatch_select = selecting;
    }
    /// Add selected objects to the boundary objects; the number of them that can bound a hatch.
    fn add_objects(&mut self, s: &Session, hs: &[Handle]) -> Result<usize> {
        let d = s.doc()?;
        let mut taken = 0;
        for h in hs {
            if d.entity(*h).is_some_and(|e| boundary_object(d, e)) {
                taken += 1;
                if !self.objects.contains(h) {
                    self.objects.push(*h);
                }
            }
        }
        self.object_loops = boundary_loops(d, &self.objects).0;
        Ok(taken)
    }
    fn finish(&mut self, s: &mut Session) -> Result<Step> {
        let mut groups = std::mem::take(&mut self.loops);
        let object_loops = std::mem::take(&mut self.object_loops);
        match self.corners.len() {
            0 => {}
            1 | 2 => s.echo("Pick at least three corners."),
            _ => match corner_loops(s, &self.corners) {
                Ok(l) => groups.push(l),
                Err(e) => s.echo(e.to_string()),
            },
        }
        if self.settings.separate {
            groups.extend(object_loops.into_iter().map(|l| vec![HatchLoop { outer: true, ..l }]));
        } else if !object_loops.is_empty() {
            groups.push(object_loops);
        }
        let made = add_hatches(s, &self.settings, groups)?;
        // Objects were selected but close no boundary: say so rather than end in silence (a
        // corner pick that outlined nothing has said why already).
        if !self.objects.is_empty() && made.is_empty() {
            s.echo("No closed boundary objects selected.");
        }
        Ok(Step::Done)
    }
    fn set_origin(&mut self, s: &mut Session, origin: Option<Vec2>, mode: OriginMode) -> Result<()> {
        let h = &mut s.doc_mut()?.header;
        if let Some(o) = origin.filter(|o| o.is_finite()) {
            self.settings.origin = o;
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
        let (au, ap) = s.doc().map(|d| (d.header.i64("AUNITS", 0), d.header.i64("AUPREC", 0))).unwrap_or((0, 0));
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
        } else if s.settings.pickfirst {
            // Objects selected before HATCH are its boundary (a figure drawn as LINEs included):
            // Enter hatches them, and more picks add to them.
            let pre = s.selection();
            if !pre.is_empty() && self.add_objects(s, &pre)? > 0 {
                s.remember_selection(&pre);
                if self.object_loops.is_empty() {
                    s.echo("The selected objects close no boundary yet.");
                } else {
                    s.echo(format!("{} boundary loop(s) from the selected objects. Press Enter to hatch.", self.object_loops.len()));
                }
            }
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
                // A pick on a figure's vertex is a corner: three or more outline the boundary.
                if let Some(c) = corner_at(s, p) {
                    self.corners.push(c);
                    let n = self.corners.len();
                    self.corner_loops = if n >= 3 { corner_loops(s, &self.corners).unwrap_or_default() } else { Vec::new() };
                    s.echo(if n < 3 { format!("Corner {n} picked") } else { format!("Corner {n} picked: Enter hatches the area they outline") });
                    return Ok(Step::Continue);
                }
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
                let taken = self.add_objects(s, &hs)?;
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
                        self.object_loops.clear();
                        self.corners.clear();
                        self.corner_loops.clear();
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
    fn preview(&self, _s: &Session, _c: Vec2) -> Vec<EntityKind> {
        if self.loops.is_empty() && self.object_loops.is_empty() && self.corner_loops.is_empty() {
            return Vec::new();
        }
        vec![self.settings.hatch(self.loops.iter().flatten().chain(&self.object_loops).chain(&self.corner_loops).cloned().collect())]
    }
}

struct BoundaryM {
    region: bool,
}

impl Interactive for BoundaryM {
    fn name(&self) -> &'static str {
        if self.region { "REGION" } else { "BOUNDARY" }
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Pick internal point", Accept::POINT)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Point(p) => {
                match boundary_at(s, p) {
                    Ok(hs) => s.echo(format!("BOUNDARY created {} polyline(s)", hs.len())),
                    Err(e) => s.echo(e.to_string()),
                }
                Ok(Step::Continue)
            }
            Input::Enter => Ok(Step::Done),
            _ => Ok(Step::Continue),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The drawing's only hatch and its handle (hatches go to the back of the draw order, so not the last entity).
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
        s.cmdline("(command \"_.-hatch\")").unwrap();
        assert!(s.prompt_text().contains("Pick internal point"), "{}", s.prompt_text());
        s.cancel();
        // Typed by a person (the interface's dialog off) it is the same command line.
        s.start("hatch").unwrap();
        assert!(s.prompt_text().contains("Pick internal point"), "{}", s.prompt_text());
        s.cancel();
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

    /// Objects selected before HATCH starts are its boundary: Enter hatches them at once.
    #[test]
    fn objects_selected_before_hatch_are_its_boundary() {
        let mut s = Session::new();
        let lines = line_square(&mut s);
        s.set_selection(lines);
        s.cmdline("-hatch").unwrap();
        assert!(s.running.is_some());
        s.input(Input::Enter).unwrap();
        assert!((hatched_area(&only_hatch(&s).1) - 100.0).abs() < 1e-6);

        // Without PICKFIRST the selection is not taken.
        let mut s = Session::new();
        let lines = line_square(&mut s);
        s.settings.pickfirst = false;
        s.set_selection(lines);
        s.cmdline("-hatch").unwrap();
        s.input(Input::Enter).unwrap();
        assert_eq!(hatch_count(&s), 0);
    }

    /// Picked at "Pick internal point", a figure's four vertices outline its boundary: Enter
    /// hatches the figure, linked to its LINEs. Three of its corners outline a triangle of it.
    #[test]
    fn picking_a_figures_vertices_hatches_the_area_they_outline() {
        let mut s = Session::new();
        let lines = line_square(&mut s);
        s.cmdline("-hatch").unwrap();
        for c in [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]] {
            s.input(Input::Point(Vec2::new(c[0], c[1]))).unwrap();
        }
        s.input(Input::Enter).unwrap();
        let (_, h) = only_hatch(&s);
        assert!((hatched_area(&h) - 100.0).abs() < 1e-6, "{}", hatched_area(&h));
        let mut sources = h.loops[0].sources.clone();
        sources.sort_unstable();
        assert_eq!(sources, lines, "the hatch follows the figure's lines");

        let mut s = Session::new();
        line_square(&mut s);
        s.execute("hatch", &json!({ "corners": [[[0, 0], [10, 0], [10, 10]]] })).unwrap();
        let (_, h) = only_hatch(&s);
        assert!((hatched_area(&h) - 50.0).abs() < 1e-6, "{}", hatched_area(&h));
        assert!(s.execute("hatch", &json!({ "corners": [[[0, 0], [10, 0]]] })).is_err(), "two corners outline nothing");
    }

    /// A rectangle drawn as four LINEs from `a` to `b`: their handles.
    fn line_rect(s: &mut Session, a: [f64; 2], b: [f64; 2]) -> Vec<Handle> {
        let before = s.doc().unwrap().model.handles();
        s.execute("line", &json!({ "points": [a, [b[0], a[1]], b, [a[0], b[1]], a] })).unwrap();
        s.doc().unwrap().model.handles().into_iter().filter(|h| !before.contains(h)).collect()
    }

    /// Review of #3916: a square's corners picked in a crossing order (a bow tie of no area) still
    /// hatch the square, linked to its lines.
    #[test]
    fn corners_picked_out_of_order_hatch_the_figure() {
        let mut s = Session::new();
        let lines = line_square(&mut s);
        s.execute("hatch", &json!({ "corners": [[[0, 0], [10, 10], [10, 0], [0, 10]]] })).unwrap();
        let (_, h) = only_hatch(&s);
        assert!((hatched_area(&h) - 100.0).abs() < 1e-6, "{}", hatched_area(&h));
        let mut sources = h.loops[0].sources.clone();
        sources.sort_unstable();
        assert_eq!(sources, lines);
        assert!(s.execute("hatch", &json!({ "corners": [[[0, 0], [5, 0], [10, 0]]] })).is_err(), "collinear corners enclose nothing");
    }

    /// Review of #3916: corners outlining a triangle inside a drawn diamond of the same extents
    /// and area hatch the triangle, not the diamond.
    #[test]
    fn corners_keep_their_own_polygon_when_the_drawing_differs() {
        let mut s = Session::new();
        s.execute("line", &json!({ "points": [[5, 0], [10, 5], [5, 10], [0, 5], [5, 0]] })).unwrap();
        s.execute("hatch", &json!({ "corners": [[[0, 0], [10, 0], [10, 10]]] })).unwrap();
        let (_, h) = only_hatch(&s);
        assert!(h.loops[0].vertices.iter().any(|v| v.p.near(Vec2::new(0.0, 0.0), 1e-9)), "the triangle, not the diamond: {:?}", h.loops[0].vertices);
        assert!(h.loops[0].sources.is_empty());
    }

    /// Review of #3916: the outer corners of a figure with an island hatch the figure with its
    /// island, linked, though the middle of the corners lies in the island.
    #[test]
    fn corners_around_an_island_keep_the_island() {
        let mut s = Session::new();
        let outer = line_rect(&mut s, [0.0, 0.0], [10.0, 10.0]);
        line_rect(&mut s, [4.0, 4.0], [6.0, 6.0]);
        s.execute("hatch", &json!({ "corners": [[[0, 0], [10, 0], [10, 10], [0, 10]]] })).unwrap();
        let (_, h) = only_hatch(&s);
        assert_eq!(h.loops.len(), 2, "outer loop and island");
        let mut sources = h.loops[0].sources.clone();
        sources.sort_unstable();
        assert_eq!(sources, outer);
    }

    /// Review of #3916: a pick inside a small circle, at a view where the circle is smaller than
    /// the corner reach, is an internal point (a circle has no vertices).
    #[test]
    fn a_pick_inside_a_small_circle_is_an_internal_point() {
        let mut s = Session::new();
        s.execute("circle", &json!({ "center": [0, 0], "radius": 1 })).unwrap();
        s.execute("zoom", &json!({ "mode": "center", "center": [0, 0], "height": 1000 })).unwrap();
        assert_eq!(corner_at(&s, Vec2::new(0.0, 0.0)), None);
        assert_eq!(corner_at(&s, Vec2::new(1.0, 0.0)), None, "nor is a point on it");
    }

    /// Review of #3916: Enter with too few corners says why once, not also that no objects were
    /// selected.
    #[test]
    fn too_few_corners_give_one_reason() {
        let mut s = Session::new();
        line_square(&mut s);
        s.cmdline("-hatch").unwrap();
        s.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
        s.input(Input::Point(Vec2::new(10.0, 0.0))).unwrap();
        s.input(Input::Enter).unwrap();
        assert!(s.log.iter().any(|l| l.contains("Pick at least three corners")), "{:?}", s.log);
        assert!(!s.log.iter().any(|l| l.contains("No closed boundary objects selected")), "{:?}", s.log);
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
        let made: Vec<HatchLoop> = boundary_loops(s.doc().unwrap(), &hs).0;
        assert_eq!(made.len(), 1);
        assert!(made[0].sources.is_empty());
        let one = line_rect(&mut s, [40.0, 0.0], [50.0, 10.0]);
        assert_eq!(boundary_loops(s.doc().unwrap(), &one).0[0].sources.len(), 4);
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
        match s.execute("hatchpick", &json!({ "handles": hs })) {
            Ok(v) => {
                let kept = v["handles"].clone();
                assert!(v["leftOut"].as_u64().is_some_and(|n| n >= 1), "{v}");
                assert!(s.execute("hatch", &json!({ "handles": kept })).is_ok(), "the kept lines hatch");
            }
            Err(_) => assert!(s.execute("hatch", &json!({ "handles": hs[..4] })).is_err(), "nor does HATCH close them"),
        }
        // A closed object and a lone line: the object is kept, the line counted.
        let mut s = Session::new();
        let r = s.execute("rectang", &json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap()["handle"].as_str().unwrap().to_string();
        s.execute("line", &json!({ "points": [[20, 0], [30, 0]] })).unwrap();
        let l = s.doc().unwrap().model.handles().last().unwrap().hex();
        let v = s.execute("hatchpick", &json!({ "handles": [r.clone(), l.clone()] })).unwrap();
        assert_eq!((v["handles"].clone(), v["leftOut"].as_u64()), (json!([r]), Some(1)));
        assert!(s.execute("hatchpick", &json!({ "handles": [l] })).is_err());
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
}
