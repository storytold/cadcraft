//! The Block Editor's state (BEDIT). While it is open, the drawing's tab shows the block's objects
//! as its model space, moved so that the block's base point is at the origin, and every command
//! edits them as it would any drawing. The drawing itself waits, untouched, with its undo history,
//! selection and views: BSAVE writes the objects back into the block definition (so every
//! reference shows them), BCLOSE puts the drawing back. The commands are in
//! `cmd::blocks::bedit`.
//!
//! Layer, style and block table changes made in the editor belong to the drawing too, as in
//! AutoCAD: saving keeps the editor's tables and only puts back what is the drawing's own (its
//! model space objects, groups, constraints, tiled viewports and hidden objects). Its model space
//! waits in the editor's block table ([`OUTSIDE`]), its layouts are the editor's: a RENAME reaches
//! their objects, PURGE sees what they use, and UNDO takes it back there too.
//!
//! The editor can also open on the drawing itself ([`CURRENT_DRAWING`], AutoCAD's
//! `<Current Drawing>`): a dynamic block's own drawing, whose model space holds the block's
//! objects and authoring elements. Its objects are edited where they are; BSAVE keeps the
//! changes as the drawing's, BCLOSE without saving puts the drawing back as it was.

use std::sync::Arc;

use cadcraft_doc::{Block, Drawing, EntityStore};
use cadcraft_geom::{Mat3, Vec2};

use crate::{DocState, EngineError, Result, Snapshot};

/// The undo step a save into the block records in the drawing.
const UNDO_LABEL: &str = "Block Editor";

/// The name the Block Editor gives the drawing itself (BEDIT `<Current Drawing>`).
pub const CURRENT_DRAWING: &str = "<Current Drawing>";

/// The block of the editor's drawing that holds the objects of the drawing's model space. Its
/// description is the edited block's name. It is not the drawing's: it is in no list, and in no
/// file written from the editor. The control character keeps it apart from every name a drawing or
/// a user gives.
pub(crate) const OUTSIDE: &str = "*\u{1}Drawing";

/// The blocks of `d` without [`OUTSIDE`].
pub(crate) fn blocks(d: &Drawing) -> impl Iterator<Item = &Arc<Block>> {
    d.blocks.values().filter(|b| b.name != OUTSIDE)
}

/// `d` without [`OUTSIDE`].
pub(crate) fn shown(d: &Arc<Drawing>) -> Arc<Drawing> {
    let mut d = d.clone();
    if d.blocks.contains_key(OUTSIDE) {
        Arc::make_mut(&mut d).blocks.remove(OUTSIDE);
    }
    d
}

/// The blocks the open Block Editor needs, whatever its objects refer to: [`OUTSIDE`] and the
/// edited block.
pub(crate) fn needed(d: &Drawing) -> Vec<String> {
    d.blocks.get(OUTSIDE).map(|b| vec![OUTSIDE.to_string(), b.description.clone()]).unwrap_or_default()
}

/// Block `from` of `d` is `to` now: the edited block, when it is that one, has that name.
pub(crate) fn renamed(d: &mut Drawing, from: &str, to: &str) {
    if let Some(b) = d.blocks.get_mut(OUTSIDE).filter(|b| b.description == from) {
        Arc::make_mut(b).description = to.to_string();
    }
}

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
    /// The block being edited: its key in the drawing's block table. The editor can have renamed it
    /// since ([`DocState::block_editor`]).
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
        out.push(e);
    }
    out
}

/// `saved`, the objects a save put into a block, for a step of the undo history: the objects that
/// were already in the edited block (`before`) come from its definition in that step (`step`),
/// which names their layers, styles and blocks as that step does.
fn as_in_step(saved: &EntityStore, before: Option<&Arc<Block>>, step: Option<&Arc<Block>>) -> EntityStore {
    let (Some(before), Some(step)) = (before, step) else { return saved.clone() };
    if Arc::ptr_eq(before, step) || before.entities.same_as(&step.entities) {
        return saved.clone();
    }
    let mut out = EntityStore::new();
    for e in saved.iter() {
        let unchanged = before.entities.get(e.handle).is_some_and(|b| Arc::ptr_eq(b, e) || b == e);
        let named = step.entities.get(e.handle).filter(|_| unchanged);
        out.push((**named.unwrap_or(e)).clone());
    }
    out
}

