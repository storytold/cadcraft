//! Associative hatches: a hatch keeps the handles of the objects each loop was made from
//! (`HatchLoop::sources`) and is filled again when a command changes them. [`refill_associative`] runs after
//! every command that changed the drawing, next to the associative dimension pass.
//!
//! - A changed boundary object: the loop is traced again from its objects. A loop of one region,
//!   or an island made only of regions, isn't traced: it takes the region's stored loop that
//!   matches it (by shape, or by its place among the region's loops after a transform), so a hole
//!   stays a hole; an island with no matching loop any more is dropped like an erased one.
//! - An erased island: the loop goes, the hatch fills the area.
//! - An erased outer boundary, or one that no longer closes: the hatch keeps its shape and
//!   stops being associative (with a message).
//! - The hatch moved or reshaped without its boundary: it stops being associative.
//! - A new hatch (COPY, paste, EXPLODE) whose loops aren't where its objects are: it stops being
//!   associative.
//!
//! A hatch made in a viewport that hides parts of a block is traced without those parts. The layers
//! they are on stay with the hatch as xdata ([`FROZEN_APP`]), so it is traced again without them
//! wherever the edit is made, UNDO included. `properties.set` and `entmod` can't change that record
//! ([`changes_record`]), since it has to agree with the fill.
//!
//! Only hatches whose own objects changed are traced again, so a command costs a scan of the
//! hatches plus the work on the ones it touched.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::{
    Drawing, Entity, EntityKind, EntityStore, Handle, Hatch, HatchLoop, HatchOpenLoop, RawTag, ViewportBounds, check_xdata_groups, set_xdata_app,
    xdata_apps, xdata_of,
};
use cadcraft_geom::{Bounds2, PolyVertex, Polyline, Vec2, region, shoelace};

use super::{closed_loop, gap_tolerance, object_polys};

/// Upper bound on the source objects of one loop that are traced (hostile files).
const MAX_SOURCES: usize = 4096;
/// Upper bound on new associative hatches checked against their objects in one command (bulk
/// paste); the ones beyond it stop being associative.
pub(crate) const MAX_NEW_CHECKED: usize = 1000;

/// The xdata application that keeps, one name per group 1000, the layers whose block parts an
/// associative hatch was traced without. Strings rather than layer names (group 1003): a layer may
/// be purged while the hatch still names it.
const FROZEN_APP: &str = "CADCRAFT_HATCH_FROZEN";
/// The most that record may take, in bytes. An entity's xdata is limited to 16K, all applications
/// together, and Bind makes the names a little longer. A rename or a Bind that would take the
/// record past it unlinks the hatch ([`rename_traced_layers`]).
const MAX_FROZEN_BYTES: usize = 12 * 1024;
/// What an entity's xdata may take in all, in bytes, the record and other applications' data
/// together.
const MAX_ENTITY_XDATA_BYTES: usize = 16 * 1024;

/// The layers whose block parts the hatch `e` was traced without.
pub(crate) fn traced_without(e: &Entity) -> Vec<String> {
    xdata_of(&e.common.xdata, FROZEN_APP).unwrap_or_default().iter().filter(|t| t.code == 1000).map(|t| t.value.clone()).collect()
}

fn record_groups(layers: &[String]) -> Vec<RawTag> {
    layers.iter().map(|l| RawTag { code: 1000, value: l.clone() }).collect()
}

fn set_traced_without(e: &mut Entity, layers: &[String]) {
    set_xdata_app(&mut e.common.xdata, FROZEN_APP, Some(&record_groups(layers)));
}

/// Whether giving `e` the xdata `after` would change the record of a hatch. The hatch is traced by
/// it, so a command that sets raw xdata may give a hatch its record back as it is, and no more.
pub(crate) fn changes_record(e: &Entity, after: &[RawTag]) -> bool {
    fn record(xdata: &[RawTag]) -> Vec<&RawTag> {
        xdata_apps(xdata).into_iter().filter(|(app, _)| app.eq_ignore_ascii_case(FROZEN_APP)).flat_map(|(_, groups)| groups).collect()
    }
    matches!(e.kind, EntityKind::Hatch(_)) && record(&e.common.xdata) != record(after)
}

/// What the xdata of `e` takes besides the record, in bytes: other applications' data, which the
/// record is written beside and which counts against the same limit (each group costs its string
/// and 4 bytes).
fn other_xdata_bytes(e: &Entity) -> usize {
    let mut rest = e.common.xdata.clone();
    set_xdata_app(&mut rest, FROZEN_APP, None);
    rest.iter().map(|t| t.value.len() + 4).sum()
}

/// Whether the record of `layers` can be written to an entity whose other xdata takes `others`
/// bytes ([`other_xdata_bytes`]): within [`MAX_FROZEN_BYTES`], with the other data within
/// [`MAX_ENTITY_XDATA_BYTES`] together, and made of strings a file may hold. No layers, no record.
fn fits_record(layers: &[String], others: usize) -> bool {
    if layers.is_empty() {
        return true;
    }
    let record: usize = layers.iter().map(|l| l.len() + 4).sum();
    record <= MAX_FROZEN_BYTES
        && record.saturating_add(FROZEN_APP.len() + 4).saturating_add(others) <= MAX_ENTITY_XDATA_BYTES
        && check_xdata_groups(&record_groups(layers)).is_ok()
}

