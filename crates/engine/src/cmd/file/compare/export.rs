//! COMPAREEXPORT: the comparison as a new drawing (a snapshot). The drawings are compared again
//! when the command runs, so edits made since COMPARE count, in the other drawing too while it is
//! open; a closed one, one read from a file, or one that has lost the compared layout is taken as it
//! was at COMPARE. The new drawing's
//! model space holds copies of the other drawing's objects that differ, then copies of the
//! current drawing's objects in the compared tab, as two groups, `COMPARE_COMPARED` and `COMPARE_CURRENT`. Objects
//! only in this drawing or changed in it are drawn in the overlay's green, objects only in the
//! other drawing or changed there in its red, and objects in both in gray (color 8). A block
//! reference, dimension or multileader refers to a copy of its block whose objects all have that
//! color (`COMPARE_CURRENT_<name>`, `COMPARE_COMPARED_<name>`, `COMPARE_COMMON_<name>`; for a
//! dimension's `*D` block, another `*D` block), and a table or tolerance uses a recolored copy
//! of its style; xrefs keep their own colors. The new
//! drawing has this drawing's layers, styles and blocks, plus the layers and styles of the other
//! drawing that this one lacks and the blocks its copied objects refer to; an anonymous block of
//! the other drawing whose name this one uses is copied under a free name. Relative xref, image
//! and data link paths become absolute paths from the folder of the drawing they came from. Handles
//! in the copies' xdata name the copies of the objects they named, or no object (0) when the new
//! drawing has none. It opens untitled as `compare_<this> vs <other>.dwg`, with unsaved changes;
//! saving it asks for a file name.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cadcraft_doc::color::{Color, Rgb};
use cadcraft_doc::{Block, CellStyle, DimStyle, Drawing, Entity, EntityKind, EntityStore, Group, Handle, Layer, MAX_BLOCK_DEPTH, TableStyle};
use serde_json::{Value, json};

use super::super::super::{CommandSpec, bad};
use super::{Comparison, MAX_OBJECTS, Signer, Truncation};
use crate::cmd::xdata_links::{has_handles, remap_handles};
use crate::{Result, Session};

/// Only in this drawing, or changed in it (the overlay's color).
const THIS: Color = Color::True(Rgb(0x4c, 0xd9, 0x7b));
/// Only in the other drawing, or changed there.
const OTHER: Color = Color::True(Rgb(0xff, 0x5c, 0x5c));
/// In both drawings.
const COMMON: Color = Color::Index(8);
/// Block definitions copied from the other drawing (the ones they reference included), and
/// recolored copies of blocks and styles, per export.
const MAX_BLOCKS: usize = 10_000;
/// Objects copied into block definitions (the other drawing's blocks and the recolored
/// copies), per export.
const MAX_COPIED: usize = 1_000_000;

pub(super) fn spec() -> CommandSpec {
    CommandSpec::new("compareexport", "Export Comparison", run)
        .params(
            "{} → {index, title, current, compared: group names, counts: {current, compared}, truncated, message}: the comparison \
             as a new drawing, opened untitled. The drawings are compared again as they are now; another drawing that was \
             closed, was read from a file or no longer has the compared layout is taken as it was at COMPARE",
        )
        .noundo()
}

/// What [`snapshot`] made: the drawing, the two group names, how many objects each holds,
/// whether a comparison budget left objects unexamined, whether the other drawing had more
/// blocks to copy than [`MAX_BLOCKS`], and whether a block was left in its own colors.
struct Snapshot {
    drawing: Drawing,
    current: String,
    compared: String,
    counts: (usize, usize),
    truncated: Truncation,
    blocks_left_out: bool,
    uncolored: bool,
}

fn run(s: &mut Session, _p: &Value) -> Result<Value> {
    let st = s.state()?;
    let (uid, cur, title, cur_folder) = (st.uid, st.shown_drawing(), st.title.clone(), folder_of(st.path.as_deref()));
    let c = s.compare.as_ref().filter(|c| c.uid == uid).ok_or_else(|| bad("compareexport", "no comparison: run COMPARE first"))?;
    let open = c.other_uid.and_then(|id| s.docs.iter().find(|d| d.uid == id));
    let closed = c.other_uid.is_some() && open.is_none();
    // The layout compared can have been renamed or deleted there since; the kept copy has it.
    let live = open.filter(|d| d.drawing().space(&c.space).is_some() || c.other.space(&c.space).is_none());
    let layout_gone = open.is_some() && live.is_none();
    let other = live.map_or_else(|| c.other.clone(), |d| d.drawing().clone());
    let other_path = live.and_then(|d| d.path.as_deref()).or(c.other_path.as_deref());
    let name = format!("compare_{} vs {}.dwg", stem(&title), stem(live.map_or(&c.other_name, |d| &d.title)));
    let folders = Folders { here: cur_folder, there: folder_of(other_path) };
    let Snapshot { drawing, current, compared, counts, truncated, blocks_left_out, uncolored } = snapshot(&cur, &other, c, &folders)?;
    let i = s.open_drawing(drawing, &name, None);
    // Not saved yet: closing it asks to save it under a name.
    let st = s.state_mut()?;
    st.saved = Arc::new((*st.doc).clone());
    let mut notes = Vec::new();
    if closed {
        notes.push("the other drawing is closed, so it is shown as it was when COMPARE ran".to_string());
    }
    if layout_gone {
        notes.push("the other drawing no longer has the compared layout, so it is shown as it was when COMPARE ran".to_string());
    }
    notes.extend(truncated.notes());
    if blocks_left_out {
        notes.push("some blocks of the other drawing were too many or too large to copy".to_string());
    }
    if uncolored {
        notes.push("some blocks keep their own colors".to_string());
    }
    let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join("; ")) };
    Ok(json!({
        "index": i,
        "title": name,
        "current": current,
        "compared": compared,
        "counts": { "current": counts.0, "compared": counts.1 },
        "truncated": truncated.any() || blocks_left_out || uncolored,
        "message": format!("The comparison was exported to the new drawing {name}{notes}."),
    }))
}

