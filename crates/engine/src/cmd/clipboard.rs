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

use super::blocks::purge;
use super::blocks::wblock::relink;
use super::merge::{CopiedBlock, Renames};

use cadcraft_doc::foreign::ForeignObject;
use cadcraft_doc::{Block, Drawing, Entity, EntityKind, HVal, Handle};
use cadcraft_geom::{Mat3, Vec2};

use super::xdata_links::{follow, follow_in_blocks};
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
    // The system clipboard merges case-only duplicates. Report lost fields before CUT erases anything.
    let mut seen = HashSet::new();
    if let Some(name) = defs.blocks.keys().find(|name| !seen.insert(up(name)))
        && ents.iter().chain(defs.blocks.values().flat_map(|b| b.entities.iter().map(AsRef::as_ref))).any(super::blocks::roomtag::is_label)
    {
        return Err(bad("copyclip", format!("room labels cannot be copied with block names differing only by case; rename block \"{name}\" first")));
    }
    super::blocks::roomtag::check_copy(s.doc()?, "copyclip", &ents)?;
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
    let ents = &s.clipboard;
    let defs = s.clipboard_source.as_ref().map(|c| &c.defs);
    let space = s.space();
    let (mut d, Merged { renames, blocks, links: in_blocks }) = paste_definitions(s, "pasteclip")?;
    let (mut pasted, copies) = adopt_all(&mut d, ents, &renames);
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
    let left_out = defs.map_or(0, |c| super::groups::replicate_groups_from(&mut d, &c.groups, &copies));
    // What the clipboard took with the objects that CADCraft doesn't model ([`defs_for`]).
    let mut cleared = 0;
    if let Some(c) = &defs {
        super::modify::keep_read_records(&mut d, super::modify::read_records(&c.foreign, &copies));
        cleared = super::merge::adopt_record_xdicts(&mut d, c, &blocks, &copies.iter().copied().collect());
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
    respell_pasted(s, &mut d, renames.exact.values());
    let notes = renames.case_notes(&d);
    let had = std::mem::replace(s.doc_mut()?, d).groups.len();
    super::groups::tell_added(s, had);
    s.groups_left_out = s.groups_left_out.saturating_add(left_out);
    notes.into_iter().for_each(|n| s.echo(n));
    s.set_selection(out.clone());
    say_cleared(s, out.len(), cleared);
    Ok(out)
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
/// a reference to it is inserted at `at`. The name is one no block has and nothing in this drawing
/// or on the clipboard refers to. Returns the block reference.
pub(crate) fn paste_block(s: &mut Session, at: Vec2) -> Result<Handle> {
    let ents = &s.clipboard;
    if ents.is_empty() {
        return Err(bad("pasteblock", "the clipboard is empty"));
    }
    let base = s.clipboard_base;
    let (mut d, Merged { renames, blocks, links: in_blocks }) = paste_definitions(s, "pasteblock")?;
    let mut links = in_blocks.clone();
    let seed = d.handseed;
    // A reference to a missing block of this name would start drawing the new one, or make it
    // hold itself.
    let defs = s.clipboard_source.as_ref().map(|c| c.defs.clone()).unwrap_or_default();
    let avoid = crate::cmd::merge::reserved_names(&d, &defs, ents);
    let name = (0..1_000_000u64)
        .map(|i| format!("A$C{:08X}", seed.wrapping_add(i) & 0xFFFF_FFFF))
        .find(|n| d.block(n).is_none() && !avoid.contains(n))
        .ok_or_else(|| bad("pasteblock", "no free block name"))?;
    let mut b = Block::new(&name);
    b.base = base.to3(0.0);
    let (pasted, copies) = adopt_all(&mut d, ents, &renames);
    links.extend(copies.iter().copied());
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
    let cleared = super::merge::adopt_record_xdicts(&mut d, &defs, &blocks, &copies.into_iter().collect());
    respell_pasted(s, &mut d, renames.exact.values());
    let notes = renames.case_notes(&d);
    *s.doc_mut()? = d;
    notes.into_iter().for_each(|n| s.echo(n));
    let h = super::blocks::insert(s, &name, at, 1.0, 0.0, &serde_json::Map::new())?;
    s.set_selection(vec![h]);
    say_cleared(s, s.clipboard.len(), cleared);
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
    let Merged { renames, blocks, mut links } = match &s.clipboard_source {
        Some(c) => {
            d.header = c.defs.header.clone();
            merge(&mut d, &c.defs, &s.clipboard)
        }
        None => Merged::default(),
    };
    d.header.set("INSBASE", HVal::Point(s.clipboard_base.to3(0.0)));
    // Its objects are all in model space, whatever tab the source drawing was saved on.
    d.header.set_i64("TILEMODE", 1);
    // The text travels as UTF-8 whatever version the source drawing has: written in its own (R12
    // or 2000, say), the text of its objects is in the header's code page, and one accented
    // letter ("ÁRVORE") made the bytes invalid UTF-8, so nothing reached the system clipboard
    // and another window had nothing to paste. 2018 writes UTF-8.
    d.header.set("ACADVER", HVal::Str("AC1032".into()));
    let (ents, copies) = adopt_all(&mut d, &s.clipboard, &renames);
    for e in ents {
        d.ensure_layer(&e.common.layer);
        d.model.push(e);
    }
    respell_pasted(s, &mut d, renames.exact.values());
    if let Some(c) = &s.clipboard_source {
        super::merge::adopt_record_xdicts(&mut d, &c.defs, &blocks, &copies.iter().copied().collect());
        super::groups::replicate_groups_from(&mut d, &c.defs.groups, &copies);
    }
    super::blocks::roomtag::relink(&mut d, &copies);
    links.extend(copies);
    follow(&mut d.model, &links, |_| false);
    follow_in_blocks(&mut d, renames.exact.values(), &links, |_| false);
    // Labels as a paste here shows them: one copied without its outline shows no area for another program.
    let mut d = Arc::new(d);
    super::blocks::roomtag::refresh(&mut d);
    let bytes = (hooks.write)(&d, "clipboard.dxf").ok().filter(|b| b.len() <= MAX_SYSTEM_BYTES)?;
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
    if !has_dxf_start(text) || !has_dxf_eof(text) || text.len() > MAX_SYSTEM_BYTES {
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
        set(s, Vec::new(), Vec2::ZERO, Drawing::new_imperial(), None);
        s.echo(why.to_string());
        return true;
    }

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
    /// Note what object `e` of `src` uses; returns the blocks it needs.
    fn note(&mut self, src: &Drawing, e: &Entity) -> Vec<String> {
        self.layers.insert(up(&e.common.layer));
        self.layers.extend(cadcraft_doc::xdata_layer_names(&e.common.xdata).map(up));
        self.linetypes.insert(up(&e.common.linetype));
        // An attribute can have a layer of its own.
        self.layers.extend(super::blocks::object_attribs(e).iter().filter_map(|a| a.props.layer.as_deref()).map(up));
        self.linetypes.extend(super::blocks::purge::linetypes_inside(e).iter().map(|n| up(n)));
        self.text_styles.extend(super::props::object_text_styles(e).iter().map(|n| up(n)));
        let mut blocks = purge::object_blocks(e);
        let mut dim_style = |name: &str| {
            if self.dim_styles.insert(up(name)) {
                blocks.extend(src.dim_style(name).into_iter().flat_map(purge::style_arrows));
            }
        };
        match &e.kind {
            EntityKind::Dimension(dm) => dim_style(&dm.style),
            EntityKind::Leader(l) => dim_style(&l.style),
            EntityKind::Tolerance(t) => dim_style(&t.style),
            EntityKind::MLeader(m) => {
                self.mleader_styles.insert(up(&m.style));
            }
            EntityKind::Table(t) => {
                self.table_styles.insert(up(&t.style));
            }
            EntityKind::MLine(m) => {
                self.mline_styles.insert(up(&m.style));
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
/// blocks they need, nested ones too) use, `src`'s header, and what `src` keeps without
/// modelling it (shared, not copied): the read-time text records and extension dictionaries of the
/// objects as they are now. Where a paste lands their handles may name other objects.
fn defs_for(src: &Drawing, ents: &[Entity]) -> Drawing {
    let objects = OnceCell::new();
    let mut used = Used::default();
    let mut frontier: Vec<String> = Vec::new();
    for e in ents {
        frontier.extend(used.note(src, e));
        frontier.extend(dynamic_block_of(src, &objects, e));
    }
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
            frontier.extend(used.note(src, e));
            frontier.extend(dynamic_block_of(src, &objects, e));
        }
        frontier.extend(purge::array_blocks(b));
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

/// What [`merge`] copied.
#[derive(Default)]
struct Merged {
    /// The blocks' names in the source to their names here.
    renames: Renames,
    /// The blocks with their objects. The caller gives them their extension dictionaries once their
    /// references are copied too ([`crate::cmd::merge::adopt_record_xdicts`]).
    blocks: Vec<CopiedBlock>,
    /// The old and new handle of each object in the blocks.
    links: BTreeMap<Handle, Handle>,
}

/// The blocks of `defs` that `ents` need, with the dynamic blocks that references among them, or in
/// those blocks, show a state of ([`dynamic_block_of`]).
fn needed(defs: &Drawing, ents: &[Entity]) -> BTreeSet<String> {
    use super::blocks::insert_file::{needed_blocks, reachable};
    let objects = OnceCell::new();
    let mut need = needed_blocks(defs, ents.iter());
    let mut roots: Vec<String> = ents.iter().filter_map(|e| dynamic_block_of(defs, &objects, e)).collect();
    let mut seen = BTreeSet::new();
    loop {
        need.extend(reachable(defs, std::mem::take(&mut roots)));
        let fresh: Vec<String> = need.difference(&seen).cloned().collect();
        let blocks = fresh.iter().filter_map(|n| defs.block(n));
        roots.extend(blocks.flat_map(|b| b.entities.iter()).filter_map(|e| dynamic_block_of(defs, &objects, e)));
        if roots.is_empty() {
            return need;
        }
        seen.extend(fresh);
    }
}

/// Add `defs`' table records and blocks that `d` doesn't have, for the objects `ents`.
fn merge(d: &mut Drawing, defs: &Drawing, ents: &[Entity]) -> Merged {
    use crate::cmd::merge::merge_named as add;
    let own_dim_styles: BTreeSet<String> = d.dim_styles.iter().map(|t| t.name.to_ascii_lowercase()).collect();
    let own_layers = d.layers.len();
    add(&mut d.layers, &defs.layers, |l| &l.name);
    add(&mut d.linetypes, &defs.linetypes, |l| &l.name);
    add(&mut d.text_styles, &defs.text_styles, |t| &t.name);
    add(&mut d.dim_styles, &defs.dim_styles, |t| &t.name);
    add(&mut d.mleader_styles, &defs.mleader_styles, |t| &t.name);
    add(&mut d.table_styles, &defs.table_styles, |t| &t.name);
    add(&mut d.mline_styles, &defs.mline_styles, |t| &t.name);
    let mut copies = Vec::new();
    let mut blocks = Vec::new();
    // `defs` holds every spelling of a name `ents` use ([`defs_for`]): copy only those they need.
    let need = needed(defs, ents);
    let renames = Renames::new(crate::cmd::merge::block_renames_of(d, defs, ents, None, None, |n| need.contains(n)));
    crate::cmd::merge::rename_style_arrows(d, &own_dim_styles, &renames);
    for (from, to) in &renames.exact {
        let Some(b) = defs.blocks.get(from) else { continue };
        let mut nb = (**b).clone();
        nb.name = to.clone();
        crate::cmd::merge::remap_array_refs(&mut nb, &renames);
        nb.entities = Default::default();
        let (ents, handles) = adopt_all(d, b.entities.iter().map(AsRef::as_ref), &renames);
        let objects = handles.iter().copied().collect();
        copies.extend(handles);
        for e in ents {
            d.ensure_layer(&e.common.layer);
            nb.entities.push(e);
        }
        d.blocks.insert(to.clone(), Arc::new(nb));
        blocks.push(crate::cmd::merge::CopiedBlock { from: from.clone(), to: to.clone(), objects });
    }
    super::drop_xdata_respellings(d, own_layers, ents);
    // The texts in the copied blocks keep the records the clipboard took for them ([`copy`]).
    super::modify::keep_read_records(d, super::modify::read_records(&defs.foreign, &copies));
    Merged { renames, blocks, links: copies.into_iter().collect() }
}

/// `defs`, what the objects `ents` need, for a paste into `d`: without the dimension styles that `d`
/// has already and keeps, and what only they need, such as their arrowheads.
fn without_own_arrows(d: &Drawing, defs: &Arc<Drawing>, ents: &[Entity]) -> Arc<Drawing> {
    let own = |name: &str| d.dim_style(name).is_some();
    if !defs.dim_styles.iter().any(|st| purge::style_arrows(st).next().is_some() && own(&st.name)) {
        return defs.clone();
    }
    let mut others = (**defs).clone();
    others.dim_styles.retain(|st| !own(&st.name));
    Arc::new(Drawing { foreign: others.foreign.clone(), ..defs_for(&others, ents) })
}

/// The pasted XDATA takes the drawing's spelling of a layer the clipboard spelled with letters of
/// another case, where the clipboard's own didn't come ([`super::respell_xdata_layers`]). Only the
/// names this paste brings count: those on the clipboard's objects and in the blocks it copied
/// (`blocks`, by their names in `d`), not in a definition `d` keeps as its own.
fn respell_pasted<'a>(s: &Session, d: &mut Drawing, blocks: impl Iterator<Item = &'a String>) {
    if s.clipboard_source.is_none() {
        return;
    }
    let copied = blocks.filter_map(|n| d.block(n)).flat_map(|b| b.entities.iter().map(AsRef::as_ref));
    let names: HashSet<String> =
        s.clipboard.iter().chain(copied).flat_map(|e| cadcraft_doc::xdata_layer_names(&e.common.xdata)).map(str::to_string).collect();
    super::respell_xdata_layers(d, names.iter().map(String::as_str));
}

/// Prepare a paste without changing the destination. Its copied blocks can contain room labels
/// that resolve to a definition already in the destination.
fn paste_definitions(s: &Session, cmd: &str) -> Result<(Drawing, Merged)> {
    use super::blocks::roomtag;
    let mut d = s.doc()?.clone();
    let Some(source) = &s.clipboard_source else { return Ok((d, Merged::default())) };
    let defs = without_own_arrows(&d, &source.defs, &s.clipboard);
    let merged = merge(&mut d, &defs, &s.clipboard);
    let renames = &merged.renames;
    adopt_pictures(&mut d, &s.clipboard, Some(&defs));
    roomtag::check_reused_definitions(&d, &source.defs, cmd, s.clipboard.iter(), renames)?;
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
    Ok((d, merged))
}

/// Copies of the objects `ents` of the clipboard or of one of its blocks for `d` ([`adopt`]), and
/// the old and the new handle of each. Associative dimensions and hatches among them follow the
/// copies of their objects, and let go of objects that have none ([`relink`]).
fn adopt_all<'a>(d: &mut Drawing, ents: impl IntoIterator<Item = &'a Entity>, renames: &Renames) -> (Vec<Entity>, Vec<(Handle, Handle)>) {
    let (mut out, mut copies) = (Vec::new(), Vec::new());
    for e in ents {
        let c = adopt(d, e, renames);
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

/// A copy of a clipboard object for `d`: a fresh handle and block references renamed. Its links to
/// other objects still name those of the source drawing ([`adopt_all`] moves them along).
fn adopt(d: &mut Drawing, e: &Entity, renames: &Renames) -> Entity {
    let mut e = e.clone();
    e.handle = d.new_handle();
    super::blocks::roomtag::cut(&mut e);
    crate::cmd::merge::rename_object_blocks(&mut e, renames);
    e
}
