//! HATCHEDIT and -HATCHEDIT: pattern, scale and angle, island style, pattern origin,
//! associativity (unlink, or link to boundary objects), separate hatches and recreated
//! boundaries of existing hatches.

use std::collections::HashSet;

use cadcraft_color::Color;
use cadcraft_doc::{BlockBoundsCache, Drawing, EntityKind, Gradient, Handle, Hatch, HatchLoop, entity_bounds_cached};
use cadcraft_geom::{PolyVertex, Polyline, Vec2, Vec3, point_in_polygon};
use serde_json::{Value, json};

use super::assoc::detach;
use super::{
    GRADIENT_NAMES, LOOP_EPS, ORIGIN_KW, OriginMode, boundary_loops, boundary_object, boundary_objects_kept, closed_loop, counts_as_open,
    dedup_loops, gradient_name, island_style, joined_vertices, loops_at, same_joined, same_vertices_within,
};
use crate::cmd::helpers::lwpoly;
use crate::cmd::{bad, bool_or, point_param, points_param, size_param, str_param, targets};
use crate::{Accept, Input, Interactive, Picker, Prompt, Result, Session, Step};

/// Upper bound on hatches edited by one call.
const MAX_EDITED: usize = 10_000;
/// Upper bound on loops looked up when linking hatches to boundary objects in one call (each
/// lookup scans the hatch's space), and on the loops of a hatch split into separate hatches.
const MAX_LOOPS: usize = 2000;
/// Most open curves interactive add Object collects before they close a boundary (closed objects
/// are not counted).
const MAX_ADDED_OPEN: usize = super::MAX_OPEN_CURVES;

fn hatches(s: &Session, p: &Value) -> Result<Vec<Handle>> {
    let hs = targets(s, p)?;
    let d = s.doc()?;
    let out: Vec<Handle> = hs.into_iter().filter(|h| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Hatch(_)))).take(MAX_EDITED).collect();
    if out.is_empty() {
        return Err(bad("hatchedit", "select one or more hatches"));
    }
    Ok(out)
}

/// Boundary polylines are added to the current space, so a hatch they are made for must be there.
fn check_in_current_space(s: &Session, cmd: &str, h: Handle) -> Result<()> {
    if s.doc()?.space_of(h) != Some(s.space()) {
        return Err(bad(cmd, format!("hatch {} is not in the current space; switch to its layout first", h.hex())));
    }
    Ok(())
}

/// Most polylines one HATCHGENERATEBOUNDARY call creates.
const MAX_GENERATED: usize = 10_000;

/// HATCHGENERATEBOUNDARY: a closed polyline around every boundary loop (outer and islands) of
/// the selected hatches, at each hatch's height. The hatches are not changed: an associative
/// hatch stays linked to its own boundary objects and is not linked to the new polylines.
pub(super) fn run_hatchgenerateboundary(s: &mut Session, p: &Value) -> Result<Value> {
    let selected = targets(s, p)?;
    let mut loops = Vec::new();
    let mut found = false;
    // A hatch named twice gets its boundary once.
    let mut seen = std::collections::HashSet::new();
    {
        let d = s.doc()?;
        for h in selected {
            let Some(e) = d.entity(h) else { continue };
            let EntityKind::Hatch(x) = &e.kind else { continue };
            if !seen.insert(h) {
                continue;
            }
            found = true;
            check_in_current_space(s, "hatchgenerateboundary", h)?;
            // Every selected hatch counts: none is left out of a call that succeeds. Compared
            // against the room left, so a hostile loop count can't overflow the sum.
            if x.loops.len() > MAX_GENERATED.saturating_sub(loops.len()) {
                return Err(bad("hatchgenerateboundary", format!("more than {MAX_GENERATED} boundary polylines in one call; select fewer hatches")));
            }
            loops.extend(x.loops.iter().map(|l| boundary_polyline(l, x.elevation, e.common.extrusion)));
        }
    }
    if !found {
        return Err(bad("hatchgenerateboundary", "select one or more hatches"));
    }
    // Everything is checked before anything is added, so a refused call leaves nothing behind.
    let mut created = Vec::new();
    for kind in loops {
        created.push(s.add_entity(kind)?.hex());
    }
    let n = created.len();
    Ok(json!({ "handles": created, "message": format!("{n} boundary polyline(s) created.") }))
}

/// A closed polyline along the boundary loop `l`, at the height the hatch lies at: `elevation`
/// along the hatch's normal `extrusion`. The polyline faces up, so a hatch facing down Z
/// (mirrored) has its boundary at the negative of its elevation.
fn boundary_polyline(l: &HatchLoop, elevation: f64, extrusion: Vec3) -> EntityKind {
    let mut kind = lwpoly(l.vertices.clone(), true);
    if let EntityKind::LwPolyline(pl) = &mut kind {
        pl.elevation = if extrusion.z < 0.0 { -elevation } else { elevation };
    }
    kind
}

fn outline(l: &HatchLoop) -> Vec<Vec2> {
    Polyline { vertices: l.vertices.clone(), closed: true }.tessellate(1e-3)
}

/// Most pairs of edges compared to match one loop with one object. Longer outlines match only when
/// their vertices do.
const MAX_OUTLINE_WORK: usize = 50_000_000;

/// The part of the segment from `a` to `b` that runs within `eps` of the edge from `c` to `d`, as a
/// range of 0 to 1.
fn part_along(a: Vec2, b: Vec2, c: Vec2, d: Vec2, eps: f64) -> Option<(f64, f64)> {
    let len = c.dist(d);
    if len <= 0.0 {
        return None;
    }
    let u = (d - c) / len;
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for (from, to, min, max) in [((a - c).dot(u), (b - c).dot(u), -eps, len + eps), (u.cross(a - c), u.cross(b - c), -eps, eps)] {
        let step = to - from;
        if step == 0.0 {
            if from < min || from > max {
                return None;
            }
            continue;
        }
        let (t0, t1) = ((min - from) / step, (max - from) / step);
        lo = lo.max(t0.min(t1));
        hi = hi.min(t0.max(t1));
    }
    (lo <= hi).then_some((lo, hi))
}

