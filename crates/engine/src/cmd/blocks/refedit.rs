//! REFEDIT, REFSET and REFCLOSE: edit a block reference or an xref in place.
//!
//! REFEDIT hides the picked reference and puts the block's objects (all, or the ones named) into
//! the drawing where the reference shows them: the *working set*, ordinary objects that every
//! command edits. The rest of the block stands there as faded copies, and everything else in the
//! drawing is locked ([`crate::cmd::curves::is_locked`], enforced by [`after_command`]) and drawn
//! faded (XFADECTL). Objects drawn while editing join the working set. REFSET adds objects to or
//! removes them from it. REFCLOSE writes the working set back into the block definition, so every
//! reference to the block shows the change, or discards the edit: the block's copies and the
//! objects made during the edit go, drawing objects added with REFSET stay. The new objects stay
//! too when one of them might hold the only copy of something the drawing had before (see
//! [`close`]).
//!
//! A reference nested in another block is picked through its parents (`path`, or "Select nesting
//! level [OK/Next]" at the command line): its own block is edited, the parents' other objects
//! stand faded around it.
//!
//! Heights go through the reference as the rest does, there and back ([`RefEdit::heights`]).
//!
//! An xref (or a block that came with one) is edited the same way, and REFCLOSE Save writes the
//! change into its source drawing the way SAVE writes a drawing: when ISAVEBAK is on, the previous
//! file is kept as its `.bak` (with it off, no backup is kept); the new one replaces it
//! atomically, and a symbolic link planted beside it or put at its path during the edit never
//! redirects the write. The save is refused when the file is read-only, open in another program
//! (or another drawing tab), or changed since it was loaded. The xref is then loaded again from
//! the file it wrote.
//!
//! The state is [`Drawing::refedit`]: it travels with undo, is never written to a file (files
//! are written from [`Drawing::committed`]) and ends with the drawing it belongs to. UNDO stops
//! at a REFCLOSE Save that wrote an xref's file ([`undo_barrier`]).
//!
//! Not yet: annotative scale contexts, attribute synchronisation and xrefs nested in xrefs (open
//! those with XOPEN).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::{Block, BlockBoundsCache, Drawing, Entity, EntityKind, EntityStore, Handle, RefEdit, WorkItem, XrefSource, XrefStatus};
use cadcraft_geom::Mat3;
use serde_json::{Value, json};

use super::super::curves::handle_value;
use super::super::machines::{SelOutcome, SelectPhase};
use super::references_block;
use super::xref::load::{self, Sym};
use crate::blockedit::copies::follow_links;
use crate::cmd::file::Version;
use crate::cmd::modify::{heights_run_down, place_at};
use crate::cmd::{CommandSpec, bad, bool_or, has_doc, str_param, targets};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

/// Most nesting levels offered for one picked reference.
const MAX_LEVELS: usize = 256;

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("refedit", "Edit Reference In-Place", run_refedit)
            .menu(&["Tools", "Xref and Block In-place Editing", "Edit Reference In-Place"])
            .alias(&["-refedit"])
            .params("{handle? | handles? | name? (a block or xref reference, default the selection), path?: [handles of nested block references, outermost first] | nested?: block name (the first nested reference to it), objects?: [block object handles] (default all)} → {block, insert, working: [handles], faded, path, xref?: {name, file, version: its $ACADVER, binary}}. Editing an xref writes its file back on REFCLOSE Save, in the version and form it was read in (refused for versions CADCraft does not write, such as R12).")
            .enabled(has_doc)
            .interactive(|_| Ok(Box::new(RefeditM::default()))),
        CommandSpec::new("refedit.levels", "Reference Nesting Levels", run_levels)
            .params("{handle (a block or xref reference)} → {levels: [{name, path: [handles], xref}]} (the picked reference first, then the references nested in it)")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("refset", "Working Set", run_refset)
            .menu(&["Tools", "Xref and Block In-place Editing", "Add to Working Set"])
            .params("{add?: [handles], remove?: [handles]} (or {handles, mode?: \"add\"|\"remove\"}); with neither: lists the working set → {working: [handles], added, removed}")
            .enabled(editing)
            .interactive(|_| Ok(Box::new(RefsetM::default()))),
        CommandSpec::new("refclose", "Save Reference Edits", run_refclose)
            .menu(&["Tools", "Xref and Block In-place Editing", "Save Reference Edits"])
            .params("{option?: \"save\"|\"discard\" | save?: bool (default true)} → {block, saved, objects, kept? (objects made during the edit that Discard left, message says why), message?, file? (an xref's source drawing written), backup? (its previous file, as SAVE names it; null when none was kept), notSaved?: {type: count} (what the file couldn't keep, also echoed), warnings?: [what a DWG xref keeps only in part, also echoed]}")
            .enabled(editing)
            .interactive(|_| Ok(Box::new(RefcloseM))),
    ]
}

fn editing(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if s.doc().is_ok_and(|d| d.refedit.is_some()) { Ok(()) } else { Err("no block reference is being edited (REFEDIT)".into()) }
}

fn active(s: &Session, cmd: &str) -> Result<RefEdit> {
    let d = s.doc()?;
    let mut r = d.refedit.clone().ok_or_else(|| bad(cmd, "no block reference is being edited (REFEDIT)"))?;
    // A layout renamed during the edit still holds the reference.
    if let Some(space) = d.space_of(r.insert) {
        r.space = space;
    }
    Ok(r)
}

/// A block object as the drawing shows it through the edited reference. The copy keeps the
/// object's own transparency: the renderer fades what is outside the working set by the current
/// XFADECTL, so changing XFADECTL during the edit shows at once.
fn to_host(to_world: &Mat3, heights: Option<(f64, f64)>, e: &Entity, h: Handle) -> Entity {
    let mut c = e.clone();
    c.handle = h;
    c.kind.transform(to_world);
    if let Some((z0, zs)) = heights {
        place_at((z0, zs), 0.0, &e.kind, &mut c);
        tilt(to_world, zs, &e.kind, &mut c.kind);
    }
    c
}

/// A drawing object as it belongs in the block, with the block object's handle `h`. `inv` is the
/// inverse of the edit's `to_world`, `heights` the edit's own.
fn to_block(inv: &Mat3, heights: Option<(f64, f64)>, e: &Entity, h: Handle) -> Entity {
    let mut c = e.clone();
    c.handle = h;
    c.kind.transform(inv);
    if let Some((z0, zs)) = heights {
        place_at((0.0, 1.0 / zs), z0, &e.kind, &mut c);
        tilt(inv, 1.0 / zs, &e.kind, &mut c.kind);
    }
    c
}

/// Give a ray or construction line, placed in plan by `m`, the slope it has when heights are
/// times `f`: the plan transform scales the Z of its direction by its own scale, and leaves no
/// direction at all of one that gets very short.
fn tilt(m: &Mat3, f: f64, from: &EntityKind, piece: &mut EntityKind) {
    if let (EntityKind::Ray(l) | EntityKind::XLine(l), EntityKind::Ray(p) | EntityKind::XLine(p)) = (from, piece)
        && f != m.scale_factor()
    {
        let dir = m.apply_vec(l.dir.xy()).to3(l.dir.z * f);
        let len = dir.len();
        if len > 0.0 && len.is_finite() {
            p.dir = dir * (1.0 / len);
        }
    }
}

/// Refuse `cmd` when `saved`, what the block would get for the drawing's object `shown`, has
/// infinite or undefined coordinates: dividing by a small scale can overflow though every number
/// in the drawing is finite. Checked before anything is replaced or written to an xref's file.
fn refuse_overflow<'a>(d: &'a Drawing, cmd: &str, saved: &Entity, shown: Handle, blocks: &mut BlockBoundsCache<'a>) -> Result<()> {
    if crate::finite::entity_is_finite(d, saved, blocks) {
        return Ok(());
    }
    Err(bad(cmd, format!("{}; the edit stays open (REFCLOSE Discard ends it)", crate::finite::too_large(shown))))
}

/// The size along Z that [`place_at`] scales with the heights, for the kinds that store one.
fn z_size(k: &mut EntityKind) -> Option<&mut f64> {
    match k {
        EntityKind::Helix(h) => Some(&mut h.height),
        EntityKind::Insert(i) => Some(&mut i.scale.z),
        EntityKind::MLeader(m) => m.block.as_mut().map(|b| &mut b.scale.z),
        _ => None,
    }
}

/// Give `saved` the heights and Z sizes of `original` where the edit left them as `shown`: up to
/// the reference and back they can lose their last digits. Not the heights of an object the edit
/// made store them the other way round (another kind, or turned over): the same number is another
/// height there.
fn keep_unedited_heights(saved: &mut Entity, original: &Entity, shown: &Entity, edited: &Entity) {
    let heights = |e: &Entity| {
        let out = RefCell::new(Vec::new());
        e.kind.clone().each_height(|h| out.borrow_mut().push(*h));
        out.into_inner()
    };
    let (was, seen, now) = (heights(original), heights(shown), heights(edited));
    if was.len() == now.len() && seen.len() == now.len() && heights_run_down(shown) == heights_run_down(edited) {
        let kept = RefCell::new(was.iter().zip(seen.iter().zip(&now)).map(|(was, (seen, now))| (seen == now).then_some(*was)));
        saved.kind.each_height(|h| {
            if let Some(Some(was)) = kept.borrow_mut().next() {
                *h = was;
            }
        });
    }
    let size = |e: &Entity| z_size(&mut e.kind.clone()).copied();
    if size(edited) == size(shown)
        && let (Some(was), Some(saved)) = (size(original), z_size(&mut saved.kind))
    {
        *saved = was;
    }
    if edited.common.thickness == shown.common.thickness {
        saved.common.thickness = original.common.thickness;
    }
    let dir = |k: &EntityKind| if let EntityKind::Ray(l) | EntityKind::XLine(l) = k { Some(l.dir) } else { None };
    if dir(&edited.kind) == dir(&shown.kind)
        && let (Some(was), EntityKind::Ray(l) | EntityKind::XLine(l)) = (dir(&original.kind), &mut saved.kind)
    {
        l.dir = was;
    }
}

/// Map an edited object back once; one the edit left alone goes back as it was. Preserve original
/// heights nobody changed ([`keep_unedited_heights`]) and original locked placement when only its display
/// values changed. Compare the forward mapping in editor coordinates: an inverse translation
/// can lose low bits of a small insertion near a large reference. An explicit unlock permits
/// every representable placement change, including one smaller than the roundoff allowance.
/// `links` are the edit's [`sources`].
fn saved_object(inv: &Mat3, r: &RefEdit, links: &BTreeMap<Handle, Handle>, original: &Entity, edited: &Entity) -> Entity {
    let original = r.released.iter().find(|e| e.handle == original.handle).unwrap_or(original);
    let shown = to_host(&r.to_world, r.heights, original, edited.handle);
    // The copy's links name the copies of what the original's name.
    let mut edited = edited.clone();
    follow_links(&mut edited.kind, links);
    let edited = &edited;
    if shown == *edited {
        return original.clone();
    }
    let mut saved = to_block(inv, r.heights, edited, original.handle);
    keep_unedited_heights(&mut saved, original, &shown, edited);
    let was_locked = crate::image_lock::is_locked(original);
    if was_locked || crate::image_lock::is_locked(edited) {
        let unchanged = match (&shown.kind, &edited.kind) {
            (EntityKind::Image(was), EntityKind::Image(now)) if !was_locked || r.unlocked_images.contains(&original.handle) => {
                crate::image_lock::same_placement_exactly(was, now)
            }
            _ => crate::image_lock::same_entity_placement_rounded(&shown, edited),
        };
        if unchanged {
            crate::image_lock::restore_placement(original, &mut saved);
        }
    }
    saved
}

fn put(d: &mut Drawing, r: &RefEdit, e: Entity) -> Result<()> {
    d.ensure_layer(&e.common.layer);
    d.space_mut(&r.space).ok_or_else(|| bad("refedit", "the space of the reference is gone"))?.push(e);
    Ok(())
}

/// The block object each copy in the drawing stands for, working or faded.
fn sources(r: &RefEdit) -> BTreeMap<Handle, Handle> {
    r.items.iter().filter_map(|i| Some((i.copy, i.source?))).chain(r.ghosts.iter().copied()).collect()
}