/// The file of the drawing COMPARE compares with: the `path` it was read from, or the open
/// drawing's own file. `None` for `{data}` and for an open drawing never saved.
pub(super) fn source_path(s: &Session, p: &Value, other_uid: Option<u64>) -> Option<String> {
    match p.get("path").and_then(Value::as_str) {
        Some(path) if p.get("document").is_none_or(Value::is_null) => Some(path.to_string()),
        _ => other_uid.and_then(|uid| s.docs.iter().find(|d| d.uid == uid)).and_then(|d| d.path.clone()),
    }
}

/// The folders of the two drawings' files. The snapshot has no folder of its own, so the
/// relative file paths it copies (xrefs, images, table data links) become absolute paths from
/// the folder of the drawing they came from.
struct Folders {
    here: Option<PathBuf>,
    there: Option<PathBuf>,
}

/// The absolute folder of the file at `path`.
fn folder_of(path: Option<&str>) -> Option<PathBuf> {
    let parent = Path::new(path?).parent()?;
    let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
    Some(std::path::absolute(parent).unwrap_or_else(|_| parent.to_path_buf()))
}

/// `p` as an absolute path from `folder` when it is relative.
pub(super) fn rebase_path(p: &mut String, folder: Option<&Path>) {
    if let Some(folder) = folder
        && !p.trim().is_empty()
        && Path::new(p.as_str()).is_relative()
    {
        let joined = folder.join(p.as_str());
        *p = std::path::absolute(&joined).unwrap_or(joined).to_string_lossy().to_string();
    }
}

/// Rebase the file an object refers to: an image's file, a table's data link.
pub(super) fn rebase(k: &mut EntityKind, folder: Option<&Path>) {
    match k {
        EntityKind::Image(i) => rebase_path(&mut i.path, folder),
        EntityKind::Table(t) => {
            if let Some(l) = t.data_link.as_mut() {
                rebase_path(&mut l.path, folder);
            }
        }
        _ => {}
    }
}

/// Rebase a block's xref path and the files its objects refer to.
fn rebase_block(b: &mut Block, folder: Option<&Path>) {
    if let Some(x) = b.xref_path.as_mut() {
        rebase_path(x, folder);
    }
    let mut store = EntityStore::new();
    for e in b.entities.iter() {
        let mut e = (**e).clone();
        rebase(&mut e.kind, folder);
        store.push(e);
    }
    b.entities = store;
}

/// Whether a block holds a relative file path that [`rebase_block`] would change.
fn has_relative_paths(b: &Block) -> bool {
    let rel = |p: &str| !p.trim().is_empty() && Path::new(p).is_relative();
    b.xref_path.as_deref().is_some_and(rel)
        || b.entities.iter().any(|e| match &e.kind {
            EntityKind::Image(i) => rel(&i.path),
            EntityKind::Table(t) => t.data_link.as_ref().is_some_and(|l| rel(&l.path)),
            _ => false,
        })
}

/// Rebase the files the objects and blocks of `d` refer to.
pub(crate) fn rebase_drawing(d: &mut Drawing, folder: Option<&Path>) {
    let relative: Vec<String> = d.blocks.values().filter(|b| has_relative_paths(b)).map(|b| b.name.clone()).collect();
    for name in relative {
        if let Some(b) = d.blocks.get_mut(&name) {
            rebase_block(Arc::make_mut(b), folder);
        }
    }
    let mut model = EntityStore::new();
    for e in d.model.iter() {
        let mut e = (**e).clone();
        rebase(&mut e.kind, folder);
        model.push(e);
    }
    d.model = model;
}

/// A drawing title without its file extension.
fn stem(title: &str) -> String {
    std::path::Path::new(title).file_stem().map(|n| n.to_string_lossy().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| title.to_string())
}

