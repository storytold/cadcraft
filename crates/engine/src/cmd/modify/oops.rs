//! OOPS: bring back the objects the last ERASE (or the Delete key) removed, or BLOCK deleting the
//! objects it makes a block of, or -WBLOCK the objects it writes, with their handles and each where
//! it was in the draw order, as AutoCAD 2024 does (accoreconsole, the drawing's `entnext` order read
//! back afterwards).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::{Block, Drawing, Entity, EntityKind, EntityStore, Handle, Space};
use serde_json::{Value, json};

use crate::{Result, Session, cmd::blocks::roomtag};

/// One erased object, with the objects that were directly under and above it.
#[derive(Clone, Debug)]
struct Taken {
    space: Space,
    entity: Arc<Entity>,
    label_definition: Option<Arc<Block>>,
    below: Option<Handle>,
    above: Option<Handle>,
}

/// Objects taken out of the drawing that can come back: what its last erase removed, for OOPS, or
/// what a PEDIT Join took in.
#[derive(Clone, Debug, Default)]
pub(crate) struct Erased(Vec<Taken>, Option<ErasedGraph>);

/// Keep only graph metadata. Never overwrite subsequent metadata changes on OOPS.
#[derive(Clone, Debug)]
struct ErasedGraph {
    before: Arc<cadcraft_doc::foreign::Foreign>,
    after: Arc<cadcraft_doc::foreign::Foreign>,
    count: usize,
}

impl Erased {
    /// Remove the objects `hs` from `d`.
    pub(crate) fn take(d: &mut Drawing, hs: &[Handle]) -> Erased {
        // Every neighbour is read before anything goes: objects erased together may be neighbours.
        let at: Vec<(Handle, Space, Option<Handle>, Option<Handle>)> = hs
            .iter()
            .filter_map(|&h| {
                let space = d.space_of(h)?;
                let (below, above) = d.space(&space)?.neighbours(h)?;
                Some((h, space, below, above))
            })
            .collect();
        let mut taken = Vec::with_capacity(at.len());
        for (h, space, below, above) in at {
            if let Some(entity) = d.space_mut(&space).and_then(|st| st.remove(h)) {
                let label_definition = roomtag::saved_definition(d, &entity);
                taken.push(Taken { space, entity, label_definition, below, above });
            }
        }
        Erased(taken, None)
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn handles(&self) -> impl Iterator<Item = Handle> + '_ {
        self.0.iter().map(|t| t.entity.handle)
    }

    /// Whether every one of the objects can come back.
    pub(crate) fn can_all_return(&self, s: &Session) -> Result<bool> {
        let editing = s.state()?.edited_key();
        let d = s.doc()?;
        Ok(in_blocks(d, &self.0, editing).is_empty() && self.0.iter().all(|t| can_return(d, t)))
    }

    /// Put all the objects back with their handles, each where it was in the draw order, once
    /// [`Erased::can_all_return`] says they can.
    pub(crate) fn bring_back(&self, d: &mut Drawing) {
        restore(d, &self.0, &vec![true; self.0.len()]);
    }

    /// Never bring back the objects `drop` picks.
    pub(crate) fn forget(&mut self, drop: impl Fn(Handle) -> bool) {
        self.0.retain(|t| !drop(t.entity.handle));
    }

    /// The objects have other handles now (`moved`: old handle to new), as their neighbours do.
    pub(crate) fn rename(&mut self, moved: &BTreeMap<Handle, Handle>) {
        // BSAVEAS changes graph ownership and may allocate new handles.
        self.1 = None;
        for t in &mut self.0 {
            t.entity = Arc::new(crate::blockedit::copies::renamed(&t.entity, moved));
            for h in t.below.iter_mut().chain(&mut t.above) {
                *h = moved.get(h).copied().unwrap_or(*h);
            }
        }
    }
}

