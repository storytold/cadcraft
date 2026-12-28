//! The clipboard every open drawing shares (COPYCLIP, CUTCLIP, COPYBASE; PASTECLIP, PASTEORIG,
//! PASTEBLOCK).
//!
//! Like AutoCAD's, it holds the copied objects together with what they refer to in their drawing:
//! layers, linetypes, text, dimension, multileader, table and multiline styles, and the blocks they
//! reference (nested ones too). Pasting adds the ones the target drawing doesn't have; a name the
//! target already has keeps the target's definition, and a generated (anonymous `*…`) block whose
//! name is taken gets a fresh one. Pasted objects get new handles.
//!
//! The clipboard can also travel as DXF text ([`system_text`], [`load_system_text`]), so a front
//! end can put it on the system clipboard and paste it into another CADCraft window.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::blocks::wblock::relink;
use super::merge::Renames;

use cadcraft_doc::{Block, Drawing, Entity, EntityKind, HVal, Handle};
use cadcraft_geom::{Mat3, Vec2};

use super::xdata_links::{follow, follow_in_blocks};
use super::{bad, has_doc};
use crate::{Result, Session};

/// More objects than this aren't mirrored to (or read from) the system clipboard.
pub const MAX_SYSTEM_OBJECTS: usize = 50_000;
/// Bounds the walk through nested block references.
const MAX_WALK: usize = 5_000_000;

/// Where the clipboard's objects came from, and the definitions they need.
#[derive(Clone, Debug)]
pub struct ClipSource {
    /// `DocState::uid` of the drawing they were copied from; `None` when they came from the system
    /// clipboard.
    pub uid: Option<u64>,
    /// File path of the drawing they were copied from, if saved (`DocState::path`), so relative
    /// image paths can be rebased when pasted into another folder.
    pub source_path: Option<String>,
    /// The layers, linetypes, styles and blocks the objects reference (and the source's header).
    pub defs: Arc<Drawing>,
    /// Counts copies, so a front end mirrors each new clipboard to the system clipboard once.
    pub serial: u64,
}

/// Put copies of `ents` from the active drawing on the clipboard, with `base` as base point.
pub(crate) fn copy(s: &mut Session, ents: Vec<Entity>, base: Vec2) -> Result<()> {
    let st = s.state()?;
    let uid = st.uid;
    let source_path = st.path.clone();
    let src = s.doc()?;
    let mut defs = defs_for(src, &ents);
    // The read-time text records of the objects, as they are now: where a paste lands their
    // handles may name other objects (another drawing has handles of its own). Those of the texts in
    // the blocks they use go along, for a drawing that gets these blocks with the paste.
    let in_blocks = defs.blocks.values().flat_map(|b| b.entities.iter());
    let own: Vec<_> = ents.iter().chain(in_blocks.map(|e| &**e)).map(|e| (e.handle, e.handle)).collect();
    super::modify::keep_read_records(&mut defs, super::modify::read_records(&src.foreign, &own));
    // The system clipboard merges case-only duplicates. Report lost fields before CUT erases anything.
    let mut seen = HashSet::new();
    if let Some(name) = defs.blocks.keys().find(|name| !seen.insert(up(name)))
        && ents.iter().chain(defs.blocks.values().flat_map(|b| b.entities.iter().map(AsRef::as_ref))).any(super::blocks::roomtag::is_label)
    {
        return Err(bad("copyclip", format!("room labels cannot be copied with block names differing only by case; rename block \"{name}\" first")));
    }
    super::blocks::roomtag::check_copy(s.doc()?, "copyclip", &ents)?;
    set(s, ents, base, defs, Some(uid), source_path);
    Ok(())
}