/// Point every hatch traced without a layer at its new name: `renames` holds the new names by
/// lower-case old name. A record the new names make too long to write is not written: the hatch
/// keeps its shape and loses its link. Returns the messages to show.
pub(crate) fn rename_traced_layers(d: &mut Drawing, renames: &HashMap<String, String>) -> Vec<String> {
    let mut notes = Vec::new();
    if renames.is_empty() {
        return notes;
    }
    // The hatch, the layers it is traced without now, whether it still had its link and whether the
    // record with the new names fits beside the entity's other xdata.
    let renamed = |e: &Entity| {
        let EntityKind::Hatch(h) = &e.kind else { return None };
        let mut layers = traced_without(e);
        let mut any = false;
        for l in &mut layers {
            if let Some(new) = renames.get(&l.to_ascii_lowercase()) {
                l.clone_from(new);
                any = true;
            }
        }
        any.then(|| {
            let fits = fits_record(&layers, other_xdata_bytes(e));
            (e.handle, layers, h.associative, fits)
        })
    };
    let write = |e: &mut Entity, layers: &[String], fits: bool| match &mut e.kind {
        EntityKind::Hatch(h) if !fits => detach(h),
        _ => set_traced_without(e, layers),
    };
    let mut check = |handle: Handle, linked: bool, fits: bool| {
        if linked && !fits {
            notes.push(unlinked(handle, "has parts on layers whose names no longer fit in its saved data"));
        }
    };
    for store in std::iter::once(&mut d.model).chain(d.layouts.iter_mut().map(|l| &mut l.entities)) {
        for (h, layers, linked, fits) in store.iter().filter_map(|e| renamed(e)).collect::<Vec<_>>() {
            check(h, linked, fits);
            store.modify(h, |e| write(e, &layers, fits));
        }
    }
    for block in d.blocks.values_mut() {
        let found: Vec<_> = block.entities.iter().filter_map(|e| renamed(e)).collect();
        for (h, layers, linked, fits) in found {
            check(h, linked, fits);
            Arc::make_mut(block).entities.modify(h, |e| write(e, &layers, fits));
        }
    }
    notes
}

/// After the layers `merged` (lower case) took in others: check that the hatches traced without
/// one of them still come out as they are, since parts they do use may be on it. One that doesn't is
/// traced with the whole objects when that gives its loops, or loses its link. Returns the messages
/// to show.
pub(crate) fn recheck_traced(d: &mut Drawing, merged: &HashSet<String>) -> Vec<String> {
    let mut found = Vec::new();
    for e in std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).flat_map(|s| s.iter()) {
        let EntityKind::Hatch(h) = &e.kind else { continue };
        let kept = traced_without(e);
        if !h.associative || !kept.iter().any(|l| merged.contains(&l.to_ascii_lowercase())) {
            continue;
        }
        let way = traced_layers(d, &sourced(h), &[&kept, &[]]).map(<[String]>::to_vec);
        if way.as_ref() != Some(&kept) {
            found.push((e.handle, way));
        }
    }
    let mut notes = Vec::new();
    for (handle, way) in found {
        if way.is_none() {
            notes.push(unlinked(handle, "is on a layer it was traced without"));
        }
        let _ = d.modify_entity(handle, |e| match (&way, &mut e.kind) {
            (Some(layers), _) => set_traced_without(e, layers),
            (None, EntityKind::Hatch(h)) => detach(h),
            _ => {}
        });
    }
    notes
}

/// The message for a hatch that loses its link: `why` says what its boundary did.
fn unlinked(handle: Handle, why: &str) -> String {
    format!("Hatch {}: its boundary {why}; the hatch is no longer associative.", handle.hex())
}

/// The layers of `frozen` that parts of the blocks `h` was traced from are on, nested ones included.
fn hidden_layers(d: &Drawing, h: &Hatch, frozen: &[String]) -> Vec<String> {
    let mut left: HashMap<String, &String> = frozen.iter().map(|l| (l.to_ascii_lowercase(), l)).collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let block_of = |e: &Entity| if let EntityKind::Insert(i) = &e.kind { Some(i.block.to_ascii_lowercase()) } else { None };
    let mut blocks: Vec<String> = h.loops.iter().flat_map(|l| &l.sources).filter_map(|s| d.entity(*s).and_then(|e| block_of(e))).collect();
    while let Some(name) = blocks.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        for e in d.block(&name).into_iter().flat_map(|b| b.entities.iter()) {
            out.extend(left.remove(&e.common.layer.to_ascii_lowercase()).cloned());
            blocks.extend(block_of(e));
        }
    }
    out
}

/// How a loop came out of its objects.
enum Refill {
    Loop(Vec<PolyVertex>),
    /// Every object of the loop was erased.
    Erased,
    /// The objects no longer enclose an area.
    Open,
}

/// How [`refill`] traces a loop.
#[derive(Clone, Copy, Default)]
struct Trace<'a> {
    /// The command's own transform, which carries the point the loop is found around.
    transform: Option<&'a cadcraft_geom::Mat3>,
    /// The layers whose block parts are left out: those frozen in the viewport the hatch was made
    /// in ([`traced_without`]), so it follows its objects the same way in every viewport.
    frozen: &'a [String],
}

