//! In-place editing of a block reference (REFEDIT / REFSET / REFCLOSE): the state kept with the
//! drawing while it lasts.
//!
//! The reference being edited is hidden and the block's objects stand in the drawing as ordinary
//! objects (the *working set*, transformed to where the reference shows them), the rest of the
//! block as faded copies (*ghosts*) that cannot be edited. REFCLOSE writes the working set back
//! into the block definition. The state lives in the [`Drawing`] itself, so undo and redo move
//! the working copies and the state together and can never leave one without the other.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use cadcraft_geom::Mat3;

use crate::{Block, Drawing, Entity, EntityStore, Handle, NamedMap, Space};

/// What REFEDIT found: the entities of model space and the layouts and the block definitions,
/// all sharing their storage with the drawing's. Set at REFEDIT; after that only
/// [`Originals::rename_model`] changes it.
#[derive(Clone)]
pub struct Originals(Arc<Found>);

#[derive(Clone)]
struct Found {
    spaces: Vec<EntityStore>,
    blocks: NamedMap<Arc<Block>>,
}

impl Originals {
    pub fn of(d: &Drawing) -> Originals {
        let spaces = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).cloned().collect();
        Originals(Arc::new(Found { spaces, blocks: d.blocks.clone() }))
    }
    /// Give the model space of then the handles `rename` gives its objects, as BSAVEAS in the
    /// Block Editor gives the objects of now others. `rename` answers `None` when it renames
    /// nothing. Returns whether it did.
    pub fn rename_model(&mut self, rename: impl FnOnce(&EntityStore) -> Option<EntityStore>) -> bool {
        let Some(model) = self.0.spaces.first().and_then(rename) else { return false };
        if let Some(space) = Arc::make_mut(&mut self.0).spaces.first_mut() {
            *space = model;
        }
        true
    }
    /// Whether the drawing held `h` when the edit began.
    pub fn contains(&self, h: Handle) -> bool {
        self.0.spaces.iter().any(|s| s.contains(h))
    }
}

/// The same snapshot, not equal entities: comparing drawings must not walk it.
impl PartialEq for Originals {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for Originals {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Originals({} entities, {} blocks)", self.0.spaces.iter().map(EntityStore::len).sum::<usize>(), self.0.blocks.len())
    }
}

/// One object of the working set.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkItem {
    /// The object in the drawing (a copy of the block object, or a drawing object of the set).
    pub copy: Handle,
    /// The block object it was copied from; `None` for a drawing object, added with REFSET or
    /// made during the edit (see [`RefEdit::created`] for those REFCLOSE Discard removes).
    pub source: Option<Handle>,
    /// Whether REFSET added it from the drawing, rather than the edit's own commands creating it.
    /// An imported object keeps its drawing handle and owning space until REFCLOSE Save moves it
    /// into the definition; one the edit created has no earlier space to leave.
    pub imported: bool,
    /// Whether it is an image the edit attached (IMAGEATTACH), or a copy of one or of an imported image: its path is from
    /// this drawing's folder, not from the xref's.
    pub attached: bool,
}

/// An active in-place edit of a block reference. Never written to a file.
#[derive(Clone, Debug, PartialEq)]
pub struct RefEdit {
    /// This edit's identity. The session gives each REFEDIT a number that it never reuses, so a
    /// REFEDIT that starts again on the same reference is a different edit. Undo restores earlier
    /// copies of the same edit, which keep its number; the counter stays with the session, not the
    /// drawing, so undo can't hand a number out twice.
    pub instance: u64,
    /// The block being edited.
    pub block: String,
    /// The reference that was picked (hidden while editing).
    pub insert: Handle,
    /// Whether the reference was visible before it was hidden.
    pub insert_was_visible: bool,
    /// The space the reference is in.
    pub space: Space,
    /// Block coordinates to drawing coordinates, through the picked reference.
    pub to_world: Mat3,
    /// The working set.
    pub items: Vec<WorkItem>,
    /// The objects made by a command during this edit. REFCLOSE Discard removes those in the
    /// working set when that can lose nothing the drawing had before the edit. REFSET Remove
    /// leaves a handle here, so an object added back is still a new one.
    pub created: HashSet<Handle>,
    /// What the drawing held when the edit began.
    pub originals: Originals,
    /// A command that began before this edit changed the drawing and ended during it.
    pub begun_outside: bool,
    /// What such a command drew in this edit, for REFCLOSE Discard to count what it keeps. Not
    /// the working set's and not what Discard removes: neither [`RefEdit::items`] nor
    /// [`RefEdit::created`] holds these.
    pub outside_made: HashSet<Handle>,
    /// REFSET added an object that was neither made by a command during the edit nor in the
    /// drawing when it began (LISP `entmake` made it, or `entdel` brought it back).
    pub added_later: bool,
    /// The rest of the block as faded copies: (copy, block object).
    pub ghosts: Vec<(Handle, Handle)>,
    /// Block objects taken out of the working set with their edits (block coordinates, the block
    /// object's handle).
    pub released: Vec<Entity>,
    /// Source image handles explicitly unlocked during this edit. A later move and relock is
    /// deliberate, even below the coordinate mapping's roundoff allowance. Kept with the edit
    /// so undo, release and re-add preserve that distinction; never written to a file.
    pub unlocked_images: Vec<Handle>,
    /// The nested references picked through to reach the edited block: block references inside
    /// block definitions, outermost first. Empty when the picked reference's own block is edited.
    pub path: Vec<Handle>,
    /// The copies of the xref's proxies whose class number, a place in its own file, named no class
    /// here when a command added classes: REFCLOSE clears the number of those that stay.
    pub file_numbered: HashSet<Handle>,
    /// The groups of those copies, for the ones a command makes of them later (BLOCK).
    pub file_groups: HashSet<Vec<(i32, String)>>,
    /// Set when the edited block comes from an external reference: REFCLOSE Save writes it back
    /// into its source drawing.
    pub xref: Option<XrefSource>,
}