/// Point the links of the working dimensions and hatches to `from` at `to`, the copy that takes
/// its place when an object enters or leaves the working set.
fn relink_working(doc: &mut Drawing, r: &RefEdit, from: Handle, to: Handle) -> Result<()> {
    let moved = BTreeMap::from([(from, to)]);
    for i in &r.items {
        let linked = doc.entity(i.copy).map(|e| &e.kind).filter(|k| matches!(k, EntityKind::Dimension(_) | EntityKind::Hatch(_)));
        let Some(mut kind) = linked.cloned() else { continue };
        follow_links(&mut kind, &moved);
        if doc.entity(i.copy).is_some_and(|e| e.kind != kind) {
            doc.modify_entity(i.copy, |e| e.kind = kind).map_err(|e| bad("refset", e.to_string()))?;
        }
    }
    Ok(())
}

/// End the link of the faded hatches of `ents`, the block's objects as they are saved, that aren't
/// where their boundary is: one out of the working set doesn't follow it. Only those the edit may
/// have parted are traced: `blk` has the objects as they were.
fn detach_parted_hatches(nd: &Drawing, r: &RefEdit, blk: &Block, inv: &Mat3, ents: &mut [Entity]) {
    let working: HashSet<Handle> = r.items.iter().filter_map(|i| i.source).collect();
    // One left alone went back as the block's own object ([`saved_object`]). One of which the edit
    // changed another property (its color) can have lost its last digits on the way.
    let unmoved = |was: &Entity| {
        let shown = to_host(&r.to_world, r.heights, was, was.handle);
        let mut back = to_block(inv, r.heights, &shown, was.handle);
        keep_unedited_heights(&mut back, was, &shown, &shown);
        back.kind
    };
    let changed = |e: &Entity| blk.entities.get(e.handle).is_none_or(|was| e.kind != was.kind && e.kind != unmoved(was));
    let edited: HashSet<Handle> = ents.iter().filter(|e| changed(e)).map(|e| e.handle).collect();
    let parted = |e: &Entity| match &e.kind {
        EntityKind::Hatch(h) if h.associative && blk.entities.get(e.handle).is_some() && !working.contains(&e.handle) => {
            edited.contains(&e.handle) || h.loops.iter().flat_map(|l| &l.sources).any(|s| edited.contains(s))
        }
        _ => false,
    };
    let check: HashSet<Handle> = ents.iter().filter(|e| parted(e)).map(|e| e.handle).collect();
    if check.is_empty() {
        return;
    }
    // The block's objects as a drawing's, where a hatch finds its boundary.
    let mut alone = nd.clone();
    alone.model = EntityStore::new();
    ents.iter().for_each(|e| alone.model.push(e.clone()));
    for e in ents.iter_mut().filter(|e| check.contains(&e.handle)) {
        if let EntityKind::Hatch(h) = &e.kind
            && !crate::cmd::hatch::fits_objects(&alone, e, h)
            && let EntityKind::Hatch(h) = &mut e.kind
        {
            crate::cmd::hatch::detach(h);
        }
    }
}

fn hexes(hs: impl IntoIterator<Item = Handle>) -> Vec<String> {
    hs.into_iter().map(|h| h.hex()).collect()
}

// ---------------- nesting ----------------

/// One level of a picked reference: a block, how its objects show in the drawing, and the
/// reference inside it that leads to the next level (none at the last).
struct Level {
    /// The block's table key: its own name can be another spelling's.
    key: String,
    block: Arc<Block>,
    to_world: Mat3,
    /// See [`RefEdit::heights`].
    heights: Option<(f64, f64)>,
    next: Option<Handle>,
}

/// Whether a reference with transform `m` can be edited in place (finite, not flat, scaled the
/// same in X and Y).
fn editable_transform(m: &Mat3, sx: f64, sy: f64) -> bool {
    let finite = [m.a, m.b, m.c, m.d, m.e, m.f].iter().all(|v| v.is_finite());
    finite && m.det().abs() >= 1e-12 && (sx.abs() - sy.abs()).abs() <= 1e-9 * sx.abs().max(sy.abs())
}

/// Whether reference `i` shows its block more than once (columns and rows, as MINSERT makes): one
/// object, so a pick can't tell which instance is meant, and hiding it hides them all.
fn several(i: &cadcraft_doc::Insert) -> bool {
    i.cols > 1 || i.rows > 1
}

fn several_refused(name: &str) -> crate::EngineError {
    bad(
        "refedit",
        format!(
            "the reference to \"{name}\" has several columns or rows, so it can't be edited in place; edit a single reference to the block, or the block with BEDIT"
        ),
    )
}

fn unequal_scale() -> crate::EngineError {
    bad("refedit", "the reference must be scaled equally in X and Y (and not flat) to be edited in place")
}

/// How the reference `ins` (with properties `common`) places the heights of block `b`, given how
/// the coordinates it is in are placed ([`RefEdit::heights`]).
fn heights_through(common: &cadcraft_doc::Common, ins: &cadcraft_doc::Insert, b: &Block, outer: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let (at, zs) = crate::snap::plan_z(common, ins, outer?)?;
    let z0 = at - zs * b.base.z;
    // As small as [`editable_transform`] refuses in plan: heights scaled by less are lost among the
    // last digits of the reference's own Z.
    (z0.is_finite() && zs.abs() >= 1e-12).then_some((z0, zs))
}

/// The levels from top reference `ins` (with properties `common`) down `path` (references inside the block definitions).
fn levels(d: &Drawing, common: &cadcraft_doc::Common, ins: &cadcraft_doc::Insert, path: &[Handle]) -> Result<Vec<Level>> {
    let entry = |name: &str| super::block_entry(d, name).map(|(key, block)| (key.clone(), block.clone()));
    let (mut key, mut block) = entry(&ins.block).ok_or_else(|| bad("refedit", format!("block \"{}\" not found", ins.block)))?;
    if several(ins) {
        return Err(several_refused(&ins.block));
    }
    let mut m = ins.transform(block.base.xy());
    if !editable_transform(&m, ins.scale.x, ins.scale.y) {
        return Err(unequal_scale());
    }
    let mut z = heights_through(common, ins, &block, Some((0.0, 1.0)));
    if path.len() >= cadcraft_doc::MAX_BLOCK_DEPTH {
        return Err(bad("refedit", "the reference is nested too deeply"));
    }
    let mut out = Vec::with_capacity(path.len() + 1);
    for h in path {
        let e = block.entities.get(*h).ok_or_else(|| bad("refedit", format!("object {} is not a reference in block \"{}\"", h.hex(), block.name)))?;
        let EntityKind::Insert(child) = &e.kind else { return Err(bad("refedit", format!("object {} is not a block reference", h.hex()))) };
        let (child_key, cb) = entry(&child.block).ok_or_else(|| bad("refedit", format!("block \"{}\" not found", child.block)))?;
        if several(child) {
            return Err(several_refused(&cb.name));
        }
        let cm = m.then_before(child.transform(cb.base.xy()));
        if !editable_transform(&cm, child.scale.x, child.scale.y) {
            return Err(bad("refedit", format!("the nested reference to \"{}\" must be scaled equally in X and Y", cb.name)));
        }
        let cz = heights_through(&e.common, child, &cb, z);
        out.push(Level { key, block, to_world: m, heights: z, next: Some(*h) });
        (key, block) = (child_key, cb);
        (m, z) = (cm, cz);
    }
    out.push(Level { key, block, to_world: m, heights: z, next: None });
    Ok(out)
}

/// The references nested in block `name` (depth first): (path of handles, block name). `m` is how
/// the block shows in the drawing: a reference is checked with everything above it, as [`levels`]
/// checks it.
fn nested(d: &Drawing, name: &str, m: &Mat3, path: &mut Vec<Handle>, out: &mut Vec<(Vec<Handle>, String)>) {
    if path.len() + 1 >= cadcraft_doc::MAX_BLOCK_DEPTH || out.len() >= MAX_LEVELS {
        return;
    }
    let Some(b) = d.block(name) else { return };
    for e in b.entities.iter() {
        let EntityKind::Insert(i) = &e.kind else { continue };
        // Generated geometry (dimensions, arrays) is not offered, nor a reference `levels` would
        // refuse (scaled differently in X and Y, flat, several columns or rows): nothing below it
        // can be edited either.
        let Some(c) = d.block(&i.block) else { continue };
        let cm = m.then_before(i.transform(c.base.xy()));
        let editable = editable_transform(&cm, i.scale.x, i.scale.y);
        if i.block.starts_with('*') || c.array.is_some() || out.len() >= MAX_LEVELS || !editable || several(i) {
            continue;
        }
        path.push(e.handle);
        out.push((path.clone(), i.block.clone()));
        nested(d, &i.block, &cm, path, out);
        path.pop();
    }
}

/// The nesting levels of reference `ih`: the reference itself, then every reference nested in it.
fn level_list(d: &Drawing, ih: Handle) -> Result<Vec<(Vec<Handle>, String)>> {
    let Some(EntityKind::Insert(ins)) = d.entity(ih).map(|e| &e.kind) else { return Err(bad("refedit", "select a block reference")) };
    let m = d.block(&ins.block).map_or(Mat3::IDENTITY, |b| ins.transform(b.base.xy()));
    // As [`levels`] checks it: a reference it would refuse offers nothing nested in it either.
    if several(ins) {
        return Err(several_refused(&ins.block));
    }
    if !editable_transform(&m, ins.scale.x, ins.scale.y) {
        return Err(unequal_scale());
    }
    let mut out = vec![(Vec::new(), ins.block.clone())];
    nested(d, &ins.block, &m, &mut Vec::new(), &mut out);
    Ok(out)
}

fn run_levels(s: &mut Session, p: &Value) -> Result<Value> {
    let ih = targets(s, p)?.into_iter().next().ok_or_else(|| bad("refedit.levels", "select a block reference"))?;
    let d = s.doc()?;
    let levels: Vec<Value> = level_list(d, ih)?
        .into_iter()
        .map(|(path, name)| json!({ "name": name, "path": hexes(path), "xref": xref_of(d, &name).is_some() }))
        .collect();
    Ok(json!({ "levels": levels }))
}

// ---------------- xrefs ----------------

/// The xref block `name` belongs to: (the xref's name, the block of its source drawing or `None`
/// for its model space). `None` for a block of this drawing.
fn xref_of(d: &Drawing, name: &str) -> Option<(String, Option<String>)> {
    let b = d.block(name)?;
    if b.xref_path.is_some() {
        return Some((b.name.clone(), None));
    }
    let (root, rest) = name.split_once('|')?;
    let x = d.block(root).filter(|x| x.xref_path.is_some())?;
    Some((x.name.clone(), Some(rest.to_string())))
}

/// Whether a drawing tab other than the active one has `file` open.
fn open_in_another_tab(s: &Session, file: &std::path::Path) -> bool {
    let canon = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let me = canon(file);
    s.docs.iter().enumerate().any(|(i, st)| i != s.active && st.path.as_deref().is_some_and(|p| canon(std::path::Path::new(p)) == me))
}

/// The source file of xref `name`, checked for an edit in place: found, not open in another
/// drawing tab, writable, not changed since this drawing loaded it. Also returns the
/// [`load::Stamp`] it had then (this drawing's own baseline, [`Block::xref_stamp`]).
fn xref_file(s: &Session, name: &str) -> Result<(std::path::PathBuf, load::Stamp)> {
    if cfg!(target_arch = "wasm32") {
        return Err(bad("refedit", "editing xrefs in place is not available on the web; open the xref's drawing instead"));
    }
    let d = s.doc()?;
    let b = d.block(name).ok_or_else(|| bad("refedit", format!("no xref \"{name}\"")))?;
    if b.xref_status != XrefStatus::Loaded {
        return Err(bad("refedit", format!("xref \"{}\" is not loaded ({}); reload it first", b.name, b.xref_status.label())));
    }
    let path = b.xref_path.clone().unwrap_or_default();
    let host = s.state().ok().and_then(|st| st.path.clone());
    let file = load::find(&path, host.as_deref().map(std::path::Path::new), false).map_err(|_| bad("refedit", format!("{path}: file not found")))?;
    // Under the automation roots: the file is read for the edit, and written by REFCLOSE Save, so
    // an edit that couldn't be saved doesn't begin.
    crate::file_access::check_read(&file).map_err(|e| bad("refedit", e))?;
    crate::file_access::check_write(&file).map_err(|e| bad("refedit", format!("{e}; open it with XOPEN instead")))?;
    if open_in_another_tab(s, &file) {
        return Err(bad("refedit", format!("{} is open in another drawing tab: edit it there, or close it first", file.display())));
    }
    writable(&file).map_err(|e| bad("refedit", e))?;
    // Unknown (the system can't tell, or the file changed while it was read) counts as changed.
    match (b.xref_stamp, load::stamp(&file)) {
        (Some(then), Some(now)) if then == now => Ok((file, then)),
        _ => Err(bad("refedit", format!("{} changed since xref \"{}\" was loaded; reload it first", file.display(), b.name))),
    }
}

