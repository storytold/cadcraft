//! Associative hatches: a hatch keeps the handles of the objects each loop was made from
//! (`HatchLoop::sources`) and is filled again when a command changes them. [`update`] runs after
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
//!   associative. COPY, MIRROR, ROTATE and SCALE that copy a hatch together with all of its
//!   objects point the copy at the copied objects first ([`remap_sources`]), so it follows them.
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
    Drawing, Entity, EntityKind, Handle, Hatch, HatchLoop, RawTag, ViewportBounds, check_xdata_groups, set_xdata_app, xdata_apps, xdata_of,
};
use cadcraft_geom::{Bounds2, PolyVertex, Polyline, Vec2, region, shoelace};

use super::{closed_loop, gap_tolerance, object_polys};

/// Upper bound on the source objects of one loop that are traced (hostile files).
const MAX_SOURCES: usize = 4096;
/// Upper bound on new associative hatches checked against their objects in one command (bulk
/// paste); the ones beyond it stop being associative, and a message says how many.
pub(crate) const MAX_NEW_CHECKED: usize = 1000;

/// The xdata application that keeps, one name per group 1000, the layers whose block parts an
/// associative hatch was traced without. Strings rather than layer names (group 1003): a layer may
/// be purged while the hatch still names it.
const FROZEN_APP: &str = "CADCRAFT_HATCH_FROZEN";
/// The most that record may take, in bytes. An entity's xdata is limited to 16K, all applications
/// together, and Bind can make the names longer. A layer remap that exceeds this limit unlinks
/// the hatch unless a merge can use a shorter trace record.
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

/// Point each host hatch traced without a renamed layer at its new name.
pub(crate) fn rename_traced_layers(d: &mut Drawing, renames: &HashMap<String, String>) -> Vec<String> {
    reconcile_traced_layers(d, renames, &HashSet::new(), None)
}

/// Remap saved exclusions from lower-case old names, naming each resulting layer once. After a
/// merge, check hatches excluding the target layers (`merged`, lower case) against their boundaries.
/// `moved` holds the objects the merge moved to a target layer, those that the merge gave another
/// layer's graphics included; `None` when the caller doesn't know them. A hatch whose record
/// already named the target, and whose boundary objects (nested block parts too) the merge didn't
/// touch, is left as it is: the merge cannot have changed what it leaves out.
/// Try dropping just the merged names, then the whole list, if the remapped record cannot be saved
/// or no longer gives the same fill. The whole list may also be confirmed in a temporary view with
/// all layers on and thawed. A shorter record has to give the fill in that view: what another layer
/// only hides for now must not change the fill once it shows. If no usable record remains, keep
/// the fill and report the lost link once for each hatch, in a block definition and its open copy
/// too.
pub(crate) fn reconcile_traced_layers(
    d: &mut Drawing,
    renames: &HashMap<String, String>,
    merged: &HashSet<String>,
    moved: Option<&HashSet<Handle>>,
) -> Vec<String> {
    let mut notes = Vec::new();
    if renames.is_empty() && merged.is_empty() {
        return notes;
    }
    let mut shown = None;
    let mut lost = HashSet::new();
    reconcile_spaces(d, renames, merged, moved, &mut shown, (&mut notes, &mut lost));

    // Attached xrefs and their dependent definitions keep their source records. Once bound, a
    // definition's hatches find their sources in that definition, as do the hatches in the model
    // space waiting in the Block Editor. Reuse the two drawing views across affected definitions.
    let blocks: Vec<_> = d
        .blocks
        .iter()
        .filter(|(_, b)| b.xref_path.is_none() && !b.name.contains('|'))
        .filter(|(_, b)| {
            b.entities.iter().any(|e| {
                let EntityKind::Hatch(h) = &e.kind else { return false };
                traced_without(e).iter().any(|l| {
                    let key = l.to_ascii_lowercase();
                    renames.contains_key(&key) || (h.associative && merged.contains(&key))
                })
            })
        })
        .map(|(name, _)| name.clone())
        .collect();
    if blocks.is_empty() {
        return notes;
    }
    let mut view = d.clone();
    view.layouts.clear();
    for name in blocks {
        let Some(block) = d.blocks.get_mut(&name) else { continue };
        view.model = block.entities.clone();
        if let Some(all) = &mut shown {
            all.layouts.clear();
            all.model = view.model.clone();
        }
        if reconcile_spaces(&mut view, renames, merged, moved, &mut shown, (&mut notes, &mut lost)) {
            Arc::make_mut(block).entities = std::mem::take(&mut view.model);
        }
    }
    notes
}