fn snapshot(cur: &Drawing, other: &Drawing, c: &Comparison, folders: &Folders) -> Result<Snapshot> {
    // A drawing of its own: the handles it takes below must not move the open drawing's floor.
    let mut d = cur.clone();
    d.detach_floor();
    // Its objects are all in model space: it opens there, whatever tab the drawing was saved on.
    d.header.set_i64("TILEMODE", 1);
    if folders.here.is_some() {
        for b in d.blocks.values_mut().filter(|b| has_relative_paths(b)) {
            rebase_block(Arc::make_mut(b), folders.here.as_deref());
        }
    }
    d.model = EntityStore::new();
    for l in &mut d.layouts {
        l.entities = EntityStore::new();
    }
    d.foreign = Arc::default();
    d.groups.clear();
    d.constraints.clear();
    // The per-object constraint bar and dimension exceptions name objects the copy doesn't have.
    d.parametric.settings.bar_exceptions.clear();
    d.parametric.settings.dim_exceptions.clear();
    d.hidden_objects.clear();
    d.read_notes.clear();
    d.refedit = None;
    d.skipped_records.clear();
    d.handseed = d.handseed.max(other.handseed);

    use crate::cmd::merge::merge_named as merge;
    merge(&mut d.layers, &other.layers, |t| &t.name);
    merge(&mut d.linetypes, &other.linetypes, |t| &t.name);
    merge(&mut d.text_styles, &other.text_styles, |t| &t.name);
    merge(&mut d.dim_styles, &other.dim_styles, |t| &t.name);
    merge(&mut d.mleader_styles, &other.mleader_styles, |t| &t.name);
    merge(&mut d.table_styles, &other.table_styles, |t| &t.name);
    merge(&mut d.mline_styles, &other.mline_styles, |t| &t.name);

    // Compared again, so edits made since COMPARE ran are classified as they are now.
    let diff = super::diff(cur, other, &c.space, c.xdata);
    let ours: HashSet<Handle> = diff.added.iter().copied().chain(diff.changed.iter().map(|(a, ..)| *a)).collect();
    let here: Vec<(&Entity, Color)> = cur
        .space(&c.space)
        .into_iter()
        .flat_map(EntityStore::iter)
        .filter(|e| !matches!(e.kind, EntityKind::Viewport(_)))
        .take(MAX_OBJECTS)
        .map(|e| (e.as_ref(), if ours.contains(&e.handle) { THIS } else { COMMON }))
        .collect();
    // In the other drawing's draw order.
    let theirs: HashSet<Handle> = diff.removed.iter().copied().chain(diff.changed.iter().map(|(_, b, ..)| *b)).collect();
    let there: Vec<(&Entity, Color)> = other
        .space(&c.space)
        .into_iter()
        .flat_map(EntityStore::iter)
        .filter(|e| theirs.contains(&e.handle) && !matches!(e.kind, EntityKind::Viewport(_)))
        .map(|e| (e.as_ref(), OTHER))
        .collect();
    // The copies read the defaults of recolored blocks, not those of a dynamic block's parent.
    for (src, objs) in [(cur, &here), (other, &there)] {
        crate::cmd::blocks::roomtag::check_copy(src, "compareexport", objs.iter().map(|(e, _)| *e))?;
    }
    let mut tinted = Tinted::default();
    let (renames, blocks_left_out) = copy_blocks(&mut d, other, there.iter().map(|(e, _)| *e), folders.there.as_deref(), &mut tinted);

    // The other drawing's objects first, so this drawing's are drawn over them.
    let (compared, compared_members) = add_group(&mut d, "COMPARE_COMPARED", &there, Some((other, &renames)), folders.there.as_deref(), &mut tinted);
    let (current, current_members) = add_group(&mut d, "COMPARE_CURRENT", &here, None, folders.here.as_deref(), &mut tinted);
    remap_xdata(&mut d, &compared_members, &current_members, &tinted);
    // The layers XDATA names, on the objects, in the blocks copied with them and in what the
    // drawings kept: the copy is a new drawing, so all of it is read. A layer neither drawing has
    // is made, after every object's own layer so none is made beside one spelled in letters of
    // another case, and a layer one drawing spells otherwise than the other gives the references
    // the name it has here. A damaged drawing's XDATA can name a layer no drawing can have.
    crate::cmd::layer::ensure_drawing_xdata_layers(&mut d);
    let uncolored = tinted.uncolored;
    Ok(Snapshot { drawing: d, current, compared, counts: (here.len(), there.len()), truncated: diff.truncated, blocks_left_out, uncolored })
}

/// Add copies of `objs` to model space with new handles, block references from `other` renamed
/// and files rebased on `folder`, each painted in its comparison color, and
/// group them as `name` (or `name_2`… when that group name is taken). Returns the group's name
/// and member handles.
fn add_group(
    d: &mut Drawing,
    name: &str,
    objs: &[(&Entity, Color)],
    other: Option<(&Drawing, &Renames)>,
    folder: Option<&Path>,
    tinted: &mut Tinted,
) -> (String, Vec<Handle>) {
    let source = if other.is_some() { Source::Other } else { Source::Cur };
    tinted.source = source;
    let mut members = Vec::new();
    let mut copies = Vec::new();
    // The layers this drawing has, looked up once per object rather than scanned.
    let mut layers: HashSet<String> = d.layers.iter().map(|l| l.name.to_ascii_uppercase()).collect();
    for (e, color) in objs {
        if layers.insert(e.common.layer.to_ascii_uppercase()) {
            d.layers.push(Layer::new(&e.common.layer));
        }
        let h = d.new_handle();
        let mut copy = Entity { handle: h, ..(*e).clone() };
        detach(&mut copy.kind);
        crate::cmd::blocks::roomtag::cut(&mut copy);
        copies.push((e.handle, h));
        tinted.source_map_mut(source).insert(e.handle, h);
        rebase(&mut copy.kind, folder);
        if let Some((drawing, renames)) = other {
            rename_refs(&mut copy.kind, drawing, renames);
        }
        paint(d, &mut copy, *color, tinted, 0);
        d.model.push(copy);
        members.push(h);
    }
    crate::cmd::blocks::roomtag::relink(d, &copies);
    let name = free_name(name, d.groups.len(), |n| d.groups.iter().any(|g| g.name.eq_ignore_ascii_case(n)));
    if !members.is_empty() {
        d.groups.push(Group { name: name.clone(), description: String::new(), selectable: true, members: members.clone() });
    }
    (name, members)
}

/// Whether a definition is an xref or came with one.
fn from_xref(b: &Block) -> bool {
    b.xref_path.is_some() || b.name.contains('|')
}

/// The objects the group 1005 handles in an object's xdata name.
fn named(e: &Entity) -> impl Iterator<Item = Handle> + '_ {
    e.common.xdata.iter().filter(|t| t.code == 1005).filter_map(|t| Handle::parse_hex(t.value.trim()))
}