/// Whether `file` may be written: not read-only and not open in another program (AutoCAD's
/// `.dwl` lock file beside it, or a file that can't be opened for writing).
fn writable(file: &std::path::Path) -> std::result::Result<(), String> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = file;
        Err("files are not available on the web".into())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let meta = std::fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?;
        if meta.permissions().readonly() {
            return Err(format!("{} is read-only", file.display()));
        }
        let lock = file.with_extension("dwl");
        if lock.is_file() {
            return Err(format!("{} is open in another program (lock file {})", file.display(), lock.display()));
        }
        std::fs::OpenOptions::new().append(true).open(file).map(|_| ()).map_err(|e| format!("{} can't be written: {e}", file.display()))
    }
}

/// The objects of the source drawing a block of xref `x` came from, matched one to one with the
/// block's objects (the order loading keeps). Refused when they no longer match.
fn source_handles(blk: &Block, src: &Drawing, inner: Option<&str>) -> Result<Vec<(Handle, Handle)>> {
    let store = match inner {
        None => &src.model,
        Some(n) => {
            let b = src.block(n).ok_or_else(|| bad("refedit", format!("block \"{n}\" is no longer in the xref's drawing; reload the xref")))?;
            if b.xref_path.is_some() {
                return Err(bad("refedit", format!("\"{n}\" is an xref of the xref's drawing: open it with XOPEN to edit it")));
            }
            &b.entities
        }
    };
    let kind = |e: &Entity| std::mem::discriminant(&e.kind);
    if store.len() != blk.entities.len() || store.iter().zip(blk.entities.iter()).any(|(a, b)| kind(a) != kind(b)) {
        return Err(bad("refedit", "the xref's drawing no longer matches what was loaded; reload the xref first"));
    }
    Ok(blk.entities.iter().zip(store.iter()).map(|(a, b)| (a.handle, b.handle)).collect())
}

/// The version (`$ACADVER` code) and form (binary DXF or not) of the xref's file `file`, read as
/// `src` from bytes beginning with `head` (one read: the file is not opened again), so it is
/// written back as it was: a DWG's version is its first bytes, a DXF's the `$ACADVER` it was read
/// with. Refused when CADCraft can't write that version (an R12 DXF, AC1009): saving would change
/// it, and the xref is often someone else's file.
fn file_form(file: &std::path::Path, src: &Drawing, head: &[u8]) -> Result<(Option<String>, bool)> {
    let dwg = head
        .get(..6)
        .filter(|t| t.starts_with(b"AC") && t.get(2..).is_some_and(|d| d.iter().all(u8::is_ascii_digit)))
        .map(|t| String::from_utf8_lossy(t).into_owned());
    let declared = || src.foreign.version.clone().or_else(|| src.header.get("ACADVER").and_then(cadcraft_doc::HVal::as_str).map(str::to_string));
    let version = dwg.or_else(declared).map(|v| v.trim().to_ascii_uppercase());
    if let Some(code) = &version
        && Version::parse(code).is_none_or(|v| v.code() != code)
    {
        return Err(bad(
            "refedit",
            format!(
                "{} is an {code} file, and CADCraft writes only 2000 to 2018 files, so the edit couldn't be saved in the file's own version; open it with XOPEN instead",
                file.display()
            ),
        ));
    }
    let binary = craft_dxf::is_binary(head);
    if (version.is_some() || binary) && crate::cmd::file::write_as().is_none() {
        return Err(bad("refedit", "saving an xref in its own version is not available in this build; open it with XOPEN instead"));
    }
    Ok((version, binary))
}

// ---------------- REFEDIT ----------------

fn run_refedit(s: &mut Session, p: &Value) -> Result<Value> {
    if s.doc()?.refedit.is_some() {
        return Err(bad("refedit", "a reference is already being edited; finish with REFCLOSE"));
    }
    let d = s.doc()?;
    let picked = match str_param(p, "name") {
        Some(n) => d
            .model
            .iter()
            .chain(d.layouts.iter().flat_map(|l| l.entities.iter()))
            .find(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block.eq_ignore_ascii_case(n)))
            .map(|e| e.handle),
        None => targets(s, p)?.into_iter().find(|h| d.entity(*h).is_some_and(|e| matches!(e.kind, EntityKind::Insert(_)))),
    };
    let ih = picked.ok_or_else(|| bad("refedit", "select a block reference"))?;
    let (common, ins, space) = match d.entity(ih).map(|e| (&e.common, &e.kind)) {
        Some((c, EntityKind::Insert(i))) => (c.clone(), i.clone(), d.space_of(ih).ok_or_else(|| bad("refedit", "the reference is in no space"))?),
        _ => return Err(bad("refedit", "select a block reference")),
    };
    // A dynamic block reference shows an anonymous copy (`*U12`) made for its values.
    if let Some(r) = cadcraft_doc::dynblock::reference(d, ih) {
        return Err(bad(
            "refedit",
            format!(
                "\"{}\" is a dynamic block: edit it in the Block Editor (BEDIT), or its attributes with Edit Attributes (ATTEDIT); editing dynamic blocks in place is not available yet",
                r.definition
            ),
        ));
    }
    let path: Vec<Handle> = match (p.get("path"), str_param(p, "nested")) {
        (Some(Value::Array(a)), _) => {
            a.iter().map(|v| handle_value(v).ok_or_else(|| bad("refedit", format!("`path`: {v} is not an object handle")))).collect::<Result<_>>()?
        }
        // The exact spelling first.
        (Some(Value::Null) | None, Some(n)) => level_list(d, ih)?
            .into_iter()
            .filter(|(path, name)| !path.is_empty() && name.eq_ignore_ascii_case(n))
            .min_by_key(|(_, name)| name != n)
            .map(|(path, _)| path)
            .ok_or_else(|| bad("refedit", format!("no reference to \"{n}\" is nested in this one")))?,
        (Some(Value::Null) | None, None) => Vec::new(),
        (Some(v), _) => return Err(bad("refedit", format!("`path` must be an array of object handles, got {v}"))),
    };
    let levels = levels(d, &common, &ins, &path)?;
    let Some(edit) = levels.last() else { return Err(bad("refedit", "select a block reference")) };
    let blk = edit.block.clone();
    let (to_world, heights) = (edit.to_world, edit.heights);
    if blk.name.starts_with('*') || blk.array.is_some() {
        return Err(bad("refedit", format!("\"{}\" is generated geometry and can't be edited in place", blk.name)));
    }
    // An xref's block: where it is written back.
    let xref = match xref_of(d, &edit.key) {
        Some((x, inner)) => {
            let (file, baseline) = xref_file(s, &x)?;
            let (src, read_as, head) = load::read_file(&file).map_err(|e| bad("refedit", format!("{}: {e}", file.display())))?;
            // The handles, version, form and stamp all come from this one read, which must be of
            // the file this drawing loaded.
            if read_as != Some(baseline) {
                return Err(bad("refedit", format!("{} changed since xref \"{x}\" was loaded; reload it first", file.display())));
            }
            let sources = source_handles(&blk, &src, inner.as_deref())?;
            let real = std::fs::canonicalize(&file).map_err(|e| bad("refedit", format!("{}: {e}", file.display())))?;
            let (version, binary) = file_form(&file, &src, &head)?;
            Some(XrefSource {
                xref: x,
                file: file.to_string_lossy().into_owned(),
                real: real.to_string_lossy().into_owned(),
                version,
                binary,
                block: inner,
                stamp: read_as,
                sources,
            })
        }
        None => None,
    };
    let d = s.doc()?;
    let chosen: Option<HashSet<Handle>> = match p.get("objects") {
        None | Some(Value::Null) => None,
        Some(Value::String(a)) if a.eq_ignore_ascii_case("all") => None,
        Some(Value::Array(a)) => {
            let mut set = HashSet::new();
            for v in a {
                let h = handle_value(v).ok_or_else(|| bad("refedit", format!("`objects`: {v} is not an object handle")))?;
                if blk.entities.get(h).is_none() {
                    return Err(bad("refedit", format!("object {} is not in block \"{}\"", h.hex(), blk.name)));
                }
                set.insert(h);
            }
            if set.is_empty() {
                return Err(bad("refedit", "`objects` is empty"));
            }
            Some(set)
        }
        Some(v) => return Err(bad("refedit", format!("`objects` must be \"all\" or an array of handles, got {v}"))),
    };
    let mut r = RefEdit::begin(d, s.refedit_instances + 1, edit.key.clone(), ih, space, to_world);
    r.heights = heights;
    r.path = path.clone();
    r.xref = xref;
    s.refedit_instances += 1;
    let doc = s.doc_mut()?;
    // Associative dimensions and hatches of the working set follow the copies of their objects.
    let copies: BTreeMap<Handle, Handle> = blk.entities.iter().map(|e| (e.handle, doc.new_handle())).collect();
    let mut linked: Vec<Entity> = blk.entities.iter().filter_map(|e| Some(to_host(&to_world, heights, e, *copies.get(&e.handle)?))).collect();
    super::wblock::relink(&mut linked, &copies);
    crate::assoc::resnap(doc, &mut linked);
    for (e, copy) in blk.entities.iter().zip(linked) {
        let h = copy.handle;
        if chosen.as_ref().is_none_or(|c| c.contains(&e.handle)) {
            put(doc, &r, copy)?;
            r.items.push(WorkItem { copy: h, source: Some(e.handle), imported: false, attached: false });
        } else {
            // A faded one stays as the block has it, whatever its objects do.
            put(doc, &r, to_host(&to_world, heights, e, h))?;
            r.ghosts.push((h, e.handle));
        }
    }
    // The parents' other objects stand faded around a nested block.
    for level in levels.iter().filter(|l| l.next.is_some()) {
        for e in level.block.entities.iter().filter(|e| Some(e.handle) != level.next && !matches!(e.kind, EntityKind::AttDef(_))) {
            let h = doc.new_handle();
            put(doc, &r, to_host(&level.to_world, level.heights, e, h))?;
            r.ghosts.push((h, e.handle));
        }
    }
    doc.modify_entity(ih, |e| e.common.visible = false).map_err(|e| bad("refedit", e.to_string()))?;
    let out = json!({
        "block": r.block,
        "insert": ih.hex(),
        "working": hexes(r.items.iter().map(|i| i.copy)),
        "faded": r.ghosts.len(),
        "path": hexes(r.path.iter().copied()),
        "xref": r.xref.as_ref().map(|x| json!({ "name": x.xref, "file": x.file, "version": x.version, "binary": x.binary })),
    });
    let sel: Vec<Handle> = r.items.iter().map(|i| i.copy).collect();
    doc.refedit = Some(r);
    s.set_selection(sel);
    Ok(out)
}

// ---------------- REFSET ----------------

fn handle_list(p: &Value, key: &str) -> Result<Vec<Handle>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => {
            a.iter().map(|v| handle_value(v).ok_or_else(|| bad("refset", format!("`{key}`: {v} is not an object handle")))).collect()
        }
        Some(v) => Err(bad("refset", format!("`{key}` must be an array of object handles, got {v}"))),
    }
}

