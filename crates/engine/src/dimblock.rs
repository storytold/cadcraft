//! Dimension blocks in the session (#2421): a dimension in model space or a layout names an
//! anonymous `*D` block that holds its graphics, as it does in a saved file, from the command
//! that made it on, not only once the drawing is saved.
//!
//! [`sync`] runs after every command that changed the drawing (see `Session::after_command`),
//! after the associative dimensions have followed their objects. It makes a block for each
//! dimension the command added or changed, with the entities the DXF/DWG writer makes
//! ([`cadcraft_render::dim_block_entities`]), and stores the dimension's measurement with it:
//!
//! - a new dimension (made by a dimension command, a copy, a paste, a routine) gets a block
//!   under the next free `*D<n>` name; one a LISP routine makes itself (`entmake`) gets it when
//!   the routine ends;
//! - a changed dimension that had such a block has it made again under the same name, with the
//!   handles its entities had, so an edit neither renames the block nor leaves old graphics in it;
//! - a copy that still names the original's block gets a block of its own;
//! - a dimension read from a file is left as it was: it keeps the block it was read with, which
//!   is its picture as read, until an edit drops the link, and then names none until the drawing
//!   is saved;
//! - when a dimension is erased or moves into a block definition, its block goes with it, unless
//!   another object names it. A dimension inside a block definition names no such block.
//!
//! The blocks are marked [`Block::generated`]: the dimension is still drawn, picked and snapped to
//! from its definition points, and the writer makes the block again from them under the same
//! name. So a change that alters a dimension's graphics without changing the dimension itself (a
//! text style's font, `DIMSCALE`) shows on screen and in the saved file at once, and in the
//! session's block when the dimension next changes.

use std::collections::HashSet;
use std::sync::Arc;

use cadcraft_doc::{Block, Dimension, Drawing, Entity, EntityKind, Handle};

/// What an anonymous dimension block's name starts with.
const PREFIX: &str = "*D";

/// A block to make, or to make again, for a dimension.
struct Job {
    /// The dimension.
    handle: Handle,
    /// The block's name.
    name: String,
    /// The block's entities, with handle 0.
    entities: Vec<Entity>,
    /// The dimension's measurement as its geometry gives it now.
    measurement: f64,
}

/// The block names given out during one [`sync`].
struct Names<'a> {
    /// The drawing after the command.
    d: &'a Drawing,
    /// The drawing the command started from.
    before: &'a Drawing,
    /// Upper-case names given to a dimension in this pass.
    taken: HashSet<String>,
    /// Upper-case names of the blocks that have their dimension from before the command still
    /// (see [`Names::held`]); gathered when first asked for.
    held: Option<HashSet<String>>,
    /// Upper-case names of the blocks that an object other than a dimension names (see
    /// [`Names::referenced`]); gathered when first asked for.
    referenced: Option<HashSet<String>>,
    /// The number the search for a free name goes on from.
    next: usize,
}

impl Names<'_> {
    /// The next `*D<n>` name that no block of the drawing and no dimension of this pass has.
    fn fresh(&mut self) -> String {
        loop {
            let name = format!("{PREFIX}{}", self.next);
            self.next = self.next.saturating_add(1);
            if self.d.block(&name).is_none() && self.taken.insert(name.clone()) {
                return name;
            }
        }
    }

    /// Whether a dimension that named the block `name` before the command is in the drawing
    /// still: the block is that dimension's, and another dimension that names it is a copy. When
    /// that dimension is gone (erased, or moved into a block definition), a new dimension that
    /// names the block has taken the name over.
    fn held(&mut self, name: &str) -> bool {
        let (d, before) = (self.d, self.before);
        let held = self.held.get_or_insert_with(|| {
            let kept = in_spaces(before).filter(|e| d.entity(e.handle).is_some());
            kept.filter_map(|e| as_dimension(e)?.block.as_deref().map(str::to_ascii_uppercase)).collect()
        });
        held.contains(&name.to_ascii_uppercase())
    }

    /// Whether an object that is no dimension names the block `name`: a block reference, a
    /// multileader's content or a dimension kept as read, in model space, a layout or a block
    /// definition. Such an object draws the block as it is, so a dimension that did not have the
    /// block before must not make it again as its own.
    fn referenced(&mut self, name: &str) -> bool {
        let d = self.d;
        let referenced = self.referenced.get_or_insert_with(|| {
            let all = in_spaces(d).chain(d.blocks.values().flat_map(|b| b.entities.iter()));
            all.filter(|e| as_dimension(e).is_none()).filter_map(|e| named_block(e)).map(str::to_ascii_uppercase).collect()
        });
        referenced.contains(&name.to_ascii_uppercase())
    }

    /// `name`, unless a dimension of this pass has it already.
    fn keep(&mut self, name: &str) -> Option<String> {
        self.taken.insert(name.to_ascii_uppercase()).then(|| name.to_string())
    }
}