/// Where an xref edited in place is written back to.
#[derive(Clone, Debug, PartialEq)]
pub struct XrefSource {
    /// The xref (its block name in this drawing).
    pub xref: String,
    /// The source drawing file.
    pub file: String,
    /// `file` with every symbolic link resolved when the edit began: the file that is written.
    /// The save is refused when `file` leads somewhere else by then.
    pub real: String,
    /// The version the file was in when the edit began, as its `$ACADVER` code ("AC1015"): it
    /// is written back in that version (`None`: in the drawing's own).
    pub version: Option<String>,
    /// Whether the file is a binary DXF (written back as one).
    pub binary: bool,
    /// The block of the source drawing being edited; `None` for its model space.
    pub block: Option<String>,
    /// The file's size and modification time when the edit began.
    pub stamp: Option<(u64, std::time::SystemTime)>,
    /// Edited block objects (their handles in this drawing) and the objects of the source
    /// drawing they were loaded from.
    pub sources: Vec<(Handle, Handle)>,
}

impl RefEdit {
    /// An edit of `insert`'s block that has just begun on `d`, `d` not yet changed by it: nothing
    /// in the working set, nothing made, the reference's own block edited, no xref.
    pub fn begin(d: &Drawing, instance: u64, block: String, insert: Handle, space: Space, to_world: Mat3) -> RefEdit {
        RefEdit {
            instance,
            block,
            insert,
            insert_was_visible: d.entity(insert).is_some_and(|e| e.common.visible),
            space,
            to_world,
            items: Vec::new(),
            created: HashSet::new(),
            originals: Originals::of(d),
            begun_outside: false,
            outside_made: HashSet::new(),
            added_later: false,
            ghosts: Vec::new(),
            released: Vec::new(),
            unlocked_images: Vec::new(),
            path: Vec::new(),
            file_numbered: HashSet::new(),
            file_groups: HashSet::new(),
            xref: None,
        }
    }

    /// Whether every object `d` held when the edit began is in it still, as it was. The edited
    /// reference, hidden by the edit, is compared as it was shown.
    pub fn originals_untouched(&self, d: &Drawing) -> bool {
        self.originals.0.spaces.iter().flat_map(EntityStore::iter).all(|was| {
            d.entity(was.handle).is_some_and(|now| {
                if Arc::ptr_eq(was, now) {
                    return true;
                }
                if was.handle != self.insert {
                    return was == now;
                }
                let mut shown = (**now).clone();
                shown.common.visible = was.common.visible;
                shown == **was
            })
        })
    }
    /// Whether every block definition of then is in `d` still and reads as it did. The edited
    /// block counts too: REFEDIT leaves it alone until REFCLOSE. Of `holder`, the block in which
    /// the Block Editor keeps the drawing's own objects, only the objects count: a save there
    /// writes what it says about itself.
    pub fn definitions_untouched(&self, d: &Drawing, holder: &str) -> bool {
        self.originals.0.blocks.iter().all(|(name, was)| {
            d.blocks.get(name).is_some_and(|now| Arc::ptr_eq(was, now) || was == now || (name == holder && was.entities == now.entities))
        })
    }
    /// Whether `h` is a working set object.
    pub fn is_working(&self, h: Handle) -> bool {
        self.items.iter().any(|i| i.copy == h)
    }
    /// Whether `h` is something the edit manages (working set, ghost, the hidden reference).
    pub fn owns(&self, h: Handle) -> bool {
        h == self.insert || self.is_working(h) || self.ghosts.iter().any(|(g, _)| *g == h)
    }
}

impl Drawing {
    /// The drawing as files are written while an edit is open: the working copies and ghosts
    /// gone, the reference shown, the block untouched, so an autosaved or exported file never
    /// holds a second copy of the block. Drawing objects stay, the ones made during the edit too
    /// (unlike REFCLOSE Discard): an autosave in the middle of an edit must not lose new work.
    /// SAVE and SAVEAS are refused until REFCLOSE. Borrowed when no edit is active.
    pub fn committed(&self) -> Cow<'_, Drawing> {
        let Some(r) = &self.refedit else { return Cow::Borrowed(self) };
        let mut d = self.clone();
        d.end_refedit(r);
        Cow::Owned(d)
    }

    /// REFCLOSE Discard: remove the objects made during the edit that are in the working set,
    /// the working copies and the ghosts, show the reference again and clear the state. Drawing
    /// objects added with REFSET stay as they are.
    pub fn end_refedit_discard(&mut self, r: &RefEdit) {
        for i in &r.items {
            if r.created.contains(&i.copy) {
                self.remove_entity(i.copy);
            }
        }
        self.end_refedit(r);
    }

    /// Remove the edit's working copies and ghosts, show the reference again and clear the state.
    fn end_refedit(&mut self, r: &RefEdit) {
        for i in &r.items {
            if i.source.is_some() {
                self.remove_entity(i.copy);
            }
        }
        for (g, _) in &r.ghosts {
            self.remove_entity(*g);
        }
        crate::foreign::clear_file_numbers(self, &r.file_numbered, &r.file_groups);
        let vis = r.insert_was_visible;
        let _ = self.modify_entity(r.insert, |e| e.common.visible = vis);
        self.refedit = None;
    }
}