fn run_refset(s: &mut Session, p: &Value) -> Result<Value> {
    let (mut add, mut remove) = (handle_list(p, "add")?, handle_list(p, "remove")?);
    let hs = handle_list(p, "handles")?;
    if str_param(p, "mode").is_some_and(|m| m.to_ascii_lowercase().starts_with('r')) {
        remove.extend(hs)
    } else {
        add.extend(hs)
    }
    apply_refset(s, &add, &remove)
}

/// The objects of `space` that clip a viewport, each with its viewport.
fn clip_boundaries(d: &Drawing, space: &cadcraft_doc::Space) -> BTreeMap<Handle, Handle> {
    let viewports = d.space(space).into_iter().flat_map(EntityStore::iter);
    viewports.filter_map(|e| if let EntityKind::Viewport(v) = &e.kind { Some((v.clip?, e.handle)) } else { None }).collect()
}

fn apply_refset(s: &mut Session, add: &[Handle], remove: &[Handle]) -> Result<Value> {
    let mut r = active(s, "refset")?;
    let inv = r.to_world.inverse().ok_or_else(|| bad("refset", "the reference can't be inverted"))?;
    let d = s.doc()?;
    for h in add.iter().chain(remove) {
        if d.entity(*h).is_none() {
            return Err(bad("refset", format!("no object {}", h.hex())));
        }
    }
    if let Some(h) = remove.iter().find(|h| !r.is_working(**h)) {
        return Err(bad("refset", format!("object {} is not in the working set", h.hex())));
    }
    // Adding a host object gives it a new handle in the edited definition when REFCLOSE saves,
    // so a directly added locked picture would leave its space while still locked. Ghosts map
    // back to their own source object and a working object is already in the set: neither moves
    // a picture into the definition.
    let mut locked: Vec<Handle> = Vec::new();
    let clips = clip_boundaries(d, &r.space);
    for h in add {
        if *h == r.insert || r.is_working(*h) || r.ghosts.iter().any(|(g, _)| g == h) {
            continue;
        }
        if d.space_of(*h).as_ref() != Some(&r.space) {
            return Err(bad("refset", format!("object {} is not in the same space as the edited reference", h.hex())));
        }
        if matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Viewport(_))) {
            return Err(bad("refset", "viewports can't be added to a block"));
        }
        if clips.contains_key(h) {
            return Err(bad("refset", format!("object {} clips a viewport, so it can't be added to a block", h.hex())));
        }
        if d.entity(*h).is_some_and(|e| d.layer(&e.common.layer).is_some_and(|l| l.locked)) {
            return Err(bad("refset", format!("object {} is on a locked layer", h.hex())));
        }
        if d.entity(*h).is_some_and(|e| crate::image_lock::is_locked(e)) {
            locked.push(*h);
        }
    }
    if !locked.is_empty() {
        return Err(crate::image_lock::refusal(&locked));
    }
    let blk = d.block(&r.block).cloned().ok_or_else(|| bad("refset", format!("block \"{}\" is gone; REFCLOSE Discard", r.block)))?;
    // What goes back to the block, worked out before anything changes: it can be refused.
    let links = sources(&r);
    let mut back: HashMap<Handle, Entity> = HashMap::new();
    let mut blocks = BlockBoundsCache::default();
    for h in remove {
        let source = r.items.iter().find(|i| i.copy == *h).and_then(|i| i.source);
        let (Some(src), Some(e)) = (source, d.entity(*h)) else { continue };
        let mut kept = match blk.entities.get(src) {
            Some(original) => saved_object(&inv, &r, &links, original, e),
            None => to_block(&inv, r.heights, e, src),
        };
        // An object drawn during the edit has no handle in the block yet: a link to it keeps
        // naming its copy until REFCLOSE.
        follow_links(&mut kept.kind, &links);
        refuse_overflow(d, "refset", &kept, *h, &mut blocks)?;
        back.insert(*h, kept);
    }
    let (mut added, mut removed) = (0usize, 0usize);
    let doc = s.doc_mut()?;
    for h in add {
        if *h == r.insert || r.is_working(*h) {
            continue;
        }
        if let Some(pos) = r.ghosts.iter().position(|(g, _)| g == h) {
            // A faded object of the edited block joins the working set (with the edits it had
            // before); a parent's faded object (nested edits) can't.
            let src = r.ghosts.get(pos).map(|g| g.1);
            let Some(src) = src.filter(|src| blk.entities.get(*src).is_some()) else { continue };
            r.ghosts.remove(pos);
            doc.remove_entity(*h);
            let cur = r.released.iter().find(|e| e.handle == src).or_else(|| blk.entities.get(src).map(AsRef::as_ref));
            if let Some(cur) = cur {
                let c = doc.new_handle();
                let mut joined = to_host(&r.to_world, r.heights, cur, c);
                follow_links(&mut joined.kind, &sources(&r).into_iter().map(|(copy, src)| (src, copy)).collect());
                // With the objects it measures, to drop a link to one that moved meanwhile.
                let measured: Vec<Entity> = match &joined.kind {
                    EntityKind::Dimension(dm) => dm.assoc.iter().filter_map(|a| doc.entity(a.handle)).map(|e| (**e).clone()).collect(),
                    _ => Vec::new(),
                };
                let mut group: Vec<Entity> = std::iter::once(joined).chain(measured).collect();
                crate::assoc::resnap(doc, &mut group);
                if let Some(joined) = group.into_iter().next() {
                    put(doc, &r, joined)?;
                }
                relink_working(doc, &r, *h, c)?;
                r.items.push(WorkItem { copy: c, source: Some(src), imported: false, attached: false });
                added += 1;
            }
        } else {
            // What it was before is not known: see [`keeps_new`].
            r.added_later |= !r.originals.contains(*h) && !r.created.contains(h);
            r.items.push(WorkItem { copy: *h, source: None, imported: true, attached: false });
            added += 1;
        }
    }
    for h in remove {
        let Some(pos) = r.items.iter().position(|i| i.copy == *h) else { continue };
        let item = r.items.remove(pos);
        if let Some(src) = item.source
            && let Some(kept) = back.remove(h)
        {
            // Back to the block, edits kept, shown faded.
            doc.remove_entity(*h);
            let g = doc.new_handle();
            put(doc, &r, to_host(&r.to_world, r.heights, &kept, g))?;
            relink_working(doc, &r, *h, g)?;
            r.ghosts.push((g, src));
            if let Some(previous) = r.released.iter_mut().find(|e| e.handle == src) {
                *previous = kept;
            } else {
                r.released.push(kept);
            }
        }
        removed += 1;
    }
    let working = hexes(r.items.iter().map(|i| i.copy));
    doc.refedit = Some(r);
    Ok(json!({ "working": working, "added": added, "removed": removed }))
}

// ---------------- REFCLOSE ----------------

fn run_refclose(s: &mut Session, p: &Value) -> Result<Value> {
    let save = match str_param(p, "option") {
        Some(o) if o.to_ascii_lowercase().starts_with('d') => false,
        Some(o) if o.to_ascii_lowercase().starts_with('s') => true,
        Some(o) => return Err(bad("refclose", format!("unknown option \"{o}\" (save or discard)"))),
        None => bool_or(p, "save", true),
    };
    close(s, save)
}

/// Whether a command other than REFCLOSE, or a LISP routine, has not finished.
fn unfinished(s: &Session) -> bool {
    s.running.iter().chain(&s.suspended).any(|r| r.id != "refclose") || s.lisp_running()
}

/// Why Discard can't tell that no new object holds the only copy of something the drawing had
/// before the edit. `None` when it can: every such object is there as it was, and nothing is
/// still to be done with one.
fn keeps_new(s: &Session, r: &RefEdit, d: &Drawing) -> Option<&'static str> {
    if !r.originals_untouched(d) {
        Some("objects the drawing had before the edit were changed or removed")
    } else if !r.definitions_untouched(d, crate::blockedit::OUTSIDE) {
        Some("block definitions the drawing had before the edit were changed or removed")
    } else if unfinished(s) {
        Some("another command or LISP routine has not finished")
    } else if r.begun_outside {
        Some("a command begun before the edit ended during it")
    } else if r.added_later {
        Some("an object that was not in the drawing at REFEDIT, and that no command of this edit made, was added to the working set")
    } else {
        None
    }
}

/// REFCLOSE Save, or Discard: the block's copies go, and the objects made during the edit too
/// unless [`keeps_new`] says why not.
fn close(s: &mut Session, save: bool) -> Result<Value> {
    let mut r = active(s, "refclose")?;
    // Neither Save nor Discard can remove working copies or unhide the reference while it sits in
    // the parked model space or inside another named block definition.
    if s.doc()?.entity(r.insert).is_none() {
        if s.doc()?.blocks.get(crate::blockedit::OUTSIDE).is_some_and(|b| b.entities.contains(r.insert)) {
            return Err(bad("refclose", "Close the Block Editor with BCLOSE before saving or discarding this drawing's reference edit."));
        }
        if let Some(holder) = s.doc()?.blocks.values().find(|b| b.entities.contains(r.insert)) {
            return Err(bad(
                "refclose",
                format!(
                    "The objects of this edit are in block \"{}\": open it with BEDIT before saving or discarding the reference edit.",
                    holder.name
                ),
            ));
        }
    }
    // Work on a copy: the drawing changes only when everything went through.
    let mut nd: Drawing = s.doc()?.clone();
    let mut objects = 0;
    let mut written = None;
    if save {
        // Purged with the block that held them, the edit's objects would pass for erased ones and leave the block empty.
        if nd.entity(r.insert).is_none() {
            return Err(bad(
                "refclose",
                "The objects of this edit are no longer in the drawing, so there is nothing to save: UNDO what removed them, or end the edit with REFCLOSE Discard",
            ));
        }
        if let Some(x) = &r.xref {
            still_the_block_opened(&nd, &r, x)?;
        }
        let done = commit_block(&mut nd, &r)?;
        objects = done.objects;
        if let Some(x) = &r.xref {
            // Opened in another tab since the edit began: that tab would hold a stale drawing.
            if open_in_another_tab(s, std::path::Path::new(&x.file)) {
                return Err(bad(
                    "refclose",
                    format!("{} is open in another drawing tab: close it there first; the edit stays open (REFCLOSE Discard ends it)", x.file),
                ));
            }
            // The file first: when it can't be written the edit stays open (Discard ends it).
            let host = s.state().ok().and_then(|st| st.path.clone());
            written = Some(write_back(s.doc()?, &nd, &r, &done, x, host.as_deref())?);
        }
    }
    let mut kept = None;
    if !save && let Some(why) = keeps_new(s, &r, &nd) {
        // Every new object of the working set stays: those the commands made, and those REFSET added
        // (a segment of a command that had not ended yet, say).
        let new = r.items.iter().filter(|i| i.source.is_none() && !r.originals.contains(i.copy));
        let mut left: HashSet<Handle> = new.map(|i| i.copy).filter(|h| nd.entity(*h).is_some()).collect();
        // What a command still running has added joins the edit only when the command ends.
        let uid = s.state()?.uid;
        for run in s.running.iter().chain(&s.suspended).filter(|run| run.id != "refclose" && run.doc_uid == uid) {
            left.extend(new_since(&run.started, &nd).filter(|h| !r.owns(*h) && !r.created.contains(h) && !r.originals.contains(*h)));
        }
        // And what a command begun before the edit drew in it, which has ended.
        left.extend(r.outside_made.iter().copied().filter(|h| nd.entity(*h).is_some()));
        let n = left.len();
        r.created.clear();
        if n > 0 {
            kept = Some((n, format!("{n} object(s) made during the edit were kept: {why}.")));
        }
    }
    if save {
        // Objects committed to the block were already removed by `commit_block`; anything else
        // created during the edit (such as objects drawn on another layout) stays in its space.
        r.created.clear();
    }
    nd.end_refedit_discard(&r);
    let mut notes: Vec<String> = Vec::new();
    if let (Some(x), Some(_)) = (&r.xref, &written) {
        let host = s.state().ok().and_then(|st| st.path.clone());
        // Those the xref showed before the edit: what the edit erased or gave another file is not among its images now.
        let pictures = crate::cmd::image::loaded_in(s.doc()?, std::slice::from_ref(&x.xref));
        crate::cmd::image::let_go(&mut nd, pictures);
        notes.extend(load::load(&mut nd, &x.xref, host.as_deref(), false).iter().map(load::Outcome::message));
    }
    *s.doc_mut()? = nd;
    // The objects the edit managed were its own: OOPS doesn't bring them back after it.
    s.state_mut()?.erased.forget(|h| r.owns(h));
    s.set_selection(Vec::new());
    for n in notes {
        s.echo(n);
    }
    let mut out = json!({ "block": r.block, "saved": save, "objects": objects });
    // Not echoed here: what runs the JSON form shows `message`, and [`RefcloseM`] echoes it.
    if let Some((n, message)) = kept {
        out["kept"] = json!(n);
        out["message"] = json!(message);
    }
    if let (Some(x), Some(w)) = (&r.xref, written) {
        out["file"] = json!(x.file);
        // `null` when the file didn't look like a whole drawing and the `.bak` there was kept.
        out["backup"] = json!(w.backup);
        // What the file couldn't keep, said as SAVE says it (nothing is dropped silently).
        let kept = w.backup.as_ref().map(|b| format!(" The previous file, with them, is kept as {b}.")).unwrap_or_default();
        let mut not_saved = w.lost.clone();
        if let Some(msg) = crate::cmd::file::lost_message(&x.file, w.version, &w.lost) {
            s.echo(format!("{}: {msg}.{kept}", x.file));
        }
        if w.associations > 0 {
            s.echo(format!(
                "{}: Not saved in the file: the dimension associations of {} dimension(s), which tie them to the objects they measure (an xref edited in place doesn't keep them yet).{kept}",
                x.file, w.associations
            ));
            not_saved.insert("dimension associations".into(), w.associations);
        }
        if !not_saved.is_empty() {
            out["notSaved"] = json!(not_saved);
        }
        let notes = w.notes.iter().map(|note| format!("{}: {note}", x.file)).collect();
        crate::cmd::file::report_dwg_notes(s, &mut out, notes);
    }
    Ok(out)
}