/// Point the xdata handles of the snapshot's objects at the copies of the objects they named:
/// `compared` and `current` are the two groups' members. Definitions kept from this drawing still
/// have their handles, so references to their objects stay; objects an xref brought are left
/// alone, their xdata names handles of the xref's own file.
fn remap_xdata(d: &mut Drawing, compared: &[Handle], current: &[Handle], tinted: &Tinted) {
    let kept: HashSet<Handle> = d
        .blocks
        .iter()
        .filter(|(name, b)| !tinted.copies.contains_key(*name) && !from_xref(b))
        .flat_map(|(_, b)| b.entities.iter().map(|e| e.handle))
        .collect();
    let find = |source: Source, h: Handle| match source {
        Source::Cur => tinted.cur_map.get(&h).copied().or_else(|| kept.get(&h).copied()),
        Source::Other => tinted.other_map.get(&h).copied(),
    };
    for (members, source) in [(compared, Source::Other), (current, Source::Cur)] {
        for h in members {
            if d.entity(*h).is_some_and(|e| has_handles(e)) {
                let _ = d.modify_entity(*h, |e| {
                    let linked = crate::cmd::blocks::roomtag::is_linked(e);
                    remap_handles(&mut e.common.xdata, linked, |old| find(source, old));
                });
            }
        }
    }
    for (name, b) in d.blocks.iter_mut().filter(|(_, b)| !from_xref(b)) {
        let handles: Vec<Handle> = b.entities.iter().filter(|e| has_handles(e)).map(|e| e.handle).collect();
        if handles.is_empty() {
            continue;
        }
        let copy = tinted.copies.get(name);
        // The objects of the same definition first: it may have been copied more than once.
        let lookup = |old: Handle| match copy {
            Some(c) => c.objects.get(&old).copied().or_else(|| find(c.source, old)),
            None => kept.get(&old).copied().or_else(|| find(Source::Cur, old)),
        };
        let b = Arc::make_mut(b);
        for h in handles {
            b.entities.modify(h, |e| remap_handles(&mut e.common.xdata, false, lookup));
        }
    }
}

/// Drop the links of an associative dimension or hatch to the objects it follows: the copies
/// have new handles, so the links would name objects the snapshot does not have.
fn detach(k: &mut EntityKind) {
    match k {
        EntityKind::Dimension(dm) => dm.assoc.clear(),
        EntityKind::Hatch(h) => {
            h.associative = false;
            h.loops.iter_mut().for_each(|l| l.sources.clear());
        }
        _ => {}
    }
}