/// What a pass over the hatches knows about the command besides the drawings.
#[derive(Clone, Copy, Default)]
struct Pass<'a> {
    scale: Option<&'a crate::assoc::HatchScaleXY>,
    /// The layers frozen in the active viewport ([`crate::Session::viewport_frozen`]).
    frozen: &'a [String],
    /// The drawing before and after each SCALE XY of the LISP routine that ended.
    scaled: &'a [(Arc<Drawing>, Arc<Drawing>)],
}

fn changed(before: &Drawing, after: &Drawing, h: Handle) -> bool {
    match (before.entity(h), after.entity(h)) {
        (Some(x), Some(y)) => !Arc::ptr_eq(x, y) && x.kind != y.kind,
        (Some(_), None) => true,
        _ => false,
    }
}

/// A boundary object that is still there (hatches never are boundaries).
fn exists(d: &Drawing, h: Handle) -> bool {
    d.entity(h).is_some_and(|e| !matches!(e.kind, EntityKind::Hatch(_)))
}

/// The box around `hs`, without the parts of blocks on the layers `frozen` in the viewport.
fn bounds_of(d: &Drawing, hs: &[Handle], frozen: &[String]) -> Bounds2 {
    let mut view = ViewportBounds::new(frozen);
    hs.iter().filter_map(|h| d.entity(*h)).fold(Bounds2::EMPTY, |b, e| b.union(&view.entity_bounds(d, e)))
}

/// `p` moved from where it sat in `from` to the same place in `to` (per axis, so a move, a
/// scale or a stretch of the objects carries a point inside the loop along).
fn map_point(p: Vec2, from: &Bounds2, to: &Bounds2) -> Vec2 {
    let axis = |v: f64, a0: f64, a1: f64, b0: f64, b1: f64| {
        let w = a1 - a0;
        if w.abs() > 1e-12 && (b1 - b0).is_finite() { b0 + (v - a0) / w * (b1 - b0) } else { v + (b0 - a0) }
    };
    Vec2::new(axis(p.x, from.min.x, from.max.x, to.min.x, to.max.x), axis(p.y, from.min.y, from.max.y, to.min.y, to.max.y))
}

fn outline_of(vs: &[PolyVertex], tol: f64) -> Vec<Vec2> {
    Polyline { vertices: vs.to_vec(), closed: true }.tessellate(tol)
}

/// Trace a copied loop before remapping the handles. A circular
/// bulge cannot describe the affine image of a circular arc. `frozen`: the layers whose block parts
/// the hatch was traced without.
pub(crate) fn retrace_copy(before: &Drawing, after: &Drawing, l: &mut HatchLoop, m: &cadcraft_geom::Mat3, frozen: &[String]) -> bool {
    if l.open {
        l.transform_open(m);
        return true;
    }
    let Refill::Loop(vertices) = refill(before, after, l, None, false, &mut HashSet::new(), Trace { transform: Some(m), frozen }) else {
        return false;
    };
    (l.vertices, l.open) = (vertices, false);
    true
}

/// The loop traced again from its objects in `after`; `before` places the point the loop is
/// found around (the drawing the loop's vertices belong to).
fn refill(
    before: &Drawing,
    after: &Drawing,
    l: &HatchLoop,
    prev_l: Option<&HatchLoop>,
    hatch_changed: bool,
    used: &mut HashSet<(Handle, usize)>,
    trace: Trace,
) -> Refill {
    let mut live: Vec<Handle> = l.sources.iter().copied().filter(|h| exists(after, *h)).take(MAX_SOURCES).collect();
    if live.is_empty() {
        return Refill::Erased;
    }
    // A region's outline is all its loops at once, which never traces as one island, and a point
    // inside its outer loop can be in a hole. A loop of one region, or an island of regions
    // alone, is the region loop it was; an island that is also another object's loop follows
    // that object.
    let is_region = |h: &Handle| after.entity(*h).is_some_and(|e| matches!(e.kind, EntityKind::Region(_)));
    if live.iter().all(is_region) && (!l.outer || live.len() == 1) {
        return region_loop(before, after, &live, l, prev_l, hatch_changed, used);
    }
    if !l.outer {
        live.retain(|h| !is_region(h));
    }
    if let [h] = live.as_slice()
        && let Some(vs) = after.entity(*h).and_then(|e| closed_loop(after, e))
    {
        return Refill::Loop(vs);
    }
    let nb = bounds_of(after, &live, trace.frozen);
    if nb.is_empty() {
        return Refill::Open;
    }
    let tol = super::outline_tol(nb);
    let mut polys: Vec<Vec<Vec2>> = Vec::new();
    let mut pieces = Vec::new();
    let mut view = ViewportBounds::new(trace.frozen);
    for e in live.iter().filter_map(|h| after.entity(*h)) {
        let ps = object_polys(after, e, &mut view, tol, nb);
        pieces.extend(super::arcs::pieces_of(e, ps.len()));
        polys.extend(ps);
    }
    let snap = ((nb.width() + nb.height()) * 1e-9).max(1e-9);
    let polys = region::snap_ends(&polys, tol, snap);
    let gap = gap_tolerance(after);
    let found = if l.outer {
        // The face around a point inside the old loop, carried along with the objects.
        let ob = if hatch_changed && prev_l.is_none() { nb } else { bounds_of(before, &live, trace.frozen) };
        let ob = if ob.is_empty() { nb } else { ob };
        let ref_l = prev_l.unwrap_or(l);
        let old = outline_of(&ref_l.vertices, (ob.width() + ob.height()).max(1e-9) / 20000.0);
        region::interior_point(&old)
            .and_then(|q| region::enclosing_loop_edges_gap(&polys, trace.transform.map_or_else(|| map_point(q, &ob, &nb), |m| m.apply(q)), snap, gap))
            .or_else(|| region::outline_edges(&polys, snap, gap))
    } else {
        region::outline_edges(&polys, snap, gap)
    };
    match found {
        // Traced again from flattened curves: circular runs become arcs again (#1167).
        Some((pts, edges)) => Refill::Loop(super::arcs::with_arcs(&pts, &edges, &pieces, tol)),
        None => Refill::Open,
    }
}