/// What writing an xref back did: the backup it kept, the version it was written at, what the
/// file couldn't keep ([`crate::cmd::file::lost_writing`]), what a DWG keeps only in part
/// ([`crate::cmd::file::dwg_notes`]), and how many dimensions were written without their
/// associations ([`put_edit`]).
struct Written {
    backup: Option<String>,
    version: Version,
    lost: std::collections::BTreeMap<String, usize>,
    notes: Vec<String>,
    associations: usize,
}

/// What [`commit_block`] put in the block.
struct Committed {
    /// How many objects the block has now.
    objects: usize,
    /// Those that were the drawing's or attached.
    added: HashSet<Handle>,
    /// The dimensions attached to objects when the edit ended, also to some not in the block.
    attached: HashSet<Handle>,
}

/// Replace the block's objects by the working set (and move the drawing objects added to it
/// into the block).
fn commit_block(nd: &mut Drawing, r: &RefEdit) -> Result<Committed> {
    // A drawing object REFSET added keeps its handle and owning space until this save moves it into
    // the definition. One that became locked while it stood in the edit would change both under its
    // lock, so the save is refused before an object leaves its space or takes a definition handle.
    // A picture the edit created has no earlier space to leave, and a source-backed one stays in
    // the definition it came from; both keep their existing answers.
    let locked: Vec<Handle> = r
        .items
        .iter()
        .filter(|i| i.source.is_none() && i.imported)
        .filter_map(|i| nd.entity(i.copy))
        .filter(|e| crate::image_lock::is_locked(e))
        .map(|e| e.handle)
        .collect();
    if !locked.is_empty() {
        return Err(bad(
            "refclose",
            format!("{} The edit was not saved (unlock the image, or end it with REFCLOSE Discard).", crate::image_lock::refusal_text(&locked)),
        ));
    }
    // The exact key: a block gone since must not send the edit to another spelling of its name.
    let (key, blk) = nd
        .blocks
        .get_key_value(&r.block)
        .map(|(key, blk)| (key.clone(), blk.clone()))
        .ok_or_else(|| bad("refclose", format!("block \"{}\" is gone; use REFCLOSE Discard", r.block)))?;
    let inv = r.to_world.inverse().ok_or_else(|| bad("refclose", "the reference can't be inverted; use REFCLOSE Discard"))?;
    let mut links = sources(r);
    // The handles of the objects new to the block first: `blocks` borrows the drawing.
    // Viewports stay on their layout, and so do the objects that clip them.
    let clips = clip_boundaries(nd, &r.space);
    let mut fresh = Vec::new();
    for i in r.items.iter().filter(|i| i.source.is_none()) {
        if clips.contains_key(&i.copy) || nd.space_of(i.copy).as_ref() != Some(&r.space) {
            continue;
        }
        if nd.entity(i.copy).is_some_and(|c| !matches!(c.kind, EntityKind::Viewport(_))) {
            fresh.push((i, nd.new_handle()));
        }
    }
    let mut ents: Vec<Entity> = Vec::new();
    let mut blocks = BlockBoundsCache::default();
    for e in blk.entities.iter() {
        match r.items.iter().find(|i| i.source == Some(e.handle)) {
            // A working object the user erased leaves the block.
            Some(i) => {
                if let Some(c) = nd.entity(i.copy) {
                    let saved = saved_object(&inv, r, &links, e, c);
                    refuse_overflow(nd, "refclose", &saved, i.copy, &mut blocks)?;
                    ents.push(saved);
                }
            }
            None => match r.released.iter().find(|x| x.handle == e.handle) {
                Some(x) => ents.push(x.clone()),
                None => ents.push((**e).clone()),
            },
        }
    }
    let mut moved = Vec::new();
    let mut added = HashSet::new();
    for (i, h) in fresh {
        if let Some(c) = nd.entity(i.copy) {
            let saved = to_block(&inv, r.heights, c, h);
            refuse_overflow(nd, "refclose", &saved, i.copy, &mut blocks)?;
            ents.push(saved);
            links.insert(i.copy, h);
            moved.push(i.copy);
            if i.imported || i.attached {
                added.insert(h);
            }
        }
    }
    let attached = ents.iter().filter(|e| matches!(&e.kind, EntityKind::Dimension(dm) if !dm.assoc.is_empty())).map(|e| e.handle).collect();
    // Dimensions and hatches follow the block's own objects again. What the edit erased or left
    // out of the block is in no one's reach there: links to it end.
    let kept: BTreeMap<Handle, Handle> = ents.iter().map(|e| (e.handle, e.handle)).collect();
    links.retain(|_, h| kept.contains_key(h));
    links.extend(kept);
    super::wblock::relink(&mut ents, &links);
    crate::assoc::resnap(nd, &mut ents);
    detach_parted_hatches(nd, r, &blk, &inv, &mut ents);
    if references_block(nd, &ents, &r.block) {
        return Err(bad("refclose", format!("Block \"{}\" would reference itself; remove that reference or use REFCLOSE Discard.", r.block)));
    }
    if let Some(why) = super::roomtag::invalid_redefinition(nd, &key, ents.iter()) {
        return Err(bad("refclose", why));
    }
    check_committed_images(&blk, r, nd, &ents)?;
    let n = ents.len();
    let mut store = EntityStore::new();
    for e in ents {
        store.push(e);
    }
    let mut nb = (*blk).clone();
    nb.entities = store;
    nd.blocks.insert(key, Arc::new(nb));
    for h in moved {
        nd.remove_entity(h);
    }
    // Both working and faded copies disappear when the edit ends. Keep any boundary
    // a viewport uses on the layout.
    let working = r.items.iter().filter(|i| i.source.is_some()).map(|i| i.copy);
    for copy in working.chain(r.ghosts.iter().map(|g| g.0)) {
        if let Some(vp) = clips.get(&copy)
            && let Some(c) = nd.entity(copy).map(|c| (**c).clone())
        {
            let clip = nd.add(&r.space, c.common, c.kind)?;
            nd.modify_entity(*vp, |e| {
                if let EntityKind::Viewport(v) = &mut e.kind {
                    v.clip = Some(clip);
                }
            })?;
        }
    }
    Ok(Committed { objects: n, added, attached })
}

// ---------------- writing an xref back ----------------

/// The images of the edited block of `nd` that came from the xref's drawing `src` and still name the file they did in
/// `before`, the drawing before the edit was committed: by handle, each with its name in `src`. So do those the edit made
/// that name such a file, as a copy does (by the name that reaches the file by its own place, not one that finds it only
/// beside the drawing: the copy keeps the file's full name then), but not those that were `added` from the drawing or
/// attached: there the name is from the drawing's folder.
fn own_image_names(before: &Drawing, nd: &Drawing, r: &RefEdit, added: &HashSet<Handle>, x: &XrefSource, src: &Drawing) -> BTreeMap<Handle, String> {
    let path = |st: &EntityStore, h: Handle| match &st.get(h)?.kind {
        EntityKind::Image(i) => Some(i.path.clone()),
        _ => None,
    };
    let theirs = match &x.block {
        None => Some(&src.model),
        Some(n) => src.block(n).map(|b| &b.entities),
    };
    let (Some(was), Some(now), Some(theirs)) = (before.block(&r.block), nd.block(&r.block), theirs) else { return BTreeMap::new() };
    let mut names = BTreeMap::new();
    let mut by_file = BTreeMap::new();
    for (h, source) in &x.sources {
        let (Some(file), Some(name)) = (path(&was.entities, *h), path(theirs, *source)) else { continue };
        if path(&now.entities, *h).as_ref() == Some(&file) {
            names.insert(*h, name.clone());
        }
        // A name that finds the file only beside the drawing is not the name of a copy of it: a file at the place it says
        // would be shown instead.
        if crate::cmd::image::names_directly(&name, &file, &x.file) {
            by_file.entry(file).or_insert(name);
        }
    }
    let sources: HashSet<Handle> = x.sources.iter().map(|(h, _)| *h).collect();
    for e in now.entities.iter().filter(|e| !sources.contains(&e.handle) && !added.contains(&e.handle)) {
        if let EntityKind::Image(i) = &e.kind
            && let Some(name) = by_file.get(&i.path)
        {
            names.insert(e.handle, name.clone());
        }
    }
    names
}

