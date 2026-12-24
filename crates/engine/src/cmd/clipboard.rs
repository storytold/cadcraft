//! The clipboard every open drawing shares (COPYCLIP, CUTCLIP, COPYBASE; PASTECLIP, PASTEORIG,
//! PASTEBLOCK).
//!
//! Like AutoCAD's, it holds the copied objects together with what they refer to in their drawing:
//! layers, linetypes, text, dimension, multileader, table and multiline styles, and the blocks they
//! reference (nested ones too, and the dynamic block a reference shows a state of). Pasting adds
//! the ones the target drawing doesn't have; a name the target already has keeps the target's
//! definition, and a generated (anonymous `*…`) block whose name is taken gets a fresh one. Pasted
//! objects get new handles.
//!
//! The clipboard can also travel as DXF text ([`system_text`], [`load_system_text`]), so a front
//! end can put it on the system clipboard and paste it into another CADCraft window.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use cadcraft_doc::foreign::ForeignObject;
use cadcraft_doc::{Block, Drawing, Entity, EntityKind, HVal, Handle};
use cadcraft_geom::{Mat3, Vec2};

use super::{bad, has_doc};
use crate::{Result, Session};

/// More objects than this aren't mirrored to (or read from) the system clipboard.
const MAX_SYSTEM_OBJECTS: usize = 50_000;
/// The longest clipboard text another window reads, and so the longest one is given.
const MAX_SYSTEM_BYTES: usize = 256 << 20;
/// Bounds the walk through nested block references.
const MAX_WALK: usize = 5_000_000;

/// Where the clipboard's objects came from, and the definitions they need.
#[derive(Clone, Debug)]
pub struct ClipSource {
    /// `DocState::uid` of the drawing they were copied from; `None` when they came from the system
    /// clipboard.
    pub uid: Option<u64>,
    /// The layers, linetypes, styles and blocks the objects reference (and the source's header).
    pub defs: Arc<Drawing>,
    /// Counts copies, so a front end mirrors each new clipboard to the system clipboard once.
    pub serial: u64,
}

/// Put copies of `ents` from the active drawing on the clipboard, with `base` as base point.
pub(crate) fn copy(s: &mut Session, ents: Vec<Entity>, base: Vec2) -> Result<()> {
    let uid = s.state()?.uid;
    let src = s.doc()?;
    let defs = defs_for(src, &ents);
    set(s, ents, base, defs, Some(uid));
    Ok(())
}

fn set(s: &mut Session, ents: Vec<Entity>, base: Vec2, defs: Drawing, uid: Option<u64>) {
    let serial = s.clipboard_source.as_ref().map_or(0, |c| c.serial).wrapping_add(1);
    s.clipboard = ents;
    s.clipboard_base = base;
    s.clipboard_source = Some(ClipSource { uid, defs: Arc::new(defs), serial });
}

/// Enabled check of PASTECLIP and PASTEBLOCK: something to paste.
pub(crate) fn has_clip(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if s.clipboard.is_empty() { Err("the clipboard is empty".into()) } else { Ok(()) }
}

/// Enabled check of PASTEORIG: as in AutoCAD, it pastes objects copied from another drawing.
pub(crate) fn can_paste_orig(s: &Session) -> std::result::Result<(), String> {
    has_clip(s)?;
    if from_active(s) {
        return Err("the clipboard holds objects from this drawing; Paste to Original Coordinates pastes into another drawing".into());
    }
    Ok(())
}

/// Whether the clipboard was copied from the active drawing.
pub fn from_active(s: &Session) -> bool {
    let active = s.state().ok().map(|st| st.uid);
    s.clipboard_source.as_ref().is_some_and(|c| c.uid.is_some() && c.uid == active)
}

