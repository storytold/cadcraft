//! The Block Editor's state (BEDIT). While it is open, the drawing's tab shows the block's objects
//! as its model space, moved so that the block's base point is at the origin, and every command
//! edits them as it would any drawing. The drawing itself waits, untouched, with its undo history,
//! selection and views: BSAVE writes the objects back into the block definition (so every
//! reference shows them), BCLOSE puts the drawing back. The commands are in
//! `cmd::blocks::bedit`.
//!
//! Layer, style and block table changes made in the editor belong to the drawing too, as in
//! AutoCAD: saving keeps the editor's tables and only puts back what is the drawing's own (its
//! model and paper space objects, groups, constraints, tiled viewports and hidden objects).
//!
//! The editor can also open on the drawing itself ([`CURRENT_DRAWING`], AutoCAD's
//! `<Current Drawing>`): a dynamic block's own drawing, whose model space holds the block's
//! objects and authoring elements. Its objects are edited where they are; BSAVE keeps the
//! changes as the drawing's, BCLOSE without saving puts the drawing back as it was.

use std::sync::Arc;

use cadcraft_doc::{Drawing, Entity, EntityStore, Handle, transform_xdata};
use cadcraft_geom::{Mat3, Vec2};

use crate::{DocState, EngineError, Result, Snapshot};

pub(crate) mod copies;

/// The undo step a save into the block records in the drawing.
const UNDO_LABEL: &str = "Block Editor";

/// The block of `d` that holds object `h` of an edit that goes on, when model space and the sheets do not: a block saved in
/// the middle of an edit takes the objects along, and only there can the edit be saved.
pub(crate) fn edited_in(d: &Drawing, h: Handle) -> Option<&str> {
    if d.entity(h).is_some() {
        return None;
    }
    d.blocks.values().find(|b| b.entities.contains(h)).map(|b| b.name.as_str())
}

/// The name the Block Editor gives the drawing itself (BEDIT `<Current Drawing>`).
pub const CURRENT_DRAWING: &str = "<Current Drawing>";

/// Whether block `name` (or `*Model_Space`, a drawing's own) carries dynamic block data from
/// another program: parameters and actions in the `ACAD_ENHANCEDBLOCK` dictionary of its
/// BLOCK_RECORD table entry.
pub fn has_dynamic_data(d: &Drawing, name: &str) -> bool {
    let key = ("BLOCK_RECORD".to_string(), name.to_ascii_uppercase());
    let Some(xdict) = d.foreign.records.get(&key).and_then(|x| x.xdict) else { return false };
    d.foreign.objects.iter().any(|o| o.handle == xdict && o.tags.iter().any(|t| t.code == 3 && t.value.eq_ignore_ascii_case("ACAD_ENHANCEDBLOCK")))
}

/// Whether drawing `d` has authoring elements: it is a dynamic block's own drawing, its model
/// space carrying the block's parameters and actions (AutoCAD offers to open it in the Block
/// Editor).
pub fn has_authoring_elements(d: &Drawing) -> bool {
    has_dynamic_data(d, "*Model_Space")
}

/// The Block Editor open in a drawing.
#[derive(Clone, Debug)]
pub struct BlockEdit {
    /// The block being edited: its key in the drawing's block table.
    pub name: String,
    /// The drawing outside the editor: its drawing, undo history, selection and views, put back
    /// by BCLOSE. Its own `block_edit` is always `None`.
    pub host: Box<DocState>,
    /// The editor's drawing as last saved into the block; later changes are unsaved.
    pub saved: Arc<Drawing>,
    /// The block's objects as the drawing has them (block coordinates): objects left unchanged in
    /// the editor are saved back exactly as they were.
    original: EntityStore,
    /// The block's base point, at the origin in the editor.
    base: Vec2,
    /// The editor is open on the drawing itself ([`CURRENT_DRAWING`]).
    pub current: bool,
    /// Each BSAVEAS that made a new block, in order: it gave the objects other handles, and an undo
    /// step from before it still has the old ones.
    copies: Vec<copies::NewBlock>,
}

/// Why a block can't be opened in the Block Editor, if it can't.
pub fn refusal(d: &Drawing, name: &str) -> Option<String> {
    let Some(b) = d.block(name) else { return Some(format!("Block \"{name}\" not found.")) };
    if b.xref_path.is_some() {
        return Some(format!("\"{}\" is an external reference; open its drawing (XOPEN) to edit it.", b.name));
    }
    if b.anonymous || b.name.starts_with('*') {
        return Some(format!("\"{}\" is an anonymous block made by another object; it can't be edited in the Block Editor.", b.name));
    }
    None
}