/// Write the edited block of `nd` (committed) into xref source `x`. `before` is the drawing, at `host`, as it was before
/// that: its block tells the objects taken out of the working set with edits from those taken out as they were.
fn write_back(before: &Drawing, nd: &Drawing, r: &RefEdit, done: &Committed, x: &XrefSource, host: Option<&str>) -> Result<Written> {
    let file = std::path::Path::new(&x.file);
    let real = std::path::Path::new(&x.real);
    // Under the automation roots, the file written and its backup, before anything is read or
    // written: roots put in force since the edit began hold too.
    for target in [real.to_path_buf(), crate::cmd::file::backup_path(real)] {
        crate::file_access::check_write(&target).map_err(|e| bad("refclose", format!("{e}; the edit stays open (REFCLOSE Discard ends it)")))?;
    }
    writable(file).map_err(|e| bad("refclose", format!("{e}; the edit stays open (REFCLOSE Discard ends it)")))?;
    still_leads_to(file, real).map_err(|e| bad("refclose", format!("{e}; the edit stays open (REFCLOSE Discard ends it)")))?;
    unchanged(file, x, load::stamp(file))?;
    let hooks = crate::cmd::file::io().ok_or_else(|| bad("refclose", "file formats are not available in this build"))?;
    let (mut src, read_as, _) = load::read_file(file).map_err(|e| bad("refclose", format!("{}: {e}", file.display())))?;
    // What is written over is what was just read, and that is the file the edit began with.
    unchanged(file, x, read_as)?;
    let mut nd = nd.clone();
    let own = own_image_names(before, &nd, r, &done.added, x, &src);
    crate::cmd::image::name_for_source(&mut nd, host, &src, &x.file, &r.block, &own);
    // What the file's labels hold is told apart before the edit, which can change their samples.
    // Only the labels of objects the edit worked on: the rest of the file stays as it was.
    let mut worked = working_handles(r, x, before.blocks.get(&r.block).map(AsRef::as_ref));
    super::roomtag::receive_source(&mut src, x.block.as_deref(), &worked);
    let (dropped, new) = put_edit(&nd, r, &done.attached, x, &mut src)?;
    worked.extend(new);
    let mut src = Arc::new(src);
    // A nested block edit changes only the labels drawn with that block, not others in a shared file.
    super::roomtag::refresh_source(&mut src, x.block.as_deref(), &worked)
        .map_err(|why| bad("refclose", format!("{}: {why}; it is not written (REFCLOSE Discard ends the edit)", file.display())))?;
    // The xref is loaded again from the file: one it could no longer load is not written.
    let objects = load::object_count(&src);
    if objects > load::MAX_XREF_OBJECTS {
        return Err(bad(
            "refclose",
            format!(
                "{} would hold {objects} objects, more than an xref loads ({}); it is not written (REFCLOSE Discard ends the edit)",
                file.display(),
                load::MAX_XREF_OBJECTS
            ),
        ));
    }
    // In the version and form the file was read in, not the writer's default (a DWG at 2004 or
    // later): a version change can lock out whoever made the file.
    let version = x.version.as_deref().and_then(Version::parse);
    let bytes = if version.is_none() && !x.binary {
        (hooks.write)(&src, &x.file)
    } else {
        let w = crate::cmd::file::write_as().ok_or_else(|| bad("refclose", "saving an xref in its own version is not available in this build"))?;
        w(&src, &x.file, &crate::cmd::file::SaveAs { version, binary: x.binary, portable_fonts: false })
    };
    let bytes = bytes.map_err(|e| bad("refclose", format!("writing {}: {e}", file.display())))?;
    let as_version =
        version.unwrap_or_else(|| src.header.get("ACADVER").and_then(cadcraft_doc::HVal::as_str).and_then(Version::for_acadver).unwrap_or_default());
    let lost = crate::cmd::file::lost_writing(&src, &x.file, as_version);
    let notes = if crate::cmd::file::drops_unknown(&x.file) { crate::cmd::file::dwg_notes(&src, as_version) } else { Vec::new() };
    // Once more just before the file is replaced: another program may have saved it while the
    // new file was made. (Without a lock every writer honours, this narrows the window; it
    // can't close it.)
    unchanged(file, x, load::stamp(file))?;
    let backup = replace_file(file, real, &bytes).map_err(|e| bad("refclose", e))?;
    Ok(Written { backup, version: as_version, lost, notes, associations: dropped })
}

/// Refuse a save when the block being edited shows something else than the file the edit began with:
/// its xref is not loaded or no longer one, or an object of the block was not there then. Loading an
/// xref gives its objects new handles, so another file and a reload show here. Another order or
/// fewer objects (BATTMAN, AUDIT) are changes to the block itself, and are saved.
fn still_the_block_opened(d: &Drawing, r: &RefEdit, x: &XrefSource) -> Result<()> {
    let opened: HashSet<Handle> = x.sources.iter().map(|(h, _)| *h).collect();
    let same = d.block(&x.xref).is_some_and(|b| b.xref_path.is_some() && b.xref_status == XrefStatus::Loaded)
        && d.blocks.get(&r.block).is_some_and(|b| b.entities.iter().all(|e| opened.contains(&e.handle)));
    if same {
        return Ok(());
    }
    Err(bad(
        "refclose",
        format!(
            "xref \"{}\" is not as it was when the edit began, so {} is not overwritten; the edit stays open: UNDO what changed the xref, or end the edit with REFCLOSE Discard",
            x.xref, x.file
        ),
    ))
}

/// Refuse when `now` (the xref's file as it is, or as just read) is not the file the edit began
/// with; an unknown stamp counts as changed.
fn unchanged(file: &std::path::Path, x: &XrefSource, now: Option<load::Stamp>) -> Result<()> {
    if x.stamp.is_none() || now != x.stamp {
        return Err(bad(
            "refclose",
            format!("{} changed since the edit began; it is not overwritten (REFCLOSE Discard ends the edit)", file.display()),
        ));
    }
    Ok(())
}

/// The handles, in the xref's file, of the objects the edit worked on: those of its working set
/// (also one erased during the edit), and those taken out of the set (REFSET Remove) with edits,
/// which are written back with them. One taken out as it was (`before` holds the block as the edit
/// found it) is carried through as it is.
fn working_handles(r: &RefEdit, x: &XrefSource, before: Option<&Block>) -> HashSet<Handle> {
    let map: HashMap<Handle, Handle> = x.sources.iter().copied().collect();
    // One left alone went back as the block's own object ([`saved_object`]).
    let changed = |e: &Entity| before.and_then(|b| b.entities.get(e.handle)).is_none_or(|orig| *e != **orig);
    let released = r.released.iter().filter(|e| changed(e)).map(|e| e.handle);
    r.items.iter().filter_map(|i| i.source).chain(released).filter_map(|h| map.get(&h).copied()).collect()
}

