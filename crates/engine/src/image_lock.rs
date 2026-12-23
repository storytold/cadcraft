//! Raster image position locking.
//!
//! The lock is the image entity's own xdata ([`cadcraft_doc::IMAGE_LOCK_APP`]), so it belongs to
//! the image in every store (model space, a layout or a block definition) and survives saving and
//! reopening. It protects only the image's local placement: insertion point, basis vectors and
//! stored pixel size. A containing block reference keeps its own transform: moving a parent block
//! carries the image with it. Copies place new objects and are allowed; a copy keeps the lock
//! xdata because it is part of the entity.

use std::sync::Arc;

use cadcraft_doc::{Drawing, Entity, EntityKind, EntityStore, Handle, Image, MAX_BLOCK_DEPTH};
use cadcraft_geom::Vec3;

use crate::{EngineError, Result, Session};

/// Where an image entity is kept. A block definition's coordinates are shared by every reference
/// of that block.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ImageStore {
    Model,
    Paper(String),
    Block(String),
}

/// Whether `e` is a raster image whose position is locked.
pub fn is_locked(e: &Entity) -> bool {
    matches!(e.kind, EntityKind::Image(_)) && e.common.image_position_locked()
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    a == b || (a.is_finite() && b.is_finite() && (a - b).abs() <= tol)
}

fn near_point3(a: Vec3, b: Vec3, tol: f64) -> bool {
    near(a.x, b.x, tol) && near(a.y, b.y, tol) && near(a.z, b.z, tol)
}