/// Remove the objects `hs` and keep them for OOPS in place of what an earlier erase kept.
/// Returns how many went; when none did, OOPS keeps what it had.
pub(crate) fn erase_kept(s: &mut Session, hs: &[Handle]) -> Result<usize> {
    let d = s.doc_mut()?;
    let taken = Erased::take(d, hs).0;
    let n = taken.len();
    // During REFEDIT, removing an object outside the working set gets the command undone
    // (`refedit::after_command`), so what OOPS had stays.
    let refused = taken.iter().any(|t| crate::cmd::blocks::refedit::locked(d, t.entity.handle));
    if n > 0 && !refused {
        // The names of the erased references' records went with them: OOPS bringing them back
        // brings none back. Other references' names keep holding (#1660).
        if let Some(names) = s.record_names() {
            for t in &taken {
                names.erased(&t.entity);
            }
        }
        s.state_mut()?.erased = Erased(taken, None);
    }
    Ok(n)
}

/// A single OOPS record covers the graph selection and the geometry erased with it.
pub(crate) fn erase_with_elements(s: &mut Session, hs: &[Handle], nodes: &[i32]) -> Result<usize> {
    if nodes.is_empty() {
        return erase_kept(s, hs);
    }
    let before = s.doc()?.foreign.clone();
    let count = s.erase_block_elements(nodes)?;
    let after = s.doc()?.foreign.clone();
    let n = erase_kept(s, hs)?;
    if count > 0 {
        let record = &mut s.state_mut()?.erased;
        if n == 0 {
            record.0.clear();
        }
        record.1 = Some(ErasedGraph { before, after, count });
    }
    Ok(n + count)
}

pub(super) fn run_oops(s: &mut Session, _p: &Value) -> Result<Value> {
    let Erased(taken, graph) = s.state()?.erased.clone();
    let current = &s.doc()?.foreign;
    let graph = graph.filter(|g| !Arc::ptr_eq(&g.before, current));
    let editing = s.state()?.edited_key().map(str::to_string);
    let mut skipped = Vec::new();
    let back: Vec<bool> = {
        let d = s.doc()?;
        let in_blocks = in_blocks(d, &taken, editing.as_deref());
        let mut back = Vec::with_capacity(taken.len());
        for t in &taken {
            let can_return = !in_blocks.contains(&t.entity.handle) && can_return(d, t);
            if can_return && let Err(why) = roomtag::check_restoration(d, "oops", &t.entity, t.label_definition.as_deref()) {
                skipped.push((t.entity.handle, why));
                back.push(false);
            } else {
                back.push(can_return);
            }
        }
        back
    };
    // Nothing to bring back leaves the drawing as it is: no undo step.
    if let Some(g) = &graph
        && (!Arc::ptr_eq(&g.after, current) || back.contains(&false))
    {
        return Err(crate::EngineError::Other("The block records changed or an erased object cannot return. Use UNDO to restore this edit.".into()));
    }
    if graph.is_none() && !back.contains(&true) {
        if let Some((_, why)) = skipped.into_iter().next() {
            return Err(why);
        }
        return Ok(json!({ "restored": 0 }));
    }
    let d = s.doc_mut()?;
    if let Some(g) = &graph {
        d.foreign = g.before.clone();
    }
    let mut n = restore(d, &taken, &back);
    if let Some(g) = graph {
        s.refresh_block_visibility()?;
        n += g.count;
    }
    let mut result = json!({ "restored": n });
    let notes = skipped
        .into_iter()
        .map(|(handle, why)| {
            let reason = match why {
                crate::EngineError::BadParams { msg, .. } => msg,
                e => e.to_string(),
            };
            format!("Skipped room label {}: {reason}", handle.hex())
        })
        .collect();
    crate::cmd::file::report_notes(s, &mut result, notes);
    Ok(result)
}