fn set(s: &mut Session, ents: Vec<Entity>, base: Vec2, defs: Drawing, uid: Option<u64>, source_path: Option<String>) {
    let serial = s.clipboard_source.as_ref().map_or(0, |c| c.serial).wrapping_add(1);
    s.clipboard = ents;
    s.clipboard_base = base;
    s.clipboard_source = Some(ClipSource { uid, source_path, defs: Arc::new(defs), serial });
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
    let ents = &s.clipboard;
    let defs = s.clipboard_source.as_ref().map(|c| c.defs.as_ref());
    let src_folder = folder_of(s.clipboard_source.as_ref().and_then(|c| c.source_path.as_deref()));
    let dst_folder = folder_of(s.state()?.path.as_deref());
    let space = s.space();
    let mut ctx = AdoptCtx { defs, src_folder: src_folder.as_deref(), dst_folder: dst_folder.as_deref(), raster_collisions: Vec::new() };
    let (mut d, renames, in_blocks) = paste_definitions(s, "pasteclip", &mut ctx)?;
    let (mut pasted, copies) = adopt_all(&mut d, ents, &renames, &mut ctx);
    let collisions = std::mem::take(&mut ctx.raster_collisions);
    if from_active(s) {
        keep_own_boundaries(&mut pasted, ents, &copies);
    }
    super::blocks::roomtag::check_transfer(&d, "pasteclip", &pasted)?;
    let out: Vec<Handle> = pasted.iter().map(|e| e.handle).collect();
    for e in &mut pasted {
        e.kind.transform(m);
        e.common.transform_moves(m);
        d.ensure_layer(&e.common.layer);
    }
    if let Some(st) = d.space_mut(&space) {
        pasted.into_iter().for_each(|e| st.push(e));
    }
    // The groups as they were copied: here their handles may name other objects, or none, as
    // after a cut.
    if let Some(c) = defs {
        super::groups::replicate_groups_from(&mut d, &c.groups, &copies);
    }
    // The records the clipboard took with the objects ([`copy`]); the system clipboard has none.
    if let Some(c) = &defs {
        super::modify::keep_read_records(&mut d, super::modify::read_records(&c.foreign, &copies));
    }
    super::blocks::roomtag::relink(&mut d, &copies);
    let mut links = in_blocks.clone();
    links.extend(copies);
    let stays = still_named(s, &in_blocks, &links)?;
    if let Some(st) = d.space_mut(&space) {
        follow(st, &links, &stays);
    }
    follow_in_blocks(&mut d, renames.exact.values(), &links, |h| !in_blocks.contains_key(&h) && stays(h));
    drop(stays);
    let notes = renames.case_notes(&d);
    let had = std::mem::replace(s.doc_mut()?, d).groups.len();
    super::groups::tell_added(s, had);
    notes.into_iter().for_each(|n| s.echo(n));
    echo_raster_collisions(s, collisions);
    s.set_selection(out.clone());
    Ok(out)
}

/// Tell the user about images whose pixels could not be carried because the target drawing holds
/// different pixels under the same path.
fn echo_raster_collisions(s: &mut Session, collisions: Vec<String>) {
    for path in collisions {
        s.echo(format!("Paste: kept the target drawing's existing image for '{path}' because different pixels are already loaded at that path."));
    }
}

/// Whether an xdata handle of a pasted object keeps naming what it does (`links`: old and new handle
/// of everything pasted, `in_blocks`: those of the copied blocks' objects). In the drawing it was
/// copied from it does while that is still there, as COPY has it. In another one it never does: the
/// handle can be an unrelated object's. The objects of a copied block differ in one thing: they name
/// each other, not those of the block they were copied from.
fn still_named<'a>(
    s: &'a Session,
    in_blocks: &'a BTreeMap<Handle, Handle>,
    links: &'a BTreeMap<Handle, Handle>,
) -> Result<impl Fn(Handle) -> bool + 'a> {
    let (same, here) = (from_active(s), s.doc()?);
    let of_a_block = |h: Handle| in_blocks.contains_key(&h) && here.blocks.values().any(|b| b.entities.get(h).is_some());
    Ok(move |h| same && (!links.contains_key(&h) || here.entity(h).is_some() || of_a_block(h)))
}

