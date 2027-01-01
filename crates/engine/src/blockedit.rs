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

use cadcraft_doc::{Block, Drawing, EntityStore, Handle};
use cadcraft_geom::{Mat3, Vec2};

use crate::{DocState, EngineError, Result, Snapshot};

pub(crate) mod copies;

/// The undo step a save into the block records in the drawing.
const UNDO_LABEL: &str = "Block Editor";

/// Where the object `h` of an edit that goes on is, when model space and the sheets of `d` do not
/// have it: the edit cannot be saved from here. A block saved in the middle of an edit takes the
/// objects along, and while the Block Editor is open the drawing's own are outside it.
pub(crate) fn edit_is_elsewhere(d: &Drawing, h: Handle) -> Option<String> {
    if d.entity(h).is_some() {
        return None;
    }
    let holder = d.blocks.values().find(|b| b.entities.contains(h))?;
    Some(if holder.name == OUTSIDE {
        "are in the drawing, not in the block that is open: close the Block Editor (BCLOSE) to save them".into()
    } else {
        format!("are in block \"{}\": open it with BEDIT to save them", holder.name)
    })
}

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
    /// The visibility state the editor shows (BVSTATE Set); `None` for the block's first.
    pub visibility: Option<String>,
    /// The parameters and actions picked in the editor (graph ids): MOVE, ERASE and Delete act on
    /// them with the selected objects, and their points have grips.
    pub picked: Vec<i32>,
    /// Each BSAVEAS that made a new block, in order: it gave the objects other handles, and an undo
    /// step from before it still has the old ones.
    copies: Vec<copies::NewBlock>,
    /// Each save, in order, for the steps from before it.
    saves: Vec<Save>,
}

/// A save into the block. The editor's drawing gets the blocks as the drawing has them then, so a
/// later save starts from them. A step of the undo history gets them when it is shown, and so does
/// what a routine brings back.
#[derive(Clone, Debug)]
struct Save {
    /// The edited block in the editor's drawing before the save.
    before: Option<Arc<Block>>,
    /// The edited block as the drawing had it before the save; none if it was never saved.
    source: Option<Arc<Block>>,
    /// The block as saved, and its objects under the handles they had before a BSAVEAS.
    saved: Arc<Block>,
    objects: EntityStore,
    /// BSAVEAS saved it under another name, of a block that was there.
    renames: bool,
    replaces: bool,
    /// The spellings of its name that are blocks of the drawing.
    spellings: Vec<String>,
    /// The handles BSAVEAS gave the objects.
    moved: copies::Moved,
    /// Static BSAVEAS replaced a dynamic definition; keep it removed in older steps too.
    replaced_dynamic: Option<Arc<Drawing>>,
}

impl Save {
    /// Bring `editor`, a drawing of the editor from before this save, up to it.
    fn apply(&self, editor: &mut Drawing) {
        let Some(edited) = editor.blocks.get(OUTSIDE).map(|b| b.description.clone()) else { return };
        let entities = as_in_step(&self.objects, self.before.as_ref(), editor.blocks.get(&edited));
        if !self.renames {
            let b = editor.blocks.entry(edited.clone()).or_insert_with(|| Arc::new(Block { name: edited, ..(*self.saved).clone() }));
            Arc::make_mut(b).entities = entities;
            return;
        }
        let entities = copies::with_handles(&entities, &self.moved);
        // The block as it was saved before, with the names of this step; none if it never was.
        let source = self.source.as_ref().map(|b| in_editor(b, editor, &edited));
        editor.blocks.remove(&edited);
        // In a step from before a RENAME, the name can be the edited block's, or another's.
        let name = &self.saved.name;
        let mut key = name.clone();
        let own = edited.eq_ignore_ascii_case(name) && source.is_some() && !editor.blocks.contains_key(name);
        if own || (!self.replaces && editor.block(name).is_some()) {
            key = (2..).map(|i| format!("{name}_{i}")).find(|n| editor.block(n).is_none()).unwrap_or(key);
        }
        // Another spelling of the name is the block saved over, before a rename, unless the
        // drawing had it as a block of its own beside that one.
        editor.blocks.retain(|k, _| *k == edited || !k.eq_ignore_ascii_case(&key) || self.spellings.contains(k));
        if let Some(source) = source {
            editor.blocks.insert(edited.clone(), source);
        }
        editor.blocks.insert(key.clone(), Arc::new(Block { name: key.clone(), entities, ..(*self.saved).clone() }));
        if let Some(saved) = &self.replaced_dynamic {
            cadcraft_doc::dynblock::restore_definition(editor, saved, name);
        }
        renamed(editor, &edited, &key);
    }
}

/// `saved`, the edited block as the drawing has it, under its name `key` in `editor`, a drawing of
/// the editor. Its objects are those of the definition there, which name layers, styles and blocks
/// as they are named there.
fn in_editor(saved: &Arc<Block>, editor: &Drawing, key: &str) -> Arc<Block> {
    let mut saved = saved.clone();
    let b = Arc::make_mut(&mut saved);
    b.name = key.to_string();
    if let Some(now) = editor.blocks.get(key) {
        b.entities.clone_from(&now.entities);
    }
    saved
}

