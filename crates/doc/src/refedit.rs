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

use cadcraft_geom::Mat3;

use crate::{Drawing, Entity, Handle, Space};

/// One object of the working set.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkItem {
    /// The object in the drawing (a copy of the block object, or a drawing object of the set).
    pub copy: Handle,
    /// The block object it was copied from; `None` for a drawing object, added with REFSET or
    /// made during the edit (see [`RefEdit::created`] for those REFCLOSE Discard removes).
    pub source: Option<Handle>,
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
    /// The new objects of this edit that REFCLOSE Discard removes while they are in the working
    /// set: made by a command during the edit, and not out of a drawing object. REFSET Remove
    /// leaves a handle here, so an object added back is still a new one.
    pub created: HashSet<Handle>,
    /// The rest of the block as faded copies: (copy, block object).
    pub ghosts: Vec<(Handle, Handle)>,
    /// Block objects taken out of the working set with their edits (block coordinates, the block
    /// object's handle).
    pub released: Vec<Entity>,
    /// The nested references picked through to reach the edited block: block references inside
    /// block definitions, outermost first. Empty when the picked reference's own block is edited.
    pub path: Vec<Handle>,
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
        let vis = r.insert_was_visible;
        let _ = self.modify_entity(r.insert, |e| e.common.visible = vis);
        self.refedit = None;
    }
}