/// PASTEBLOCK: the clipboard becomes a new block (named `A$C…`, base point = the clipboard's), and
/// a reference to it is inserted at `at`. Returns the block reference.
pub(crate) fn paste_block(s: &mut Session, at: Vec2) -> Result<Handle> {
    let ents = &s.clipboard;
    if ents.is_empty() {
        return Err(bad("pasteblock", "the clipboard is empty"));
    }
    let defs = s.clipboard_source.as_ref().map(|c| c.defs.as_ref());
    let src_folder = folder_of(s.clipboard_source.as_ref().and_then(|c| c.source_path.as_deref()));
    let dst_folder = folder_of(s.state()?.path.as_deref());
    let base = s.clipboard_base;
    let mut ctx = AdoptCtx { defs, src_folder: src_folder.as_deref(), dst_folder: dst_folder.as_deref(), raster_collisions: Vec::new() };
    let (mut d, renames, in_blocks) = paste_definitions(s, "pasteblock", &mut ctx)?;
    let mut links = in_blocks.clone();
    let seed = d.handseed;
    let name = (0..1_000_000u64)
        .map(|i| format!("A$C{:08X}", seed.wrapping_add(i) & 0xFFFF_FFFF))
        .find(|n| d.block(n).is_none())
        .ok_or_else(|| bad("pasteblock", "no free block name"))?;
    let mut b = Block::new(&name);
    b.base = base.to3(0.0);
    let (pasted, copies) = adopt_all(&mut d, ents, &renames, &mut ctx);
    let collisions = std::mem::take(&mut ctx.raster_collisions);
    links.extend(copies);
    super::blocks::roomtag::check_transfer(&d, "pasteblock", &pasted)?;
    for e in pasted {
        d.ensure_layer(&e.common.layer);
        b.entities.push(e);
    }
    let stays = still_named(s, &in_blocks, &links)?;
    follow(&mut b.entities, &links, &stays);
    follow_in_blocks(&mut d, renames.exact.values(), &links, |h| !in_blocks.contains_key(&h) && stays(h));
    drop(stays);
    d.blocks.insert(name.clone(), Arc::new(b));
    let notes = renames.case_notes(&d);
    *s.doc_mut()? = d;
    notes.into_iter().for_each(|n| s.echo(n));
    echo_raster_collisions(s, collisions);
    let h = super::blocks::insert(s, &name, at, 1.0, 0.0, &serde_json::Map::new())?;
    s.set_selection(vec![h]);
    Ok(h)
}

/// The clipboard as DXF text (base point in `$INSBASE`), for the system clipboard. `None` when
/// it is empty, very large, or this build has no DXF writer.
pub fn system_text(s: &Session) -> Option<String> {
    if s.clipboard.is_empty() || s.clipboard.len() > MAX_SYSTEM_OBJECTS {
        return None;
    }
    let hooks = super::file::io()?;
    let mut d = Drawing::new_imperial();
    let src_folder = folder_of(s.clipboard_source.as_ref().and_then(|c| c.source_path.as_deref()));
    let mut ctx = AdoptCtx {
        defs: s.clipboard_source.as_ref().map(|c| c.defs.as_ref()),
        src_folder: src_folder.as_deref(),
        dst_folder: None,
        raster_collisions: Vec::new(),
    };
    let (renames, mut links) = match &s.clipboard_source {
        Some(c) => {
            d.header = c.defs.header.clone();
            merge(&mut d, &c.defs, &s.clipboard, &mut ctx)
        }
        None => Default::default(),
    };
    d.header.set("INSBASE", HVal::Point(s.clipboard_base.to3(0.0)));
    // The text travels as UTF-8 whatever version the source drawing has: written in its own (R12
    // or 2000, say), the text of its objects is in the header's code page, and one accented
    // letter ("ÁRVORE") made the bytes invalid UTF-8, so nothing reached the system clipboard
    // and another window had nothing to paste. 2018 writes UTF-8.
    d.header.set("ACADVER", HVal::Str("AC1032".into()));
    let (ents, copies) = adopt_all(&mut d, &s.clipboard, &renames, &mut ctx);
    for e in ents {
        d.ensure_layer(&e.common.layer);
        d.model.push(e);
    }
    if let Some(c) = &s.clipboard_source {
        super::groups::replicate_groups_from(&mut d, &c.defs.groups, &copies);
    }
    super::blocks::roomtag::relink(&mut d, &copies);
    links.extend(copies);
    follow(&mut d.model, &links, |_| false);
    follow_in_blocks(&mut d, renames.exact.values(), &links, |_| false);
    // Labels as a paste here shows them: one copied without its outline shows no area for another program.
    let mut d = Arc::new(d);
    super::blocks::roomtag::refresh(&mut d);
    let bytes = (hooks.write)(&d, "clipboard.dxf").ok()?;
    String::from_utf8(bytes).ok()
}