fn region_of(d: &Drawing, h: Handle) -> Option<&cadcraft_doc::Region> {
    match d.entity(h).map(|e| &e.kind) {
        Some(EntityKind::Region(r)) => Some(r),
        _ => None,
    }
}

fn best_shape_match(
    d: &Drawing,
    hs: &[Handle],
    target: &[PolyVertex],
    outer: bool,
    used: &HashSet<(Handle, usize)>,
    filter: impl Fn(Handle, &cadcraft_doc::Region) -> bool,
) -> Option<(Handle, usize)> {
    let mut best: Option<(f64, bool, Handle, usize)> = None;
    for &h in hs {
        let Some(r) = region_of(d, h).filter(|r| filter(h, r)) else { continue };
        for (i, rl) in r.loops.iter().enumerate() {
            if used.contains(&(h, i)) {
                continue;
            }
            let Some(err) = shape_error(&rl.vertices, target) else { continue };
            let role_diff = rl.outer != outer;
            if best.is_none_or(|(be, br, ..)| err.total_cmp(&be).then_with(|| role_diff.cmp(&br)).is_lt()) {
                best = Some((err, role_diff, h, i));
            }
        }
    }
    best.map(|(_, _, h, i)| (h, i))
}

/// The loop of the regions `hs` in `after` matching `l` (or `prev_l` before the command),
/// without assigning two loops of the same hatch to the same region loop.
fn region_loop(
    before: &Drawing,
    after: &Drawing,
    hs: &[Handle],
    l: &HatchLoop,
    prev_l: Option<&HatchLoop>,
    hatch_changed: bool,
    used: &mut HashSet<(Handle, usize)>,
) -> Refill {
    // When the hatch itself changed in the same command (or is a new hatch), match `l` directly
    // against the region in `after` first so a shared move/rotate doesn't double-map bounds.
    if (hatch_changed || std::ptr::eq(before, after))
        && let Some((h, i)) = best_shape_match(after, hs, &l.vertices, l.outer, used, |_, _| true)
        && let Some(rl) = region_of(after, h).and_then(|r| r.loops.get(i))
    {
        used.insert((h, i));
        return Refill::Loop(rl.vertices.clone());
    }
    let ref_l = prev_l.unwrap_or(l);
    // A transform keeps a region's loops in order: the loop that was `ref_l` is the same loop
    // index now, wherever it went (a half turn swaps where the outer loop and a hole sit by bounds).
    if let Some((h, i)) =
        best_shape_match(before, hs, &ref_l.vertices, l.outer, used, |h, r0| region_of(after, h).is_some_and(|r1| r0.loops.len() == r1.loops.len()))
        && let Some(rl) = region_of(after, h).and_then(|r| r.loops.get(i))
    {
        used.insert((h, i));
        return Refill::Loop(rl.vertices.clone());
    }
    // If the loop count changed (e.g. UNION/SUBTRACT), surviving loops may still sit at the same
    // shape in `after`.
    if let Some((h, i)) = best_shape_match(after, hs, &ref_l.vertices, l.outer, used, |_, _| true)
        && let Some(rl) = region_of(after, h).and_then(|r| r.loops.get(i))
    {
        used.insert((h, i));
        return Refill::Loop(rl.vertices.clone());
    }
    let nb = bounds_of(after, hs, &[]);
    let ob = if hatch_changed && prev_l.is_none() { nb } else { bounds_of(before, hs, &[]) };
    let ob = if ob.is_empty() { nb } else { ob };
    let tol = super::outline_tol(nb);
    let old = Bounds2::from_points(outline_of(&ref_l.vertices, tol));
    if nb.is_empty() || old.is_empty() {
        return if l.outer { Refill::Open } else { Refill::Erased };
    }
    let (lo, hi) = (map_point(old.min, &ob, &nb), map_point(old.max, &ob, &nb));
    let mapped_size = (hi.x - lo.x).abs() + (hi.y - lo.y).abs();
    let max_off = 1e-3 * (1.0 + mapped_size);
    let best = hs
        .iter()
        .filter_map(|&h| region_of(after, h).map(|r| (h, r)))
        .flat_map(|(h, r)| r.loops.iter().enumerate().map(move |(i, rl)| (h, i, rl)))
        .filter(|(h, i, rl)| rl.outer == l.outer && !used.contains(&(*h, *i)))
        .filter_map(|(h, i, rl)| {
            let b = Bounds2::from_points(outline_of(&rl.vertices, tol));
            let off = b.min.dist(lo) + b.max.dist(hi);
            (!b.is_empty() && off.is_finite() && off <= max_off).then_some((off, h, i, rl))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match best {
        Some((_, h, i, rl)) => {
            used.insert((h, i));
            Refill::Loop(rl.vertices.clone())
        }
        None => {
            if l.outer {
                Refill::Open
            } else {
                Refill::Erased
            }
        }
    }
}

/// How closely two loops match in extents and area (`None` when outside `same_shape` tolerance).
fn shape_error(a: &[PolyVertex], b: &[PolyVertex]) -> Option<f64> {
    let pa = outline_of(a, 1e-3);
    let pb = outline_of(b, 1e-3);
    let (ba, bb) = (Bounds2::from_points(pa.iter().copied()), Bounds2::from_points(pb.iter().copied()));
    if ba.is_empty() || bb.is_empty() {
        return None;
    }
    let size = ba.width() + ba.height();
    let eps = 1e-4 * (1.0 + size);
    let dmin = ba.min.dist(bb.min);
    let dmax = ba.max.dist(bb.max);
    let da = (shoelace(&pa).abs() - shoelace(&pb).abs()).abs();
    if dmin <= eps && dmax <= eps && da <= eps * (1.0 + size) {
        let err = dmin + dmax + da / (1.0 + size);
        err.is_finite().then_some(err)
    } else {
        None
    }
}

/// Two loops cover the same area (same extents and area, within a small tolerance).
pub(super) fn same_shape(a: &[PolyVertex], b: &[PolyVertex]) -> bool {
    shape_error(a, b).is_some()
}

pub(crate) fn detach(h: &mut Hatch) {
    h.associative = false;
    h.loops.iter_mut().for_each(|l| l.sources.clear());
    h.open_loops.iter_mut().for_each(|l| l.sources.clear());
}

/// [`Hatch::relink_open_paths`] for every hatch of `st`, all of it copied from elsewhere.
pub(crate) fn relink_open_paths(st: &mut EntityStore, copies: &HashMap<Handle, Handle>) {
    let hatches: Vec<Handle> = st.iter().filter(|e| matches!(&e.kind, EntityKind::Hatch(h) if !h.open_loops.is_empty())).map(|e| e.handle).collect();
    for h in hatches {
        st.modify(h, |e| {
            if let EntityKind::Hatch(h) = &mut e.kind {
                h.relink_open_paths(copies);
            }
        });
    }
}

/// Loops of `h` that aren't loops of `prev` (a hatch split by HATCHEDIT, or one that lost an
/// island, keeps the rest unchanged).
fn reshaped(prev: &Hatch, h: &Hatch) -> bool {
    if prev.loops.len() == h.loops.len() {
        return prev.loops.iter().zip(&h.loops).any(|(a, b)| a.vertices != b.vertices);
    }
    if prev.loops.len().saturating_mul(h.loops.len()) > 4_000_000 {
        return true;
    }
    h.loops.iter().any(|l| !prev.loops.iter().any(|q| q.vertices == l.vertices))
}

/// The first of `ways`, each the layers whose block parts are left out, that gives all of `loops`
/// (outer ones first) as they are; `None` when no single one does.
fn traced_layers<'a>(after: &Drawing, loops: &[&HatchLoop], ways: &[&'a [String]]) -> Option<&'a [String]> {
    let fits = |l: &HatchLoop, frozen: &[String], used: &mut HashSet<(Handle, usize)>| matches!(refill(after, after, l, None, true, used, Trace { transform: None, frozen }), Refill::Loop(vs) if same_shape(&vs, &l.vertices));
    ways.iter().enumerate().find_map(|(i, way)| {
        let mut used = HashSet::new();
        (!ways.iter().take(i).any(|w| w == way) && loops.iter().all(|l| fits(l, way, &mut used))).then_some(*way)
    })
}