fn relative(a: f64, b: f64) -> f64 {
    1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn near_point3_relative(a: Vec3, b: Vec3) -> bool {
    near_point3(a, b, 1e-9 * a.len().max(b.len()).max(1.0))
}

/// A direct placement change compared exactly: whether two images are in the same place, field
/// for field — insertion point, both basis vectors and stored pixel size. A writer that stores the
/// values it was given changes the placement whenever any field differs, however small the
/// difference is, so no roundoff allowance may authorize a direct write.
pub fn same_placement_exactly(a: &Image, b: &Image) -> bool {
    a.insert == b.insert && a.u == b.u && a.v == b.v && a.size == b.size
}

/// The same, for an editor that mapped the placement through a transform and back (REFEDIT's
/// working copies, BEDIT's base translation): floating-point roundoff there is relative to the
/// coordinate magnitude, so at x = 1e9 a few 1e-7 is expected and legitimate. A deliberate
/// 0.5-unit edit is still far outside this tolerance. It decides only whether an editor moved a
/// picture at all; the values a save keeps are the block's own ([`same_placement_exactly`]).
pub fn same_placement_rounded(a: &Image, b: &Image) -> bool {
    let coord =
        a.insert.x.abs().max(b.insert.x.abs()).max(a.insert.y.abs()).max(b.insert.y.abs()).max(a.insert.z.abs()).max(b.insert.z.abs()).max(1.0);
    let extent = (a.u.xy().len() * a.size.x).max(a.v.xy().len() * a.size.y).max(1.0);
    near_point3(a.insert, b.insert, 1e-12 * coord.max(extent))
        && near_point3_relative(a.u, b.u)
        && near_point3_relative(a.v, b.v)
        && near(a.size.x, b.size.x, relative(a.size.x, b.size.x))
        && near(a.size.y, b.size.y, relative(a.size.y, b.size.y))
}

/// [`same_placement_rounded`] for two entities.
pub fn same_entity_placement_rounded(a: &Entity, b: &Entity) -> bool {
    match (&a.kind, &b.kind) {
        (EntityKind::Image(x), EntityKind::Image(y)) => same_placement_rounded(x, y),
        _ => true,
    }
}

/// A locked-image refusal that names what it protects.
pub fn refusal(handles: &[Handle]) -> EngineError {
    EngineError::Other(refusal_text(handles))
}

/// The explanation [`refusal`] gives, for a caller that must add what the refusal means for its
/// own command.
pub(crate) fn refusal_text(handles: &[Handle]) -> String {
    let mut names: Vec<String> = handles.iter().take(3).map(|h| h.hex()).collect();
    names.sort();
    let more = handles.len().saturating_sub(names.len());
    let list = if more > 0 { format!("{} and {more} more", names.join(", ")) } else { names.join(", ") };
    let (what, them) = if handles.len() == 1 { ("image", "it") } else { ("images", "them") };
    format!("The position of {what} {list} is locked. Unlock {them} with IMAGEPOSITIONLOCK before changing the placement.")
}

/// Every store of the drawing, in a fixed order: model space, each layout, then each block
/// definition. The block list makes a nested image reachable without pixels.
pub fn stores(d: &Drawing) -> Vec<(ImageStore, &EntityStore)> {
    let mut out: Vec<(ImageStore, &EntityStore)> = Vec::with_capacity(2 + d.layouts.len() + d.blocks.len());
    out.push((ImageStore::Model, &d.model));
    out.extend(d.layouts.iter().map(|l| (ImageStore::Paper(l.name.clone()), &l.entities)));
    out.extend(d.blocks.values().map(|b| (ImageStore::Block(b.name.clone()), &b.entities)));
    out
}

/// Where `h` is an image, and the entity: model space, a layout, else a block definition. Handles
/// are unique in a drawing, so the first store that holds it is its own.
pub fn image_entry(d: &Drawing, h: Handle) -> Option<(ImageStore, &Entity)> {
    for (store, entities) in stores(d) {
        let Some(e) = entities.get(h) else { continue };
        if matches!(e.kind, EntityKind::Image(_)) {
            return Some((store, e.as_ref()));
        }
    }
    None
}

/// The entity in `store`, for resolving a nested image by its owning block's name.
pub fn entity_in(d: &Drawing, store: &ImageStore, h: Handle) -> Option<Arc<Entity>> {
    let entities = match store {
        ImageStore::Model => &d.model,
        ImageStore::Paper(name) => d.layouts.iter().find(|l| l.name.eq_ignore_ascii_case(name)).map(|l| &l.entities)?,
        ImageStore::Block(name) => &d.block(name)?.entities,
    };
    entities.get(h).cloned()
}

/// Set the lock on the image in `store`, through copy-on-write, and report whether it changed.
/// `None` when the store or the image is gone.
pub fn set_locked(d: &mut Drawing, store: &ImageStore, h: Handle, locked: bool) -> Option<bool> {
    let entities = match store {
        ImageStore::Model => &mut d.model,
        ImageStore::Paper(name) => {
            let key = name.clone();
            &mut d.layouts.iter_mut().find(|l| l.name.eq_ignore_ascii_case(&key))?.entities
        }
        ImageStore::Block(name) => {
            let key = if d.blocks.contains_key(name) { name.clone() } else { d.blocks.keys().find(|k| k.eq_ignore_ascii_case(name))?.clone() };
            &mut Arc::make_mut(d.blocks.get_mut(&key)?).entities
        }
    };
    let entity = entities.get(h)?;
    if !matches!(entity.kind, EntityKind::Image(_)) {
        return None;
    }
    let before = entity.common.image_position_locked();
    if before == locked {
        return Some(false);
    }
    entities.modify(h, |e| e.common.set_image_position_locked(locked));
    Some(true)
}

/// Refuse the whole edit when any of `handles` is an image whose position is locked. `copy` edits
/// place a new object instead of moving one, so COPY never needs the lock. An image on a locked
/// layer is skipped by the existing layer policy, so it is not refused here either: the refusal
/// is for the image that would actually move.
pub fn refuse_entities(s: &Session, handles: impl IntoIterator<Item = Handle>, copy: bool) -> Result<()> {
    if copy {
        return Ok(());
    }
    let d = s.doc()?;
    let mut locked = Vec::new();
    for h in handles {
        let Some(e) = d.entity(h) else { continue };
        if !is_locked(e) {
            continue;
        }
        if d.layer(&e.common.layer).is_some_and(|l| l.locked) {
            continue;
        }
        locked.push(h);
    }
    if locked.is_empty() { Ok(()) } else { Err(refusal(&locked)) }
}

/// [`refuse_entities`] for a slice of handles.
pub fn refuse_moved(s: &Session, hs: &[Handle], copy: bool) -> Result<()> {
    refuse_entities(s, hs.iter().copied(), copy)
}

/// Whether replacing an existing image's xdata applications with `changes` would change its
/// position lock. Other entity kinds retain unrestricted editing of this application name. A
/// change that does not name the application changes nothing.
pub fn xdata_changes_lock<'a>(entity: &Entity, changes: impl IntoIterator<Item = (&'a str, Option<&'a [cadcraft_doc::RawTag]>)>) -> bool {
    if !matches!(entity.kind, EntityKind::Image(_)) {
        return false;
    }
    let xdata = &entity.common.xdata;
    let changes: Vec<(&str, Option<&[cadcraft_doc::RawTag]>)> = changes.into_iter().collect();
    if !changes.iter().any(|(app, _)| app.trim().eq_ignore_ascii_case(cadcraft_doc::IMAGE_LOCK_APP)) {
        return false;
    }
    let mut after = xdata.to_vec();
    for (app, groups) in changes {
        cadcraft_doc::set_xdata_app(&mut after, app, groups);
    }
    cadcraft_doc::xdata_locks_position(&after) != cadcraft_doc::xdata_locks_position(xdata)
}