fn has_dxf_start(text: &str) -> bool {
    let mut lines = text.lines().map(str::trim);
    lines.next() == Some("0") && lines.next() == Some("SECTION")
}

fn has_dxf_eof(text: &str) -> bool {
    let mut lines = text.trim_end().lines().rev().map(str::trim);
    lines.next() == Some("EOF") && lines.next() == Some("0")
}

/// A DXF payload that begins like a drawing but has lost its final EOF record. The file reader
/// deliberately recovers such files; a clipboard import must not replace a good copy with one.
pub fn incomplete_system_text(text: &str) -> bool {
    has_dxf_start(text) && !has_dxf_eof(text)
}

/// Make DXF text (from the system clipboard) the clipboard: its model space objects with what
/// they reference, the base point from `$INSBASE`. `false` (clipboard unchanged) when the text
/// isn't a complete DXF drawing with objects.
pub fn load_system_text(s: &mut Session, text: &str) -> bool {
    if !has_dxf_start(text) || !has_dxf_eof(text) || text.len() > 256 << 20 {
        return false;
    }
    let Some(hooks) = super::file::io() else { return false };
    let Ok(mut src) = (hooks.read)(text.as_bytes(), "clipboard.dxf") else { return false };
    if src.model.is_empty() || src.model.len() > MAX_SYSTEM_OBJECTS {
        return false;
    }
    // The pictures of OLE objects are not in the text: they are read from the objects, as when a file is opened.
    super::image::load_pictures_of(&mut src);
    super::blocks::roomtag::receive(&mut src);
    if let Err(why) = super::blocks::roomtag::check_copy(&src, "pasteclip", src.model.iter().map(AsRef::as_ref)) {
        // This is DXF. Consume it so the paste cannot fall back to the previous selection.
        set(s, Vec::new(), Vec2::ZERO, Drawing::new_imperial(), None, None);
        s.echo(why.to_string());
        return true;
    }

    let ents: Vec<Entity> = src.model.iter().map(|e| (**e).clone()).collect();
    let base = src.header.point("INSBASE").map(|p| p.xy()).filter(|p| p.is_finite()).unwrap_or(Vec2::ZERO);
    let defs = defs_for(&src, &ents);
    set(s, ents, base, defs, None, None);
    true
}

/// Upper-case names of the table records and blocks some objects use, plus exact raster keys
/// they depend on.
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
    rasters: HashSet<String>,
}

fn up(n: &str) -> String {
    n.to_ascii_uppercase()
}

impl Used {
    /// Note what `e` uses; returns the blocks it references.
    fn note(&mut self, e: &Entity) -> Vec<String> {
        self.layers.insert(up(&e.common.layer));
        self.linetypes.insert(up(&e.common.linetype));
        // An attribute can have a layer of its own.
        self.layers.extend(super::blocks::object_attribs(e).iter().filter_map(|a| a.props.layer.as_deref()).map(up));
        self.linetypes.extend(super::blocks::purge::linetypes_inside(e).iter().map(|n| up(n)));
        self.text_styles.extend(super::props::object_text_styles(e).iter().map(|n| up(n)));
        let mut blocks = Vec::new();
        match &e.kind {
            EntityKind::Insert(i) => blocks.push(i.block.clone()),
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
                blocks.extend(m.block.as_ref().map(|b| b.block.clone()));
            }
            EntityKind::Table(t) => {
                self.table_styles.insert(up(&t.style));
            }
            EntityKind::Image(img) if !img.path.is_empty() => {
                self.rasters.insert(img.path.clone());
            }
            EntityKind::MLine(m) => {
                self.mline_styles.insert(up(&m.style));
            }
            _ => {}
        }
        blocks
    }
}