/// Put the edited block of `nd` (committed) into `src`, the xref's drawing as read: its objects
/// with their source handles and names, and the host symbols they use. Returns how many of the
/// dimensions written lose associations: those of the file's own dimensions (loading the xref
/// dropped them; a dimension erased during the edit isn't written, so it doesn't count) and those
/// of a dimension drawn during the edit and `attached` to objects, of the xref or of the host; and
/// the handles the objects new to the file got.
fn put_edit(nd: &Drawing, r: &RefEdit, attached: &HashSet<Handle>, x: &XrefSource, src: &mut Drawing) -> Result<(usize, Vec<Handle>)> {
    let file = std::path::Path::new(&x.file);
    let blk = nd.block(&r.block).ok_or_else(|| bad("refclose", format!("block \"{}\" is gone", r.block)))?;
    if let Some(name) = &x.block
        && let Some(why) = super::roomtag::invalid_redefinition(src, name, blk.entities.iter().map(AsRef::as_ref))
    {
        return Err(bad("refclose", why));
    }
    let prefix = format!("{}|", x.xref);
    let map: HashMap<Handle, Handle> = x.sources.iter().copied().collect();
    let mut ents: Vec<Entity> = Vec::new();
    let mut file_handles: BTreeMap<Handle, Handle> = BTreeMap::new();
    let mut wanted: Vec<(Sym, String)> = Vec::new();
    // The file's own dimensions attached to objects, in the part the edit replaces.
    let replaced = match &x.block {
        None => Some(&src.model),
        Some(n) => src.block(n).map(|b| &b.entities),
    };
    let associative: HashSet<Handle> = replaced
        .map(|st| st.iter().filter(|e| matches!(&e.kind, EntityKind::Dimension(dm) if !dm.assoc.is_empty())).map(|e| e.handle).collect())
        .unwrap_or_default();
    // The XDATA layer names each object of the file had: one that stays is not brought in.
    let had: HashMap<Handle, Vec<String>> = replaced
        .map(|st| {
            st.iter()
                .map(|e| (e.handle, cadcraft_doc::xdata_layer_names(&e.common.xdata).map(str::to_string).collect::<Vec<_>>()))
                .filter(|(_, names)| !names.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let mut dropped = 0usize;
    let mut added = Vec::new();
    // The XDATA layer names the edit brings into the file.
    let mut written = Vec::new();
    for e in blk.entities.iter() {
        let mut e = (**e).clone();
        let source = map.get(&e.handle).copied();
        let host_assoc = attached.contains(&e.handle);
        let to = source.unwrap_or_else(|| src.new_handle());
        file_handles.insert(e.handle, to);
        e.handle = to;
        if source.is_none() {
            added.push(e.handle);
            super::roomtag::cut(&mut e);
        }
        rename_into_source(&mut e, &prefix, &mut wanted);
        let was = had.get(&e.handle);
        let new = cadcraft_doc::xdata_layer_names(&e.common.xdata).filter(|n| !was.is_some_and(|w| w.iter().any(|x| x == n)));
        written.extend(new.map(str::to_string));
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.assoc.clear();
        }
        if host_assoc || source.is_some_and(|h| associative.contains(&h)) {
            dropped = dropped.saturating_add(1);
        }
        ents.push(e);
    }
    // Hatches name their boundary objects by the handles these have in the file.
    let mut store = EntityStore::new();
    for mut e in ents {
        follow_links(&mut e.kind, &file_handles);
        store.push(e);
    }
    let own_layers = src.layers.len();
    let own_blocks: HashSet<String> = src.blocks.keys().cloned().collect();
    bring_symbols(nd, src, &prefix, wanted, MAX_SYMBOLS)?;
    let brought = src.blocks.iter().filter(|(n, _)| !own_blocks.contains(*n)).flat_map(|(_, b)| b.entities.iter());
    written.extend(brought.flat_map(|e| cadcraft_doc::xdata_layer_names(&e.common.xdata)).map(str::to_string));
    match &x.block {
        None => src.model = store,
        Some(name) => {
            let key = super::block_entry(src, name)
                .map(|(key, _)| key.clone())
                .ok_or_else(|| bad("refclose", format!("block \"{name}\" is gone from {}", file.display())))?;
            if let Some(b) = src.blocks.get_mut(&key) {
                Arc::make_mut(b).entities = store;
            }
        }
    }
    // What XDATA alone names doesn't go beside a layer of the file spelled otherwise.
    crate::cmd::drop_xdata_respellings(src, own_layers, &[]);
    crate::cmd::respell_xdata_layers(src, written.iter().map(String::as_str));
    Ok((dropped, added))
}

/// Refuse a save when `file` no longer leads to `real` (the file the edit began with), or `real`
/// is no longer a plain file: a symbolic link put at either since would send the edit to another
/// file.
fn still_leads_to(file: &std::path::Path, real: &std::path::Path) -> std::result::Result<(), String> {
    let now = std::fs::canonicalize(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let plain = std::fs::symlink_metadata(real).is_ok_and(|m| m.is_file());
    if now != real || !plain {
        return Err(format!(
            "{} leads to another file than when the edit began (a symbolic link was put there); it is not overwritten",
            file.display()
        ));
    }
    Ok(())
}

/// Symbol names of a host object as the xref's drawing has them: `xref|name` loses its prefix;
/// the host's own symbols keep their names and are noted in `wanted` (copied into the drawing).
fn rename_into_source(e: &mut Entity, prefix: &str, wanted: &mut Vec<(Sym, String)>) {
    let found = std::cell::RefCell::new(Vec::new());
    load::rename_refs(e, &|sym, n| {
        if load::has_prefix(n, prefix) {
            return n.get(prefix.len()..).map(str::to_string);
        }
        found.borrow_mut().push((sym, n.to_string()));
        None
    });
    wanted.extend(found.into_inner());
}

/// Most distinct symbols [`bring_symbols`] looks at for one save (hostile drawings: blocks naming
/// blocks naming blocks…).
const MAX_SYMBOLS: usize = 100_000;

/// Copy the host's symbols that objects written into `src` use and `src` lacks (layers,
/// linetypes, text, dimension, multileader and table styles, and blocks with what they use in
/// turn). Only distinct names count against `cap`; past it the save is refused rather than
/// written with symbols missing.
fn bring_symbols(host: &Drawing, src: &mut Drawing, prefix: &str, mut wanted: Vec<(Sym, String)>, cap: usize) -> Result<()> {
    let mut seen: HashSet<(Sym, String)> = HashSet::new();
    let mut blocks: Vec<String> = Vec::new();
    while let Some((sym, name)) = wanted.pop() {
        if name.is_empty() || !seen.insert((sym, name.to_ascii_uppercase())) {
            continue;
        }
        if seen.len() > cap {
            return Err(bad("refclose", format!("the edit uses more than {cap} symbols; the xref is not written (REFCLOSE Discard ends the edit)")));
        }
        if sym == Sym::Block {
            blocks.push(name.clone());
        }
        bring_symbol(host, src, prefix, sym, &name, &mut wanted)?;
    }
    // A block the written objects name that the drawing still lacks (an xref of the host, added
    // with REFSET) would leave a reference to nothing in the file: refused, nothing written. Only
    // names the edit brings in are checked: a reference the file already had (named `xref|name`
    // in the host) is written as it was, even to a block the file doesn't define.
    if let Some(name) = blocks.iter().find(|n| src.block(n).is_none()) {
        return Err(unwritable_block(name));
    }
    Ok(())
}

/// The refusal for a block the edit uses that the xref's drawing can't take.
fn unwritable_block(name: &str) -> crate::EngineError {
    bad(
        "refclose",
        format!(
            "the edit uses block \"{name}\", which can't be written into the xref's drawing (an xref of this drawing, or a block it doesn't define); remove it from the working set (REFSET) or use REFCLOSE Discard"
        ),
    )
}

/// The blocks dimension style `t` of `host` draws its arrowheads with: the names `host` defines as
/// blocks (a built-in arrowhead name is drawn in code, not a block), as the xref's drawing names
/// them.
fn arrow_blocks(host: &Drawing, t: &cadcraft_doc::DimStyle, prefix: &str) -> Vec<(Sym, String)> {
    [&t.arrow_block, &t.arrow_block1, &t.arrow_block2, &t.leader_arrow_block]
        .into_iter()
        .map(|n| n.trim())
        // A name with the xref's prefix is a block of the xref's own file: nothing to bring, and
        // its bare name must not be taken for a block (or an xref) of the host with that name.
        .filter(|n| !n.is_empty() && !load::has_prefix(n, prefix) && host.block(n).is_some())
        .map(|n| (Sym::Block, n.to_string()))
        .collect()
}

/// Whether block `h` of the host defines what block `s` of the xref's drawing does: the same base
/// point and the same objects in the same order, each compared whole (attribute definitions
/// included) but for its own handle, with the symbols it uses named as the xref's drawing names
/// them. The names its objects use are put in `uses`. One pass over the two definitions, copying
/// one object at a time; it stops at the first difference.
fn same_definition(h: &Block, s: &Block, prefix: &str, uses: &mut Vec<(Sym, String)>) -> bool {
    h.base == s.base
        && h.entities.len() == s.entities.len()
        && h.entities.iter().zip(s.entities.iter()).all(|(a, b)| {
            let mut a = (**a).clone();
            a.handle = b.handle;
            rename_into_source(&mut a, prefix, uses);
            a == **b
        })
}

/// Copy host symbol `name` of kind `sym` into `src` when `src` lacks it, queueing what it uses.
/// Refused when `src` defines a block `name` differently from the host: the objects written would
/// show the file's block, not the one they showed in the host. A linetype name `src` already
/// defines keeps `src`'s dashes.
fn bring_symbol(host: &Drawing, src: &mut Drawing, prefix: &str, sym: Sym, name: &str, wanted: &mut Vec<(Sym, String)>) -> Result<()> {
    let name = name.to_string();
    {
        match sym {
            Sym::Layer => {
                if name != "0"
                    && src.layer(&name).is_none()
                    && let Some(l) = host.layer(&name)
                {
                    wanted.push((Sym::Linetype, l.linetype.clone()));
                    src.layers.push(l.clone());
                }
            }
            Sym::Linetype => {
                let builtin = ["ByLayer", "ByBlock", "Continuous"].iter().any(|n| n.eq_ignore_ascii_case(&name));
                if !builtin
                    && src.linetype(&name).is_none()
                    && let Some(t) = host.linetype(&name)
                {
                    // The text styles its text elements are drawn in.
                    wanted.extend(t.pattern.iter().filter_map(|e| e.style.clone()).map(|s| (Sym::Style, s)));
                    src.linetypes.push(t.clone());
                }
            }
            Sym::Style => {
                if src.text_style(&name).is_none()
                    && let Some(t) = host.text_style(&name)
                {
                    src.text_styles.push(t.clone());
                }
            }
            Sym::DimStyle => {
                if src.dim_style(&name).is_none()
                    && let Some(t) = host.dim_style(&name)
                {
                    wanted.push((Sym::Style, t.text_style.clone()));
                    wanted.extend(arrow_blocks(host, t, prefix));
                    let mut t = t.clone();
                    // A style saved from an xref's dimension names the xref's linetypes.
                    for l in load::dim_style_linetypes(&mut t) {
                        if load::has_prefix(l, prefix) {
                            l.drain(..prefix.len());
                        } else {
                            wanted.push((Sym::Linetype, l.clone()));
                        }
                    }
                    src.dim_styles.push(t);
                }
            }
            Sym::Block => {
                let Some(b) = host.block(&name) else { return Ok(()) };
                // An xref of the host can't go into the file, whether or not the file has a block
                // of that name: with one, the reference would be written and show the file's block.
                if b.xref_path.is_some() {
                    return Err(unwritable_block(&name));
                }
                if let Some(have) = src.block(&name) {
                    // The same block (its objects may name blocks that differ in turn): kept.
                    let mut uses = Vec::new();
                    if !same_definition(b, have, prefix, &mut uses) {
                        return Err(bad(
                            "refclose",
                            format!(
                                "the edit uses block \"{name}\" of this drawing, and the xref's drawing defines a different block of that name; remove its references from the working set (REFSET) or use REFCLOSE Discard"
                            ),
                        ));
                    }
                    wanted.extend(uses);
                } else {
                    let mut nb = (**b).clone();
                    let mut store = EntityStore::new();
                    for e in b.entities.iter() {
                        let mut e = (**e).clone();
                        e.handle = src.new_handle();
                        rename_into_source(&mut e, prefix, wanted);
                        store.push(e);
                    }
                    nb.entities = store;
                    src.blocks.insert(nb.name.clone(), Arc::new(nb));
                }
            }
            Sym::MLeaderStyle => {
                let have = src.mleader_styles.iter().any(|t| t.name.eq_ignore_ascii_case(&name));
                if !have && let Some(t) = host.mleader_styles.iter().find(|t| t.name.eq_ignore_ascii_case(&name)) {
                    wanted.push((Sym::Style, t.text_style.clone()));
                    src.mleader_styles.push(t.clone());
                }
            }
            Sym::TableStyle => {
                let have = src.table_styles.iter().any(|t| t.name.eq_ignore_ascii_case(&name));
                if !have && let Some(t) = host.table_styles.iter().find(|t| t.name.eq_ignore_ascii_case(&name)) {
                    wanted.extend(t.cell_styles.iter().map(|c| (Sym::Style, c.text_style.clone())));
                    src.table_styles.push(t.clone());
                }
            }
        }
    }
    Ok(())
}

/// Replace the xref's file (`file` as the xref names it, `real` the file it leads to) by `bytes`,
/// the way SAVE replaces a drawing: the old file is kept as its `.bak` (when ISAVEBAK is on)
/// ([`crate::cmd::file::backup_path`]: `site.dwg` as `site.bak`, `site.dxf` as `site.dxf.bak`),
/// and the new one goes into a fresh, exclusively created temporary file that is renamed over
/// `real` ([`crate::atomic_write`]). A symbolic link planted at the temporary or backup path is
/// never written through, and a link at `real` is replaced, not followed. Returns the backup's
/// path (`None` when none was kept).
fn replace_file(file: &std::path::Path, real: &std::path::Path, bytes: &[u8]) -> std::result::Result<Option<String>, String> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (file, real, bytes);
        Err("files are not available on the web".into())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // As SAVE: ISAVEBAK off keeps no backup.
        let kept = if crate::autosave::isavebak() {
            crate::cmd::file::backup(real)
                .map_err(|e| format!("the backup copy of {} could not be written ({e}); it is unchanged", file.display()))?
        } else {
            false
        };
        let permissions = std::fs::symlink_metadata(real).ok().filter(std::fs::Metadata::is_file).map(|m| m.permissions());
        crate::atomic_write::write_atomic_with(real, permissions, |f| std::io::Write::write_all(f, bytes))
            .map_err(|e| format!("{} can't be replaced: {e}; it is unchanged", file.display()))?;
        // Named beside the file as the xref names it, unless that name is itself a link.
        let shown = if std::fs::symlink_metadata(file).is_ok_and(|m| m.file_type().is_symlink()) { real } else { file };
        Ok(kept.then(|| crate::cmd::file::backup_path(shown).to_string_lossy().into_owned()))
    }
}

// ---------------- while editing ----------------

/// A locked image the edit left where the reference showed it must map back to exactly the
/// block's own placement (the inverse of `to_world`) and keep its lock. A deliberate edit
/// (unlock, move, lock again) is not compared to the reference: it is what the drafter chose.
fn check_committed_images(blk: &cadcraft_doc::Block, r: &RefEdit, nd: &Drawing, ents: &[Entity]) -> Result<()> {
    for e in blk.entities.iter().filter(|e| matches!(e.kind, cadcraft_doc::EntityKind::Image(_))) {
        let Some(item) = r.items.iter().find(|i| i.source == Some(e.handle)) else { continue };
        let Some(copy) = nd.entity(item.copy) else { continue };
        // The working copy is what the block gets: a writer that rebuilt the object would drop
        // the lock here while the copy still has it.
        if let (cadcraft_doc::EntityKind::Image(_), Some(now)) = (&copy.kind, ents.iter().find(|x| x.handle == e.handle))
            && copy.common.image_position_locked()
            && !now.common.image_position_locked()
        {
            return Err(bad(
                "refclose",
                format!("Image {} would lose its locked position; the edit was not saved (use REFCLOSE Discard).", e.handle.hex()),
            ));
        }
    }
    Ok(())
}

/// The objects of model space and the layouts that are new since the drawing was `before`: their
/// handles were given out since. An object erased before then that `entdel` brought back is not:
/// its handle is below the seed, or, a file's handle in the reserved range, was never given out.
fn new_since<'a>(before: &'a Drawing, d: &'a Drawing) -> impl Iterator<Item = Handle> + 'a {
    std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .flat_map(|store| store.iter().map(|e| e.handle))
        .filter(move |h| h.0 >= before.handseed && d.gave_out(*h) && before.entity(*h).is_none())
}

/// Whether `h` is on a layout of `d` that is not in `before`.
fn on_new_layout(before: &Drawing, d: &Drawing, h: Handle) -> bool {
    d.layouts.iter().any(|l| before.layout(&l.name).is_none() && l.entities.contains(h))
}

/// After a command ran: objects it created join the working set, and a command that changed
/// anything outside the working set is undone (returns the reason).
pub(crate) fn after_command(s: &mut Session, before: &Arc<Drawing>, id: &str) -> Option<String> {
    if matches!(id, "refedit" | "refset" | "refclose") || !crate::cmd::find_command(id).is_some_and(|c| c.undoable) {
        return None;
    }
    let st = s.state_mut().ok()?;
    if Arc::ptr_eq(before, &st.doc) {
        return None;
    }
    // A command that began before the open edit (outside one, or in an earlier one) is not held to
    // the working set, and what it goes on to do with the new objects can't be told.
    let from_outside = st.doc.refedit.as_ref().is_some_and(|ra| before.refedit.as_ref().is_none_or(|rb| rb.instance != ra.instance));
    if from_outside {
        // What it drew in this edit (not what the drawing held when the edit began) is counted when
        // Discard keeps it, whatever edit, or none, the command began in.
        let drawn: Vec<Handle> = st.doc.refedit.as_ref().map_or_else(Vec::new, |ra| {
            new_since(before, &st.doc).filter(|h| !ra.owns(*h) && !ra.originals.contains(*h) && !on_new_layout(before, &st.doc, *h)).collect()
        });
        if let Some(r) = Arc::make_mut(&mut st.doc).refedit.as_mut() {
            r.begun_outside = true;
            r.outside_made.extend(drawn);
        }
    }
    let rb = before.refedit.as_ref()?;
    let ra = st.doc.refedit.as_ref().filter(|ra| ra.insert == rb.insert)?;
    // The working set as it was when the command began and as it is now: an object REFSET added while
    // a typed command was waiting is the working set's, and the command may change it.
    let owned: HashSet<Handle> = rb.items.iter().chain(&ra.items).map(|i| i.copy).chain(rb.ghosts.iter().map(|g| g.0)).chain([rb.insert]).collect();
    let stores = |d: &Drawing| std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).cloned().collect::<Vec<_>>();
    let touched = stores(before)
        .iter()
        .any(|store| store.iter().any(|e| !owned.contains(&e.handle) && !st.doc.entity(e.handle).is_some_and(|a| Arc::ptr_eq(a, e))));
    // Only for a command begun in this edit: bringing back the start of one begun in an earlier edit
    // would put that closed edit in place of this one.
    if touched && rb.instance == ra.instance {
        st.restore_drawing(before.clone());
        return Some("Only the working set can be edited during REFEDIT (REFSET adds objects, REFCLOSE ends the edit).".into());
    }
    // A layout made by the command keeps its own objects (LAYOUT New and Copy): they join neither
    // the working set nor what Discard removes, so Save leaves them on the layout too.
    // One REFSET removed while the command waited is not the command's to add again. A command
    // that was still running when REFCLOSE ended its edit goes on in this one with
    // `begun_outside` set (above), so Discard removes none of these: they are recorded for it to
    // count what it keeps. What the drawing held when this edit began (what the command, or any
    // other, drew before it) is the drawing's, not the edit's.
    let new: Vec<Handle> = new_since(before, &st.doc)
        .filter(|h| !ra.owns(*h) && !ra.created.contains(h) && !ra.originals.contains(*h) && !on_new_layout(before, &st.doc, *h))
        .collect();
    if new.is_empty() {
        return None;
    }
    // A copy names the file its original does. When the xref and this drawing both have an image of that name in the edit,
    // it is taken to be a copy of this drawing's, whose picture it shows.
    let image = |d: &Drawing, h: Handle| match &d.entity(h)?.kind {
        EntityKind::Image(i) => Some(i.path.clone()),
        _ => None,
    };
    // Those REFSET added while the command waited are there only now.
    let had = rb.items.iter().map(|i| (before, i)).chain(ra.items.iter().map(|i| (&st.doc, i)));
    let ours: HashSet<String> = had.filter(|(_, i)| i.imported || i.attached).filter_map(|(d, i)| image(d, i.copy)).collect();
    let attached = |h: Handle| image(&st.doc, h).is_some_and(|path| id == "imageattach" || ours.contains(&path));
    let items: Vec<WorkItem> = new.iter().map(|&copy| WorkItem { copy, source: None, imported: false, attached: attached(copy) }).collect();
    if let Some(r) = Arc::make_mut(&mut st.doc).refedit.as_mut() {
        r.created.extend(new);
        r.items.extend(items);
    }
    None
}