/// Whether every edge of the closed outline `a` runs along edges of `b`, within `eps`.
fn runs_along(a: &[Vec2], b: &[Vec2], eps: f64) -> bool {
    let edges = |poly: &[Vec2]| -> Vec<(Vec2, Vec2)> { poly.iter().zip(poly.iter().cycle().skip(1)).map(|(p, q)| (*p, *q)).collect() };
    let along = edges(b);
    edges(a).into_iter().all(|(p, q)| {
        let mut parts: Vec<(f64, f64)> = along.iter().filter_map(|&(c, d)| part_along(p, q, c, d, eps)).collect();
        parts.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut reached = 0.0_f64;
        for (lo, hi) in parts {
            if lo > reached {
                break;
            }
            reached = reached.max(hi);
        }
        reached >= 1.0
    })
}

/// Whether the closed outlines `a` and `b` are equally long and enclose the same area, as far as
/// moving their points by `eps` can tell. An outline that goes over some of its edges again fills
/// otherwise. Both are needed: many short edges leave the lengths a wide margin, and turns in
/// opposite directions can cancel out in the area.
fn same_measure(a: &[Vec2], b: &[Vec2], eps: f64) -> bool {
    let from = a.first().copied().unwrap_or_default();
    let measure = |poly: &[Vec2]| {
        poly.iter()
            .zip(poly.iter().cycle().skip(1))
            .fold((0.0, 0.0), |(len, area), (p, q)| (len + p.dist(*q), area + (*p - from).cross(*q - from) / 2.0))
    };
    let ((la, aa), (lb, ab)) = (measure(a), measure(b));
    (la - lb).abs() <= eps * a.len().min(b.len()) as f64 && (aa.abs() - ab.abs()).abs() <= eps * la.min(lb)
}

/// The closed outline of `vs` as points, its arcs cut into chords at most `tol` away. Unlike
/// [`Polyline::tessellate`], also for an arc with a radius over a million times `tol`.
fn flatten(vs: &[PolyVertex], tol: f64) -> Vec<Vec2> {
    let mut out = Vec::with_capacity(vs.len());
    for (v, w) in vs.iter().zip(vs.iter().cycle().skip(1)) {
        out.push(v.p);
        let (bulge, chord) = (v.bulge, v.p.dist(w.p));
        if bulge.abs() < 1e-12 || chord <= 0.0 {
            continue;
        }
        // Worked out from the chord, as the center of a large arc is too far away to be exact.
        // The diameter has the sign of the bulge.
        let sweep = 4.0 * bulge.atan();
        let diameter = chord * (1.0 + bulge * bulge) / (2.0 * bulge);
        let gap = diameter.abs() * sweep * sweep / 16.0;
        let n = (1..4096_u32).find(|&n| gap <= tol * f64::from(n) * f64::from(n)).unwrap_or(4096);
        let tangent = v.p.angle_to(w.p) - sweep / 2.0;
        out.extend((1..n).map(|i| {
            let turn = sweep / 2.0 * f64::from(i) / f64::from(n);
            Vec2::polar(v.p, diameter * turn.sin(), tangent + turn)
        }));
    }
    out
}

/// Whether two closed loops follow the same outline once within `eps`, wherever each one starts,
/// whichever way it runs and however its edges are split.
fn same_outline(a: &[PolyVertex], b: &[PolyVertex], eps: f64) -> bool {
    if same_vertices_within(a, b, LOOP_EPS, MAX_OUTLINE_WORK) {
        return true;
    }
    let (pa, pb) = (flatten(a, eps * 0.1), flatten(b, eps * 0.1));
    pa.len().saturating_mul(pb.len()) <= MAX_OUTLINE_WORK && same_measure(&pa, &pb, eps) && runs_along(&pa, &pb, eps) && runs_along(&pb, &pa, eps)
}

/// How far the chords [`closed_loop`] gives for `e` may lie from its curve.
fn chord_error(e: &cadcraft_doc::Entity) -> f64 {
    match &e.kind {
        EntityKind::Ellipse(el) => el.major.xy().len() * 1e-3,
        EntityKind::Spline(_) => 1e-3,
        _ => 0.0,
    }
}

/// Link the loops of `h` to closed objects with the same outline: the `boundary` objects when given,
/// otherwise any in the hatch's space. Returns the number of loops left without an object.
fn link(d: &Drawing, handle: Handle, h: &mut Hatch, boundary: Option<&[Handle]>, budget: &mut usize) -> usize {
    let space = d.space_of(handle);
    let store = space.as_ref().and_then(|sp| d.space(sp));
    let mut missing = 0;
    let mut cache = BlockBoundsCache::default();
    for l in &mut h.loops {
        if boundary.is_none() && !l.sources.is_empty() {
            continue;
        }
        if *budget == 0 {
            missing += 1;
            continue;
        }
        *budget -= 1;
        let lb = Polyline { vertices: l.vertices.clone(), closed: true }.bounds();
        let eps = 1e-4 * (1.0 + lb.width() + lb.height());
        let mut fits = |e: &cadcraft_doc::Entity| {
            let eb = entity_bounds_cached(d, e, 0, &mut cache);
            e.handle != handle
                && eb.min.dist(lb.min) <= eps
                && eb.max.dist(lb.max) <= eps
                && closed_loop(d, e).is_some_and(|vs| same_outline(&vs, &l.vertices, 2.0 * eps + chord_error(e)))
        };
        let found = match boundary {
            Some(hs) => hs.iter().filter_map(|h| d.entity(*h)).find(|e| fits(e)).map(|e| e.handle),
            None => store.and_then(|st| st.iter().find(|e| fits(e)).map(|e| e.handle)),
        };
        match found {
            Some(src) => l.sources = vec![src],
            None => missing += 1,
        }
    }
    h.associative = missing == 0 && h.loops.iter().all(|l| !l.sources.is_empty());
    if !h.associative && missing == 0 {
        missing = h.loops.len();
    }
    missing
}