/// The definitions `ents` need from `src`: the layers, linetypes, styles, blocks and decoded
/// rasters they (and the blocks they reference, nested ones too) use, and `src`'s header.
fn defs_for(src: &Drawing, ents: &[Entity]) -> Drawing {
    let mut used = Used::default();
    let mut frontier: Vec<String> = ents.iter().flat_map(|e| used.note(e)).collect();
    let mut visited = HashSet::new();
    let mut walked = 0usize;
    while let Some(name) = frontier.pop() {
        let Some(b) = src.block(&name) else { continue };
        if !visited.insert(std::ptr::from_ref(b)) {
            continue;
        }
        // Collect case-only duplicates for the transfer check, but walk each resolved entry.
        used.blocks.insert(up(&name));
        for e in b.entities.iter() {
            walked += 1;
            if walked > MAX_WALK {
                break;
            }
            frontier.extend(used.note(e));
        }
    }
    // Records referenced by other records.
    for l in src.layers.iter().filter(|l| used.layers.contains(&up(&l.name))) {
        used.linetypes.insert(up(&l.linetype));
    }
    for ms in src.mline_styles.iter().filter(|t| used.mline_styles.contains(&up(&t.name))) {
        used.linetypes.extend(ms.elements.iter().map(|el| up(&el.linetype)));
    }
    for ds in src.dim_styles.iter().filter(|t| used.dim_styles.contains(&up(&t.name))) {
        used.text_styles.insert(up(&ds.text_style));
        used.linetypes.extend([&ds.dim_linetype, &ds.ext_linetype1, &ds.ext_linetype2].map(|n| up(n)));
    }
    for ts in src.table_styles.iter().filter(|t| used.table_styles.contains(&up(&t.name))) {
        used.text_styles.extend(ts.cell_styles.iter().map(|c| up(&c.text_style)));
    }
    for t in src.linetypes.iter().filter(|t| used.linetypes.contains(&up(&t.name))) {
        used.text_styles.extend(t.pattern.iter().filter_map(|p| p.style.as_deref()).map(up));
    }
    for ms in src.mleader_styles.iter().filter(|t| used.mleader_styles.contains(&up(&t.name))) {
        used.text_styles.insert(up(&ms.text_style));
    }
    fn pick<T: Clone>(all: &[T], used: &HashSet<String>, name: fn(&T) -> &str) -> Vec<T> {
        all.iter().filter(|t| used.contains(&up(name(t)))).cloned().collect()
    }
    let mut d = Drawing::new_imperial();
    d.header = src.header.clone();
    d.layers = pick(&src.layers, &used.layers, |l| &l.name).into();
    d.linetypes = pick(&src.linetypes, &used.linetypes, |l| &l.name).into();
    d.text_styles = pick(&src.text_styles, &used.text_styles, |t| &t.name).into();
    d.dim_styles = pick(&src.dim_styles, &used.dim_styles, |t| &t.name).into();
    d.mleader_styles = pick(&src.mleader_styles, &used.mleader_styles, |t| &t.name);
    d.table_styles = pick(&src.table_styles, &used.table_styles, |t| &t.name).into();
    d.mline_styles = pick(&src.mline_styles, &used.mline_styles, |t| &t.name);
    d.blocks = src.blocks.iter().filter(|(k, _)| used.blocks.contains(&up(k))).map(|(k, b)| (k.clone(), b.clone())).collect();
    for path in &used.rasters {
        if let Some(r) = src.rasters.get(path) {
            d.rasters.insert(path, r.clone());
        }
    }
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

struct AdoptCtx<'a> {
    defs: Option<&'a Drawing>,
    src_folder: Option<&'a Path>,
    dst_folder: Option<&'a Path>,
    raster_collisions: Vec<String>,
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

/// Add `defs`' table records and blocks that `d` doesn't have, for the objects `ents`. Returns
/// the blocks copied, from their name in `defs` to their name in `d`, and the old and new handle of
/// each object in them.
fn merge(d: &mut Drawing, defs: &Drawing, ents: &[Entity], ctx: &mut AdoptCtx<'_>) -> (Renames, BTreeMap<Handle, Handle>) {
    use crate::cmd::merge::merge_named as add;
    let own_dim_styles: BTreeSet<String> = d.dim_styles.iter().map(|t| t.name.to_ascii_lowercase()).collect();
    add(&mut d.layers, &defs.layers, |l| &l.name);
    add(&mut d.linetypes, &defs.linetypes, |l| &l.name);
    add(&mut d.text_styles, &defs.text_styles, |t| &t.name);
    add(&mut d.dim_styles, &defs.dim_styles, |t| &t.name);
    add(&mut d.mleader_styles, &defs.mleader_styles, |t| &t.name);
    add(&mut d.table_styles, &defs.table_styles, |t| &t.name);
    add(&mut d.mline_styles, &defs.mline_styles, |t| &t.name);
    let mut copies = Vec::new();
    // `defs` holds every spelling of a name `ents` use ([`defs_for`]): copy only those they need.
    let need = super::blocks::insert_file::needed_blocks(defs, ents.iter());
    let renames = Renames::from_source(crate::cmd::merge::block_renames_of(d, defs, None, None, |n| need.contains(n)), defs);
    crate::cmd::merge::rename_style_arrows(d, &own_dim_styles, &renames);
    for (from, to) in &renames.exact {
        let Some(b) = defs.blocks.get(from) else { continue };
        let mut nb = (**b).clone();
        nb.name = to.clone();
        crate::cmd::merge::remap_array_refs(&mut nb, &renames);
        nb.entities = Default::default();
        let (ents, handles) = adopt_all(d, b.entities.iter().map(AsRef::as_ref), &renames, ctx);
        copies.extend(handles);
        for e in ents {
            d.ensure_layer(&e.common.layer);
            nb.entities.push(e);
        }
        d.blocks.insert(to.clone(), Arc::new(nb));
    }
    // The texts in the copied blocks keep the records the clipboard took for them ([`copy`]).
    super::modify::keep_read_records(d, super::modify::read_records(&defs.foreign, &copies));
    (renames, copies.into_iter().collect())
}

fn folder_of(path: Option<&str>) -> Option<PathBuf> {
    let parent = Path::new(path?).parent()?;
    let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
    Some(std::path::absolute(parent).unwrap_or_else(|_| parent.to_path_buf()))
}

fn rebase_relative(path: &str, src_folder: &Path) -> String {
    let joined = src_folder.join(path);
    std::path::absolute(&joined).unwrap_or(joined).to_string_lossy().to_string()
}

/// Prepare a paste without changing the destination. Its copied blocks can contain room labels
/// that resolve to a definition already in the destination.
fn paste_definitions(s: &Session, cmd: &str, ctx: &mut AdoptCtx<'_>) -> Result<(Drawing, Renames, BTreeMap<Handle, Handle>)> {
    use super::blocks::roomtag;
    let mut d = s.doc()?.clone();
    let Some(source) = &s.clipboard_source else { return Ok((d, Renames::default(), BTreeMap::new())) };
    let (renames, links) = merge(&mut d, &source.defs, &s.clipboard, ctx);
    adopt_pictures(&mut d, &s.clipboard, Some(&source.defs));
    roomtag::check_reused_definitions(&d, &source.defs, cmd, s.clipboard.iter(), &renames)?;
    roomtag::check_transferred_blocks(&d, cmd, renames.exact.values())?;
    if from_active(s) {
        let originals = s
            .clipboard
            .iter()
            .chain(renames.exact.keys().filter_map(|name| source.defs.block(name)).flat_map(|b| b.entities.iter().map(AsRef::as_ref)));
        for e in originals {
            if let EntityKind::Insert(ins) = &e.kind
                && !renames.copied_definition(&source.defs, &ins.block)
                && let Some(saved) = roomtag::saved_definition(&source.defs, e)
            {
                roomtag::check_restoration(&d, cmd, e, Some(&saved))?;
            }
        }
    }
    Ok((d, renames, links))
}

/// Copies of the objects `ents` of the clipboard or of one of its blocks for `d` ([`adopt`]), and
/// the old and the new handle of each. Associative dimensions and hatches among them follow the
/// copies of their objects, and let go of objects that have none ([`relink`]).
fn adopt_all<'a>(
    d: &mut Drawing,
    ents: impl IntoIterator<Item = &'a Entity>,
    renames: &Renames,
    ctx: &mut AdoptCtx<'_>,
) -> (Vec<Entity>, Vec<(Handle, Handle)>) {
    let (mut out, mut copies) = (Vec::new(), Vec::new());
    for e in ents {
        let c = adopt(d, e, renames, ctx);
        copies.push((e.handle, c.handle));
        out.push(c);
    }
    relink(&mut out, &copies.iter().copied().collect::<BTreeMap<_, _>>());
    (out, copies)
}