/// Paste the clipboard into the active drawing's current space, moved by `m`; selects and
/// returns the new objects.
pub(crate) fn paste(s: &mut Session, m: &Mat3) -> Result<Vec<Handle>> {
    let ents = s.clipboard.clone();
    let defs = s.clipboard_source.as_ref().map(|c| c.defs.clone());
    let space = s.space();
    let d = s.doc_mut()?;
    let Merged { renames, blocks } = defs.as_ref().map(|x| merge(d, x)).unwrap_or_default();
    adopt_pictures(d, &ents, defs.as_deref());
    let mut out = Vec::new();
    let mut copies = Vec::new();
    for e in &ents {
        let old_h = e.handle;
        let mut e = adopt(d, e, &renames);
        e.kind.transform(m);
        e.common.transform_moves(m);
        d.ensure_layer(&e.common.layer);
        out.push(e.handle);
        copies.push((old_h, e.handle));
        if let Some(st) = d.space_mut(&space) {
            st.push(e);
        }
    }
    if let Some(c) = &defs
        && !c.groups.is_empty()
    {
        super::groups::replicate_groups_from(d, &c.groups, &copies);
    } else {
        super::groups::replicate_groups_for_copies(d, &copies);
    }
    // What the clipboard took with the objects that CADCraft doesn't model ([`defs_for`]).
    let mut cleared = 0;
    if let Some(c) = &defs {
        super::modify::keep_read_records(d, super::modify::read_records(&c.foreign, &copies));
        cleared = super::merge::adopt_record_xdicts(d, c, &blocks, &copies.into_iter().collect());
    }
    s.set_selection(out.clone());
    say_cleared(s, out.len(), cleared);
    Ok(out)
}

/// PASTEBLOCK: the clipboard becomes a new block (named `A$C…`, base point = the clipboard's), and
/// a reference to it is inserted at `at`. Returns the block reference.
pub(crate) fn paste_block(s: &mut Session, at: Vec2) -> Result<Handle> {
    let ents = s.clipboard.clone();
    if ents.is_empty() {
        return Err(bad("pasteblock", "the clipboard is empty"));
    }
    let defs = s.clipboard_source.as_ref().map(|c| c.defs.clone());
    let base = s.clipboard_base;
    let d = s.doc_mut()?;
    adopt_pictures(d, &ents, defs.as_deref());
    let Merged { renames, blocks } = defs.as_ref().map(|x| merge(d, x)).unwrap_or_default();
    let seed = d.handseed;
    let name = (0..1_000_000u64)
        .map(|i| format!("A$C{:08X}", seed.wrapping_add(i) & 0xFFFF_FFFF))
        .find(|n| d.block(n).is_none())
        .ok_or_else(|| bad("pasteblock", "no free block name"))?;
    let mut b = Block::new(&name);
    b.base = base.to3(0.0);
    let mut copies = BTreeMap::new();
    for e in &ents {
        let old_h = e.handle;
        let e = adopt(d, e, &renames);
        copies.insert(old_h, e.handle);
        d.ensure_layer(&e.common.layer);
        b.entities.push(e);
    }
    d.blocks.insert(name.clone(), Arc::new(b));
    let cleared = defs.map_or(0, |c| super::merge::adopt_record_xdicts(d, &c, &blocks, &copies));
    let h = super::blocks::insert(s, &name, at, 1.0, 0.0, &serde_json::Map::new())?;
    s.set_selection(vec![h]);
    say_cleared(s, ents.len(), cleared);
    Ok(h)
}

/// Say on the command line that a paste of `n` objects left out links of the copied blocks'
/// extension dictionaries, when it did.
fn say_cleared(s: &mut Session, n: usize, cleared: usize) {
    if cleared > 0 {
        s.echo(format!("{n} objects pasted{}.", super::exchange::cleared_note(cleared)));
    }
}

/// The clipboard as DXF text (base point in `$INSBASE`), for the system clipboard. `None` when
/// it is empty, very large, or this build has no DXF writer.
pub fn system_text(s: &Session) -> Option<String> {
    if s.clipboard.is_empty() || s.clipboard.len() > MAX_SYSTEM_OBJECTS {
        return None;
    }
    let hooks = super::file::io()?;
    let mut d = Drawing::new_imperial();
    let Merged { renames, blocks } = match &s.clipboard_source {
        Some(c) => {
            d.header = c.defs.header.clone();
            merge(&mut d, &c.defs)
        }
        None => Merged::default(),
    };
    d.header.set("INSBASE", HVal::Point(s.clipboard_base.to3(0.0)));
    // The text travels as UTF-8 whatever version the source drawing has: written in its own (R12
    // or 2000, say), the text of its objects is in the header's code page, and one accented
    // letter ("ÁRVORE") made the bytes invalid UTF-8, so nothing reached the system clipboard
    // and another window had nothing to paste. 2018 writes UTF-8.
    d.header.set("ACADVER", HVal::Str("AC1032".into()));
    let mut copies = BTreeMap::new();
    for e in &s.clipboard {
        let old_h = e.handle;
        let e = adopt(&mut d, e, &renames);
        copies.insert(old_h, e.handle);
        d.ensure_layer(&e.common.layer);
        d.model.push(e);
    }
    if let Some(c) = &s.clipboard_source {
        super::merge::adopt_record_xdicts(&mut d, &c.defs, &blocks, &copies);
    }
    let bytes = (hooks.write)(&d, "clipboard.dxf").ok().filter(|b| b.len() <= MAX_SYSTEM_BYTES)?;
    String::from_utf8(bytes).ok()
}