/// The loops of `h` in groups that fill separate areas: each loop not inside another one
/// (counting nesting, so an island's island starts a new area) with the islands directly in it.
fn areas(h: &Hatch) -> Vec<Vec<HatchLoop>> {
    let polys: Vec<Vec<Vec2>> = h.loops.iter().map(outline).collect();
    let first: Vec<Option<Vec2>> = polys.iter().map(|p| p.first().copied()).collect();
    let area = |i: usize| polys.get(i).map_or(0.0, |p| cadcraft_geom::shoelace(p).abs());
    // The loops containing each loop, smallest first.
    let parents: Vec<Vec<usize>> = (0..polys.len())
        .map(|i| {
            let mut ps: Vec<usize> = (0..polys.len())
                .filter(|&j| j != i && first.get(i).copied().flatten().zip(polys.get(j)).is_some_and(|(q, pj)| point_in_polygon(pj, q)))
                .collect();
            ps.sort_by(|a, b| area(*a).total_cmp(&area(*b)));
            ps
        })
        .collect();
    let mut groups: Vec<(usize, Vec<HatchLoop>)> = Vec::new();
    for (i, ps) in parents.iter().enumerate() {
        if ps.len() % 2 == 0
            && let Some(l) = h.loops.get(i)
        {
            groups.push((i, vec![HatchLoop { outer: true, ..l.clone() }]));
        }
    }
    for (i, ps) in parents.iter().enumerate() {
        if ps.len() % 2 == 1
            && let (Some(l), Some(top)) = (h.loops.get(i), ps.first())
            && let Some(g) = groups.iter_mut().find(|g| g.0 == *top)
        {
            g.1.push(HatchLoop { outer: false, ..l.clone() });
        }
    }
    groups.into_iter().map(|g| g.1).collect()
}

/// Split a hatch into one hatch per separate area. Returns the new hatches.
fn separate(s: &mut Session, handle: Handle) -> Result<Vec<Handle>> {
    let (h, common, space) = {
        let d = s.doc()?;
        let Some(e) = d.entity(handle) else { return Ok(Vec::new()) };
        let EntityKind::Hatch(h) = &e.kind else { return Ok(Vec::new()) };
        (h.clone(), e.common.clone(), d.space_of(handle))
    };
    if h.loops.len() > MAX_LOOPS {
        return Err(bad("hatchedit", format!("a hatch with more than {MAX_LOOPS} loops can't be separated")));
    }
    let mut groups = areas(&h).into_iter();
    let (Some(first), Some(space)) = (groups.next(), space) else { return Ok(Vec::new()) };
    let rest: Vec<Vec<HatchLoop>> = groups.collect();
    if rest.is_empty() {
        return Ok(Vec::new());
    }
    let d = s.doc_mut()?;
    let mut out = Vec::new();
    for loops in rest {
        let mut nh = Hatch { loops, ..h.clone() };
        nh.associative = h.associative && nh.loops.iter().all(|l| !l.sources.is_empty());
        let n = d.add(&space, common.clone(), EntityKind::Hatch(nh))?;
        if let Some(st) = d.space_mut(&space) {
            // Next to the hatch it was part of, over whatever that one is over.
            st.move_next_to(n, handle, false);
        }
        out.push(n);
    }
    let kept = Hatch { loops: first, ..h };
    d.modify_entity(handle, |e| e.kind = EntityKind::Hatch(kept))?;
    Ok(out)
}

/// Pattern, scale and angle (degrees) from the parameters.
fn properties(h: &mut Hatch, p: &Value, local: Option<&[cadcraft_doc::library::PatternLine]>) {
    if let Some(v) = str_param(p, "pattern") {
        set_pattern(h, v, local);
    }
    if let Some(x) = p.get("scale").and_then(Value::as_f64).filter(|x| x.is_finite() && *x > 0.0) {
        h.scale = x;
    }
    if let Some(x) = p.get("angle").and_then(Value::as_f64).filter(|x| x.is_finite()) {
        h.angle = x.to_radians();
    }
}

/// Whether the pattern called `up` (upper case) is defined: SOLID, one CADCraft defines, or a
/// loaded .pat pattern.
fn defined_pattern(up: &str) -> bool {
    up == "SOLID" || cadcraft_doc::library::pattern(up).is_some() || super::patfile::user_pattern(up).is_some()
}

/// Whether `h` can take the pattern called `name`: a defined one, or the hatch's own (a pattern
/// read from a file keeps its definition).
pub(crate) fn takes_pattern(h: &Hatch, name: &str) -> bool {
    let up = name.trim().to_ascii_uppercase();
    defined_pattern(&up) || h.pattern.eq_ignore_ascii_case(&up)
}

/// Give `h` the pattern called `name` (HATCHEDIT's and Properties' pattern edit); false, and
/// nothing changes, for a blank name or one the hatch can't take ([`takes_pattern`]).
pub(crate) fn set_pattern(h: &mut Hatch, name: &str, local: Option<&[cadcraft_doc::library::PatternLine]>) -> bool {
    let name = name.trim();
    if name.is_empty() || (local.is_none() && !takes_pattern(h, name)) {
        return false;
    }
    let keep_lines = h.pattern.eq_ignore_ascii_case(name) && !h.pattern_lines.is_empty();
    h.pattern = name.to_ascii_uppercase();
    h.solid = h.pattern == "SOLID";
    // A named pattern, SOLID included, replaces the gradient fill; the renderer draws the
    // gradient first when it is set.
    h.gradient = None;
    if !h.solid {
        // A library pattern is drawn from the library; a loaded .pat pattern brings its lines;
        // any other name is the hatch's own and keeps its definition.
        if cadcraft_doc::library::pattern(&h.pattern).is_some() {
            h.pattern_lines.clear();
        } else if keep_lines {
            return true;
        } else if let Some(lines) = local {
            h.pattern_lines = lines.to_vec();
        } else if let Some(user) = super::patfile::user_pattern(&h.pattern) {
            h.pattern_lines = user.lines;
        }
    }
    true
}