/// Whether the merge moved an object `h` is traced from, or one inside the blocks those objects
/// are references to, nested ones included (`moved`: the handles of the objects it moved).
fn touches_moved(d: &Drawing, h: &Hatch, moved: &HashSet<Handle>) -> bool {
    let block_of = |e: &Entity| if let EntityKind::Insert(i) = &e.kind { Some(i.block.to_ascii_lowercase()) } else { None };
    let mut blocks = Vec::new();
    for s in h.loops.iter().flat_map(|l| &l.sources) {
        if moved.contains(s) {
            return true;
        }
        blocks.extend(d.entity(*s).and_then(|e| block_of(e)));
    }
    let mut seen = HashSet::new();
    while let Some(name) = blocks.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        for e in d.block(&name).into_iter().flat_map(|b| b.entities.iter()) {
            if moved.contains(&e.handle) {
                return true;
            }
            blocks.extend(block_of(e));
        }
    }
    false
}

/// Reconcile model space and the layouts. Returns whether any record or link changed. `report`: the
/// messages, and the hatches already reported, so a hatch that is in two stores (the Block Editor's
/// model space and its saved definition) is reported once.
fn reconcile_spaces(
    d: &mut Drawing,
    renames: &HashMap<String, String>,
    merged: &HashSet<String>,
    moved: Option<&HashSet<Handle>>,
    shown: &mut Option<Drawing>,
    report: (&mut Vec<String>, &mut HashSet<Handle>),
) -> bool {
    let (notes, lost) = report;
    let mut found = Vec::new();
    for (space, store) in std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).enumerate() {
        for e in store.iter() {
            let EntityKind::Hatch(h) = &e.kind else { continue };
            let mut kept = traced_without(e);
            let named = kept.iter().any(|l| merged.contains(&l.to_ascii_lowercase()));
            let mut renamed = false;
            for layer in &mut kept {
                if let Some(new) = renames.get(&layer.to_ascii_lowercase()) {
                    layer.clone_from(new);
                    renamed = true;
                }
            }
            if renamed {
                let mut seen = HashSet::new();
                kept.retain(|l| seen.insert(l.to_ascii_lowercase()));
            }
            // The record already left out the target's parts: the merge changes what is left out
            // only where it moved a part of the boundary.
            let recheck = h.associative
                && kept.iter().any(|l| merged.contains(&l.to_ascii_lowercase()))
                && (!named || moved.is_none_or(|moved| touches_moved(d, h, moved)));
            if !renamed && !recheck {
                continue;
            }
            let others = other_xdata_bytes(e);
            let fits = !renamed || fits_record(&kept, others);
            let way = if recheck {
                let loops = sourced(h);
                let mut shown_fill =
                    |layers: &[String]| traced_layers(shown.get_or_insert_with(|| with_layers_shown(d)), &loops, &[layers]).is_some();
                if fits && (traced_layers(d, &loops, &[&kept]).is_some() || shown_fill(&kept)) {
                    if !renamed {
                        continue;
                    }
                    Some(kept)
                } else {
                    // A shorter record stands in for what the merge changed, so it has to give the
                    // fill with every layer shown too: another layer may only hide parts for now.
                    kept.retain(|l| !merged.contains(&l.to_ascii_lowercase()));
                    if !kept.is_empty() && fits_record(&kept, others) && shown_fill(&kept) { Some(kept) } else { shown_fill(&[]).then(Vec::new) }
                }
            } else {
                fits.then_some(kept)
            };
            if h.associative && way.is_none() && lost.insert(e.handle) {
                let why =
                    if fits { "is on a layer it was traced without" } else { "has parts on layers whose names no longer fit in its saved data" };
                notes.push(unlinked(e.handle, why));
            }
            found.push((space, e.handle, way));
        }
    }
    let changed = !found.is_empty();
    for (space, handle, way) in found {
        let store = if space == 0 { &mut d.model } else { &mut d.layouts[space - 1].entities };
        store.modify(handle, |e| match (&way, &mut e.kind) {
            (Some(layers), _) => set_traced_without(e, layers),
            (None, EntityKind::Hatch(h)) => detach(h),
            _ => {}
        });
    }
    changed
}