/// The block names an object refers to.
fn block_refs(k: &EntityKind) -> Vec<String> {
    match k {
        EntityKind::Insert(i) => vec![i.block.clone()],
        EntityKind::Dimension(dm) => dm.block.iter().cloned().collect(),
        EntityKind::MLeader(m) => m.block.iter().map(|b| b.block.clone()).collect(),
        EntityKind::Unknown(u) => u.drawn_block().map(str::to_string).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// Call `f` on each block name an object refers to.
fn each_ref(k: &mut EntityKind, mut f: impl FnMut(&mut String)) {
    match k {
        EntityKind::Insert(i) => f(&mut i.block),
        EntityKind::Dimension(dm) => {
            if let Some(n) = dm.block.as_mut() {
                f(n);
            }
        }
        EntityKind::MLeader(m) => {
            if let Some(b) = m.block.as_mut() {
                f(&mut b.block);
            }
        }
        EntityKind::Unknown(u) => {
            if let Some(old) = u.drawn_block().map(str::to_string) {
                let mut name = old.clone();
                f(&mut name);
                if name != old {
                    u.set_drawn_block(&name);
                }
            }
        }
        _ => {}
    }
}

/// Point the block references of an object at the names its blocks were copied under.
fn rename_refs(k: &mut EntityKind, other: &Drawing, renames: &Renames) {
    let left_out = |n: &str| other.block(n).is_some_and(|b| renames.left_out.contains(&b.name));
    // A dimension whose block was left out is drawn again from its geometry, as one whose block
    // can't be tinted is.
    if let EntityKind::Dimension(dm) = k
        && dm.block.as_deref().is_some_and(left_out)
    {
        dm.block = None;
    }
    each_ref(k, |n| {
        // Even a shared definition needs its own spelling: the same reference can resolve
        // to a different block in the snapshot. A definition left out has no block there: its
        // references point at an empty one, as their own spelling could find another block.
        let Some(b) = other.block(n) else { return };
        if let Some(empty) = renames.left_out_block.as_ref().filter(|_| renames.left_out.contains(&b.name)) {
            n.clone_from(empty);
        } else {
            n.clone_from(renames.names.get(&b.name).unwrap_or(&b.name));
        }
    });
}

/// Which source drawing a copied entity or block came from.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Source {
    #[default]
    Cur,
    Other,
}

/// Where the objects of a block definition made for the snapshot came from.
struct BlockCopy {
    source: Source,
    /// Handle in `source` → handle in this copy.
    objects: HashMap<Handle, Handle>,
}

/// Recolored copies of blocks and styles made so far, and whether a block was left in its own
/// colors because the nesting or copy limit was reached.
#[derive(Default)]
struct Tinted {
    /// Copies by comparison tag, kind and name (exact definition name for blocks, upper case
    /// for table and dimension styles).
    names: HashMap<(&'static str, &'static str, String), String>,
    /// The exact definition name of each block reference spelled other than its block's name. A
    /// block never gets a name that matches one in another case, so an entry stays valid.
    aliases: HashMap<String, String>,
    uncolored: bool,
    /// Objects copied into block definitions so far, counted against [`MAX_COPIED`].
    copied: usize,
    next: NextFree,
    /// The drawing's block names in upper case, filled on the first block copy. Only
    /// [`tinted_block`] adds blocks after that, and it adds their names here too.
    blocks: Option<HashSet<String>>,
    /// The definitions [`copy_blocks`] and [`tinted_block`] made, by name. The snapshot's other
    /// definitions are this drawing's own.
    copies: HashMap<String, BlockCopy>,
    /// The drawing whose objects are being copied, set by [`add_group`].
    source: Source,
    /// An object of a definition that stands for one of the other drawing (its copy, or this
    /// drawing's own when both draw the same) → the object there, or the objects of several generated
    /// definitions there that this drawing has once.
    theirs: HashMap<Handle, Vec<Arc<Entity>>>,
    /// Handle in this drawing → handle of its copy (the last one made).
    cur_map: HashMap<Handle, Handle>,
    /// Handle in the other drawing → handle of its copy (the last one made), or of the object that
    /// stands for it in a definition kept from this drawing.
    other_map: HashMap<Handle, Handle>,
}

impl Tinted {
    fn source_map_mut(&mut self, source: Source) -> &mut HashMap<Handle, Handle> {
        match source {
            Source::Cur => &mut self.cur_map,
            Source::Other => &mut self.other_map,
        }
    }
}

/// The next index to try for each name base. Names are only added while a snapshot is built,
/// so an index found taken stays taken, and each search starts where the last one for the same
/// base stopped: a name costs O(1) amortised instead of a scan from 1.
#[derive(Default)]
struct NextFree(HashMap<(&'static str, String), usize>);

impl NextFree {
    /// The first of `name(i)` for `i` from 1 that `taken` doesn't hold, skipping the indices
    /// earlier searches for `base` in namespace `kind` passed. `n` is how many names there are,
    /// so one of `name(1)`…`name(n + 1)` is free. The caller adds the returned name.
    fn find(&mut self, kind: &'static str, base: &str, n: usize, name: impl Fn(usize) -> String, taken: impl Fn(&str) -> bool) -> String {
        let key = (kind, base.to_ascii_uppercase());
        let start = self.0.get(&key).copied().unwrap_or(1);
        let i = (start..=n.saturating_add(1)).find(|&i| !taken(&name(i))).unwrap_or_else(|| n.saturating_add(2).max(start));
        self.0.insert(key, i.saturating_add(1));
        name(i)
    }
}

/// `base` for 1, `base_2`, `base_3`… after it.
fn suffixed(base: &str, i: usize) -> String {
    if i == 1 { base.to_string() } else { format!("{base}_{i}") }
}

/// The word a comparison color adds to the names of its recolored copies.
fn tag(color: Color) -> &'static str {
    if color == THIS {
        "CURRENT"
    } else if color == OTHER {
        "COMPARED"
    } else {
        "COMMON"
    }
}

/// `base`, or `base_2`, `base_3`… when `taken` holds that name. `n` is how many names there are.
fn free_name(base: &str, n: usize, taken: impl Fn(&str) -> bool) -> String {
    (1..=n + 1).map(|i| suffixed(base, i)).find(|c| !taken(c)).unwrap_or_else(|| suffixed(base, n + 2))
}

/// Give an object its comparison color: its own color, its attributes' colors, and, through
/// recolored copies of the blocks and styles it refers to, the color of everything they draw.
fn paint(d: &mut Drawing, e: &mut Entity, color: Color, tinted: &mut Tinted, depth: usize) {
    e.common.color = color;
    let attribs = match &mut e.kind {
        EntityKind::Insert(i) => Some(&mut i.attribs),
        EntityKind::MLeader(m) => m.block.as_mut().map(|b| &mut b.attribs),
        _ => None,
    };
    for a in attribs.into_iter().flatten() {
        a.props.color = Some(color);
        if let Some(ml) = a.multiline.as_mut() {
            ml.mtext.contents = without_color_codes(&ml.mtext.contents);
        }
    }
    // Colors an object carries apart from its own: inline MTEXT colors (in multiline attributes
    // too), a dimension style's DIMCLRD, DIMCLRE and DIMCLRT, gradient colors, multiline element
    // colors, the style colors of a table or a tolerance (through a recolored copy of the style)
    // and inline cell colors. Hatch backgrounds, multiline fills and table cell fills are left out.
    match &mut e.kind {
        EntityKind::MText(t) => t.contents = without_color_codes(&t.contents),
        EntityKind::AttDef(a) => {
            if let Some(ml) = a.multiline.as_mut() {
                ml.mtext.contents = without_color_codes(&ml.mtext.contents);
            }
        }
        EntityKind::MLeader(m) => {
            if let Some(t) = m.text.as_mut() {
                t.contents = without_color_codes(&t.contents);
            }
        }
        EntityKind::Dimension(dm) => {
            if let Ok(by_block) = serde_json::to_value(Color::ByBlock) {
                for var in ["DIMCLRD", "DIMCLRE", "DIMCLRT"] {
                    dm.overrides.retain(|k, _| DimStyle::field_name(k) != DimStyle::field_name(var));
                    dm.overrides.insert(var.into(), by_block.clone());
                }
            }
        }
        EntityKind::Tolerance(t) => {
            if let Some(style) = tinted_dim_style(d, &t.style, color, tinted) {
                t.style = style;
            }
        }
        EntityKind::Hatch(h) => {
            if let Some(g) = h.gradient.as_mut() {
                (g.color1, g.color2) = (color, color);
            }
            h.background = None;
        }
        EntityKind::MLine(m) => {
            for el in &mut m.def.elements {
                el.color = Color::ByBlock;
            }
            m.def.fill = None;
        }
        EntityKind::Table(t) => {
            for cell in t.cells.iter_mut().flatten() {
                cell.text = without_color_codes(&cell.text);
            }
            if let Some(style) = tinted_table_style(d, &t.style, color, tinted) {
                t.style = style;
            }
        }
        _ => {}
    }
    if let EntityKind::Dimension(dm) = &mut e.kind {
        // A dimension whose block can't be copied (past the limits) is drawn again from its
        // geometry: its DIMCLR* overrides are ByBlock, so the original block would keep its colors.
        dm.block = dm.block.take().and_then(|n| tinted_block(d, &n, color, tinted, depth));
        return;
    }
    each_ref(&mut e.kind, |n| {
        if let Some(copy) = tinted_block(d, n, color, tinted, depth) {
            *n = copy;
        }
    });
}

/// The name of a copy of dimension style `name` that draws lines and text in the object's
/// color, made on first use. `None` when the drawing has no such style.
fn tinted_dim_style(d: &mut Drawing, name: &str, color: Color, tinted: &mut Tinted) -> Option<String> {
    let key = (tag(color), "dimension style", name.to_ascii_uppercase());
    if let Some(n) = tinted.names.get(&key) {
        return Some(n.clone());
    }
    let st = d.dim_style(name)?.clone();
    let base = format!("COMPARE_{}_{}", tag(color), st.name);
    let new = tinted.next.find("dimension style", &base, d.dim_styles.len(), |i| suffixed(&base, i), |n| d.dim_style(n).is_some());
    d.dim_styles.push(DimStyle {
        name: new.clone(),
        dim_line_color: Color::ByBlock,
        ext_line_color: Color::ByBlock,
        text_color: Color::ByBlock,
        ..st
    });
    tinted.names.insert(key, new.clone());
    Some(new)
}

/// The name of a copy of table style `name` whose cell styles draw text and borders in the
/// table's color and fill no cells, made on first use. `None` when the drawing has no such style.
fn tinted_table_style(d: &mut Drawing, name: &str, color: Color, tinted: &mut Tinted) -> Option<String> {
    let key = (tag(color), "table style", name.to_ascii_uppercase());
    if let Some(n) = tinted.names.get(&key) {
        return Some(n.clone());
    }
    let st = d.table_styles.iter().find(|s| s.name.eq_ignore_ascii_case(name))?.clone();
    let base = format!("COMPARE_{}_{}", tag(color), st.name);
    let new = tinted.next.find(
        "table style",
        &base,
        d.table_styles.len(),
        |i| suffixed(&base, i),
        |n| d.table_styles.iter().any(|s| s.name.eq_ignore_ascii_case(n)),
    );
    let names =
        [CellStyle::TITLE, CellStyle::HEADER, CellStyle::DATA].into_iter().map(str::to_string).chain(st.cell_styles.iter().map(|c| c.name.clone()));
    let mut cell_styles: Vec<CellStyle> = Vec::new();
    for n in names {
        if cell_styles.iter().any(|c| c.name.eq_ignore_ascii_case(&n)) {
            continue;
        }
        let mut cs = st.cell_style(&n);
        cs.name = n;
        cs.text_color = Color::ByBlock;
        cs.fill = None;
        let b = &mut cs.borders;
        for border in [&mut b.top, &mut b.inside_h, &mut b.bottom, &mut b.left, &mut b.inside_v, &mut b.right] {
            border.color = Color::ByBlock;
        }
        cell_styles.push(cs);
    }
    d.table_styles.push(TableStyle { name: new.clone(), cell_styles, ..st });
    tinted.names.insert(key, new.clone());
    Some(new)
}

/// MTEXT contents without inline color codes (`\C1;`, `\c255;`), so the text takes the
/// object's color. An escaped backslash (`\\`) stays.
fn without_color_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.peek().copied() {
            Some('C' | 'c') => {
                for d in it.by_ref() {
                    if d == ';' {
                        break;
                    }
                }
            }
            Some(n) => {
                out.push('\\');
                out.push(n);
                it.next();
            }
            None => out.push('\\'),
        }
    }
    out
}