/// HATCHEDIT's `gradient`: the fields to change, all checked before any hatch is touched.
struct GradientEdit {
    name: Option<&'static str>,
    color1: Option<Color>,
    color2: Option<Color>,
    /// Radians.
    angle: Option<f64>,
    centered: Option<bool>,
}

impl GradientEdit {
    /// Make `h` a gradient fill (from the default LINEAR blue-to-white one when it has none) and
    /// set the given fields.
    fn apply(&self, h: &mut Hatch) {
        let mut g = h.gradient.clone().unwrap_or(Gradient {
            name: "LINEAR".into(),
            color1: Color::Index(5),
            color2: Color::Index(7),
            angle: 0.0,
            centered: true,
        });
        if let Some(n) = self.name {
            g.name = n.into();
        }
        if let Some(c) = self.color1 {
            g.color1 = c;
        }
        if let Some(c) = self.color2 {
            g.color2 = c;
        }
        if let Some(a) = self.angle {
            g.angle = a;
        }
        if let Some(c) = self.centered {
            g.centered = c;
        }
        h.gradient = Some(g);
        h.pattern = "SOLID".into();
        h.solid = true;
        h.pattern_lines.clear();
    }
}

fn gradient_edit(p: &Value) -> Result<Option<GradientEdit>> {
    let g = match p.get("gradient") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(g)) => g,
        Some(_) => return Err(bad("hatchedit", "`gradient` is an object {name?, color1?, color2?, angle?, centered?}")),
    };
    let field = |k: &str| g.get(k).filter(|v| !v.is_null());
    let name = match field("name") {
        None => None,
        Some(v) => Some(
            v.as_str()
                .and_then(gradient_name)
                .ok_or_else(|| bad("hatchedit", format!("unknown gradient `name`; use one of {}", GRADIENT_NAMES.join(", "))))?,
        ),
    };
    let color = |k: &str| -> Result<Option<Color>> {
        match field(k) {
            None => Ok(None),
            Some(v) => v
                .as_str()
                .and_then(Color::parse)
                .map(Some)
                .ok_or_else(|| bad("hatchedit", format!("`gradient.{k}` is a colour such as \"5\", \"red\" or \"255,128,0\""))),
        }
    };
    let angle = match field("angle") {
        None => None,
        Some(v) => Some(
            v.as_f64().map(f64::to_radians).filter(|a| a.is_finite()).ok_or_else(|| bad("hatchedit", "`gradient.angle` is a number of degrees"))?,
        ),
    };
    let centered = match field("centered") {
        None => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad("hatchedit", "`gradient.centered` is true or false"))?),
    };
    Ok(Some(GradientEdit { name, color1: color("color1")?, color2: color("color2")?, angle, centered }))
}

/// An explicit `scale` must be positive and an explicit `angle` a number, checked before anything
/// is edited so a refused request changes nothing (absent and null leave them as they are).
fn check_numbers(p: &Value) -> Result<()> {
    size_param("hatchedit", p, "scale", false)?;
    match p.get("angle") {
        None | Some(Value::Null) => Ok(()),
        Some(v) if v.as_f64().is_some_and(f64::is_finite) => Ok(()),
        Some(_) => Err(bad("hatchedit", "`angle` must be a number of degrees")),
    }
}

#[derive(Default)]
struct BoundaryChanges {
    added: Vec<HatchLoop>,
    object_start: usize,
    removed: Vec<usize>,
}

impl BoundaryChanges {
    fn objects(&self) -> &[HatchLoop] {
        &self.added[self.object_start..]
    }

    fn apply(&self, d: &Drawing, handle: Handle, h: &mut Hatch, p: &Value, budget: &mut usize) -> Result<Option<String>> {
        let preserve_links = h.associative && !self.objects().is_empty() && h.loops.iter().any(|l| !l.sources.is_empty());
        edit_loops(h, &self.added, &self.removed)?;
        if h.associative && h.loops.iter().any(|l| l.sources.is_empty()) && p.get("associative").and_then(Value::as_bool) != Some(false) {
            let missing = link(d, handle, h, None, budget);
            if missing != 0 {
                if preserve_links {
                    return Err(bad(
                        "hatchedit",
                        "a boundary cannot be linked. Select another boundary or explicitly make the hatch non-associative",
                    ));
                }
                detach(h);
                return Ok(Some(format!("Hatch {}: {missing} new boundary loop(s) could not be linked; it is now non-associative.", handle.hex())));
            }
        }
        Ok(None)
    }
}