/// Whether `name` is an anonymous dimension block's name (`*D…`).
fn is_dim_name(name: &str) -> bool {
    name.get(..PREFIX.len()).is_some_and(|p| p.eq_ignore_ascii_case(PREFIX))
}

/// The entities of model space and the layouts.
fn in_spaces(d: &Drawing) -> impl Iterator<Item = &Arc<Entity>> {
    d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter()))
}

/// The dimension an entity is, if it is one.
fn as_dimension(e: &Entity) -> Option<&Dimension> {
    match &e.kind {
        EntityKind::Dimension(dm) => Some(dm),
        _ => None,
    }
}

/// The measurement of `dm` from its geometry, in paper space (`paper`) or model space, as a new
/// dimension stores it (DIMLFAC applied).
fn measurement(d: &Drawing, dm: &Dimension, paper: bool) -> f64 {
    let mut dm = dm.clone();
    crate::assoc::remeasure(&mut dm, d, paper);
    dm.measurement
}

/// The name of the block to make for `dm`, a dimension the command added or changed (`prev`: as
/// it was before the command); `None` when the block it names stays as it is.
fn block_name(names: &mut Names<'_>, dm: &Dimension, prev: Option<&Dimension>) -> Option<String> {
    let d = names.d;
    let before = prev.and_then(|p| p.block.as_deref());
    match dm.block.as_deref() {
        Some(n) => match d.block(n) {
            // Its picture as read from a file.
            Some(b) if !b.generated => None,
            // Its own block is made again in place; a copy names the original's and gets its own.
            // A block the drawing did not have before (a command inside a routine made it, see
            // `lisp_end`), or whose dimension from before is gone (the routine erased it and a
            // command gave the freed name out again), is its first dimension's own; unless
            // another kind of object names the block (a block reference draws it): that object
            // keeps the block as it is and the dimension gets one of its own.
            Some(b) => {
                let had = before.is_some_and(|p| p.eq_ignore_ascii_case(n));
                let own = had || ((names.before.block(n).is_none() || !names.held(n)) && !names.referenced(n));
                Some(if own { names.keep(&b.name) } else { None }.unwrap_or_else(|| names.fresh()))
            }
            // The block it had is gone (the dimension was erased and brought back).
            None if is_dim_name(n) => Some(names.fresh()),
            None => None,
        },
        None => match (prev, before.and_then(|p| d.block(p)).filter(|b| b.generated)) {
            // Made by this command.
            (None, _) => Some(names.fresh()),
            // An edit dropped the link to its own block: that block is made again.
            (Some(_), Some(b)) => Some(names.keep(&b.name).unwrap_or_else(|| names.fresh())),
            // It had no such block: read from a file and edited since, it gets its block when the
            // drawing is saved, as before.
            (Some(_), None) => None,
        },
    }
}

/// Upper-case names of the blocks that the objects of model space, the layouts and the block
/// definitions name: block references, dimensions and multileader contents.
fn named_blocks(d: &Drawing) -> HashSet<String> {
    let all = in_spaces(d).chain(d.blocks.values().flat_map(|b| b.entities.iter()));
    all.filter_map(|e| named_block(e)).map(str::to_ascii_uppercase).collect()
}

/// The block an object names: a block reference, a dimension, a multileader's content or a
/// dimension kept as read.
fn named_block(e: &Entity) -> Option<&str> {
    match &e.kind {
        EntityKind::Insert(i) => Some(i.block.as_str()),
        EntityKind::Dimension(dm) => dm.block.as_deref(),
        EntityKind::MLeader(m) => m.block.as_ref().map(|b| b.block.as_str()),
        EntityKind::Unknown(u) => u.dimension_block(),
        _ => None,
    }
}

/// Whether the drawing has the block of `job` already, named in `dm` with its measurement: making
/// it again would change only the drawing's identity, and record an undo step for nothing.
fn is_current(d: &Drawing, dm: &Dimension, job: &Job) -> bool {
    dm.block.as_deref() == Some(job.name.as_str())
        && dm.measurement == job.measurement
        && d.block(&job.name).is_some_and(|b| b.entities.iter().map(|e| (&e.common, &e.kind)).eq(job.entities.iter().map(|e| (&e.common, &e.kind))))
}