/// Keep an image's stored placement without replacing its appearance or clip edits.
pub(crate) fn restore_placement(original: &Entity, saved: &mut Entity) {
    if let (EntityKind::Image(was), EntityKind::Image(now)) = (&original.kind, &mut saved.kind) {
        now.insert = was.insert;
        now.u = was.u;
        now.v = was.v;
        now.size = was.size;
    }
}

/// A locked image whose lock metadata a store rewrite dropped: `edited` is what the editor shows,
/// `saved` what it would write. Locking or unlocking there is a deliberate edit, so only an image
/// locked in the editor and unlocked in the saved store is reported.
pub fn lost_lock(edited: &EntityStore, saved: &EntityStore) -> Option<Handle> {
    for e in edited.iter() {
        if !is_locked(e) {
            continue;
        }
        let Some(now) = saved.get(e.handle) else { continue };
        if matches!(now.kind, EntityKind::Image(_)) && !now.common.image_position_locked() {
            return Some(e.handle);
        }
    }
    None
}

/// The image leaves a selected container shows, with the block holding each leaf, bounded by
/// `limit`, block depth and cycles. `complete` is false when a limit stopped the walk.
#[derive(Default)]
pub struct LeafScan {
    pub leaves: Vec<(Option<String>, Handle)>,
    pub complete: bool,
}

/// Find the image leaves of `e`: the image itself, or the images in the block content of an
/// INSERT, DIMENSION or multileader. This reads only block definitions; it does not change
/// selection or rendering.
pub fn leaf_images(d: &Drawing, e: &Entity, limit: usize) -> LeafScan {
    if matches!(e.kind, EntityKind::Image(_)) {
        return LeafScan { leaves: vec![(None, e.handle)], complete: true };
    }
    let mut scan = LeafScan { complete: true, ..Default::default() };
    let mut stack = Vec::new();
    match &e.kind {
        EntityKind::Insert(i) => walk_block(d, &i.block, limit, 0, &mut stack, &mut scan),
        EntityKind::Dimension(dm) => {
            if let Some(b) = &dm.block {
                walk_block(d, b, limit, 0, &mut stack, &mut scan);
            }
        }
        EntityKind::MLeader(m) => {
            if let Some(i) = &m.block {
                walk_block(d, &i.block, limit, 0, &mut stack, &mut scan);
            }
        }
        _ => {}
    }
    scan
}

fn walk_block(d: &Drawing, name: &str, limit: usize, depth: usize, stack: &mut Vec<String>, scan: &mut LeafScan) {
    if scan.leaves.len() >= limit || depth >= MAX_BLOCK_DEPTH || stack.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        scan.complete = false;
        return;
    }
    let Some(block) = d.block(name) else {
        scan.complete = false;
        return;
    };
    stack.push(name.to_string());
    for be in block.entities.iter() {
        if scan.leaves.len() >= limit {
            scan.complete = false;
            break;
        }
        match &be.kind {
            EntityKind::Image(_) => scan.leaves.push((Some(block.name.clone()), be.handle)),
            EntityKind::Insert(i) => walk_block(d, &i.block, limit, depth + 1, stack, scan),
            EntityKind::Dimension(dm) => {
                if let Some(b) = &dm.block {
                    walk_block(d, b, limit, depth + 1, stack, scan);
                }
            }
            EntityKind::MLeader(m) => {
                if let Some(i) = &m.block {
                    walk_block(d, &i.block, limit, depth + 1, stack, scan);
                }
            }
            _ => {}
        }
        if !scan.complete && scan.leaves.len() >= limit {
            break;
        }
    }
    stack.pop();
}