/// Boundary changes are prepared before any hatch is edited, so a bad pick cannot leave a
/// partially changed drawing. Loop numbers refer to the hatch before this request.
fn boundary_changes(s: &Session, p: &Value, hs: &[Handle]) -> Result<BoundaryChanges> {
    let given = |key: &str| p.get(key).is_some_and(|v| !v.is_null());
    if !["addPoints", "addBoundary", "removeLoops"].into_iter().any(given) {
        return Ok(BoundaryChanges::default());
    }
    if hs.len() != 1 {
        return Err(bad("hatchedit", "edit the boundaries of one hatch at a time"));
    }
    let mut added = Vec::new();
    if given("addPoints") {
        if s.doc()?.space_of(hs[0]) != Some(s.space()) {
            return Err(bad("hatchedit", "open the hatch's space before adding points"));
        }
        let points = points_param(p, "addPoints").ok_or_else(|| bad("hatchedit", "`addPoints` is an array of finite [x, y] points"))?;
        if points.len() > MAX_LOOPS {
            return Err(bad("hatchedit", format!("at most {MAX_LOOPS} points")));
        }
        for q in points {
            if !q.is_finite() {
                return Err(bad("hatchedit", "`addPoints` must contain finite points"));
            }
            added.extend(loops_at(s, q)?);
            if added.len() > MAX_LOOPS {
                return Err(bad("hatchedit", format!("at most {MAX_LOOPS} added loops")));
            }
        }
    }
    let object_start = added.len();
    if given("addBoundary") {
        let raw =
            p.get("addBoundary").and_then(Value::as_array).ok_or_else(|| bad("hatchedit", "`addBoundary` is an array of boundary object handles"))?;
        if raw.len() > MAX_LOOPS {
            return Err(bad("hatchedit", format!("at most {MAX_LOOPS} boundary objects")));
        }
        let d = s.doc()?;
        let space = d.space_of(hs[0]);
        let mut handles = Vec::with_capacity(raw.len());
        for value in raw {
            let h = value.as_str().and_then(Handle::parse_hex).ok_or_else(|| bad("hatchedit", "invalid `addBoundary` handle"))?;
            let e = d.entity(h).ok_or_else(|| bad("hatchedit", format!("boundary object {} not found", h.hex())))?;
            if d.space_of(h) != space || !boundary_object(d, e) {
                return Err(bad(
                    "hatchedit",
                    format!("boundary object {} must be closed, or a curve of a closed boundary, and in the hatch's space", h.hex()),
                ));
            }
            handles.push(h);
        }
        // An open curve must close a boundary with the others given, not be dropped silently.
        let (loops, used) = boundary_loops(d, &handles)?;
        if let Some(h) = handles.iter().find(|h| !used.contains(h)) {
            return Err(bad("hatchedit", format!("boundary object {} closes no boundary with the others given", h.hex())));
        }
        added.extend(loops);
    }
    let mut removed = Vec::new();
    if given("removeLoops") {
        let raw =
            p.get("removeLoops").and_then(Value::as_array).ok_or_else(|| bad("hatchedit", "`removeLoops` is an array of zero-based loop numbers"))?;
        if raw.len() > MAX_LOOPS {
            return Err(bad("hatchedit", format!("at most {MAX_LOOPS} loop numbers")));
        }
        let count = hs
            .first()
            .and_then(|h| s.try_doc()?.entity(*h))
            .and_then(|e| match &e.kind {
                EntityKind::Hatch(h) => Some(h.loops.len()),
                _ => None,
            })
            .unwrap_or(0);
        for value in raw {
            let index = value
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n < count)
                .ok_or_else(|| bad("hatchedit", "`removeLoops` contains an invalid loop number"))?;
            if !removed.contains(&index) {
                removed.push(index);
            }
        }
    }
    Ok(BoundaryChanges { added, object_start, removed })
}

pub(super) fn check_dialog_picks(s: &Session, p: &Value, shown: &[HatchLoop]) -> Result<()> {
    let hs = hatches(s, p)?;
    let changes = boundary_changes(s, p, &hs)?;
    super::check_picked_outlines(changes.objects(), shown)?;
    let d = s.doc()?;
    let [handle] = hs.as_slice() else { return Err(bad("hatchedit", "edit the boundaries of one hatch at a time")) };
    let Some(EntityKind::Hatch(mut h)) = d.entity(*handle).map(|e| e.kind.clone()) else { return Err(bad("hatchedit", "select a hatch")) };
    let mut budget = MAX_LOOPS;
    changes.apply(d, *handle, &mut h, p, &mut budget)?;
    Ok(())
}

fn edit_loops(h: &mut Hatch, added: &[HatchLoop], removed: &[usize]) -> Result<()> {
    if added.is_empty() && removed.is_empty() {
        return Ok(());
    }
    h.loops = h.loops.drain(..).enumerate().filter_map(|(i, l)| (!removed.contains(&i)).then_some(l)).collect();
    // A boundary the hatch already has is not added again (whatever role it has here): a second
    // copy would cancel it under the odd-parity fill. Its objects join the loop there, so picking
    // it links an unlinked loop to them.
    let mut joined: Vec<Vec<PolyVertex>> = h.loops.iter().map(joined_vertices).collect();
    for a in added {
        let ja = joined_vertices(a);
        match joined.iter().position(|j| same_joined(j, &ja)).and_then(|i| h.loops.get_mut(i)) {
            Some(l) => {
                for s in &a.sources {
                    if !l.sources.contains(s) {
                        l.sources.push(*s);
                    }
                }
            }
            None => {
                h.loops.push(a.clone());
                joined.push(ja);
            }
        }
    }
    dedup_loops(&mut h.loops);
    if h.loops.is_empty() {
        return Err(bad("hatchedit", "a hatch needs at least one boundary loop"));
    }
    if h.loops.len() > MAX_LOOPS {
        return Err(bad("hatchedit", format!("a hatch may have at most {MAX_LOOPS} loops")));
    }
    let outlines: Vec<Vec<Vec2>> = h.loops.iter().map(outline).collect();
    for (i, l) in h.loops.iter_mut().enumerate() {
        let p = outlines.get(i).and_then(|v| v.first()).copied();
        let depth = p.map_or(0, |q| outlines.iter().enumerate().filter(|(j, other)| *j != i && point_in_polygon(other, q)).count());
        l.outer = depth % 2 == 0;
        // Keep the stored External (1) bit in step with the new classification,
        // as renest does: the writer derives it from `outer` either way, so
        // this is for in-memory/JSON consistency (no phantom flag change).
        if let Some(f) = &mut l.boundary_flags {
            *f = (*f & !1) | i64::from(l.outer);
        }
    }
    Ok(())
}