/// Make the block of `job` (again), with the handles its entities had, and name it in the
/// dimension.
fn apply(d: &mut Drawing, job: Job) {
    let old = d.block(&job.name).cloned();
    let mut handles = old.iter().flat_map(|b| b.entities.iter()).map(|e| e.handle).filter(|h| h.0 != 0);
    let mut block = Block::new(&job.name);
    block.generated = true;
    for mut e in job.entities {
        e.handle = handles.next().unwrap_or_else(|| d.new_handle());
        block.entities.push(e);
    }
    d.blocks.insert(job.name.clone(), Arc::new(block));
    let _ = d.modify_entity(job.handle, |e| {
        if let EntityKind::Dimension(dm) = &mut e.kind {
            dm.block = Some(job.name);
            dm.measurement = job.measurement;
        }
    });
}

/// After a change: make the block of every dimension the command added or changed, and remove
/// the blocks of the dimensions it took away (see the module). `before` is the drawing the
/// command started from. Returns the number of blocks made.
pub(crate) fn sync(after: &mut Arc<Drawing>, before: &Drawing) -> usize {
    let d: &Drawing = after;
    let mut names = Names { d, before, taken: HashSet::new(), held: None, referenced: None, next: 1 };
    let mut jobs: Vec<Job> = Vec::new();
    for e in in_spaces(d) {
        let Some(dm) = as_dimension(e) else { continue };
        let prev = before.entity(e.handle);
        if prev.is_some_and(|p| Arc::ptr_eq(p, e)) {
            continue;
        }
        let Some(name) = block_name(&mut names, dm, prev.and_then(|p| as_dimension(p))) else { continue };
        let paper = d.space_of(e.handle).is_some_and(|s| s.is_paper());
        let entities = cadcraft_render::dim_block_entities(d, dm, &e.common.layer, paper);
        let job = Job { handle: e.handle, name, entities, measurement: measurement(d, dm, paper) };
        // `before` can be older than a dimension a program made or edited during the command.
        if !is_current(d, dm, &job) {
            jobs.push(job);
        }
    }
    let taken = names.taken;
    let generated = |n: &str| d.block(n).is_some_and(|b| b.generated);
    // Blocks that may have lost their dimension: those of the dimensions the command took out of
    // model space and the layouts, and those that came into the drawing with a copy.
    let mut loose: Vec<String> = Vec::new();
    // Dimensions inside the block definitions the command made or changed that name such a block.
    let mut nested: Vec<(String, Handle)> = Vec::new();
    for (key, b) in d.blocks.iter() {
        if before.blocks.get(key).is_some_and(|x| Arc::ptr_eq(x, b)) {
            continue;
        }
        if b.generated {
            loose.push(key.clone());
            continue;
        }
        let stale = b.entities.iter().filter(|e| as_dimension(e).and_then(|dm| dm.block.as_deref()).is_some_and(generated));
        nested.extend(stale.map(|e| (key.clone(), e.handle)));
    }
    for e in in_spaces(before) {
        let Some(n) = as_dimension(e).and_then(|dm| dm.block.as_deref()) else { continue };
        if d.entity(e.handle).is_some_and(|x| Arc::ptr_eq(x, e)) {
            continue;
        }
        if let Some(b) = d.block(n).filter(|b| b.generated) {
            loose.push(b.name.clone());
        }
    }
    loose.retain(|n| !taken.contains(&n.to_ascii_uppercase()));
    if jobs.is_empty() && nested.is_empty() && loose.is_empty() {
        return 0;
    }
    let made = jobs.len();
    let d = Arc::make_mut(after);
    for job in jobs {
        apply(d, job);
    }
    for (key, h) in nested {
        if let Some(b) = d.blocks.get_mut(&key) {
            Arc::make_mut(b).entities.modify(h, |e| {
                if let EntityKind::Dimension(dm) = &mut e.kind {
                    dm.block = None;
                }
            });
        }
    }
    if !loose.is_empty() {
        let named = named_blocks(d);
        for n in loose.iter().filter(|n| !named.contains(&n.to_ascii_uppercase())) {
            d.blocks.remove(n);
        }
    }
    made
}

/// The post-command pass: called by `Session::after_command` for a command that takes part in
/// undo, so the blocks land in the command's own undo step, and when a LISP routine ends, for
/// the dimensions the routine made or changed itself (`entmake`, `entmod`), before its undo step
/// is recorded. `uid` (when known) is the document the command started in. Inside the Block
/// Editor nothing is made: the dimensions there are the contents of a block definition.
pub(crate) fn after_command(s: &mut crate::Session, before: Option<&Arc<Drawing>>, uid: Option<u64>) {
    let Some(before) = before else { return };
    if let Ok(st) = s.state_mut()
        && uid.is_none_or(|u| u == st.uid)
        && st.block_edit.is_none()
        && !Arc::ptr_eq(before, &st.doc)
    {
        sync(&mut st.doc, before);
    }
}