/// The name of a copy of block `name` whose objects all have `color`, made on first use. `None`
/// (the reference keeps the original block) for an xref, a missing block, or past the nesting
/// and copy limits.
fn tinted_block(d: &mut Drawing, name: &str, color: Color, tinted: &mut Tinted, depth: usize) -> Option<String> {
    // A reference spelled other than its block's name finds the block by a scan of the table, so
    // the spellings found are remembered.
    let (exact, found) = match tinted.aliases.get(name) {
        Some(exact) => (exact.clone(), None),
        None => {
            let b = d.block(name)?.clone();
            if b.name != name {
                tinted.aliases.insert(name.to_owned(), b.name.clone());
            }
            (b.name.clone(), Some(b))
        }
    };
    let key = (tag(color), "block", exact);
    if let Some(n) = tinted.names.get(&key) {
        return Some(n.clone());
    }
    let b = match found {
        Some(b) => b,
        None => d.block(&key.2)?.clone(),
    };
    if b.xref_path.is_some() {
        return None;
    }
    if depth >= MAX_BLOCK_DEPTH || tinted.names.len() >= MAX_BLOCKS || tinted.copied.saturating_add(b.entities.len()) > MAX_COPIED {
        tinted.uncolored = true;
        return None;
    }
    tinted.copied += b.entities.len();
    // A dimension's block copy stays a `*D` block, so saving keeps its geometry instead of
    // drawing the dimension again.
    let dim_block = b.anonymous && b.name.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("*D"));
    let Tinted { next, blocks, .. } = tinted;
    let taken = blocks.get_or_insert_with(|| d.blocks.keys().map(|k| k.to_ascii_uppercase()).collect());
    let is_taken = |n: &str| taken.contains(&n.to_ascii_uppercase());
    let new = if dim_block {
        next.find("block", "*D", d.blocks.len(), |i| format!("*D{i}"), is_taken)
    } else {
        let base = format!("COMPARE_{}_{}", tag(color), b.name.trim_start_matches('*'));
        next.find("block", &base, d.blocks.len(), |i| suffixed(&base, i), is_taken)
    };
    taken.insert(new.to_ascii_uppercase());
    // An object of the other drawing can refer to this drawing's definition, when both draw the
    // same: the copy stands for the other drawing's, with the handles and the xdata it has there.
    let known = tinted.source == Source::Cur || b.entities.iter().all(|e| tinted.theirs.contains_key(&e.handle));
    let source = if known { tinted.source } else { Source::Cur };
    tinted.names.insert(key, new.clone());
    // Hold the name while the nested copies pick theirs.
    d.blocks.insert(new.clone(), Arc::new(Block::new(&new)));
    let mut copy = Block { name: new.clone(), anonymous: dim_block, entities: EntityStore::new(), ..(*b).clone() };
    let mut objects = HashMap::new();
    for e in b.entities.iter() {
        let there = if source == Source::Other { tinted.theirs.get(&e.handle).cloned().unwrap_or_default() } else { Vec::new() };
        let old = if there.is_empty() { vec![e.handle] } else { there.iter().map(|t| t.handle).collect() };
        let h = d.new_handle();
        let mut e = Entity { handle: h, ..(**e).clone() };
        if let Some(t) = there.first() {
            e.common.xdata.clone_from(&t.common.xdata);
        }
        detach(&mut e.kind);
        paint(d, &mut e, color, tinted, depth + 1);
        copy.entities.push(e);
        for old in old {
            objects.insert(old, h);
            if known {
                tinted.source_map_mut(source).insert(old, h);
            }
        }
    }
    d.blocks.insert(new.clone(), Arc::new(copy));
    tinted.copies.insert(new.clone(), BlockCopy { source, objects });
    Some(new)
}

