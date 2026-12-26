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

use cadcraft_doc::{Drawing, EntityStore, Handle};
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
    /// The visibility state the editor shows (BVSTATE Set); `None` for the block's first.
    pub visibility: Option<String>,
    /// The parameters and actions picked in the editor (graph ids): MOVE, ERASE and Delete act on
    /// them with the selected objects, and their points have grips.
    pub picked: Vec<i32>,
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
        out.push(e);
    }
    out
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

    /// The block's base point, which is the editor's origin.
    pub fn base(&self) -> Vec2 {
        self.base
    }

    /// The edited block's parameters and actions as the editor draws them, in the editor's
    /// coordinates (`editor` is the editor's drawing).
    pub fn marks(&self, editor: &Drawing) -> Vec<cadcraft_doc::dynblock::Mark> {
        // Parameters the visibility state shown leaves out aren't drawn, as in AutoCAD.
        let inactive = self.inactive_parameters(editor);
        self.all_marks(editor).into_iter().filter(|m| m.parameter_node().is_none_or(|n| !inactive.contains(&n))).collect()
    }

    /// [`BlockEdit::marks`] with the parameters the visibility state shown leaves out too (BVMODE 1
    /// draws them dimmed; [`BlockEdit::inactive_parameters`] names them).
    pub fn all_marks(&self, editor: &Drawing) -> Vec<cadcraft_doc::dynblock::Mark> {
        use cadcraft_doc::dynblock::Mark;
        let off = self.base.to3(0.0);
        let mut out = cadcraft_doc::dynblock::marks(editor, self.key_in(editor));
        for m in &mut out {
            match m {
                Mark::Linear { base, end, .. } | Mark::Rotation { base, end, .. } => (*base, *end) = (*base - off, *end - off),
                Mark::Point { at, label_at, .. } => (*at, *label_at) = (*at - off, *label_at - off),
                Mark::List { at, .. } | Mark::Parameter { at, .. } | Mark::Action { at, .. } => *at = *at - off,
            }
        }
        out
    }

    /// The visibility state the editor shows: its name, the objects it hides (none without a
    /// visibility parameter). `editor` is the editor's drawing.
    pub fn visibility_state(&self, editor: &Drawing) -> Option<(String, Vec<cadcraft_doc::Handle>)> {
        use cadcraft_doc::dynblock::ParameterKind;
        let m = cadcraft_doc::dynblock::dynamic_block(editor, self.key_in(editor))?;
        let (controlled, states) = m.parameters.into_iter().find_map(|p| match p.kind {
            ParameterKind::Visibility { controlled, states, .. } => Some((controlled, states)),
            _ => None,
        })?;
        let state = self.visibility.as_deref().and_then(|v| states.iter().find(|s| s.name.eq_ignore_ascii_case(v))).or(states.first())?;
        let shown: std::collections::HashSet<_> = state.visible.iter().copied().collect();
        Some((state.name.clone(), controlled.into_iter().filter(|h| !shown.contains(h)).collect()))
    }

    /// Graph ids of the parameters the visibility state the editor shows doesn't list as active
    /// (the visibility parameter itself always shows).
    pub fn inactive_parameters(&self, editor: &Drawing) -> Vec<i32> {
        use cadcraft_doc::dynblock::ParameterKind;
        let Some(m) = cadcraft_doc::dynblock::dynamic_block(editor, self.key_in(editor)) else { return Vec::new() };
        let Some(states) = m.parameters.iter().find_map(|p| match &p.kind {
            ParameterKind::Visibility { states, .. } => Some(states),
            _ => None,
        }) else {
            return Vec::new();
        };
        let Some(state) = self.visibility.as_deref().and_then(|v| states.iter().find(|s| s.name.eq_ignore_ascii_case(v))).or(states.first()) else {
            return Vec::new();
        };
        m.parameters
            .iter()
            .filter(|p| !matches!(p.kind, ParameterKind::Visibility { .. }) && !state.active.contains(&p.handle))
            .map(|p| p.node)
            .collect()
    }

    /// Hide in `editor` (the editor's drawing) what the visibility state it shows hides, and show
    /// the rest, as AutoCAD's Block Editor does with BVMODE 0; with `bvmode` (1) hide nothing.
    pub fn show_visibility_state(&self, editor: &mut Drawing, bvmode: bool) {
        let hidden = if bvmode { Vec::new() } else { self.visibility_state(editor).map(|(_, h)| h).unwrap_or_default() };
        let hidden: std::collections::BTreeSet<_> = hidden.into_iter().filter(|h| editor.model.get(*h).is_some()).collect();
        if editor.hidden_objects != hidden {
            editor.hidden_objects = hidden;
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
            let unchanged = self.original.get(e.handle).filter(|o| {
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
        self.compose_mapped(editor, name).map(|(d, _)| d)
    }

    /// [`BlockEdit::compose`], and the handles the saved objects got when a dynamic block is saved
    /// under another name (they are a copy's, with a graph of their own), by their old ones.
    pub fn compose_mapped(
        &self,
        editor: &Drawing,
        name: &str,
    ) -> Result<(Drawing, std::collections::HashMap<cadcraft_doc::Handle, cadcraft_doc::Handle>)> {
        // The drawing itself: the editor's drawing is the drawing.
        if self.current {
            if !name.eq_ignore_ascii_case(CURRENT_DRAWING) {
                return Err(EngineError::Other("The current drawing can't be saved as a block from the Block Editor; use WBLOCK or BLOCK.".into()));
            }
            return Ok((editor.clone(), std::collections::HashMap::new()));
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
        let mut entities = entities;
        // Saved under another name, a dynamic block's copy has its own graph and objects; the
        // edited block stays as the drawing has it (the editor's changes to its graph are the
        // copy's).
        let mut remap = std::collections::HashMap::new();
        if key != source {
            // Kept dynamic records are keyed without case. Two distinct spellings cannot
            // safely own independent evaluation graphs until one block is renamed.
            if key.eq_ignore_ascii_case(source) && (has_dynamic_data(&d, source) || has_dynamic_data(&d, &key)) {
                return Err(EngineError::Other("Rename the dynamic block before saving over another spelling of its name.".into()));
            }
            remap = cadcraft_doc::dynblock::copy_definition(&mut d, source, &key, &mut entities).map_err(EngineError::Other)?;
            cadcraft_doc::dynblock::restore_definition(&mut d, host, source);
        }
        // Objects drawn in the editor show in the visibility state it shows only, as in AutoCAD.
        let handles: Vec<cadcraft_doc::Handle> = entities.iter().map(|e| e.handle).collect();
        cadcraft_doc::dynblock::adopt_objects(&mut d, &key, &handles, self.visibility.as_deref()).map_err(EngineError::Other)?;
        // A dynamic block's objects carry element tags, which its references' copies are paired
        // with; objects added in the editor get theirs here.
        cadcraft_doc::dynblock::tag_elements(&mut d, &key, &mut entities);
        b.entities = entities;
        // Also when only the case differs: the edited block saved over the other spelling.
        b.name.clone_from(&key);
        d.blocks.insert(key, Arc::new(b));
        Ok((d, remap))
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
        self.open_block_editor_with(name, create, false)
    }

    /// [`DocState::open_block_editor`] with BVMODE `bvmode`: objects the first visibility state
    /// hides are hidden (false) or left shown for the canvas to dim (true).
    pub fn open_block_editor_with(&mut self, name: &str, create: bool, bvmode: bool) -> Result<()> {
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
                visibility: None,
                picked: Vec::new(),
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
        let mut be = BlockEdit {
            name: key,
            host,
            saved: self.doc.clone(),
            original: block.entities.clone(),
            base,
            current: false,
            visibility: None,
            picked: Vec::new(),
            copies: Vec::new(),
        };
        // The editor shows the block's first visibility state (its other objects hidden).
        be.show_visibility_state(&mut d, bvmode);
        be.saved = Arc::new(d);
        self.doc = be.saved.clone();
        self.enter_block_editor(be);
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
        // Objects drawn in the editor join its visibility states here too, so the editor and the
        // block agree.
        let handles: Vec<cadcraft_doc::Handle> = self.doc.model.iter().map(|e| e.handle).collect();
        let mut staged = (*self.doc).clone();
        let source = be.key_in(&self.doc).to_string();
        cadcraft_doc::dynblock::adopt_objects(&mut staged, &source, &handles, be.visibility.as_deref()).map_err(EngineError::Other)?;
        let name = as_name.unwrap_or(&be.name).to_string();
        let first = staged.next_handle();
        let (mut d, remap) = be.compose_mapped(&staged, &name)?;
        if !be.current
            && let Some(why) = crate::cmd::blocks::roomtag::invalid_host_redefinition(&be.host.doc, &d, None)
        {
            return Err(EngineError::Other(why));
        }
        let name = d.block(&name).map(|b| b.name.clone()).unwrap_or(name);
        // The edited block stays beside the one BSAVEAS makes, with its objects' handles.
        let dynamic_copy = !remap.is_empty();
        let new = if dynamic_copy {
            Some(copies::NewBlock::from_dynamic(&mut d, &source, &name, remap.into_iter().collect(), first))
        } else if name == source {
            None
        } else {
            copies::NewBlock::of(&mut d, &source, &name)
        };
        // Do not change the live graph if the save was refused.
        if !Arc::ptr_eq(&staged.foreign, &self.doc.foreign) {
            self.doc = Arc::new(staged);
        }
        let original = d.block(&name).map(|b| b.entities.clone()).unwrap_or_default();
        // When BSAVEAS saves the block under another name, the editor's drawing and each undo and
        // redo step get the block as saved and the edited block as the drawing has it, so a later
        // save and the description shown start from them after an undo too.
        if name != be.name || name != source {
            let was = source;
            let host = &be.host.doc.blocks;
            let replaced_dynamic =
                !dynamic_copy && !was.eq_ignore_ascii_case(&name) && (has_dynamic_data(&self.doc, &name) || has_dynamic_data(&be.host.doc, &name));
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
                if replaced_dynamic {
                    cadcraft_doc::dynblock::restore_definition(editor, &d, &name);
                }
            };
            reconcile(&mut self.doc);
            if !dynamic_copy {
                for step in self.undo.iter_mut().chain(self.redo.iter_mut()) {
                    reconcile(&mut step.doc);
                }
            } else {
                // Older steps hold the handles and graph from before the copy; they can't be
                // remapped consistently, so the copy starts a new history.
                self.undo.clear();
                self.redo.clear();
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

impl crate::Session {
    /// Show in the Block Editor what the visibility state it shows shows (BVSTATE): the other
    /// objects hidden, or with BVMODE 1 left for the canvas to dim. Nothing outside the editor.
    pub(crate) fn refresh_block_visibility(&mut self) -> Result<()> {
        let bvmode = self.settings.bvmode;
        // Without a drawing there is no Block Editor (SETVAR BVMODE from the Start tab).
        let Ok(st) = self.state() else { return Ok(()) };
        let Some(be) = &st.block_edit else { return Ok(()) };
        let hidden = if bvmode { Vec::new() } else { be.visibility_state(&st.doc).map(|(_, h)| h).unwrap_or_default() };
        let hidden: std::collections::BTreeSet<_> = hidden.into_iter().filter(|h| st.doc.model.get(*h).is_some()).collect();
        if hidden != st.doc.hidden_objects {
            self.doc_mut()?.hidden_objects = hidden;
        }
        Ok(())
    }

    /// The parameters and actions picked in the Block Editor (graph ids), those still there.
    pub fn picked_elements(&self) -> Vec<i32> {
        let Ok(st) = self.state() else { return Vec::new() };
        let Some(be) = &st.block_edit else { return Vec::new() };
        if be.picked.is_empty() {
            return Vec::new();
        }
        let Some(m) = cadcraft_doc::dynblock::dynamic_block(&st.doc, &be.name) else { return Vec::new() };
        be.picked.iter().copied().filter(|n| m.parameters.iter().any(|p| p.node == *n) || m.actions.iter().any(|a| a.node == *n)).collect()
    }

    /// Pick parameters and actions `nodes` in the Block Editor (added to those picked with
    /// `add`; none and not `add` picks nothing).
    pub fn pick_elements(&mut self, nodes: &[i32], add: bool) -> Result<()> {
        let st = self.state_mut()?;
        let Some(be) = st.block_edit.as_mut() else { return Ok(()) };
        if !add {
            be.picked.clear();
        }
        for n in nodes {
            if !be.picked.contains(n) {
                be.picked.push(*n);
            }
        }
        Ok(())
    }

    /// Move the picked parameters and actions by `d` (MOVE with them picked); they stay picked.
    /// One that can't be moved yet (a kind from another file, such as a polar parameter) stays
    /// where it is and is reported, so MOVE never stops after the objects have moved.
    pub(crate) fn move_picked_elements(&mut self, d: Vec2) -> Result<usize> {
        let nodes = self.picked_elements();
        if nodes.is_empty() || d == Vec2::ZERO {
            return Ok(0);
        }
        let name = self.state()?.block_edit.as_ref().map(|b| b.name.clone()).unwrap_or_default();
        let mut doc = self.doc()?.clone();
        let (mut moved, mut stayed) = (0, 0);
        for n in &nodes {
            // Each on a copy: a refused one leaves the others' moves alone.
            let mut trial = doc.clone();
            match cadcraft_doc::dynblock::move_element(&mut trial, &name, *n, d.to3(0.0)) {
                Ok(()) => {
                    doc = trial;
                    moved += 1;
                }
                Err(_) => stayed += 1,
            }
        }
        if stayed > 0 {
            self.echo(format!("{stayed} parameter(s) of a kind that can't be moved yet stayed where they were."));
        }
        if moved > 0 {
            *self.doc_mut()? = doc;
        }
        Ok(moved)
    }

    /// Erase the picked parameters and actions (ERASE, Delete), as AutoCAD erases them: a
    /// parameter takes its actions along. Nothing is picked afterwards.
    pub(crate) fn erase_picked_elements(&mut self) -> Result<usize> {
        let nodes = self.picked_elements();
        self.pick_elements(&[], false)?;
        if nodes.is_empty() {
            return Ok(0);
        }
        let name = self.state()?.block_edit.as_ref().map(|b| b.name.clone()).unwrap_or_default();
        let mut doc = self.doc()?.clone();
        let erased = cadcraft_doc::dynblock::erase_elements(&mut doc, &name, &nodes).map_err(EngineError::Other)?;
        *self.doc_mut()? = doc;
        Ok(erased.len())
    }
}