/// HATCHEDIT may add or remove whole loops without moving the ones it kept. New associative
/// loops must still match their source objects; a hatch moved on its own must not keep its link.
/// The layers the hatch is traced without after the edit, or an error when it loses its link, with
/// what to tell the user when the loops alone don't show why.
fn valid_loop_edit<'a>(
    prev: &Hatch,
    h: &Hatch,
    after: &Drawing,
    kept: &'a [String],
    frozen: &'a [String],
) -> Result<&'a [String], Option<&'static str>> {
    if prev.loops.len().saturating_mul(h.loops.len()) > 4_000_000 {
        return Err(None);
    }
    let new: Vec<&HatchLoop> = outer_first(h).into_iter().filter(|l| !prev.loops.iter().any(|old| old.vertices == l.vertices)).collect();
    if new.iter().any(|l| l.sources.is_empty()) {
        return Err(None);
    }
    if traced_layers(after, &new, &[kept]).is_some() {
        return Ok(kept);
    }
    // The loops it kept are traced the new way from now on, so they have to come out as they are.
    let ways: [&[String]; 2] = [&[], frozen];
    traced_layers(after, &sourced(h), &ways)
        .ok_or_else(|| traced_layers(after, &new, &ways).filter(|_| new.len() < h.loops.len()).map(|_| "is not drawn the same way for all its areas"))
}