/// A hatch pasted into its own drawing without any of its boundary objects keeps naming them: the
/// pass after the command keeps the link when the hatch is pasted where they are, and drops it
/// anywhere else. `pasted` are the copies of `ents`, in the same order.
fn keep_own_boundaries(pasted: &mut [Entity], ents: &[Entity], copies: &[(Handle, Handle)]) {
    let copied: HashSet<Handle> = copies.iter().map(|(from, _)| *from).collect();
    for (new, old) in pasted.iter_mut().zip(ents) {
        if let EntityKind::Hatch(h) = &old.kind
            && !h.loops.iter().flat_map(|l| &l.sources).any(|src| copied.contains(src))
        {
            new.kind = old.kind.clone();
        }
    }
}

/// A copy of a clipboard object for `d`: a fresh handle, block references renamed, rasters carried
/// into the target drawing, and links to objects still naming those of the source drawing
/// ([`adopt_all`] moves them along).
fn adopt(d: &mut Drawing, e: &Entity, renames: &Renames, ctx: &mut AdoptCtx<'_>) -> Entity {
    let mut e = e.clone();
    e.handle = d.new_handle();
    super::blocks::roomtag::cut(&mut e);
    match &mut e.kind {
        EntityKind::Insert(i) => {
            if let Some(n) = renames.get(&i.block) {
                i.block = n.clone();
            }
        }
        EntityKind::Dimension(dm) => {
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
        EntityKind::Image(img) => {
            let orig_path = img.path.clone();
            let src_raster = ctx.defs.and_then(|s| s.rasters.get(&orig_path)).cloned();
            if !orig_path.trim().is_empty()
                && !super::image::full_path(&orig_path)
                && let Some(src_dir) = ctx.src_folder
                && ctx.dst_folder != Some(src_dir)
            {
                img.path = rebase_relative(&orig_path, src_dir);
            }
            if let Some(src_raster) = src_raster {
                match d.rasters.get(&img.path) {
                    None => d.rasters.insert(&img.path, src_raster),
                    Some(existing) if Arc::ptr_eq(existing, &src_raster) || existing.as_ref() == src_raster.as_ref() => {}
                    Some(_) => {
                        if !ctx.raster_collisions.contains(&img.path) {
                            ctx.raster_collisions.push(img.path.clone());
                        }
                    }
                }
            }
        }
        _ => {}
    }
    e
}