/// `store` moved by `m`, objects in the same order with the same handles.
fn moved(store: &EntityStore, m: &Mat3) -> EntityStore {
    let mut out = EntityStore::new();
    for e in store.iter() {
        let mut e = (**e).clone();
        e.kind.transform(m);
        transform_xdata(&mut e.common.xdata, m);
        out.push(e);
    }
    out
}

/// Take the xdata of `e` back to its block with `back`, after an edit where `to_shown` showed the
/// block. Xdata still as `source`, the block's own object, shows it is put back as the block has
/// it: the way there and back would round its numbers.
pub(crate) fn xdata_back(e: &mut Entity, source: Option<&Entity>, to_shown: &Mat3, back: &Mat3) {
    let unchanged = source.filter(|o| {
        let mut shown = o.common.xdata.clone();
        transform_xdata(&mut shown, to_shown);
        shown == e.common.xdata
    });
    match unchanged {
        Some(o) => e.common.xdata.clone_from(&o.common.xdata),
        None => transform_xdata(&mut e.common.xdata, back),
    }
}

impl BlockEdit {
    /// The edited block's key in `d`, a drawing of the editor: its name, or the spelling RENAME
    /// gave it there. A spelling the host has too is another block.
    fn key_in<'a>(&'a self, d: &'a Drawing) -> &'a str {
        match crate::cmd::blocks::block_entry(d, &self.name) {
            Some((key, _)) if !self.host.doc.blocks.contains_key(key) => key,
            _ => &self.name,
        }
    }

    /// The handle that the object which had `h` has now: BSAVEAS gives the objects others.
    pub(crate) fn handle_now(&self, h: Handle) -> Handle {
        self.copies.iter().fold(h, |h, c| c.moved.get(&h).copied().unwrap_or(h))
    }

    /// Whether `name` means the edited block in `d`, not another block whose name differs only by
    /// case.
    fn edits(&self, d: &Drawing, name: &str) -> bool {
        name == self.name
            || (name.eq_ignore_ascii_case(&self.name) && crate::cmd::blocks::block_entry(d, name).is_none_or(|(key, _)| key == self.key_in(d)))
    }

    /// The editor's objects in block coordinates, ready to be the block's: unchanged objects are
    /// the block's own, the others are moved back from the editor's origin to the base point.
    fn block_objects(&self, editor: &Drawing) -> EntityStore {
        if self.base == Vec2::ZERO {
            return editor.model.clone();
        }
        let (to_editor, back) = (Mat3::translate(-self.base), Mat3::translate(self.base));
        let mut out = EntityStore::new();
        for e in editor.model.iter() {
            let original = self.original.get(e.handle);
            let unchanged = original.filter(|o| {
                let mut shown = (***o).clone();
                shown.kind.transform(&to_editor);
                transform_xdata(&mut shown.common.xdata, &to_editor);
                shown == **e
            });
            match unchanged {
                Some(o) => out.push((**o).clone()),
                None => {
                    let mut saved = (**e).clone();
                    saved.kind.transform(&back);
                    xdata_back(&mut saved, original.map(|o| &**o), &to_editor, &back);
                    // Compare in editor coordinates, before the inverse translation loses low
                    // bits. Lock and appearance edits keep the original placement field for field. Use
                    // the last saved editor object too: another BSAVE must not accumulate drift.
                    if let Some(original) = self.original.get(e.handle).filter(|o| crate::image_lock::is_locked(o) || crate::image_lock::is_locked(e))
                        && let Some(shown) = self.saved.model.get(e.handle)
                        && let (cadcraft_doc::EntityKind::Image(was), cadcraft_doc::EntityKind::Image(now)) = (&shown.kind, &e.kind)
                        && crate::image_lock::same_placement_exactly(was, now)
                    {
                        crate::image_lock::restore_placement(original, &mut saved);
                    }
                    out.push(saved);
                }
            }
        }
        out
    }

