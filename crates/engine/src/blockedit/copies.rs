//! The objects of a block that BSAVEAS saves under another name. The block they come from stays in
//! the drawing with its own, and no two objects of a drawing can have one handle: a DWG keeps one
//! of the two only, and the block edited came back from the file empty. So those of the new block
//! get handles of their own, in the editor too, which edits the new block from then on. The source
//! block's keep theirs, by which kept data of other programs names them.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use cadcraft_doc::foreign::{Foreign, follow_handles};
use cadcraft_doc::{AssocSnap, Drawing, Entity, EntityKind, EntityStore, Handle};

/// Handles of the edited block's objects, and of what is kept for them, before a BSAVEAS, and what
/// they are since.
pub(super) type Moved = BTreeMap<Handle, Handle>;

fn now(moved: &Moved, h: Handle) -> Handle {
    moved.get(&h).copied().unwrap_or(h)
}

/// Point an associative dimension's or hatch's links at the objects' handles in `moved`; links to
/// other objects stay as they are.
pub(crate) fn follow_links(kind: &mut EntityKind, moved: &BTreeMap<Handle, Handle>) {
    match kind {
        EntityKind::Dimension(d) => {
            for a in &mut d.assoc {
                a.handle = now(moved, a.handle);
                if let AssocSnap::Intersection { other } = &mut a.snap {
                    *other = now(moved, *other);
                }
            }
        }
        EntityKind::Hatch(h) => h.loops.iter_mut().flat_map(|l| &mut l.sources).for_each(|s| *s = now(moved, *s)),
        _ => {}
    }
}