/// `d` with every layer on and thawed.
fn with_layers_shown(d: &Drawing) -> Drawing {
    let mut d = d.clone();
    for l in d.layers.iter_mut() {
        l.on = true;
        l.frozen = false;
    }
    d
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
    let Refill::Loop(vertices) = refill(before, after, l, None, false, &mut HashSet::new(), Trace { transform: Some(m), frozen }) else {
        return false;
    };
    l.vertices = vertices;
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

/// Whether tracing a new loop's objects again gives the loop back, as the check of a new hatch
/// does ([`update`]); a loop that doesn't would lose its link at once.
pub(super) fn reproduces(d: &Drawing, l: &HatchLoop) -> bool {
    matches!(refill(d, d, l, None, true, &mut HashSet::new(), Trace::default()), Refill::Loop(vs) if same_shape(&vs, &l.vertices))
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
}

/// Point the loops of a copied hatch at the copies of its objects, when every object of every
/// loop was copied with it (`map`: original handle to copy). A hatch copied with only some of its
/// objects is detached. Returns whether `h` changed; a hatch copied without any of its objects
/// keeps its sources, and [`update`] keeps its link only where those objects still enclose it.
pub(crate) fn remap_sources(h: &mut Hatch, map: &HashMap<Handle, Handle>) -> bool {
    let srcs = || h.loops.iter().flat_map(|l| &l.sources);
    if !h.associative || srcs().next().is_none() || !srcs().any(|s| map.contains_key(s)) {
        return false;
    }
    if !srcs().all(|s| map.contains_key(s)) {
        detach(h);
        return true;
    }
    for l in &mut h.loops {
        for s in &mut l.sources {
            if let Some(&c) = map.get(s) {
                *s = c;
            }
        }
    }
    true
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

/// Whether the loops of `h`, the hatch `e` holds, are where their objects in `d` are.
pub(crate) fn fits_objects(d: &Drawing, e: &Entity, h: &Hatch) -> bool {
    traced_layers(d, &sourced(h), &[&traced_without(e)]).is_some()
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
        match refill(from, after, l, prev_l, hatch_changed, &mut used, Trace { transform: matrix_for(l), frozen: &kept }) {
            Refill::Loop(vertices) => {
                let sources = l.sources.iter().copied().filter(|s| exists(after, *s)).take(MAX_SOURCES).collect();
                out[i] = Some(HatchLoop { vertices, outer: l.outer, boundary_flags: l.boundary_flags, sources });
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

/// After a change: fill every associative hatch whose boundary objects changed again, and
/// unlink hatches that no longer follow their boundary. `frozen`: the layers frozen in the active
/// viewport, whose block parts a new loop may have been traced without. Returns the messages to show.
pub fn update(after: &mut Arc<Drawing>, before: &Drawing, frozen: &[String]) -> Vec<String> {
    update_hatches(after, before, None, Pass { scale: None, frozen })
}

/// A LISP routine may use `entdel` without starting a command. At the end of the routine, refresh
/// only hatches that still have an erased source. A source brought back by `entdel` or Undo is live.
pub fn refill_erased_boundaries(after: &mut Arc<Drawing>, before: &Drawing, erased: impl Fn(Handle) -> bool) -> Vec<String> {
    update_hatches(after, before, Some(&erased), Pass::default())
}

pub(crate) fn refill_scaled(after: &mut Arc<Drawing>, before: &Drawing, scale: &crate::assoc::HatchScaleXY, frozen: &[String]) -> Vec<String> {
    update_hatches(after, before, None, Pass { scale: Some(scale), frozen })
}

fn update_hatches(after: &mut Arc<Drawing>, before: &Drawing, erased: Option<&dyn Fn(Handle) -> bool>, pass: Pass) -> Vec<String> {
    let mut changes: Vec<(Handle, Followed)> = Vec::new();
    let mut notes = Vec::new();
    let mut checked = 0;
    {
        let d: &Drawing = after;
        for store in std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)) {
            for e in store.iter() {
                let EntityKind::Hatch(h) = &e.kind else { continue };
                if !h.associative || h.loops.iter().all(|l| l.sources.is_empty()) {
                    continue;
                }
                let erased_source = erased.is_some_and(|erased| {
                    h.loops.iter().flat_map(|loop_| &loop_.sources).copied().any(|source| erased(source) && !exists(d, source))
                });
                if erased.is_some() && !erased_source {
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
                }
            }
        }
    }
    // The hatches past the limit were not checked, so they were unlinked: say so once.
    if checked > MAX_NEW_CHECKED {
        notes.push(format!(
            "{} new associative hatches past the first {MAX_NEW_CHECKED} in one command are no longer associative.",
            checked - MAX_NEW_CHECKED
        ));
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