/// Make DXF text (from the system clipboard) the clipboard: its model space objects with what
/// they reference, the base point from `$INSBASE`. `false` (clipboard unchanged) when the text
/// isn't a DXF drawing with objects.
pub fn load_system_text(s: &mut Session, text: &str) -> bool {
    let mut lines = text.lines().map(str::trim);
    if lines.next() != Some("0") || lines.next() != Some("SECTION") || text.len() > MAX_SYSTEM_BYTES {
        return false;
    }
    let Some(hooks) = super::file::io() else { return false };
    let Ok(mut src) = (hooks.read)(text.as_bytes(), "clipboard.dxf") else { return false };
    if src.model.is_empty() || src.model.len() > MAX_SYSTEM_OBJECTS {
        return false;
    }
    // The pictures of OLE objects are not in the text: they are read from the objects, as when a file is opened.
    super::image::load_pictures_of(&mut src);
    let ents: Vec<Entity> = src.model.iter().map(|e| (**e).clone()).collect();
    let base = src.header.point("INSBASE").map(|p| p.xy()).filter(|p| p.is_finite()).unwrap_or(Vec2::ZERO);
    let defs = defs_for(&src, &ents);
    set(s, ents, base, defs, None);
    true
}

/// Upper-case names of the table records and blocks some objects use.
#[derive(Default)]
struct Used {
    layers: HashSet<String>,
    linetypes: HashSet<String>,
    text_styles: HashSet<String>,
    dim_styles: HashSet<String>,
    mleader_styles: HashSet<String>,
    table_styles: HashSet<String>,
    mline_styles: HashSet<String>,
    blocks: HashSet<String>,
}

fn up(n: &str) -> String {
    n.to_ascii_uppercase()
}

impl Used {
    /// Note what `e` uses; returns the blocks it references.
    fn note(&mut self, e: &Entity) -> Vec<String> {
        self.layers.insert(up(&e.common.layer));
        self.linetypes.insert(up(&e.common.linetype));
        let mut blocks = Vec::new();
        match &e.kind {
            EntityKind::Text(t) => {
                self.text_styles.insert(up(&t.style));
            }
            EntityKind::MText(t) => {
                self.text_styles.insert(up(&t.style));
            }
            EntityKind::AttDef(a) => {
                self.text_styles.insert(up(&a.text.style));
            }
            EntityKind::Insert(i) => {
                self.text_styles.extend(i.attribs.iter().map(|a| up(&a.text.style)));
                blocks.push(i.block.clone());
            }
            EntityKind::Dimension(dm) => {
                self.dim_styles.insert(up(&dm.style));
                blocks.extend(dm.block.clone());
            }
            EntityKind::Leader(l) => {
                self.dim_styles.insert(up(&l.style));
            }
            EntityKind::Tolerance(t) => {
                self.dim_styles.insert(up(&t.style));
            }
            EntityKind::MLeader(m) => {
                self.mleader_styles.insert(up(&m.style));
                self.text_styles.extend(m.text.iter().map(|t| up(&t.style)));
                blocks.extend(m.block.as_ref().map(|b| b.block.clone()));
            }
            EntityKind::Table(t) => {
                self.table_styles.insert(up(&t.style));
            }
            EntityKind::MLine(m) => {
                self.mline_styles.insert(up(&m.style));
                self.linetypes.extend(m.def.elements.iter().map(|el| up(&el.linetype)));
            }
            _ => {}
        }
        blocks
    }
}

/// The dynamic block `e` shows a state of, when it is such a reference: it shows a generated block,
/// so nothing else names the dynamic block. `objects`: `src`'s kept objects, indexed once, by the
/// first object that needs them.
fn dynamic_block_of<'a>(src: &'a Drawing, objects: &OnceCell<BTreeMap<Handle, &'a ForeignObject>>, e: &Entity) -> Option<String> {
    let object = |h| objects.get_or_init(|| src.foreign.object_index()).get(&h).copied();
    let rep = cadcraft_doc::dynblock::representation(&src.foreign, object, e.handle)?;
    src.foreign.targets.get(&rep.definition).filter(|r| r.0 == "BLOCK_RECORD").map(|r| r.1.clone())
}