/// How many of the editor's saves `d` has: [`OUTSIDE`] has it for its file's stamp.
fn saves_in(d: &Drawing) -> Option<usize> {
    let outside = d.blocks.get(OUTSIDE)?;
    Some(outside.xref_stamp.and_then(|(n, _)| usize::try_from(n).ok()).unwrap_or_default())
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
    // Its save would put objects in the xref's block that REFCLOSE Save can't tell from another file's.
    // Block names are case-insensitive, but the file can hold `TAG` and `tag` as two blocks: compare table keys.
    if d.refedit.as_ref().is_some_and(|r| r.xref.is_some() && crate::cmd::blocks::block_entry(d, name).is_some_and(|(key, _)| *key == r.block)) {
        return Some(format!("Block \"{}\" is being edited in place; finish with REFCLOSE first.", b.name));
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
        let edited = self.key_in(d);
        name == edited || (name.eq_ignore_ascii_case(edited) && crate::cmd::blocks::block_entry(d, name).is_none_or(|(key, _)| key == edited))
    }

    /// The edited block as the drawing has it, for `editor`, a drawing of the editor.
    fn saved_block(&self, editor: &Drawing) -> Option<Arc<Block>> {
        Some(in_editor(self.host.doc.blocks.get(&self.name)?, editor, self.key_in(editor)))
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
        d.block_editor_visibility.clone_from(&host.block_editor_visibility);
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
    /// Visibility is a view setting. A clean block stays clean when the mask changes.
    pub(crate) fn update_block_mask(&mut self, bvmode: bool) {
        let Some(be) = &mut self.block_edit else { return };
        let hidden = if bvmode { Vec::new() } else { be.visibility_state(&self.doc).map(|(_, h)| h).unwrap_or_default() };
        let hidden: std::collections::BTreeSet<_> = hidden.into_iter().filter(|h| self.doc.model.get(*h).is_some()).collect();
        if self.doc.hidden_objects != hidden {
            let clean = Arc::ptr_eq(&be.saved, &self.doc);
            Arc::make_mut(&mut self.doc).hidden_objects = hidden;
            self.revision += 1;
            if clean {
                be.saved = self.doc.clone();
            }
        }
    }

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
        self.edits_block_key(name.trim())
    }
    /// BLOCK has already resolved the name. Spaces in the key are significant.
    pub(crate) fn edits_block_key(&self, key: &str) -> bool {
        self.block_edit.as_ref().is_some_and(|b| b.edits(&self.doc, key))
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
    /// block (it would contain itself): the host drawing alone would lose them. It opens on Model:
    /// an autosave is written when the drawing changes, not on a tab switch, so the `$TILEMODE`
    /// the drawing was read with would not say which tab is current.
    pub fn recovery_drawing(&self) -> Result<Arc<Drawing>> {
        let mut d = self.recovery_contents()?;
        if d.header.i64("TILEMODE", 1) == 0 {
            let copy = Arc::make_mut(&mut d);
            copy.detach_floor();
            copy.header.set_i64("TILEMODE", 1);
        }
        Ok(d)
    }

    /// What [`DocState::recovery_drawing`] keeps, with the `$TILEMODE` it was read with.
    fn recovery_contents(&self) -> Result<Arc<Drawing>> {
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
                saves: Vec::new(),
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
            saves: Vec::new(),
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
        self.forget_windows();
        self.previous_selection.clear();
        self.space = cadcraft_doc::Space::Model;
        self.mspace = None;
        self.tiles = Default::default();
        self.views.clear();
        self.first_frame_fits.clear();
        self.view_history.clear();
        self.block_edit = Some(be);
        self.editor_epoch = self.editor_epoch.wrapping_add(1);
        self.shown_drawing_id = self.editor_epoch;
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
        let name = as_name.unwrap_or(&source).to_string();
        let first = staged.next_handle();
        let (mut d, remap) = be.compose_mapped(&staged, &name)?;
        if !be.current
            && let Some(why) = crate::cmd::blocks::roomtag::invalid_host_redefinition(&be.host.doc, &d, None)
        {
            return Err(EngineError::Other(why));
        }
        let name = d.block(&name).map(|b| b.name.clone()).unwrap_or(name);
        // The edited block stays beside the one BSAVEAS makes, with its objects' handles.
        let objects = d.block(&name).map(|b| b.entities.clone()).unwrap_or_default();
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
        let replaced_dynamic =
            !dynamic_copy && !source.eq_ignore_ascii_case(&name) && (has_dynamic_data(&self.doc, &name) || has_dynamic_data(&be.host.doc, &name));
        let host = &be.host.doc.blocks;
        let save = d.blocks.get(&name).filter(|_| !be.current).map(|saved| Save {
            before: self.doc.blocks.get(&source).cloned(),
            source: host.get(&be.name).cloned(),
            saved: saved.clone(),
            objects,
            renames: name != source,
            replaces: self.doc.block(&name).is_some(),
            spellings: {
                let theirs = host.keys().filter(|_| host.contains_key(&name));
                d.blocks.keys().chain(theirs).filter(|k| k.eq_ignore_ascii_case(&name)).cloned().collect()
            },
            // Dynamic copies already have their new handles.
            moved: if dynamic_copy { Default::default() } else { new.as_ref().map(|n| n.moved.clone()).unwrap_or_default() },
            replaced_dynamic: replaced_dynamic.then(|| Arc::new(d.clone())),
        });
        if dynamic_copy {
            // Older steps hold the handles and graph from before the copy; they can't be
            // remapped consistently, so the copy starts a new history.
            self.undo.clear();
            self.redo.clear();
        }
        if let Some(be) = &mut self.block_edit {
            be.saves.extend(save);
        }
        self.follow_saves();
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

    /// Bring a drawing just shown in the Block Editor up to the saves since it.
    fn follow_saves(&mut self) {
        let Some(be) = &self.block_edit else { return };
        let Some(later) = saves_in(&self.doc).and_then(|n| be.saves.get(n..)).filter(|s| !s.is_empty()) else { return };
        let editor = Arc::make_mut(&mut self.doc);
        later.iter().for_each(|s| s.apply(editor));
        if let Some(outside) = editor.blocks.get_mut(OUTSIDE) {
            Arc::make_mut(outside).xref_stamp = Some((be.saves.len() as u64, std::time::UNIX_EPOCH));
        }
    }

    /// Bring a drawing just shown in the Block Editor up to the saves since it, and give its objects
    /// the handles BSAVEAS gave them, with what is kept for them.
    pub(crate) fn follow_block_copies(&mut self) {
        self.follow_saves();
        if let Some(be) = &mut self.block_edit {
            be.copies.iter_mut().for_each(|c| c.follow(&mut self.doc));
        }
    }

    /// A command that began in the drawing `drawing`, behind the Block Editor now, ended in the
    /// editor: record what it did there as that drawing's undo step.
    pub(crate) fn push_host_undo(&mut self, drawing: u64, snap: Snapshot) {
        if let Some(be) = &mut self.block_edit
            && be.host.shown_drawing_id == drawing
            && !Arc::ptr_eq(&be.host.doc, &snap.doc)
        {
            be.host.push_undo(snap);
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
        self.forget_windows();
        self.previous_selection = if host.selection.is_empty() { host.previous_selection } else { host.selection };
        self.space = host.space;
        self.mspace = host.mspace;
        self.tiles = host.tiles;
        self.views = host.views;
        self.first_frame_fits = host.first_frame_fits;
        self.view_history = host.view_history;
        self.editor_epoch = self.editor_epoch.wrapping_add(1);
        self.shown_drawing_id = host.shown_drawing_id;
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
        if let Ok(st) = self.state_mut() {
            st.update_block_mask(bvmode);
        }
        Ok(())
    }

    pub(crate) fn hidden_parameters(&self) -> Vec<i32> {
        if self.settings.bvmode {
            return Vec::new();
        }
        let Ok(st) = self.state() else {
            return Vec::new();
        };
        st.block_edit.as_ref().map(|be| be.inactive_parameters(&st.doc)).unwrap_or_default()
    }

    /// The drawing and the editor's active state form one transaction.
    pub(crate) fn graph_edit<T>(&mut self, edit: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let st = self.state()?;
        let before = st.doc.clone();
        let revision = st.revision;
        let editor = st.block_edit.as_ref().map(|be| (be.visibility.clone(), be.saved.clone()));
        let result = edit(self);
        if result.is_err() {
            let st = self.state_mut()?;
            st.doc = before;
            st.revision = revision;
            if let (Some(be), Some((visibility, saved))) = (&mut st.block_edit, editor) {
                be.visibility = visibility;
                be.saved = saved;
            }
        }
        result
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
    pub(crate) fn move_block_elements(&mut self, nodes: &[i32], d: Vec2) -> Result<usize> {
        if nodes.is_empty() || d == Vec2::ZERO {
            return Ok(0);
        }
        let name = self.state()?.block_edit.as_ref().map(|b| b.name.clone()).unwrap_or_default();
        let mut doc = self.doc()?.clone();
        let (mut moved, mut stayed) = (0, 0);
        for n in nodes {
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
    pub(crate) fn erase_block_elements(&mut self, nodes: &[i32]) -> Result<usize> {
        if nodes.is_empty() {
            return Ok(0);
        }
        let name = self.state()?.block_edit.as_ref().map(|b| b.name.clone()).unwrap_or_default();
        let mut doc = self.doc()?.clone();
        let erased = cadcraft_doc::dynblock::erase_elements(&mut doc, &name, nodes).map_err(EngineError::Other)?;
        *self.doc_mut()? = doc;
        self.pick_elements(&[], false)?;
        self.refresh_block_visibility()?;
        Ok(erased.len())
    }
}