/// The loops of `h` that are tied to objects, outer ones first.
fn sourced(h: &Hatch) -> Vec<&HatchLoop> {
    outer_first(h).into_iter().filter(|l| !l.sources.is_empty()).collect()
}

fn outer_first(h: &Hatch) -> Vec<&HatchLoop> {
    let mut loops: Vec<&HatchLoop> = h.loops.iter().collect();
    loops.sort_by_key(|l| !l.outer);
    loops
}

/// What a command leaves of one associative hatch.
struct Followed {
    hatch: Hatch,
    /// The layers it is now traced without, when that changed.
    frozen: Option<Vec<String>>,
    note: Option<String>,
}

impl Followed {
    fn new(hatch: Hatch) -> Self {
        Followed { hatch, frozen: None, note: None }
    }
}

/// What happens to one associative hatch after a command; `None` when nothing changes.
fn follow(before: &Drawing, after: &Drawing, handle: Handle, h: &Hatch, erased_source: bool, checked: &mut usize, pass: Pass) -> Option<Followed> {
    let prev = match before.entity(handle).map(|e| &e.kind) {
        Some(EntityKind::Hatch(p)) => Some(p),
        _ => None,
    };
    // A boundary created and erased within one Lisp routine is absent from both snapshots.
    let touched = erased_source || h.loops.iter().flat_map(|l| &l.sources).any(|s| changed(before, after, *s));
    let mut nh = h.clone();
    let kept = after.entity(handle).map(|e| traced_without(e)).unwrap_or_default();
    // The link stays; the layers it is traced without go with the hatch when they are others now.
    let linked = |way: &[String]| {
        let frozen = if way == kept { return None } else { hidden_layers(after, h, way) };
        if !fits_record(&frozen, after.entity(handle).map_or(0, |e| other_xdata_bytes(e))) {
            let mut alone = h.clone();
            detach(&mut alone);
            return Some(Followed { note: Some(unlinked(handle, "has parts on too many frozen layers")), ..Followed::new(alone) });
        }
        (frozen != kept).then(|| Followed { frozen: Some(frozen), ..Followed::new(h.clone()) })
    };
    if !touched {
        if let (Some(x), Some(y)) = (before.entity(handle), after.entity(handle))
            && Arc::ptr_eq(x, y)
        {
            return None;
        }
        match prev {
            // Moved or reshaped on its own: no longer tied to the boundary.
            Some(p) if reshaped(p, h) => {
                let why = match valid_loop_edit(p, h, after, &kept, pass.frozen) {
                    Ok(way) => return linked(way),
                    Err(why) => why,
                };
                detach(&mut nh);
                return Some(Followed { note: why.map(|why| unlinked(handle, why)), ..Followed::new(nh) });
            }
            Some(_) => return None,
            None => {
                // A new hatch (a copy, a paste, an exploded block) keeps its link only when its
                // loops are where its objects are.
                *checked += 1;
                if *checked <= MAX_NEW_CHECKED
                    && let Some(way) = traced_layers(after, &sourced(h), &[&kept, &[], pass.frozen])
                {
                    return linked(way);
                }
                detach(&mut nh);
                return Some(Followed::new(nh));
            }
        }
    }
    // Use the exact transform only where the constraint pass kept the scaled geometry.
    let matrix_for = |l: &HatchLoop| {
        pass.scale
            .filter(|scale| {
                prev.is_some()
                    && !l.sources.is_empty()
                    && l.sources.iter().all(|src| scale.sources.get(src).is_some_and(|kind| after.entity(*src).is_some_and(|e| &e.kind == kind)))
            })
            .map(|scale| &scale.matrix)
    };
    let hatch_changed = prev.is_some_and(|p| reshaped(p, h));
    let mut order: Vec<usize> = (0..h.loops.len()).collect();
    order.sort_by_key(|&i| !h.loops[i].outer);
    let mut used = HashSet::new();
    let mut out: Vec<Option<HatchLoop>> = vec![None; h.loops.len()];
    for i in order {
        let Some(l) = h.loops.get(i) else { continue };
        if l.sources.is_empty() {
            out[i] = Some(l.clone());
            continue;
        }
        let from = if prev.is_some() { before } else { after };
        let prev_l = prev.filter(|p| p.loops.len() == h.loops.len()).and_then(|p| p.loops.get(i));
        // A path stored as open that only moved or was scaled with its objects isn't traced again.
        if l.open && !erased_source {
            if let Some(m) = matrix_for(l) {
                let mut moved = l.clone();
                moved.transform_open(m);
                out[i] = Some(moved);
                continue;
            }
            if prev_l.is_some_and(|p| path_linked(before, after, Some(&p.as_path()), false, &l.as_path())) {
                out[i] = Some(l.clone());
                continue;
            }
        }
        match refill(from, after, l, prev_l, hatch_changed, &mut used, Trace { transform: matrix_for(l), frozen: &kept }) {
            Refill::Loop(vertices) => {
                let sources = l.sources.iter().copied().filter(|s| exists(after, *s)).take(MAX_SOURCES).collect();
                // Traced from a closed boundary, with no repeated point to close it: stored closed.
                out[i] = Some(HatchLoop { vertices, outer: l.outer, boundary_flags: l.boundary_flags, open: false, sources });
            }
            // An erased island: the hatch fills its area.
            Refill::Erased if !l.outer => {}
            r @ (Refill::Erased | Refill::Open) => {
                detach(&mut nh);
                let why = if matches!(r, Refill::Erased) { "was erased" } else { "no longer encloses an area" };
                return Some(Followed { note: Some(unlinked(handle, why)), ..Followed::new(nh) });
            }
        }
    }
    let loops: Vec<HatchLoop> = out.into_iter().flatten().collect();
    if !loops.iter().any(|l| l.outer) && h.loops.iter().any(|l| l.outer) {
        detach(&mut nh);
        return Some(Followed::new(nh));
    }
    if !h.loops.is_empty()
        && h.loops.iter().all(|l| matrix_for(l).is_some())
        && let Some(scale) = pass.scale
    {
        nh.origin = scale.matrix.apply(nh.origin);
    }
    nh.loops = loops;
    (nh != *h).then(|| Followed::new(nh))
}