/// `e` under its handle in `moved`, with what it links to: an associative dimension's or hatch's
/// objects, a room label's outline, a viewport's clipping outline and the objects its extended data
/// or, for an object kept as it was read, its groups name.
pub(crate) fn renamed(e: &Entity, moved: &Moved) -> Entity {
    let mut e = e.clone();
    crate::cmd::blocks::roomtag::follow(&mut e, moved);
    follow_handles(&mut e.common.xdata, moved);
    follow_links(&mut e.kind, moved);
    match &mut e.kind {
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

/// The objects of `store` under their handles in `moved`.
pub(super) fn with_handles(store: &EntityStore, moved: &Moved) -> EntityStore {
    renamed_store(store, moved).unwrap_or_else(|| store.clone())
}

/// An edit in place or of an array's source in `d` goes on with the objects under their handles in
/// `moved`. Returns whether it named any.
fn rename_edits(d: &mut Drawing, moved: &Moved) -> bool {
    let mut changed = false;
    let mut rename = |h: &mut Handle| {
        if let Some(to) = moved.get(h) {
            *h = *to;
            changed = true;
        }
    };
    let mut older = false;
    let mut originals = false;
    if let Some(r) = &mut d.refedit {
        rename(&mut r.insert);
        r.items.iter_mut().for_each(|i| rename(&mut i.copy));
        r.ghosts.iter_mut().for_each(|(copy, _)| rename(copy));
        // REFCLOSE Discard tells by these what the edit made and what was there before it.
        let mut created: Vec<Handle> = r.created.iter().copied().collect();
        created.iter_mut().for_each(&mut rename);
        r.created = created.into_iter().collect();
        let mut outside: Vec<Handle> = r.outside_made.iter().copied().collect();
        outside.iter_mut().for_each(&mut rename);
        r.outside_made = outside.into_iter().collect();
        originals = r.originals.rename_model(|model| renamed_store(model, moved));
    }
    for b in d.blocks.values_mut().filter(|b| b.array.as_ref().is_some_and(|a| a.editing.is_some())) {
        if let Some(edit) = Arc::make_mut(b).array.as_mut().and_then(|a| a.editing.as_mut()) {
            rename(&mut edit.array);
            edit.objects.iter_mut().for_each(&mut rename);
            let was = |from: &Handle, to: &Handle| edit.older.contains(from) || (from.0 < edit.first_new && edit.first_new <= to.0);
            let since: Vec<Handle> = moved.iter().filter(|(from, to)| was(from, to)).map(|(_, to)| *to).collect();
            let before = edit.older.len();
            edit.older.extend(since);
            older |= edit.older.len() != before;
        }
    }
    changed || older || originals
}

/// Give the objects of `doc`, a drawing of the editor, their handles in `moved`, wherever it has or
/// names them. A drawing that has them already (one from after the BSAVEAS) stays as it is.
fn rename_editor(doc: &mut Arc<Drawing>, moved: &Moved) {
    if moved.is_empty() {
        return;
    }
    let mut d = Drawing::clone(doc);
    let mut changed = rename_edits(&mut d, moved);
    let mut rename = |h: &mut Handle| {
        if let Some(to) = moved.get(h) {
            *h = *to;
            changed = true;
        }
    };
    let mut hidden: Vec<Handle> = d.hidden_objects.iter().copied().collect();
    hidden.iter_mut().for_each(&mut rename);
    d.hidden_objects = hidden.into_iter().collect();
    d.groups.iter_mut().flat_map(|g| &mut g.members).for_each(&mut rename);
    d.constraints.iter_mut().flat_map(|c| &mut c.refs).for_each(|r| rename(&mut r.handle));
    let shown = &mut d.parametric.settings;
    shown.bar_exceptions.iter_mut().chain(&mut shown.dim_exceptions).for_each(&mut rename);
    if let Some(model) = renamed_store(&d.model, moved) {
        d.model = model;
        changed = true;
    }
    if changed {
        *doc = Arc::new(d);
    }
}

/// EXPORT writes both the block definition and the editor's model space. Give only the model
/// objects they share new handles, without taking any from the live drawing.
pub(crate) fn for_export(doc: &mut Arc<Drawing>, name: &str) {
    let d = Arc::make_mut(doc);
    let Some(block) = d.blocks.get(name).cloned() else { return };
    d.detach_floor();
    let mut moved = Moved::new();
    for e in block.entities.iter() {
        if d.model.contains(e.handle) {
            moved.insert(e.handle, d.new_handle());
        }
    }
    if moved.is_empty() {
        return;
    }
    let mut kept = (*d.foreign).clone();
    kept.keep_for_copies(&mut moved, || d.new_handle());
    d.foreign = Arc::new(kept);
    rename_editor(doc, &moved);
}

/// A BSAVEAS that made a new block.
#[derive(Clone, Debug)]
pub(super) struct NewBlock {
    pub moved: Moved,
    /// A copy of the drawing that gives the handles out: a handle one copy gives out no other does
    /// ([`Drawing::handle_floor`]).
    seeds: Drawing,
    /// The handles given out at first. A drawing that has them has the new objects.
    given: Range<u64>,
    /// The last kept data as it was and with the new objects': undo steps mostly share one.
    kept: Option<(Arc<Foreign>, Arc<Foreign>)>,
    /// A dynamic copy already has all of its objects and graph mapped. Its graph and definitions
    /// must travel together when a routine restores an older drawing.
    dynamic: Option<(String, String)>,
}

impl NewBlock {
    /// `d` has the new block `name`, with the objects of the editor: they get new handles where
    /// block `source`, which stays beside it, has theirs. `None` when it has none.
    pub fn of(d: &mut Drawing, source: &str, name: &str) -> Option<NewBlock> {
        let left = d.blocks.get(source).filter(|b| !b.entities.is_empty())?.entities.handles();
        let mut seeds = d.clone();
        let first = seeds.next_handle().0;
        let moved: Moved = left.into_iter().map(|h| (h, seeds.new_handle())).collect();
        let mut new = NewBlock { moved, seeds, given: first..first, kept: None, dynamic: None };
        // First, because what is kept for the objects is in `moved` after it.
        new.keep(d);
        if let Some(b) = d.blocks.get_mut(name)
            && let Some(entities) = renamed_store(&b.entities, &new.moved)
        {
            Arc::make_mut(b).entities = entities;
        }
        // The new block has the objects of an edit that goes on, also when it is opened again.
        rename_edits(d, &new.moved);
        Some(new)
    }

    /// Use the handles already allocated by the dynamic graph copy, rather than giving the
    /// same entities another set of handles. Apply the general CAD links with that same map.
    pub fn from_dynamic(d: &mut Drawing, source: &str, name: &str, moved: Moved, first: Handle) -> NewBlock {
        if let Some(b) = d.blocks.get_mut(name)
            && let Some(entities) = renamed_store(&b.entities, &moved)
        {
            Arc::make_mut(b).entities = entities;
        }
        rename_edits(d, &moved);
        NewBlock { moved, seeds: d.clone(), given: first.0..d.handseed, kept: None, dynamic: Some((source.to_string(), name.to_string())) }
    }

    /// Bring `doc`, a drawing of the editor, up to this BSAVEAS when it is from before it (an undo
    /// step, or what a routine brings back).
    pub fn follow(&mut self, doc: &mut Arc<Drawing>) {
        if !doc.gave_out(Handle(self.given.start)) {
            self.keep(Arc::make_mut(doc));
        }
        rename_editor(doc, &self.moved);
    }

    /// Keep in `doc`, a copy of the drawing, for the new block's objects what it keeps for the
    /// source block's.
    fn keep(&mut self, doc: &mut Drawing) {
        if let Some((source, name)) = &self.dynamic {
            doc.foreign.clone_from(&self.seeds.foreign);
            for key in [source, name] {
                if let Some(block) = self.seeds.blocks.get(key) {
                    doc.blocks.insert(key.clone(), block.clone());
                } else {
                    doc.blocks.remove(key);
                }
            }
        } else {
            let was = doc.foreign.clone();
            match &self.kept {
                Some((from, kept)) if Arc::ptr_eq(from, &was) => doc.foreign.clone_from(kept),
                _ => {
                    Arc::make_mut(&mut doc.foreign).keep_for_copies(&mut self.moved, || self.seeds.new_handle());
                    self.kept = Some((was, doc.foreign.clone()));
                }
            }
        }
        let end = self.seeds.handseed;
        if self.given.is_empty() {
            self.given.end = end;
        }
        // The new handles are this drawing's too; the others up to them that it had not reached
        // are not.
        let given = &self.given;
        doc.passed_over.extend([doc.handseed..given.start, doc.handseed.max(given.end)..end]);
        let without = |r: &Range<u64>| [r.start..r.end.min(given.start), r.start.max(given.end)..r.end];
        doc.passed_over = doc.passed_over.iter().flat_map(without).filter(|r| !r.is_empty()).collect();
        doc.handseed = doc.handseed.max(end);
    }
}