/// Snapshot names by exact definition name in the other drawing. Resolve references with
/// Drawing::block first so alternate spellings of one definition still share a copy.
#[derive(Default)]
struct Renames {
    /// The name each copied definition has in the snapshot.
    names: HashMap<String, String>,
    /// The definitions that were needed but left out at the copy limits.
    left_out: HashSet<String>,
    /// The empty block a reference to a definition in `left_out` points at (set when there is
    /// one): its spelling could otherwise find another block in the snapshot, also without case.
    left_out_block: Option<String>,
}

/// The definitions [`pair`] went through, by definition name in this drawing and in the other, with
/// the lowest nesting depth each was reached at.
#[derive(Default)]
struct Paired {
    here: HashMap<String, usize>,
    there: HashMap<String, usize>,
}

impl Paired {
    /// Whether going through the pair adds something: one of the two is new, or was only reached
    /// deeper, where fewer of the blocks in it could be read. Generated blocks have other names in
    /// the other drawing, and one here can stand for several there.
    fn add(&mut self, here: &str, there: &str, depth: usize) -> bool {
        let lower = |names: &mut HashMap<String, usize>, name: &str| {
            let at = names.entry(name.to_owned()).or_insert(usize::MAX);
            let new = depth < *at;
            *at = depth.min(*at);
            new
        };
        let (a, b) = (lower(&mut self.here, here), lower(&mut self.there, there));
        a || b
    }
}

/// Whether two definitions with the same signature hold the same objects, by handle, in another
/// order: some of the objects are alike, and only their handles tell which is which. Objects that
/// moved must refer to no block, as their blocks were compared in the order of the signatures.
fn same_objects_reordered(a: &Block, b: &Block) -> bool {
    let mut moved = false;
    a.entities.len() == b.entities.len()
        && a.entities.iter().zip(b.entities.iter()).all(|(e, t)| {
            e.handle == t.handle || {
                moved = true;
                a.entities.get(t.handle).is_some_and(|e| {
                    block_refs(&t.kind).is_empty()
                        && super::own_geometry(&e.kind) == super::own_geometry(&t.kind)
                        && super::properties(e) == super::properties(t)
                })
            }
        })
        && moved
}

/// Note which object of `mine` stands for which of `theirs` in the definitions both have alike, given by their names in each, and in the blocks those refer to. The
/// same signature means the same objects in the same order, except in the blocks too deep for the
/// signers to read, which are left out. `links` gets what the xdata there names.
fn pair(mine: &Drawing, theirs: &Drawing, shared: Vec<(String, String)>, paired: &mut Paired, tinted: &mut Tinted, links: &mut HashSet<Handle>) {
    let mut todo: Vec<(String, String, usize)> = shared.into_iter().map(|(here, there)| (here, there, 0)).collect();
    while let Some((here, there, depth)) = todo.pop() {
        let (Some(a), Some(b)) = (mine.block(&here), theirs.block(&there)) else { continue };
        if depth >= MAX_BLOCK_DEPTH || !paired.add(&a.name, &b.name, depth) {
            continue;
        }
        let by_handle = same_objects_reordered(a, b);
        for (e, t) in a.entities.iter().zip(b.entities.iter()) {
            let e = if by_handle { a.entities.get(t.handle).unwrap_or(e) } else { e };
            todo.extend(block_refs(&e.kind).into_iter().zip(block_refs(&t.kind)).map(|(x, y)| (x, y, depth + 1)));
            links.extend(named(t));
            if !from_xref(a) {
                tinted.other_map.insert(t.handle, e.handle);
            }
            tinted.theirs.entry(e.handle).or_default().push(t.clone());
        }
    }
}