/// Whether the path `l`, that isn't closed, still comes from its objects. It is never traced again,
/// so it does only while neither changed, or both were moved, turned, mirrored or scaled together.
/// `prev`: the path before the change; `None` for a new hatch, whose path keeps new objects only (a
/// copy's are the first one's).
fn path_linked(before: &Drawing, after: &Drawing, prev: Option<&HatchOpenLoop>, new_hatch: bool, l: &HatchOpenLoop) -> bool {
    if new_hatch {
        return l.sources.iter().all(|s| exists(after, *s) && !exists(before, *s));
    }
    let Some(prev) = prev else { return false };
    l.moves_from(prev).iter().any(|m| {
        l.sources.iter().all(|s| match (before.entity(*s), after.entity(*s)) {
            (Some(a), Some(b)) => (*m == cadcraft_geom::Mat3::IDENTITY && Arc::ptr_eq(a, b)) || a.kind.is_moved(&b.kind, m),
            // Missing from the file already: left as it was read.
            (None, None) => true,
            _ => false,
        })
    })
}

/// The paths of `h`, that aren't closed, SCALE XY takes along: those whose objects were all scaled
/// and, of the paths with no objects, those of a hatch whose closed loops all follow scaled objects.
fn scaled_paths(after: &Drawing, h: &Hatch, scale: &crate::assoc::HatchScaleXY) -> HashSet<usize> {
    let all = |sources: &[Handle]| {
        !sources.is_empty() && sources.iter().all(|s| scale.sources.get(s).is_some_and(|k| after.entity(*s).is_some_and(|e| &e.kind == k)))
    };
    let whole = !h.open_loops.is_empty() && !h.loops.is_empty() && h.loops.iter().all(|l| all(&l.sources));
    let fits = |l: &HatchOpenLoop| l.edges.iter().flatten().all(|v| scale.matrix.apply(v.p).is_finite());
    let goes = |l: &HatchOpenLoop| if l.sources.is_empty() { whole } else { all(&l.sources) };
    h.open_loops.iter().enumerate().filter(|(_, l)| goes(l) && fits(l)).map(|(i, _)| i).collect()
}

/// Scale the paths of `h` that SCALE XY takes along (see `scaled_paths`), end the links of those that
/// no longer come from their objects (see `path_linked`), and of the hatch when none is left.
/// `erased`: the objects a LISP routine erased, when one ran. A SCALE XY it ran has ended the links
/// it breaks already, so a path is compared up to each one and on from it. Returns the changed hatch.
fn update_paths(
    before: &Drawing,
    after: &Drawing,
    handle: Handle,
    h: &Hatch,
    erased: Option<&dyn Fn(Handle) -> bool>,
    pass: Pass,
) -> Option<Hatch> {
    let was = before.entity(handle);
    let scale = pass.scale.filter(|_| was.is_some());
    let scaled = scale.map(|scale| scaled_paths(after, h, scale)).unwrap_or_default();
    if scaled.is_empty() && h.open_loops.iter().all(|l| l.sources.is_empty()) {
        return None;
    }
    let prev = match was.map(|e| &e.kind) {
        Some(EntityKind::Hatch(p)) => Some(p),
        _ => None,
    };
    let path = |d: &Drawing, i: usize| match d.entity(handle).map(|e| &e.kind) {
        Some(EntityKind::Hatch(h)) => h.open_loops.get(i).cloned(),
        _ => None,
    };
    let same = |from: &Drawing, to: &Drawing, i: usize| path(to, i).is_some_and(|l| path_linked(from, to, path(from, i).as_ref(), false, &l));
    let between_scales = |i: usize| {
        let starts = std::iter::once(before).chain(pass.scaled.iter().map(|(_, a)| &**a));
        let ends = pass.scaled.iter().map(|(b, _)| &**b).chain([after]);
        starts.zip(ends).all(|(from, to)| same(from, to, i))
    };
    let linked = |i: usize, l: &HatchOpenLoop| match erased {
        // A hatch the routine made has nothing to compare with.
        Some(erased) => {
            !l.sources.iter().any(|s| erased(*s) && !exists(after, *s))
                && (prev.is_none_or(|p| path_linked(before, after, p.open_loops.get(i), false, l)) || between_scales(i))
        }
        None => path_linked(before, after, prev.and_then(|p| p.open_loops.get(i)), prev.is_none(), l) || (prev.is_some() && between_scales(i)),
    };
    let stale: Vec<usize> = h
        .open_loops
        .iter()
        .enumerate()
        .filter(|(i, l)| !l.sources.is_empty() && !scaled.contains(i) && !linked(*i, l))
        .map(|(i, _)| i)
        .collect();
    if stale.is_empty() && scaled.is_empty() {
        return None;
    }
    let mut nh = h.clone();
    if let Some(scale) = scale {
        for (_, l) in nh.open_loops.iter_mut().enumerate().filter(|(i, _)| scaled.contains(i)) {
            l.transform(&scale.matrix);
        }
        // With closed loops, `follow` decides it from them.
        if h.loops.is_empty() && scaled.len() == h.open_loops.len() {
            nh.origin = scale.matrix.apply(nh.origin);
        }
    }
    for i in stale {
        if let Some(l) = nh.open_loops.get_mut(i) {
            l.sources.clear();
        }
    }
    let left = nh.loops.iter().map(|l| &l.sources).chain(nh.open_loops.iter().map(|l| &l.sources)).any(|s| !s.is_empty());
    if !left {
        detach(&mut nh);
    }
    Some(nh)
}