/// The definitions `ents` need from `src`: the layers, linetypes, styles and blocks they (and the
/// blocks they reference, nested ones too) use, `src`'s header, and what `src` keeps without
/// modelling it (shared, not copied): the read-time text records and extension dictionaries of the
/// objects as they are now. Where a paste lands their handles may name other objects.
fn defs_for(src: &Drawing, ents: &[Entity]) -> Drawing {
    let objects = OnceCell::new();
    let mut used = Used::default();
    let mut frontier: Vec<String> = Vec::new();
    for e in ents {
        frontier.extend(used.note(e));
        frontier.extend(dynamic_block_of(src, &objects, e));
    }
    let mut walked = 0usize;
    while let Some(name) = frontier.pop() {
        if !used.blocks.insert(up(&name)) {
            continue;
        }
        let Some(b) = src.block(&name) else { continue };
        for e in b.entities.iter() {
            walked += 1;
            if walked > MAX_WALK {
                break;
            }
            frontier.extend(used.note(e));
            frontier.extend(dynamic_block_of(src, &objects, e));
        }
    }
    // Records referenced by other records.
    for l in src.layers.iter().filter(|l| used.layers.contains(&up(&l.name))) {
        used.linetypes.insert(up(&l.linetype));
    }
    for ms in src.mline_styles.iter().filter(|t| used.mline_styles.contains(&up(&t.name))) {
        used.linetypes.extend(ms.elements.iter().map(|el| up(&el.linetype)));
    }
    for t in src.linetypes.iter().filter(|t| used.linetypes.contains(&up(&t.name))) {
        used.text_styles.extend(t.pattern.iter().filter_map(|p| p.style.as_deref()).map(up));
    }
    for ds in src.dim_styles.iter().filter(|t| used.dim_styles.contains(&up(&t.name))) {
        used.text_styles.insert(up(&ds.text_style));
    }
    for ms in src.mleader_styles.iter().filter(|t| used.mleader_styles.contains(&up(&t.name))) {
        used.text_styles.insert(up(&ms.text_style));
    }
    fn pick<T: Clone>(all: &[T], used: &HashSet<String>, name: fn(&T) -> &str) -> Vec<T> {
        all.iter().filter(|t| used.contains(&up(name(t)))).cloned().collect()
    }
    let mut d = Drawing::new_imperial();
    d.header = src.header.clone();
    d.foreign = src.foreign.clone();
    d.layers = pick(&src.layers, &used.layers, |l| &l.name).into();
    d.linetypes = pick(&src.linetypes, &used.linetypes, |l| &l.name).into();
    d.text_styles = pick(&src.text_styles, &used.text_styles, |t| &t.name).into();
    d.dim_styles = pick(&src.dim_styles, &used.dim_styles, |t| &t.name).into();
    d.mleader_styles = pick(&src.mleader_styles, &used.mleader_styles, |t| &t.name);
    d.table_styles = pick(&src.table_styles, &used.table_styles, |t| &t.name).into();
    d.mline_styles = pick(&src.mline_styles, &used.mline_styles, |t| &t.name);
    d.blocks = src.blocks.iter().filter(|(k, _)| used.blocks.contains(&up(k))).map(|(k, b)| (k.clone(), b.clone())).collect();
    let ent_handles: HashSet<Handle> = ents.iter().map(|e| e.handle).collect();
    d.groups = src.groups.iter().filter(|g| !g.members.is_empty() && g.members.iter().all(|m| ent_handles.contains(m))).cloned().collect();
    d.layouts.clear();
    // The pictures of OLE objects, so that a paste into another drawing shows them at once.
    if !src.rasters.is_empty() {
        let found: Vec<_> =
            ents.iter().chain(d.blocks.values().flat_map(|b| b.entities.iter().map(|e| &**e))).filter_map(|e| ole_picture_of(src, e)).collect();
        for (key, r) in found {
            d.rasters.insert_ole(key, r);
        }
    }
    d
}

/// The key and picture of `e` when it is an OLE object whose picture `d` holds.
fn ole_picture_of(d: &Drawing, e: &Entity) -> Option<(cadcraft_doc::OleKey, Arc<cadcraft_doc::Raster>)> {
    let EntityKind::Unknown(u) = &e.kind else { return None };
    if !u.is_ole_frame() {
        return None;
    }
    let key = cadcraft_doc::ole_key(&u.tags)?;
    let r = d.rasters.get_ole(key)?.clone();
    Some((key, r))
}