impl BlockEdit {
    /// The edited block's key in `d`, a drawing of the editor: its name, or the one RENAME gave it
    /// there.
    fn key_in<'a>(&'a self, d: &'a Drawing) -> &'a str {
        d.blocks.get(OUTSIDE).map_or(&self.name, |b| &b.description)
    }

    /// Whether `name` means the edited block in `d`, not another block whose name differs only by
    /// case.
    fn edits(&self, d: &Drawing, name: &str) -> bool {
        let edited = self.key_in(d);
        name == edited || (name.eq_ignore_ascii_case(edited) && crate::cmd::blocks::block_entry(d, name).is_none_or(|(key, _)| key == edited))
    }

    /// The edited block as the drawing has it. Its objects are those of the definition in `editor`,
    /// a drawing of the editor, which name layers, styles and blocks as they are named there.
    fn saved_block(&self, editor: &Drawing) -> Option<Arc<Block>> {
        let mut saved = self.host.doc.blocks.get(&self.name)?.clone();
        let key = self.key_in(editor);
        let b = Arc::make_mut(&mut saved);
        b.name = key.to_string();
        if let Some(now) = editor.blocks.get(key) {
            b.entities.clone_from(&now.entities);
        }
        Some(saved)
    }

    /// The editor's objects in block coordinates, ready to be the block's: unchanged objects are
    /// the block's own, the others are moved back from the editor's origin to the base point.
    fn block_objects(&self, editor: &Drawing) -> EntityStore {
        if self.base == Vec2::ZERO {
            return editor.model.clone();
        }
        // The block's definition in the editor names layers, styles and blocks as the objects do.
        let original = editor.blocks.get(self.key_in(editor)).map_or(&self.original, |b| &b.entities);
        let (to_editor, back) = (Mat3::translate(-self.base), Mat3::translate(self.base));
        let mut out = EntityStore::new();
        for e in editor.model.iter() {
            let unchanged = original.get(e.handle).filter(|o| {
                let mut shown = (***o).clone();
                shown.kind.transform(&to_editor);
                shown == **e
            });
            match unchanged {
                Some(o) => out.push((**o).clone()),
                None => {
                    let mut saved = (**e).clone();
                    saved.kind.transform(&back);
                    // Compare in editor coordinates, before the inverse translation loses low
                    // bits. Lock and appearance edits keep the original placement field for field. Use
                    // the last saved editor object too: another BSAVE must not accumulate drift.
                    if let Some(o) = original.get(e.handle).filter(|o| crate::image_lock::is_locked(o) || crate::image_lock::is_locked(e))
                        && let Some(shown) = self.saved.model.get(e.handle)
                        && let (cadcraft_doc::EntityKind::Image(was), cadcraft_doc::EntityKind::Image(now)) = (&shown.kind, &e.kind)
                        && crate::image_lock::same_placement_exactly(was, now)
                    {
                        crate::image_lock::restore_placement(o, &mut saved);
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
        // When saving a copy, the source keeps its last saved definition: the copy gets what was
        // changed of it in the editor (its description).
        // A block PURGE took from the editor's table comes back too: its name must not find
        // another spelling's block there.
        let source = self.key_in(editor);
        if !self.edits(editor, name) || !d.blocks.contains_key(source) {
            match self.saved_block(editor) {
                Some(saved) => {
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
        d.model = d.blocks.remove(OUTSIDE).map_or_else(|| host.model.clone(), |b| b.entities.clone());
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
            None => Block::new(name),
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
    /// The drawing on screen, as a file of its own.
    pub fn shown_drawing(&self) -> Arc<Drawing> {
        shown(&self.doc)
    }
    /// The block the Block Editor is editing, when it is open.
    pub fn block_editor(&self) -> Option<&str> {
        self.block_edit.as_ref().map(|b| b.key_in(&self.doc))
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
                let mut d = Arc::new(be.compose(&self.doc, be.key_in(&self.doc))?);
                // A refused edit can make the displayed area unreliable. Mark affected labels
                // for recovery before the changed heading can be mistaken for user-entered text.
                if !be.current && crate::cmd::blocks::roomtag::invalid_host_redefinition(&be.host.doc, &d, None).is_some() {
                    // Labels the definitions already saved leave out of date (a heading BSAVE changed)
                    // are brought up to date first: only those the refused edit itself changes are held.
                    let mut host = d.clone();
                    if let Some(saved) = be.saved_block(&self.doc) {
                        Arc::make_mut(&mut host).blocks.insert(saved.name.clone(), saved);
                    }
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
            });
            return Ok(());
        }
        let (key, block) = match crate::cmd::blocks::block_entry(&self.doc, name) {
            None if create => (name.to_string(), Arc::new(Block::new(name))),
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
        let outside = Block { entities: self.doc.model.clone(), description: key.clone(), anonymous: true, ..Block::new(OUTSIDE) };
        d.blocks.insert(OUTSIDE.to_string(), Arc::new(outside));
        let host = Box::new(self.clone());
        let editor = Arc::new(d);
        self.doc = editor.clone();
        self.enter_block_editor(BlockEdit { name: key, host, saved: editor, original: block.entities.clone(), base, current: false });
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
        let Some(be) = &self.block_edit else { return Err(EngineError::Other("The Block Editor is not open.".into())) };
        let was = be.key_in(&self.doc).to_string();
        let name = as_name.unwrap_or(&was).to_string();
        let d = be.compose(&self.doc, &name)?;
        if !be.current
            && let Some(why) = crate::cmd::blocks::roomtag::invalid_host_redefinition(&be.host.doc, &d, None)
        {
            return Err(EngineError::Other(why));
        }
        let original = d.block(&name).map(|b| b.entities.clone()).unwrap_or_default();
        let name = d.block(&name).map(|b| b.name.clone()).unwrap_or(name);
        // The editor's drawing and each undo and redo step get the edited block as the drawing has it,
        // under the name it has in that step, so a later save starts from it after an undo too. When
        // BSAVEAS saves the block under another name, they also get that one, and edit it.
        let host = &be.host.doc.blocks;
        let replaces = self.doc.block(&name).is_some();
        let before = self.doc.blocks.get(&was).cloned();
        let reconcile = |doc: &mut Arc<Drawing>| {
            let edited = be.key_in(doc).to_string();
            let editor = Arc::make_mut(doc);
            let Some(saved) = d.blocks.get(&name) else { return };
            let entities = as_in_step(&saved.entities, before.as_ref(), editor.blocks.get(&edited));
            if name == was {
                let b = editor.blocks.entry(edited.clone()).or_insert_with(|| Arc::new(Block { name: edited, ..(**saved).clone() }));
                Arc::make_mut(b).entities = entities;
                return;
            }
            // The block as it was saved before, with the names of this step; none if it never was.
            let source = be.saved_block(editor);
            editor.blocks.remove(&edited);
            // In a step from before a RENAME, the name can be the edited block's, or another's.
            let mut key = name.clone();
            let own = edited.eq_ignore_ascii_case(&name) && source.is_some() && !editor.blocks.contains_key(&name);
            if own || (!replaces && editor.block(&name).is_some()) {
                key = (2..).map(|i| format!("{name}_{i}")).find(|n| editor.block(n).is_none()).unwrap_or(key);
            }
            // Another spelling of the name is the block saved over, before a rename, unless the
            // drawing had it as a block of its own beside that one.
            editor.blocks.retain(|k, _| {
                *k == edited || !k.eq_ignore_ascii_case(&key) || d.blocks.contains_key(k) || (host.contains_key(k) && host.contains_key(&key))
            });
            if let Some(source) = source {
                editor.blocks.insert(edited.clone(), source);
            }
            editor.blocks.insert(key.clone(), Arc::new(Block { name: key.clone(), entities, ..(**saved).clone() }));
            renamed(editor, &edited, &key);
        };
        reconcile(&mut self.doc);
        for step in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            reconcile(&mut step.doc);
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