/// After a change: fill every associative hatch whose boundary objects changed again, and
/// unlink hatches that no longer follow their boundary. `frozen`: the layers frozen in the active
/// viewport, whose block parts a new loop may have been traced without. `scale`: the SCALE XY that
/// made the change; `scaled`: as in [`refill_erased_boundaries`], when it was a LISP routine. Returns
/// the messages to show.
pub(crate) fn refill_associative(
    after: &mut Arc<Drawing>,
    before: &Drawing,
    scale: Option<&crate::assoc::HatchScaleXY>,
    scaled: &[(Arc<Drawing>, Arc<Drawing>)],
    frozen: &[String],
) -> Vec<String> {
    update_hatches(after, before, None, Pass { scale, frozen, scaled })
}

/// A LISP routine may use `entdel` or `entmod` without starting a command. At the end of the
/// routine, refresh only hatches that still have an erased source, and end the links of the paths
/// that aren't closed when their objects changed. A source brought back by `entdel` or Undo is live.
/// `scaled`: the drawing before and after each SCALE XY the routine ran.
pub fn refill_erased_boundaries(
    after: &mut Arc<Drawing>,
    before: &Drawing,
    erased: impl Fn(Handle) -> bool,
    scaled: &[(Arc<Drawing>, Arc<Drawing>)],
) -> Vec<String> {
    update_hatches(after, before, Some(&erased), Pass { scaled, ..Pass::default() })
}

fn update_hatches(after: &mut Arc<Drawing>, before: &Drawing, erased: Option<&dyn Fn(Handle) -> bool>, pass: Pass) -> Vec<String> {
    let mut changes: Vec<(Handle, Followed)> = Vec::new();
    let mut notes = Vec::new();
    {
        let d: &Drawing = after;
        let mut checked = 0;
        for store in std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)) {
            for e in store.iter() {
                let EntityKind::Hatch(h) = &e.kind else { continue };
                if !h.associative {
                    continue;
                }
                let updated = update_paths(before, d, e.handle, h, erased, pass);
                let h = updated.as_ref().unwrap_or(h);
                if !h.associative || h.loops.iter().all(|l| l.sources.is_empty()) {
                    changes.extend(updated.map(|nh| (e.handle, Followed::new(nh))));
                    continue;
                }
                let erased_source = erased.is_some_and(|erased| {
                    h.loops.iter().flat_map(|loop_| &loop_.sources).copied().any(|source| erased(source) && !exists(d, source))
                });
                if erased.is_some() && !erased_source {
                    changes.extend(updated.map(|nh| (e.handle, Followed::new(nh))));
                    continue;
                }
                // A hatch on scaled sources compares with the drawing just before the scale, which
                // an edit made at an earlier prompt does not disturb; any other hatch compares
                // with the command's start, so a boundary edited at a prompt still refills it.
                let from: &Drawing = match pass.scale {
                    Some(sc) if h.loops.iter().flat_map(|l| &l.sources).any(|s| sc.sources.contains_key(s)) => &sc.before,
                    _ => before,
                };
                if let Some(mut f) = follow(from, d, e.handle, h, erased_source, &mut checked, pass) {
                    notes.extend(f.note.take());
                    changes.push((e.handle, f));
                } else {
                    changes.extend(updated.map(|nh| (e.handle, Followed::new(nh))));
                }
            }
        }
    }
    if changes.is_empty() {
        return notes;
    }
    let d = Arc::make_mut(after);
    for (h, f) in changes {
        let _ = d.modify_entity(h, |e| {
            e.kind = EntityKind::Hatch(f.hatch);
            if let Some(layers) = &f.frozen {
                set_traced_without(e, layers);
            }
        });
    }
    notes
}