/// The handles of `taken` that a block's object has now (an undo can take the drawing back to
/// before an erased object was made, and a block's new object take its handle). The block open
/// in the Block Editor (`editing`) doesn't count: its objects there keep the handles they have in
/// it.
fn in_blocks(d: &Drawing, taken: &[Taken], editing: Option<&str>) -> HashSet<Handle> {
    let hs: HashSet<Handle> = taken.iter().map(|t| t.entity.handle).collect();
    let mut out = HashSet::new();
    for b in d.blocks.values() {
        if editing.is_some_and(|n| b.name.eq_ignore_ascii_case(n)) {
            continue;
        }
        // Through whichever is smaller.
        if b.entities.len() < hs.len() {
            out.extend(b.entities.iter().map(|e| e.handle).filter(|h| hs.contains(h)));
        } else {
            out.extend(hs.iter().copied().filter(|h| b.entities.contains(*h)));
        }
    }
    out
}

/// Whether `t` can come back: it is not in the drawing (OOPS again, or an undo brought it back),
/// its handle is one the drawing has given out, a reference being edited in place (REFEDIT)
/// doesn't keep it out, and its layout, layer and block are still there.
fn can_return(d: &Drawing, t: &Taken) -> bool {
    let h = t.entity.handle;
    d.gave_out(h)
        && d.entity(h).is_none()
        && !crate::cmd::blocks::refedit::locked(d, h)
        && d.space(&t.space).is_some()
        && d.layer(&t.entity.common.layer).is_some()
        && match &t.entity.kind {
            EntityKind::Insert(i) => d.block(&i.block).is_some(),
            _ => true,
        }
}

/// Put back the objects `back` marks. Each run of objects that were neighbours comes back from
/// its bottom one up, so each goes directly above the one that was under it.
fn restore(d: &mut Drawing, taken: &[Taken], back: &[bool]) -> usize {
    let index: HashMap<Handle, usize> = taken.iter().enumerate().map(|(i, t)| (t.entity.handle, i)).collect();
    let next: HashMap<Handle, usize> = taken.iter().enumerate().filter_map(|(i, t)| Some((t.below.filter(|b| index.contains_key(b))?, i))).collect();
    let mut done = vec![false; taken.len()];
    let mut n = 0;
    for first in 0..taken.len() {
        if taken[first].below.is_some_and(|b| index.contains_key(&b)) {
            continue;
        }
        let mut at = Some(first);
        while let Some(i) = at {
            if std::mem::replace(&mut done[i], true) {
                break;
            }
            if back[i] && put_back(d, taken, &index, i) {
                n += 1;
            }
            at = next.get(&taken[i].entity.handle).copied();
        }
    }
    n
}

/// Put `taken[i]` back directly above the nearest object that was under it and is here; when
/// those are gone, directly under the nearest one that was above it; else on top.
fn put_back(d: &mut Drawing, taken: &[Taken], index: &HashMap<Handle, usize>, i: usize) -> bool {
    let t = &taken[i];
    let Some(store) = d.space_mut(&t.space) else { return false };
    let h = t.entity.handle;
    store.push(Entity::clone(&t.entity));
    match nearest(store, taken, index, t.below, |t| t.below) {
        Some(Some(b)) => {
            store.move_next_to(h, b, true);
        }
        Some(None) => {
            store.send_to_back(h);
        }
        None => {
            if let Some(Some(a)) = nearest(store, taken, index, t.above, |t| t.above) {
                store.move_next_to(h, a, false);
            }
        }
    }
    true
}

/// From `h`, past objects erased with it that are not here, to the first object that is
/// (`Some(Some)`), the end of the draw order (`Some(None)`), or an object that is gone (`None`).
fn nearest(
    store: &EntityStore,
    taken: &[Taken],
    index: &HashMap<Handle, usize>,
    mut h: Option<Handle>,
    step: fn(&Taken) -> Option<Handle>,
) -> Option<Option<Handle>> {
    for _ in 0..=taken.len() {
        let Some(x) = h else { return Some(None) };
        if store.contains(x) {
            return Some(Some(x));
        }
        h = step(taken.get(*index.get(&x)?)?);
    }
    None
}