/// Copy into `d` the blocks of `other` that `objs` refer to, directly or through other blocks.
/// A named block `d` already has keeps `d`'s definition when it draws the same thing there (the
/// same objects, base point, units, flags and xref file, in it and in the blocks it refers to);
/// otherwise the other drawing's block is copied as `PART_2` (or `PART_3`…). An anonymous block
/// (`*D3`, `*U7`…) whose name `d` already uses is copied under the next free name with the same
/// prefix. Copied
/// objects get new handles, and relative file paths are rebased on `folder`. The flag is true
/// when more than [`MAX_BLOCKS`] blocks or [`MAX_COPIED`] objects were needed and the rest were
/// left out; references to those point at an empty block (`COMPARE_LEFT_OUT`, or the next free
/// name) and a dimension's is drawn again from its geometry.
fn copy_blocks<'a>(
    d: &mut Drawing,
    other: &Drawing,
    objs: impl Iterator<Item = &'a Entity>,
    folder: Option<&Path>,
    tinted: &mut Tinted,
) -> (Renames, bool) {
    let mut frontier: Vec<String> = Vec::new();
    // What the copied objects' xdata names.
    let mut links: HashSet<Handle> = HashSet::new();
    for e in objs {
        frontier.extend(block_refs(&e.kind));
        links.extend(named(e));
    }
    let mut seen = HashSet::new();
    let mut needed: Vec<Arc<Block>> = Vec::new();
    let mut left_out = false;
    // The names of the definitions left out.
    let mut skipped: HashSet<String> = HashSet::new();
    // Definitions both drawings have alike: the name in `d`, and in `other`.
    let mut shared: Vec<(String, String)> = Vec::new();
    // `d`'s relative paths were made absolute from its own folder before the copy.
    let (mut mine, mut theirs) = (Signer::with_frames(d, None), Signer::with_frames(other, folder));
    // Whether `d`'s block `n` draws what `other`'s block `b` draws. Past the signers' work limit
    // the signatures no longer cover every object, so the blocks count as different.
    let same = |mine: &mut Signer, theirs: &mut Signer, n: &str, b: &Block| {
        !b.anonymous
            && d.block(n).is_some()
            && mine.block(n, 0) == theirs.block(n, 0)
            && mine.work < super::MAX_BLOCK_WORK
            && theirs.work < super::MAX_BLOCK_WORK
    };
    while let Some(n) = frontier.pop() {
        let Some(b) = other.block(&n) else { continue };
        let n = &b.name;
        if seen.contains(n) {
            continue;
        }
        if seen.len() >= MAX_BLOCKS {
            if !same(&mut mine, &mut theirs, n, b) {
                left_out = true;
                skipped.insert(n.clone());
            }
            continue;
        }
        seen.insert(n.clone());
        if same(&mut mine, &mut theirs, n, b) {
            shared.push((n.clone(), n.clone()));
            continue;
        }
        if tinted.copied.saturating_add(b.entities.len()) > MAX_COPIED {
            left_out = true;
            skipped.insert(n.clone());
            continue;
        }
        tinted.copied += b.entities.len();
        frontier.extend(b.entities.iter().flat_map(|e| block_refs(&e.kind)));
        needed.push(b.clone());
    }
    links.extend(needed.iter().flat_map(|b| b.entities.iter()).flat_map(|e| named(e)));
    let mut paired = Paired::default();
    pair(d, other, shared, &mut paired, tinted, &mut links);
    // A handle can also name an object of a definition that none of the copied objects refers to.
    let linked = other.blocks.iter().filter(|(n, b)| {
        paired.there.get(*n) != Some(&0)
            && !from_xref(b)
            && b.entities.iter().any(|e| links.contains(&e.handle))
            && same(&mut mine, &mut theirs, n, b)
    });
    let linked = linked.map(|(n, _)| (n.clone(), n.clone())).collect();
    pair(d, other, linked, &mut paired, tinted, &mut links);
    // Names `d` does not use stay; the others get free names, avoiding the kept ones.
    let mut renames = Renames { left_out: skipped, ..Renames::default() };
    let mut taken: HashSet<String> = d.blocks.keys().map(|k| k.to_ascii_uppercase()).collect();
    let mut next = NextFree::default();
    for b in &needed {
        if taken.insert(b.name.to_ascii_uppercase()) {
            renames.names.insert(b.name.clone(), b.name.clone());
        }
    }
    for b in &needed {
        if renames.names.contains_key(&b.name) {
            continue;
        }
        let is_taken = |n: &str| taken.contains(&n.to_ascii_uppercase());
        let free = if b.anonymous {
            let prefix: String = b.name.chars().take_while(|c| *c == '*' || c.is_ascii_alphabetic()).collect();
            next.find("anonymous block", &prefix, taken.len(), |i| format!("{prefix}{i}"), is_taken)
        } else {
            next.find("block", &b.name, taken.len(), |i| suffixed(&b.name, i), is_taken)
        };
        taken.insert(free.to_ascii_uppercase());
        renames.names.insert(b.name.clone(), free);
    }
    if !renames.left_out.is_empty() {
        // One empty block stands for every definition left out, under a name no other block has
        // in any case, so a reference to one draws nothing instead of another block.
        let is_taken = |n: &str| taken.contains(&n.to_ascii_uppercase());
        let name = next.find("block", "COMPARE_LEFT_OUT", taken.len(), |i| suffixed("COMPARE_LEFT_OUT", i), is_taken);
        taken.insert(name.to_ascii_uppercase());
        d.blocks.insert(name.clone(), Arc::new(Block::new(&name)));
        renames.left_out_block = Some(name);
    }
    for b in needed {
        let Some(name) = renames.names.get(&b.name).cloned() else { continue };
        let mut copy = Block { name: name.clone(), entities: EntityStore::new(), ..(*b).clone() };
        let mut objects = HashMap::new();
        for e in b.entities.iter() {
            let h = d.new_handle();
            let mut copied = Entity { handle: h, ..(**e).clone() };
            detach(&mut copied.kind);
            rename_refs(&mut copied.kind, other, &renames);
            copy.entities.push(copied);
            objects.insert(e.handle, h);
            tinted.theirs.insert(h, vec![e.clone()]);
            tinted.other_map.insert(e.handle, h);
        }
        rebase_block(&mut copy, folder);
        d.blocks.insert(name.clone(), Arc::new(copy));
        tinted.copies.insert(name, BlockCopy { source: Source::Other, objects });
    }
    (renames, left_out)
}