/// Why UNDO stops before bringing back `snap` while the drawing is `cur`: `snap` holds an edit of
/// an xref in place whose file REFCLOSE Save has written since (`cur` shows the xref loaded again
/// from the file as written, so its stamp is no longer the one the edit began with). Brought back,
/// that edit could never be saved (its file changed since it began) and the drawing would show the
/// xref as it was before the save. A discarded edit leaves the xref's stamp as it was: it comes
/// back with UNDO as any other step.
pub(crate) fn undo_barrier(cur: &Drawing, snap: &Drawing) -> Option<String> {
    let x = snap.refedit.as_ref()?.xref.as_ref()?;
    let now = cur.block(&x.xref).and_then(|b| b.xref_stamp);
    (now != x.stamp).then(|| format!("The reference edit was saved to {}, so it can't be undone; the drawing stays as saved.", x.file))
}

/// Whether the step from `snap` to `after`, the drawing it led to, is a REFCLOSE Save that wrote an
/// xref's file. [`undo_barrier`] also stops at a step that reloads or detaches the xref during its
/// edit, and at a Discard after one; those wrote nothing. A save ends its edit and changes the
/// xref's stamp in one step. A LISP routine's steps come as one: when that one also detaches the
/// xref, it counts as a save, since it may hold one.
pub(crate) fn saves_xref(snap: &Drawing, after: &Drawing) -> bool {
    let Some(x) = snap.refedit.as_ref().and_then(|r| r.xref.as_ref()) else { return false };
    let still_open = after.refedit.as_ref().and_then(|r| r.xref.as_ref()).is_some_and(|now| now.xref == x.xref && now.stamp == x.stamp);
    let stamp = |d: &Drawing| d.block(&x.xref).and_then(|b| b.xref_stamp);
    !still_open && stamp(after) != stamp(snap) && undo_barrier(after, snap).is_some()
}

/// Whether block `name` may not be redefined now: REFEDIT edits it in place, or it is the xref whose
/// block is being edited.
pub(crate) fn holds_block(d: &Drawing, name: &str) -> bool {
    d.refedit.as_ref().is_some_and(|r| r.block == name || r.xref.as_ref().is_some_and(|x| x.xref == name))
}

/// Refuse to rename `name` when it is a symbol of the xref being edited in place (`site|Walls`):
/// REFCLOSE Save knows the file's own symbols by those names, and would write the new name into the
/// file as another symbol, also on the objects the edit doesn't touch.
pub(crate) fn check_rename(d: &Drawing, cmd: &str, name: &str) -> Result<()> {
    let Some(x) = d.refedit.as_ref().and_then(|r| r.xref.as_ref()) else { return Ok(()) };
    match name.trim().split_once('|') {
        Some((xref, _)) if xref.eq_ignore_ascii_case(&x.xref) => {
            Err(bad(cmd, format!("\"{name}\" belongs to xref \"{}\", which is being edited in place; finish with REFCLOSE first", x.xref)))
        }
        _ => Ok(()),
    }
}

/// Whether `h` may not be edited because a reference is being edited and it is not in the working set.
pub(crate) fn locked(d: &Drawing, h: Handle) -> bool {
    d.refedit.as_ref().is_some_and(|r| !r.is_working(h))
}

// ---------------- interactive ----------------

/// REFEDIT at the command line: "Select reference", then "Select nesting level [OK/Next]" when
/// the reference has others nested in it.
#[derive(Default)]
struct RefeditM {
    sel: SelectPhase,
    picked: Option<Handle>,
    levels: Vec<(Vec<Handle>, String)>,
    at: usize,
}

impl RefeditM {
    fn picked(&mut self, s: &mut Session, hs: &[Handle]) -> Result<Step> {
        let d = s.doc()?;
        let Some(h) = hs.iter().copied().find(|h| d.entity(*h).is_some_and(|e| matches!(e.kind, EntityKind::Insert(_)))) else {
            s.echo("Select a block or xref reference.");
            self.sel = SelectPhase::single();
            return Ok(Step::Continue);
        };
        self.levels = level_list(d, h)?;
        self.picked = Some(h);
        if self.levels.len() > 1 {
            self.echo_level(s);
            return Ok(Step::Continue);
        }
        self.finish(s)
    }
    fn echo_level(&self, s: &mut Session) {
        if let Some((path, name)) = self.levels.get(self.at) {
            s.echo(format!("Reference name: {name}{}", if path.is_empty() { String::new() } else { format!(" (nested {} deep)", path.len()) }));
        }
    }
    fn finish(&mut self, s: &mut Session) -> Result<Step> {
        let Some(h) = self.picked else { return Ok(Step::Cancel) };
        let path = self.levels.get(self.at).map(|(p, _)| hexes(p.iter().copied())).unwrap_or_default();
        let r = run_refedit(s, &json!({ "handle": h.hex(), "path": path }))?;
        let n = r["working"].as_array().map_or(0, Vec::len);
        s.set_selection(Vec::new());
        s.echo(format!("{n} object(s) in the working set. Use REFCLOSE to save or discard the changes."));
        Ok(Step::Done)
    }
}

impl Interactive for RefeditM {
    fn name(&self) -> &'static str {
        "REFEDIT"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        self.sel = SelectPhase::begin(s);
        self.sel.single = true;
        if self.sel.done {
            let hs = self.sel.picked.clone();
            return self.picked(s, &hs);
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if self.picked.is_none() {
            return Prompt::new("Select reference", Accept::SELECT);
        }
        Prompt::new("Select nesting level", Accept::TEXT).kw(&["OK", "Next"]).default("Next")
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if matches!(i, Input::Cancel) {
            return Ok(Step::Cancel);
        }
        if self.picked.is_none() {
            return match self.sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Empty => Ok(Step::Done),
                SelOutcome::Done(hs) => self.picked(s, &hs),
            };
        }
        let k = match &i {
            Input::Keyword(k) | Input::Text(k) => k.trim().to_ascii_lowercase(),
            Input::Enter => "next".into(),
            _ => return Ok(Step::Continue),
        };
        if k.starts_with('o') {
            return self.finish(s);
        }
        if k.starts_with('n') {
            self.at = (self.at + 1) % self.levels.len().max(1);
            self.echo_level(s);
        }
        Ok(Step::Continue)
    }
}

#[derive(Default)]
enum RStage {
    #[default]
    Mode,
    Pick(bool),
}

#[derive(Default)]
struct RefsetM {
    stage: RStage,
    sel: SelectPhase,
}

impl Interactive for RefsetM {
    fn name(&self) -> &'static str {
        "REFSET"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        active(s, "refset").map(|_| Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.stage {
            RStage::Mode => {
                let mut p = Prompt::new("Enter an option [Add/Remove] <Add>", Accept::TEXT);
                p.keywords = vec!["Add".into(), "Remove".into()];
                p.default = Some("Add".into());
                p
            }
            RStage::Pick(remove) => {
                let mut p = self.sel.prompt();
                p.message = format!("Select objects to {}", if remove { "remove" } else { "add" });
                p
            }
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.stage {
            RStage::Mode => {
                let remove = match i {
                    Input::Keyword(k) | Input::Text(k) => k.to_ascii_lowercase().starts_with('r'),
                    Input::Enter => false,
                    _ => return Ok(Step::Cancel),
                };
                self.sel = SelectPhase::begin(s);
                self.stage = RStage::Pick(remove);
                if self.sel.done {
                    let hs = self.sel.picked.clone();
                    return self.finish(s, remove, &hs);
                }
                Ok(Step::Continue)
            }
            RStage::Pick(remove) => match self.sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Empty => Ok(Step::Done),
                SelOutcome::Done(hs) => self.finish(s, remove, &hs),
            },
        }
    }
}

impl RefsetM {
    fn finish(&mut self, s: &mut Session, remove: bool, hs: &[Handle]) -> Result<Step> {
        let r = if remove { apply_refset(s, &[], hs) } else { apply_refset(s, hs, &[]) }?;
        s.echo(format!("{} object(s) in the working set.", r.get("working").and_then(Value::as_array).map_or(0, Vec::len)));
        s.set_selection(Vec::new());
        Ok(Step::Done)
    }
}

struct RefcloseM;

impl Interactive for RefcloseM {
    fn name(&self) -> &'static str {
        "REFCLOSE"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        let mut p = Prompt::new("Enter option [Save/Discard reference changes] <Save>", Accept::TEXT);
        p.keywords = vec!["Save".into(), "Discard".into()];
        p.default = Some("Save".into());
        p
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let save = match i {
            Input::Keyword(k) | Input::Text(k) => !k.to_ascii_lowercase().starts_with('d'),
            Input::Enter => true,
            _ => return Ok(Step::Cancel),
        };
        let r = close(s, save)?;
        s.echo(match (save, r.get("file").and_then(Value::as_str)) {
            (true, Some(f)) => match r["backup"].as_str() {
                Some(b) => format!("Reference changes saved to {f} (the previous file is kept as {b})."),
                None => format!("Reference changes saved to {f}."),
            },
            (true, None) => "Reference changes saved.".to_string(),
            (false, _) => "Reference changes discarded.".to_string(),
        });
        if let Some(message) = r["message"].as_str() {
            s.echo(message);
        }
        Ok(Step::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review of #2355: the budget counted every queued reference, so a host-only layer queued
    /// first was skipped once enough repeated ones followed it, and the file was written without
    /// it. Only distinct names count now, and running out refuses the save.
    #[test]
    fn repeated_symbols_do_not_use_up_the_budget() {
        let mut host = Drawing::new_metric();
        host.layers.push(cadcraft_doc::Layer { name: "Added".into(), ..cadcraft_doc::Layer::default() });
        let mut wanted = vec![(Sym::Layer, "Added".to_string())];
        for _ in 0..1000 {
            wanted.push((Sym::Layer, "0".into()));
            wanted.push((Sym::Linetype, "ByLayer".into()));
        }
        // Distinct: ByLayer, 0, Added and its linetype.
        let mut src = Drawing::new_metric();
        bring_symbols(&host, &mut src, "x|", wanted.clone(), 4).unwrap();
        assert!(src.layer("Added").is_some(), "the layer queued first is copied");
        let mut src = Drawing::new_metric();
        assert!(bring_symbols(&host, &mut src, "x|", wanted, 2).is_err(), "past the budget the save is refused");
    }
}