    /// The drawing with the editor's objects saved into block `name` (the edited block, or a new
    /// name for BSAVEAS), from `editor`, the editor's drawing.
    pub fn compose(&self, editor: &Drawing, name: &str) -> Result<Drawing> {
        // The drawing itself: the editor's drawing is the drawing.
        if self.current {
            if !name.eq_ignore_ascii_case(CURRENT_DRAWING) {
                return Err(EngineError::Other("The current drawing can't be saved as a block from the Block Editor; use WBLOCK or BLOCK.".into()));
            }
            return Ok(editor.clone());
        }
        let host = &self.host.doc;
        let mut d = editor.clone();
        // When saving a copy, the source keeps its last saved definition. The editor's own
        // table entry can still be the one from before BSAVE; the copy gets the edited data.
        // A block PURGE took from the editor's table comes back too: its name must not find
        // another spelling's block there.
        let source = self.key_in(editor);
        if !self.edits(editor, name) || !d.blocks.contains_key(source) {
            match host.blocks.get(&self.name).cloned() {
                Some(mut saved) => {
                    if saved.name != source {
                        Arc::make_mut(&mut saved).name = source.to_string();
                    }
                    d.blocks.insert(source.to_string(), saved);
                }
                // Not saved yet: drop the empty definition an editor description may have created.
                None => d.blocks.retain(|k, b| !(k == source && b.entities.is_empty())),
            }
        }
        let refs = editor.model.iter().filter_map(|e| crate::cmd::blocks::referenced_block(e)).collect();
        if crate::cmd::blocks::blocks_reach(&d, refs, name) {
            return Err(EngineError::Other(format!("Block \"{name}\" can't contain a reference to itself.")));
        }
        d.model = host.model.clone();
        d.layouts = host.layouts.clone();
        d.groups = host.groups.clone();
        d.constraints = host.constraints.clone();
        d.vports = host.vports.clone();
        d.hidden_objects = host.hidden_objects.clone();
        let entities = self.block_objects(editor);
        // Saving a block definition keeps the entities it cloned, so the editor's lock state (a
        // deliberate lock or unlock there) is what the definition gets. This reports a writer that
        // rebuilt an object and dropped the metadata instead (the lock is the object's own data,
        // not a separate definition record).
        if let Some(h) = crate::image_lock::lost_lock(&editor.model, &entities) {
            return Err(EngineError::Other(format!(
                "Image {} would lose its locked position saving block \"{name}\"; the edit was not saved.",
                h.hex()
            )));
        }
        // The edited block's properties (the editor's definition, else the drawing's): the objects
        // are placed for its base point, also when saved under another name (BSAVEAS).
        let template = editor.blocks.get(source).or_else(|| host.blocks.get(&self.name));
        let mut b = match template {
            Some(b) => (**b).clone(),
            None => cadcraft_doc::Block::new(name),
        };
        // Block names are case-insensitive: an existing block keeps its name's spelling.
        let key = crate::cmd::blocks::block_entry(&d, name).map(|(key, _)| key.clone()).unwrap_or_else(|| name.to_string());
        b.base.x = self.base.x;
        b.base.y = self.base.y;
        b.entities = entities;
        // Also when only the case differs: the edited block saved over the other spelling.
        b.name.clone_from(&key);
        d.blocks.insert(key, Arc::new(b));
        Ok(d)
    }
}

impl DocState {
    /// The drawing as a file saves it: outside the Block Editor's changes while it is open.
    pub fn drawing(&self) -> &Arc<Drawing> {
        match &self.block_edit {
            Some(be) => &be.host.doc,
            None => &self.doc,
        }
    }
    /// [`DocState::drawing`], to change it (a save's file version).
    pub fn drawing_arc_mut(&mut self) -> &mut Arc<Drawing> {
        match &mut self.block_edit {
            Some(be) => &mut be.host.doc,
            None => &mut self.doc,
        }
    }
    /// The block the Block Editor is editing, when it is open.
    pub fn block_editor(&self) -> Option<&str> {
        self.block_edit.as_ref().map(|b| b.name.as_str())
    }
    /// Whether the Block Editor is open on the block that `name` means.
    pub fn edits_block(&self, name: &str) -> bool {
        self.block_edit.as_ref().is_some_and(|b| b.edits(&self.doc, name.trim()))
    }
    /// The edited block's key in the editor's block table.
    pub fn edited_key(&self) -> Option<&str> {
        self.block_edit.as_ref().filter(|b| !b.current).map(|b| b.key_in(&self.doc))
    }
    /// The Block Editor has changes not yet saved into the block.
    pub fn block_unsaved(&self) -> bool {
        self.block_edit.as_ref().is_some_and(|b| !Arc::ptr_eq(&b.saved, &self.doc))
    }
    /// The drawing to keep for recovery (autosave): with the Block Editor's unsaved changes in the
    /// block, so a crash doesn't lose them. An error when the editor's changes can't be put in the
    /// block (it would contain itself): the host drawing alone would lose them.
    pub fn recovery_drawing(&self) -> Result<Arc<Drawing>> {
        let mut d = match &self.block_edit {
            Some(be) if self.block_unsaved() => {
                let mut d = Arc::new(be.compose(&self.doc, &be.name)?);
                // A refused edit can make the displayed area unreliable. Mark affected labels
                // for recovery before the changed heading can be mistaken for user-entered text.
                if !be.current && crate::cmd::blocks::roomtag::invalid_host_redefinition(&be.host.doc, &d, None).is_some() {
                    // Labels the definitions already saved leave out of date (a heading BSAVE changed)
                    // are brought up to date first: only those the refused edit itself changes are held.
                    let mut host = be.host.doc.clone();
                    crate::cmd::blocks::roomtag::refresh(&mut host);
                    let held = Arc::make_mut(&mut d);
                    held.model = host.model.clone();
                    held.layouts = host.layouts.clone();
                    crate::cmd::blocks::roomtag::hold(&mut d);
                    return Ok(d);
                }
                d
            }
            Some(be) => be.host.doc.clone(),
            None => return Ok(self.doc.clone()),
        };
        // The room labels as BCLOSE leaves them: one showing the block's old heading would read as
        // text entered elsewhere when the file is recovered, and lose its link.
        crate::cmd::blocks::roomtag::refresh(&mut d);
        Ok(d)
    }