/// Give `d` the pictures of the OLE objects among `ents` and in the blocks of `defs`, from `defs`.
fn adopt_pictures(d: &mut Drawing, ents: &[Entity], defs: Option<&Drawing>) {
    let Some(defs) = defs.filter(|x| !x.rasters.is_empty()) else { return };
    let found: Vec<_> =
        ents.iter().chain(defs.blocks.values().flat_map(|b| b.entities.iter().map(|e| &**e))).filter_map(|e| ole_picture_of(defs, e)).collect();
    for (key, r) in found {
        if d.rasters.get_ole(key).is_none() {
            d.rasters.insert_ole(key, r);
        }
    }
}

/// The blocks [`merge`] copied: their names in the source to their names here, and their objects.
#[derive(Default)]
struct Merged {
    renames: crate::cmd::merge::Renames,
    blocks: Vec<crate::cmd::merge::CopiedBlock>,
}

/// Add `defs`' table records and blocks that `d` doesn't have. Returns the blocks copied; the
/// caller gives them their extension dictionaries once their references are copied too
/// ([`crate::cmd::merge::adopt_record_xdicts`]).
fn merge(d: &mut Drawing, defs: &Drawing) -> Merged {
    use crate::cmd::merge::merge_named as add;
    let own_dim_styles: BTreeSet<String> = d.dim_styles.iter().map(|t| t.name.to_ascii_lowercase()).collect();
    add(&mut d.layers, &defs.layers, |l| &l.name);
    add(&mut d.linetypes, &defs.linetypes, |l| &l.name);
    add(&mut d.text_styles, &defs.text_styles, |t| &t.name);
    add(&mut d.dim_styles, &defs.dim_styles, |t| &t.name);
    add(&mut d.mleader_styles, &defs.mleader_styles, |t| &t.name);
    add(&mut d.table_styles, &defs.table_styles, |t| &t.name);
    add(&mut d.mline_styles, &defs.mline_styles, |t| &t.name);
    let map = crate::cmd::merge::block_renames(d, defs, None);
    let renames = crate::cmd::merge::Renames::new(map.clone());
    crate::cmd::merge::rename_style_arrows(d, &own_dim_styles, &renames);
    let mut copies = Vec::new();
    let mut blocks = Vec::new();
    for (from, to) in &map {
        let Some(b) = defs.blocks.get(from) else { continue };
        let mut nb = (**b).clone();
        nb.name = to.clone();
        crate::cmd::merge::remap_array_refs(&mut nb, &renames);
        nb.entities = Default::default();
        let mut objects = BTreeMap::new();
        for e in b.entities.iter() {
            let old_h = e.handle;
            let e = adopt(d, e, &renames);
            copies.push((old_h, e.handle));
            objects.insert(old_h, e.handle);
            d.ensure_layer(&e.common.layer);
            nb.entities.push(e);
        }
        d.blocks.insert(to.clone(), Arc::new(nb));
        blocks.push(crate::cmd::merge::CopiedBlock { from: from.clone(), to: to.clone(), objects });
    }
    // The texts in the copied blocks keep the records the clipboard took for them ([`copy`]).
    super::modify::keep_read_records(d, super::modify::read_records(&defs.foreign, &copies));
    Merged { renames, blocks }
}

/// A copy of a clipboard object for `d`: a fresh handle, block references renamed, and links to
/// objects of the source drawing (associative dimension points) dropped.
fn adopt(d: &mut Drawing, e: &Entity, renames: &crate::cmd::merge::Renames) -> Entity {
    let mut e = e.clone();
    e.handle = d.new_handle();
    match &mut e.kind {
        EntityKind::Insert(i) => {
            if let Some(n) = renames.get(&i.block) {
                i.block = n.clone();
            }
        }
        EntityKind::Dimension(dm) => {
            dm.assoc.clear();
            if let Some(n) = dm.block.as_ref().and_then(|b| renames.get(b)) {
                dm.block = Some(n.clone());
            }
            crate::cmd::merge::rename_override_arrows(&mut dm.overrides, renames);
        }
        EntityKind::Leader(l) => crate::cmd::merge::rename_override_arrows(&mut l.overrides, renames),
        EntityKind::MLeader(m) => {
            if let Some(b) = &mut m.block
                && let Some(n) = renames.get(&b.block)
            {
                b.block = n.clone();
            }
        }
        _ => {}
    }
    e
}