pub(super) fn run_hatchedit(s: &mut Session, p: &Value) -> Result<Value> {
    check_numbers(p)?;
    let hs = hatches(s, p)?;
    let changes = boundary_changes(s, p, &hs)?;
    let style = match str_param(p, "style") {
        Some(t) => Some(island_style(t).ok_or_else(|| bad("hatchedit", "`style` is \"normal\", \"outer\" or \"ignore\""))?),
        None => None,
    };
    let origin = point_param(p, "origin").filter(|o| o.is_finite());
    let mode = match str_param(p, "originMode") {
        Some(t) => Some(OriginMode::parse(t).ok_or_else(|| bad("hatchedit", "unknown `originMode`"))?),
        None => None,
    };
    let recreate = match p.get("recreate") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(Value::String(t)) if t.eq_ignore_ascii_case("polyline") => true,
        Some(Value::String(t)) if t.eq_ignore_ascii_case("region") => {
            return Err(bad("hatchedit", "region boundaries are not available yet; use \"polyline\""));
        }
        Some(_) => return Err(bad("hatchedit", "`recreate` is \"polyline\"")),
    };
    let grad = gradient_edit(p)?;
    if grad.is_some() && str_param(p, "pattern").map(|v| v.trim().to_ascii_uppercase()).is_some_and(|v| !v.is_empty() && v != "SOLID") {
        return Err(bad("hatchedit", "give `pattern` or `gradient`, not both"));
    }
    // Like the prompt: a pattern must be one CADCraft defines, SOLID, or the hatches' own (a
    // pattern read from a file keeps its definition).
    let local = str_param(p, "pattern").and_then(|n| super::drawing_lines(s.try_doc()?, n.trim()));
    if let Some(up) = str_param(p, "pattern").map(|v| v.trim().to_ascii_uppercase()).filter(|v| !v.is_empty())
        && local.is_none()
        && !defined_pattern(&up)
    {
        let d = s.doc()?;
        let own = hs.iter().all(|h| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Hatch(x)) if x.pattern == up));
        if !own {
            return Err(bad("hatchedit", format!("unknown pattern {up}")));
        }
    }
    let boundary: Option<Vec<Handle>> = match p.get("boundary") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(a.iter().filter_map(|v| v.as_str().and_then(Handle::parse_hex)).take(MAX_EDITED).collect()),
        Some(_) => return Err(bad("hatchedit", "`boundary` is an array of object handles")),
    };
    let associate = bool_or(p, "associate", false);
    if recreate {
        // Every hatch before the first change, so a refused call leaves nothing behind.
        hs.iter().try_for_each(|h| check_in_current_space(s, "hatchedit", *h))?;
    }
    let mut created = Vec::new();
    let mut notes = Vec::new();
    let mut budget = MAX_LOOPS;
    for handle in &hs {
        let Some((EntityKind::Hatch(mut h), extrusion)) = s.doc()?.entity(*handle).map(|e| (e.kind.clone(), e.common.extrusion)) else { continue };
        notes.extend(changes.apply(s.doc()?, *handle, &mut h, p, &mut budget)?);
        properties(&mut h, p, local.as_deref());
        if let Some(g) = &grad {
            g.apply(&mut h);
        }
        if let Some(st) = style {
            h.style = st;
        }
        if origin.is_some() || mode.is_some() {
            h.origin = mode.unwrap_or_default().origin(&h.loops, origin.unwrap_or(h.origin));
        }
        match p.get("associative").and_then(Value::as_bool) {
            Some(false) => detach(&mut h),
            Some(true) => {
                // All loops or none: a hatch with loops left over keeps what it had.
                let mut linked = h.clone();
                let missing = link(s.doc()?, *handle, &mut linked, boundary.as_deref(), &mut budget);
                if missing == 0 {
                    h = linked;
                } else {
                    notes.push(format!("Hatch {}: no boundary object found for {missing} loop(s); it stays non-associative.", handle.hex()));
                }
            }
            None => {}
        }
        if recreate {
            let mut new = Vec::new();
            for l in &h.loops {
                new.push(s.add_entity(boundary_polyline(l, h.elevation, extrusion))?);
            }
            if associate {
                for (l, n) in h.loops.iter_mut().zip(&new) {
                    l.sources = vec![*n];
                }
                h.associative = true;
            }
            created.extend(new);
        }
        s.doc_mut()?.modify_entity(*handle, |e| {
            e.kind = EntityKind::Hatch(h);
            super::patfile::end_left_mark(e);
        })?;
        if bool_or(p, "separate", false) {
            created.extend(separate(s, *handle)?);
        }
    }
    for n in &notes {
        s.echo(n.clone());
    }
    Ok(json!({ "changed": hs.len(), "handles": created.iter().map(|h| h.hex()).collect::<Vec<_>>(), "messages": notes }))
}

/// What a -HATCHEDIT prompt asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Option,
    AddPoint,
    AddObject,
    Remove,
    Style,
    Pattern,
    Scale,
    Angle,
    Origin,
    Recreate,
    RecreateLink,
    Link,
}

const OPTIONS: [&str; 10] = [
    "Disassociate",
    "Style",
    "Properties",
    "recreate Boundary",
    "ASsociate",
    "separate Hatches",
    "Origin",
    "add Point",
    "add Object",
    "remove Boundary",
];

/// -HATCHEDIT: select hatches, then one option.
pub(crate) struct HatchEditM {
    hatches: Vec<Handle>,
    ask: Ask,
    /// Properties typed so far (pattern, scale, angle in degrees).
    props: serde_json::Map<String, Value>,
    /// Objects picked at "add Object" that don't close a boundary yet: the LINEs of a figure,
    /// picked one at a time, are added together once they close it.
    added: Vec<Handle>,
}

impl HatchEditM {
    pub(crate) fn new(s: &Session) -> Self {
        let hatches = s
            .try_doc()
            .map(|d| s.selection().into_iter().filter(|h| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Hatch(_)))).collect())
            .unwrap_or_default();
        HatchEditM { hatches, ask: Ask::Option, props: serde_json::Map::new(), added: Vec::new() }
    }
    fn first(&self, s: &Session) -> Option<Hatch> {
        let d = s.try_doc()?;
        self.hatches.iter().find_map(|h| match &d.entity(*h)?.kind {
            EntityKind::Hatch(x) => Some(x.clone()),
            _ => None,
        })
    }
    fn apply(&self, s: &mut Session, mut p: Value) -> Result<Step> {
        if let Some(o) = p.as_object_mut() {
            o.insert("handles".into(), json!(self.hatches.iter().map(|h| h.hex()).collect::<Vec<_>>()));
        }
        match run_hatchedit(s, &p) {
            Ok(v) => {
                if let Some(n) = v.get("handles").and_then(Value::as_array).map(Vec::len).filter(|n| *n > 0) {
                    s.echo(format!("{n} object(s) created."));
                }
            }
            Err(e) => s.echo(e.to_string()),
        }
        Ok(Step::Done)
    }
}