    /// Open the Block Editor on block `name` (BEDIT).
    /// With `create`, a name no block has yet starts a new, empty block, which BSAVE creates.
    pub fn open_block_editor(&mut self, name: &str, create: bool) -> Result<()> {
        if let Some(open) = self.block_editor() {
            return Err(EngineError::Other(format!("The Block Editor is already open on \"{open}\"; close it first (BCLOSE).")));
        }
        if name.trim().eq_ignore_ascii_case(CURRENT_DRAWING) {
            let host = Box::new(self.clone());
            let editor = self.doc.clone();
            self.enter_block_editor(BlockEdit {
                name: CURRENT_DRAWING.into(),
                host,
                saved: editor,
                original: EntityStore::new(),
                base: Vec2::ZERO,
                current: true,
                copies: Vec::new(),
            });
            return Ok(());
        }
        let (key, block) = match crate::cmd::blocks::block_entry(&self.doc, name) {
            None if create => (name.to_string(), Arc::new(cadcraft_doc::Block::new(name))),
            found => {
                if let Some(why) = refusal(&self.doc, name) {
                    return Err(EngineError::Other(why));
                }
                found.map(|(k, b)| (k.clone(), b.clone())).ok_or_else(|| EngineError::Other(format!("Block \"{name}\" not found.")))?
            }
        };
        let base = block.base.xy();
        let mut d = (*self.doc).clone();
        d.model = if base == Vec2::ZERO { block.entities.clone() } else { moved(&block.entities, &Mat3::translate(-base)) };
        // The drawing's own groups, constraints and hidden objects stay with it.
        d.groups.clear();
        d.constraints.clear();
        d.hidden_objects.clear();
        let host = Box::new(self.clone());
        let editor = Arc::new(d);
        self.doc = editor.clone();
        self.enter_block_editor(BlockEdit {
            name: key,
            host,
            saved: editor,
            original: block.entities.clone(),
            base,
            current: false,
            copies: Vec::new(),
        });
        Ok(())
    }

    /// Start editing in the Block Editor `be` (the drawing is already the editor's): a fresh
    /// undo history, nothing selected, nothing for OOPS, model space.
    fn enter_block_editor(&mut self, be: BlockEdit) {
        self.undo.clear();
        self.redo.clear();
        self.undo_ctl = Default::default();
        self.erased = Default::default();
        self.selection.clear();
        self.previous_selection.clear();
        self.space = cadcraft_doc::Space::Model;
        self.mspace = None;
        self.tiles = Default::default();
        self.views.clear();
        self.view_history.clear();
        self.block_edit = Some(be);
        self.editor_epoch = self.editor_epoch.wrapping_add(1);
        self.revision += 1;
        // The editor's drawing is another drawing with the host's handles: a name given in the
        // host must not resolve in it (BCLOSE ends the editor's names the same way, #1660).
        self.expire_names();
    }

