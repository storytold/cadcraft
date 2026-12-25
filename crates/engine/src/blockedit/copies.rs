//! The objects of a block that BSAVEAS saves under another name. The block they come from stays in
//! the drawing with its own, and no two objects of a drawing can have one handle: a DWG keeps one
//! of the two only, and the block edited came back from the file empty. So those of the new block
//! get handles of their own, in the editor too, which edits the new block from then on. The source
//! block's keep theirs, by which kept data of other programs names them.

use std::collections::BTreeMap;
use std::sync::Arc;

use cadcraft_doc::foreign::{Foreign, follow_handles};
use cadcraft_doc::{AssocSnap, Drawing, Entity, EntityKind, EntityStore, Handle};

/// Handles of the edited block's objects before a BSAVEAS, and what they are since.
pub(super) type Moved = BTreeMap<Handle, Handle>;

fn now(moved: &Moved, h: Handle) -> Handle {
    moved.get(&h).copied().unwrap_or(h)
}

/// `e` under its handle in `moved`, with what it links to: an associative dimension's or hatch's
/// objects, a room label's outline, a viewport's clipping outline and the objects its extended data
/// or, for an object kept as it was read, its groups name.
pub(crate) fn renamed(e: &Entity, moved: &Moved) -> Entity {
    let mut e = e.clone();
    crate::cmd::blocks::roomtag::follow(&mut e, moved);
    follow_handles(&mut e.common.xdata, moved);
    match &mut e.kind {
        EntityKind::Dimension(d) => {
            for a in &mut d.assoc {
                a.handle = now(moved, a.handle);
                if let AssocSnap::Intersection { other } = &mut a.snap {
                    *other = now(moved, *other);
                }
            }
        }
        EntityKind::Hatch(h) => h.loops.iter_mut().flat_map(|l| &mut l.sources).for_each(|s| *s = now(moved, *s)),
        EntityKind::Viewport(v) => {
            v.clip = v.clip.map(|c| now(moved, c));
            follow_handles(&mut v.extra, moved);
        }
        EntityKind::Unknown(u) => follow_handles(&mut u.tags, moved),
        _ => {}
    }
    e.handle = now(moved, e.handle);
    e
}

/// The objects of `store`, in their order, under their handles in `moved` and with links to each
/// other by them; `None` when none has or names one of these.
fn renamed_store(store: &EntityStore, moved: &Moved) -> Option<EntityStore> {
    let mut changed = false;
    let mut out = EntityStore::new();
    for e in store.iter() {
        let new = renamed(e, moved);
        changed |= new != **e;
        out.push(new);
    }
    changed.then_some(out)
}

/// Give the objects of `doc`, a drawing of the editor, their handles in `moved`, wherever it has or
/// names them. A drawing that has them already (one from after the BSAVEAS) stays as it is.
pub(super) fn rename_editor(doc: &mut Arc<Drawing>, moved: &Moved) {
    if moved.is_empty() {
        return;
    }
    let mut d = Drawing::clone(doc);
    let mut changed = false;
    let mut rename = |h: &mut Handle| {
        if let Some(to) = moved.get(h) {
            *h = *to;
            changed = true;
        }
    };
    let mut older = false;
    let mut hidden: Vec<Handle> = d.hidden_objects.iter().copied().collect();
    hidden.iter_mut().for_each(&mut rename);
    d.hidden_objects = hidden.into_iter().collect();
    d.groups.iter_mut().flat_map(|g| &mut g.members).for_each(&mut rename);
    d.constraints.iter_mut().flat_map(|c| &mut c.refs).for_each(|r| rename(&mut r.handle));
    let shown = &mut d.parametric.settings;
    shown.bar_exceptions.iter_mut().chain(&mut shown.dim_exceptions).for_each(&mut rename);
    // An edit in place or of an array's source goes on.
    if let Some(r) = &mut d.refedit {
        rename(&mut r.insert);
        r.items.iter_mut().for_each(|i| rename(&mut i.copy));
        r.ghosts.iter_mut().for_each(|(copy, _)| rename(copy));
    }
    for b in d.blocks.values_mut().filter(|b| b.array.as_ref().is_some_and(|a| a.editing.is_some())) {
        if let Some(edit) = Arc::make_mut(b).array.as_mut().and_then(|a| a.editing.as_mut()) {
            rename(&mut edit.array);
            edit.objects.iter_mut().for_each(&mut rename);
            let (first, before) = (edit.first_new, edit.older.len());
            edit.older.extend(moved.iter().filter(|(from, to)| from.0 < first && first <= to.0).map(|(_, to)| *to));
            older |= edit.older.len() != before;
        }
    }
    if let Some(model) = renamed_store(&d.model, moved) {
        d.model = model;
        changed = true;
    }
    if changed || older {
        *doc = Arc::new(d);
    }
}

/// A BSAVEAS: the new handles, and what the drawings keep for the objects that have them.
pub(super) struct NewBlock {
    pub moved: Moved,
    /// A copy of the drawing that gives the handles out: a handle one copy gives out no other does
    /// ([`Drawing::handle_floor`]).
    seeds: Drawing,
    /// The first handle given out.
    first: Handle,
    /// Each kept data as it was and with the new objects' (undo steps mostly share one).
    kept: Vec<(Arc<Foreign>, Arc<Foreign>)>,
}

impl NewBlock {
    /// `d` has the new block `name`, with the objects of the editor: they get new handles where
    /// block `source`, which stays beside it, has theirs. `None` when it has none.
    pub fn of(d: &mut Drawing, source: &str, name: &str) -> Option<NewBlock> {
        let left = d.blocks.get(source).filter(|b| !b.entities.is_empty())?.entities.handles();
        let mut seeds = d.clone();
        let first = seeds.next_handle();
        let moved: Moved = left.into_iter().map(|h| (h, seeds.new_handle())).collect();
        let mut new = NewBlock { moved, seeds, first, kept: Vec::new() };
        // First, because the attributes that something names are in `moved` after it.
        new.keep(d);
        if let Some(b) = d.blocks.get_mut(name)
            && let Some(entities) = renamed_store(&b.entities, &new.moved)
        {
            Arc::make_mut(b).entities = entities;
        }
        Some(new)
    }

    /// Keep in `doc`, a copy of the drawing, for the new block's objects what it keeps for the
    /// source block's.
    pub fn keep(&mut self, doc: &mut Drawing) {
        let done = self.kept.iter().find(|(was, _)| Arc::ptr_eq(was, &doc.foreign)).map(|(_, kept)| kept.clone());
        doc.foreign = done.unwrap_or_else(|| {
            let mut kept = (*doc.foreign).clone();
            kept.keep_for_copies(&mut self.moved, || self.seeds.new_handle());
            let kept = Arc::new(kept);
            self.kept.push((doc.foreign.clone(), kept.clone()));
            kept
        });
        // The new handles are this drawing's too; those before them that it had not reached are not.
        if doc.handseed < self.first.0 {
            doc.passed_over.push(doc.handseed..self.first.0);
        }
        doc.handseed = doc.handseed.max(self.seeds.handseed);
    }
}