impl Interactive for HatchEditM {
    fn name(&self) -> &'static str {
        "HATCHEDIT"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        if self.hatches.is_empty() {
            return Prompt::new("Select hatch object", Accept::SELECT);
        }
        let h = self.first(s);
        match self.ask {
            Ask::Option => Prompt::new("Enter a hatch option", Accept::TEXT).kw(&OPTIONS),
            Ask::AddPoint => Prompt::new("Pick an internal point for the new boundary", Accept::POINT),
            Ask::AddObject => Prompt::new("Select closed boundary objects to add", Accept::SELECT),
            Ask::Remove => Prompt::new("Enter a boundary loop number to remove (starting at 1)", Accept::TEXT),
            Ask::Style => {
                let cur = match h.map_or(0, |h| h.style) {
                    1 => "Outer",
                    2 => "Ignore",
                    _ => "Normal",
                };
                Prompt::new("Island detection style", Accept::TEXT).kw(&["Ignore", "Outer", "Normal"]).default(cur)
            }
            Ask::Pattern => {
                let current = h.map(|h| h.pattern).unwrap_or_default();
                Prompt::new("Enter a pattern name", Accept::TEXT).default(current.clone()).picker(Picker::HatchPattern(current))
            }
            Ask::Scale => Prompt::new("Specify a scale for the hatch pattern", Accept::NUMBER).default(format!("{:.4}", h.map_or(1.0, |h| h.scale))),
            Ask::Angle => Prompt::new("Specify an angle for the hatch pattern", Accept::NUMBER)
                .default(format!("{:.0}", h.map_or(0.0, |h| h.angle.to_degrees()))),
            Ask::Origin => Prompt::new("Specify the pattern origin", Accept::POINT).kw(&ORIGIN_KW).default("Use current"),
            // Region boundaries come with REGION objects; polylines until then.
            Ask::Recreate => Prompt::new("Type of boundary object", Accept::TEXT).kw(&["Polyline"]).default("Polyline"),
            Ask::RecreateLink => Prompt::new("Associate the hatch with the new boundary?", Accept::TEXT).kw(&["Yes", "No"]).default("No"),
            Ask::Link => Prompt::new("Select boundary objects (Enter finds them)", Accept::SELECT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if self.hatches.is_empty() {
            return Ok(match i {
                Input::Pick(hs) => {
                    let d = s.doc()?;
                    self.hatches = hs.into_iter().filter(|h| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Hatch(_)))).collect();
                    if self.hatches.is_empty() {
                        s.echo("No hatch selected.");
                    }
                    Step::Continue
                }
                Input::Enter | Input::Cancel => Step::Done,
                _ => Step::Continue,
            });
        }
        let text = match &i {
            Input::Keyword(t) | Input::Text(t) => Some(t.trim().to_string()),
            _ => None,
        };
        match (self.ask, i) {
            (_, Input::Cancel) => Ok(Step::Cancel),
            (Ask::Option, Input::Enter) => Ok(Step::Done),
            (Ask::Option, _) => {
                match text.as_deref() {
                    Some("Disassociate") => return self.apply(s, json!({ "associative": false })),
                    Some("separate Hatches") => return self.apply(s, json!({ "separate": true })),
                    Some("Style") => self.ask = Ask::Style,
                    Some("Properties") => self.ask = Ask::Pattern,
                    Some("recreate Boundary") => self.ask = Ask::Recreate,
                    Some("ASsociate") => self.ask = Ask::Link,
                    Some("Origin") => self.ask = Ask::Origin,
                    Some("add Point") => self.ask = Ask::AddPoint,
                    Some("add Object") => self.ask = Ask::AddObject,
                    Some("remove Boundary") => self.ask = Ask::Remove,
                    _ => s.echo("Choose one of the options."),
                }
                Ok(Step::Continue)
            }
            (Ask::AddPoint, Input::Point(p)) => self.apply(s, json!({ "addPoints": [[p.x, p.y]] })),
            (Ask::AddObject, Input::Pick(hs)) => {
                let (used, closed, left_out, over, full) = {
                    let d = s.doc()?;
                    let mut have: HashSet<Handle> = self.added.iter().copied().collect();
                    let mut open = self.added.iter().filter(|h| d.entity(**h).is_some_and(|e| counts_as_open(d, e))).count();
                    let (mut left_out, mut over) = (0, 0);
                    let before = self.added.len();
                    for h in hs {
                        let Some(e) = d.entity(h).filter(|e| !have.contains(&h) && boundary_object(d, e)) else { continue };
                        let is_open = counts_as_open(d, e);
                        // `addBoundary` takes at most MAX_LOOPS objects at once.
                        if self.added.len() >= MAX_LOOPS {
                            over += 1;
                        } else if !is_open || open < MAX_ADDED_OPEN {
                            open += usize::from(is_open);
                            have.insert(h);
                            self.added.push(h);
                        } else {
                            left_out += 1;
                        }
                    }
                    let (loops, used) = match boundary_loops(d, &self.added) {
                        Ok(traced) => traced,
                        Err(e) => {
                            self.added.truncate(before);
                            s.echo(e.to_string());
                            return Ok(Step::Continue);
                        }
                    };
                    // A hatch has at most MAX_LOOPS loops: the loops these objects close that the
                    // fullest hatch selected doesn't have yet must fit. Otherwise this pick is
                    // taken back, the earlier ones kept, so the objects that fit can still be added.
                    let fullest = self
                        .hatches
                        .iter()
                        .filter_map(|h| match &d.entity(*h)?.kind {
                            EntityKind::Hatch(x) => Some(x.loops.iter().map(joined_vertices).collect::<Vec<_>>()),
                            _ => None,
                        })
                        .max_by_key(Vec::len)
                        .unwrap_or_default();
                    let room = MAX_LOOPS.saturating_sub(fullest.len());
                    let new = loops
                        .iter()
                        .filter(|l| {
                            let j = joined_vertices(l);
                            !fullest.iter().any(|f| same_joined(f, &j))
                        })
                        .count();
                    let full = (new > room).then(|| {
                        self.added.truncate(before);
                        (new, room)
                    });
                    (used, loops.len(), left_out, over, full)
                };
                if left_out > 0 {
                    s.echo(format!("At most {MAX_ADDED_OPEN} open curves trace boundaries together; {left_out} more are left out."));
                }
                if over > 0 {
                    s.echo(format!("At most {MAX_LOOPS} objects are added at once; {over} more are left out."));
                }
                if let Some((new, room)) = full {
                    s.echo(format!(
                        "A hatch has at most {MAX_LOOPS} loops: these objects close {new} new ones and there is room for {room}. Select fewer."
                    ));
                    return Ok(Step::Continue);
                }
                // Added once every object picked so far is part of a boundary.
                if !self.added.is_empty() && self.added.iter().all(|h| used.contains(h)) {
                    let hs: Vec<String> = std::mem::take(&mut self.added).iter().map(|h| h.hex()).collect();
                    return self.apply(s, json!({ "addBoundary": hs }));
                }
                let unused = self.added.iter().filter(|h| !used.contains(*h)).count();
                s.echo(if self.added.is_empty() {
                    "No closed boundary objects selected.".to_string()
                } else if closed > 0 {
                    // Some loops close, but objects beside them close none: Enter adds the loops.
                    format!(
                        "{} found, {closed} boundary loop(s); {unused} object(s) close none. Enter adds those loops and leaves those objects out",
                        self.added.len()
                    )
                } else {
                    format!("{} found; they close no boundary yet", self.added.len())
                });
                Ok(Step::Continue)
            }
            (Ask::AddObject, Input::Enter) if !self.added.is_empty() => {
                // Only leave curves out when they cannot change the traced outlines. The edit
                // still refuses unused curves when retaining them is necessary to get that shape.
                let kept = boundary_objects_kept(s.doc()?, &self.added)?;
                if kept.is_empty() {
                    s.echo("The selected objects close no boundary.");
                    return Ok(Step::Done);
                }
                let left_out = self.added.len() - kept.len();
                if left_out > 0 {
                    s.echo(format!("{left_out} selected object(s) close no boundary and are left out"));
                }
                self.apply(s, json!({ "addBoundary": kept.iter().map(|h| h.hex()).collect::<Vec<_>>() }))
            }
            (Ask::AddPoint | Ask::AddObject, Input::Enter) => Ok(Step::Done),
            (Ask::AddPoint | Ask::AddObject, _) => Ok(Step::Continue),
            (Ask::Remove, _) => {
                let Some(index) = text.as_deref().and_then(|t| t.parse::<usize>().ok()).and_then(|n| n.checked_sub(1)) else {
                    s.echo("Enter a positive boundary loop number.");
                    return Ok(Step::Continue);
                };
                self.apply(s, json!({ "removeLoops": [index] }))
            }
            (Ask::Style, Input::Enter) => Ok(Step::Done),
            (Ask::Style, _) => match text.as_deref().and_then(island_style) {
                Some(st) => {
                    let name = ["normal", "outer", "ignore"].get(usize::from(st)).copied().unwrap_or("normal");
                    self.apply(s, json!({ "style": name }))
                }
                None => Ok(Step::Continue),
            },
            (Ask::Pattern, _) => {
                if let Some(t) = text.filter(|t| !t.is_empty()) {
                    let up = t.to_ascii_uppercase();
                    if cadcraft_doc::library::pattern(&up).is_none()
                        && super::patfile::user_pattern(&up).is_none()
                        && super::drawing_lines(s.doc()?, &up).is_none()
                    {
                        s.echo(format!("Unknown pattern {up}."));
                        return Ok(Step::Continue);
                    }
                    self.props.insert("pattern".into(), json!(up));
                }
                self.ask = Ask::Scale;
                Ok(Step::Continue)
            }
            (Ask::Scale, _) => {
                if let Some(t) = text {
                    match crate::cmd::machines::number(&t).filter(|v| v.is_finite() && *v > 0.0) {
                        Some(v) => {
                            self.props.insert("scale".into(), json!(v));
                        }
                        None => return Ok(Step::Continue),
                    }
                }
                self.ask = Ask::Angle;
                Ok(Step::Continue)
            }
            (Ask::Angle, _) => {
                if let Some(t) = text {
                    match s.angle_settings().rotation(&t).filter(|a| a.is_finite()) {
                        Some(a) => {
                            self.props.insert("angle".into(), json!(a.to_degrees()));
                        }
                        None => return Ok(Step::Continue),
                    }
                }
                self.apply(s, Value::Object(self.props.clone()))
            }
            (Ask::Origin, Input::Point(p)) => self.apply(s, json!({ "origin": [p.x, p.y], "originMode": "current" })),
            (Ask::Origin, Input::Enter) => Ok(Step::Done),
            (Ask::Origin, _) => {
                let mode = match text.as_deref() {
                    Some("Bottom left") => "bottomLeft",
                    Some("bottom Right") => "bottomRight",
                    Some("Top left") => "topLeft",
                    Some("top riGht") => "topRight",
                    Some("Center") => "center",
                    Some("Use current") => return Ok(Step::Done),
                    _ => return Ok(Step::Continue),
                };
                self.apply(s, json!({ "originMode": mode }))
            }
            (Ask::Recreate, _) => {
                self.ask = Ask::RecreateLink;
                Ok(Step::Continue)
            }
            (Ask::RecreateLink, _) => self.apply(s, json!({ "recreate": "polyline", "associate": text.as_deref() == Some("Yes") })),
            (Ask::Link, Input::Pick(hs)) => self.apply(s, json!({ "associative": true, "boundary": hs.iter().map(|h| h.hex()).collect::<Vec<_>>() })),
            (Ask::Link, Input::Enter) => self.apply(s, json!({ "associative": true })),
            (Ask::Link, _) => Ok(Step::Continue),
        }
    }
}