    /// Save the Block Editor's objects into the block (BSAVE), or into a new block `as_name`
    /// (BSAVEAS), which the editor then edits. One undo step in the drawing.
    pub fn save_block_editor(&mut self, as_name: Option<&str>) -> Result<()> {
        // A routine can bring back a drawing or an object from before a BSAVEAS too.
        self.follow_block_copies();
        let Some(be) = &self.block_edit else { return Err(EngineError::Other("The Block Editor is not open.".into())) };
        let name = as_name.unwrap_or(&be.name).to_string();
        let mut d = be.compose(&self.doc, &name)?;
        if !be.current
            && let Some(why) = crate::cmd::blocks::roomtag::invalid_host_redefinition(&be.host.doc, &d, None)
        {
            return Err(EngineError::Other(why));
        }
        let name = d.block(&name).map(|b| b.name.clone()).unwrap_or(name);
        // The edited block stays beside the one BSAVEAS makes, with its objects' handles.
        let source = be.key_in(&self.doc);
        let new = if name == source { None } else { copies::NewBlock::of(&mut d, source, &name) };
        let original = d.block(&name).map(|b| b.entities.clone()).unwrap_or_default();
        // When BSAVEAS saves the block under another name, the editor's drawing and each undo and
        // redo step get the block as saved and the edited block as the drawing has it, so a later
        // save and the description shown start from them after an undo too.
        if name != be.name {
            let was = be.key_in(&self.doc).to_string();
            let host = &be.host.doc.blocks;
            let reconcile = |doc: &mut Arc<Drawing>| {
                let editor = Arc::make_mut(doc);
                // Another spelling of these two is their name before a rename, unless the drawing
                // had it as a block of its own, beside the one saved over.
                editor.blocks.retain(|k, _| {
                    d.blocks.contains_key(k)
                        || (*k != be.name && host.contains_key(k) && (host.contains_key(&name) || !k.eq_ignore_ascii_case(&name)))
                        || ![&was, &name].iter().any(|n| k.eq_ignore_ascii_case(n))
                });
                for key in [&was, &name] {
                    if let Some(b) = d.blocks.get(key) {
                        editor.blocks.insert(key.clone(), b.clone());
                    }
                }
            };
            reconcile(&mut self.doc);
            for step in self.undo.iter_mut().chain(self.redo.iter_mut()) {
                reconcile(&mut step.doc);
            }
        }
        if let Some(new) = new {
            self.rename_edited(new);
        }
        let editor = self.doc.clone();
        let Some(be) = &mut self.block_edit else { return Ok(()) };
        let before = be.host.doc.clone();
        let selection = be.host.selection.clone();
        be.host.push_undo(Snapshot { label: UNDO_LABEL.into(), doc: before, selection });
        be.host.doc = Arc::new(d);
        be.host.revision += 1;
        be.original = original;
        be.saved = editor;
        be.name = name;
        self.revision += 1;
        Ok(())
    }

    /// The editor's objects have the handles `new` gives them from now on.
    fn rename_edited(&mut self, mut new: copies::NewBlock) {
        new.follow(&mut self.doc);
        for h in self.selection.iter_mut().chain(&mut self.previous_selection) {
            *h = new.moved.get(h).copied().unwrap_or(*h);
        }
        self.erased.rename(&new.moved);
        self.expire_names();
        if let Some(be) = &mut self.block_edit {
            be.copies.push(new);
        }
    }

    /// Give the objects of a drawing just shown in the Block Editor the handles BSAVEAS gave them
    /// since, with what is kept for them.
    pub(crate) fn follow_block_copies(&mut self) {
        if let Some(be) = &mut self.block_edit {
            be.copies.iter_mut().for_each(|c| c.follow(&mut self.doc));
        }
    }

    /// Close the Block Editor (BCLOSE), saving its changes into the block first when `save`.
    pub fn close_block_editor(&mut self, save: bool) -> Result<()> {
        if self.block_edit.is_none() {
            return Err(EngineError::Other("The Block Editor is not open.".into()));
        }
        if save && self.block_unsaved() {
            self.save_block_editor(None)?;
        }
        let Some(be) = self.block_edit.take() else { return Ok(()) };
        let host = *be.host;
        self.doc = host.doc;
        self.undo = host.undo;
        self.redo = host.redo;
        self.undo_ctl = host.undo_ctl;
        self.erased = host.erased;
        // The drawing comes back with nothing selected; Previous is what was selected before.
        self.selection.clear();
        self.previous_selection = if host.selection.is_empty() { host.previous_selection } else { host.selection };
        self.space = host.space;
        self.mspace = host.mspace;
        self.tiles = host.tiles;
        self.views = host.views;
        self.view_history = host.view_history;
        self.editor_epoch = self.editor_epoch.wrapping_add(1);
        self.revision += 1;
        // The editor's drawing shares the host's handles: a name given in it must never resolve
        // to a host record (or the other way round) after the drawing comes back.
        self.expire_names();
        Ok(())
    }
}
