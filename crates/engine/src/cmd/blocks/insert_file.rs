//! INSERT of a drawing file (`-INSERT C:\parts\bolt.dxf`, `bolt=C:\parts\bolt.dwg`, JSON `file`)
//! and exploded insertion (`*name`).
//!
//! A file becomes a block named after it (or after the part before `=`): its model space, with
//! the file's `$INSBASE` as the base point, plus the layers, linetypes, styles and blocks it needs
//! (names this drawing already has keep this drawing's definitions). The file is read through the
//! host's io hooks like OPEN, so the engine stays I/O-agnostic.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::foreign::{adopt_proxy, clear_unnamed_proxy_classes, is_proxy};
use cadcraft_doc::{Block, Drawing, Entity, EntityKind, Handle, name_key};
use serde_json::{Value, json};

use super::super::file::io;
use super::super::modify::{explode_kind, keep_skewed, push_pieces};
use super::purge::{Kind, array_blocks, candidates, object_blocks, scan_reads_everything, style_arrows};
use super::{references_block, valid_block_name};
use crate::cmd::merge::{Renames, rename_object_blocks, rename_style_arrows};
use crate::cmd::{bad, bool_or, str_param};
use crate::{EngineError, Result, Session};

/// A drawing file named at the block name prompt.
#[derive(Clone, Debug)]
pub(super) struct FileRef {
    /// The block to define.
    pub name: String,
    pub path: String,
    /// `name=path`: redefine the block without asking.
    explicit: bool,
}

impl FileRef {
    /// Whether to ask before redefining: a plain path whose block already exists. EXPERT 2 or
    /// more answers Yes without asking.
    pub fn ask_redefine(&self, s: &Session) -> bool {
        !self.explicit && s.doc().is_ok_and(|d| d.block(&self.name).is_some() && d.header.i64("EXPERT", 0) < 2)
    }

    /// Read the file and (re)define its block. Returns the block's name and how many links in the
    /// copied blocks' extension dictionaries were removed ([`define_from`]).
    pub fn define(&self, s: &mut Session, exploded: bool) -> Result<(String, usize)> {
        let mut src = read_drawing(&self.path)?;
        let notes = super::roomtag::receive(&mut src).notes();
        // Exploded, its room labels follow their outlines again, though their dynamic blocks no
        // longer know the blocks they came from. In the block they only show ####.
        if exploded {
            super::roomtag::check_copy(&src, "insert", src.model.iter().map(AsRef::as_ref))?;
        }
        let name = define_from(s, &src, &self.name, false, None)?;
        notes.into_iter().for_each(|n| s.echo(n));
        Ok(name)
    }
}

/// The file `t` names at the block name prompt: `name=path` (`name=` alone: the file `name`), or a
/// path (it has a folder separator or a .dwg/.dxf extension) that isn't the name of a block.
/// Only an `=` outside double quotes starts a redefinition.
pub(super) fn file_ref(s: &Session, t: &str, allow_explicit: bool) -> Option<FileRef> {
    let t = t.trim();
    // A block of this drawing is that block, whatever its name looks like: a name read from a file
    // must not pass for `name=path` and make INSERT read another file (CWE-74).
    if s.doc().is_ok_and(|d| d.block(t).is_some()) {
        return None;
    }
    if allow_explicit && let Some((name, path)) = t.split_once('=') {
        let name = name.trim();
        let path = if path.trim().is_empty() { name } else { path.trim() };
        return (!name.is_empty()).then(|| FileRef { name: name.to_string(), path: path.to_string(), explicit: true });
    }
    let lower = t.to_ascii_lowercase();
    let pathlike = t.contains(['/', '\\']) || lower.ends_with(".dwg") || lower.ends_with(".dxf");
    if !pathlike {
        return None;
    }
    Some(FileRef { name: stem(t), path: t.to_string(), explicit: false })
}

/// The file name without folders and extension (either separator, so Windows paths work anywhere).
pub(super) fn stem(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match file.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => file.to_string(),
    }
}

/// Read a drawing file through the io hooks; a path without extension tries .dwg, then .dxf.
pub(super) fn read_drawing(path: &str) -> Result<Drawing> {
    let hooks = io().ok_or_else(|| bad("insert", "file formats are not available in this build"))?;
    let has_ext = stem(path) != path.rsplit(['/', '\\']).next().unwrap_or(path);
    let candidates = if has_ext { vec![path.to_string()] } else { vec![path.to_string(), format!("{path}.dwg"), format!("{path}.dxf")] };
    let mut last = None;
    for p in candidates {
        match read_file(&p) {
            Ok(bytes) => return (hooks.read)(&bytes, &p).map_err(|e| bad("insert", format!("{p}: {e}"))),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| bad("insert", format!("{path}: file not found"))))
}

/// The bytes of the drawing to insert, held to the automation roots.
fn read_file(_path: &str) -> Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::file_access::check_read(_path).map_err(|e| bad("insert", e))?;
        crate::capped_read::read_capped(std::path::Path::new(_path), crate::cmd::file::MAX_DRAWING_BYTES)
            .map_err(|e| bad("insert", format!("{_path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    Err(bad("insert", "paths are not available on the web"))
}

/// (Re)define block `name` from `src`'s model space with base point `$INSBASE`, adding the
/// layers, linetypes, styles and blocks of `src` this drawing doesn't have (each block with its
/// record's extension dictionary, [`crate::cmd::merge::adopt_record_xdicts`]). With `only_needed`
/// the layers, linetypes and styles that nothing uses are left out again, as when a block is
/// taken from a library drawing: only what the block needs comes along. Nothing changes when the
/// definition fails (an invalid name, or a block that would contain itself). `picked` names the
/// block of `src` whose objects `src`'s model space holds (a block picked from a library): the new
/// block takes that block's record's extension dictionary and its associative array (with the
/// source and replacement blocks the array names). Returns the block's name and how many
/// links in the copied blocks' extension dictionaries were removed (also told on the command
/// line), which a command's result reports as `clearedReferences`.
pub(super) fn define_from(s: &mut Session, src: &Drawing, name: &str, only_needed: bool, picked: Option<&str>) -> Result<(String, usize)> {
    if !valid_block_name(name) {
        return Err(bad("insert", format!("\"{name}\" is not a valid block name")));
    }
    let mut d = s.doc()?.clone();
    let before = TableNames::of(&d);
    // Redefining keeps the existing definition's name (block names are case-insensitive).
    // A fresh name a layout holds would be written twice (the layout's record and
    // this definition, which then routes into the layout on reopen): allocate
    // the next free name instead and return it to the caller.
    let name = match super::block_entry(&d, name).map(|(key, _)| key.clone()) {
        Some(existing) => existing,
        None => {
            let layouts = d.paper_space_layouts();
            let layout_names: std::collections::HashSet<String> =
                cadcraft_doc::Layout::block_record_names(&layouts).iter().map(|n| n.to_ascii_uppercase()).collect();
            if layout_names.contains(&name.to_ascii_uppercase()) {
                // The candidate also stays clear of the source's own block names: taking one (say
                // `B1`) for the outer block would shadow that source block in `block_renames` (the
                // defining name is reserved). So it does of names that are only referenced: a
                // reference to a missing `B1` would start drawing this block.
                let reserved = crate::cmd::merge::reserved_names(&d, src, &[]);
                let mut i = 1u32;
                loop {
                    let suffix = i.to_string();
                    // Reserve room for the suffix within the block-name limit,
                    // truncating the requested name on a char boundary.
                    let room = 255usize.saturating_sub(suffix.len());
                    let mut base = name.to_string();
                    if base.len() > room {
                        let mut cut = room;
                        while cut > 0 && !base.is_char_boundary(cut) {
                            cut -= 1;
                        }
                        base.truncate(cut);
                    }
                    let cand = format!("{base}{suffix}");
                    if valid_block_name(&cand)
                        && d.block(&cand).is_none()
                        && !layout_names.contains(&cand.to_ascii_uppercase())
                        && !reserved.contains(&cand.to_ascii_uppercase())
                    {
                        break cand;
                    }
                    i += 1;
                }
            } else {
                name.to_string()
            }
        }
    };
    if super::refedit::holds_block(&d, &name) {
        return Err(bad("insert", format!("Block \"{name}\" is being edited in place; finish with REFCLOSE first.")));
    }
    let own_dim_styles = names_of(&d, Kind::Dimstyles);
    if !src.foreign.classes.is_empty() {
        clear_unnamed_proxy_classes(&mut d);
    }
    let own_layers = d.layers.len();
    let own_objects: HashSet<Handle> = d.foreign.objects.iter().map(|o| o.handle).collect();
    merge_tables(&mut d, src);
    // With `only_needed` the other blocks of the file are not copied at all.
    // A picked associative array keeps its source and replacement blocks: no object names them.
    let picked_array = picked.and_then(|p| src.block(p)).filter(|b| b.array.is_some());
    let need = only_needed.then(|| {
        let mut need = needed_blocks(src, src.model.iter().map(AsRef::as_ref));
        need.extend(reachable(src, picked_array.iter().flat_map(|b| array_blocks(b)).collect()));
        need
    });
    let wanted = |n: &str| need.as_ref().is_none_or(|need| need.contains(n));
    let renames = Renames::new(crate::cmd::merge::block_renames_of(&d, src, &[], Some(&name), picked, wanted));
    rename_style_arrows(&mut d, &own_dim_styles, &renames);
    let mut copied = copy_blocks(&mut d, src, &renames, Some(&name));
    let mut b = Block::new(&name);
    if let Some(from) = picked_array {
        b.array.clone_from(&from.array);
        crate::cmd::merge::remap_array_refs(&mut b, &renames);
    }
    b.base = src.header.point("INSBASE").filter(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).unwrap_or_default();
    let mut ents = Vec::new();
    let mut objects = BTreeMap::new();
    for e in src.model.iter() {
        let c = adopt(&mut d, src, e, &renames);
        objects.insert(e.handle, c.handle);
        d.ensure_layer(&c.common.layer);
        ents.push(c);
    }
    super::wblock::relink(&mut ents, &objects);
    // For an exploded insertion: in the block itself the links end.
    super::roomtag::relink_objects(&mut ents, &objects);
    // An array's source or replacement block named like the block defined here is not copied (the
    // name is the new block's): the array would take the new block for its source. Only the arrays
    // of the blocks the new one needs count: a copied block nothing here draws can't loop back.
    let roots: Vec<String> = ents.iter().flat_map(object_blocks).chain(array_blocks(&b)).collect();
    let needed = reachable(&d, roots);
    let array_roots: Vec<String> = array_blocks(&b).chain(needed.iter().filter_map(|n| d.block(n)).flat_map(|blk| array_blocks(blk))).collect();
    if references_block(&d, &ents, &name) || super::blocks_reach(&d, array_roots, &name) {
        return Err(bad("insert", format!("Block \"{name}\" references itself.")));
    }
    for e in ents {
        b.entities.push(e);
    }
    if let Some(why) = super::roomtag::invalid_redefinition(&d, &name, b.entities.iter().map(AsRef::as_ref)) {
        return Err(bad("insert", why));
    }
    d.blocks.insert(name.clone(), Arc::new(b));
    super::roomtag::check_reused_definitions(&d, src, "insert", src.model.iter().map(AsRef::as_ref), &renames)?;
    super::roomtag::check_transferred_blocks(&d, "insert", renames.exact.values().chain(std::iter::once(&name)))?;
    if only_needed {
        drop_unused_new(&mut d, &before, &name);
        // What XDATA alone names doesn't come beside a layer of this drawing spelled otherwise.
        crate::cmd::drop_xdata_respellings(&mut d, own_layers, &[]);
    }
    // After the unused blocks are gone, so a dropped block leaves no copied dictionary behind.
    copied.retain(|b| d.block(&b.to).is_some());
    // The file's model space became this block: a dictionary's link to one of its objects follows it.
    let mut others = BTreeMap::new();
    if let Some(from) = picked {
        copied.push(crate::cmd::merge::CopiedBlock { from: from.to_string(), to: name.clone(), objects });
    } else {
        crate::cmd::merge::forget_record_xdict(&mut d, &name);
        others = objects;
    }
    let cleared = crate::cmd::merge::adopt_record_xdicts(&mut d, src, &copied, &others);
    if only_needed {
        let brought = brought_xdata_layers(&d, &name, &copied, &own_objects);
        restore_xdata_layers(&mut d, src, &brought);
        crate::cmd::respell_xdata_layers(&mut d, brought.iter().map(String::as_str));
    }
    *s.doc_mut()? = d;
    if cleared > 0 {
        s.echo(format!("Block \"{name}\" defined{}.", crate::cmd::exchange::cleared_note(cleared)));
    }
    renames.case_notes(s.doc()?).into_iter().for_each(|n| s.echo(n));
    Ok((name, cleared))
}

/// The layer names XDATA brings with the block `name` just defined: on its objects, on those of the
/// `copied` blocks, and in the kept objects copied along (those not among `own`, which `d` had).
/// What the file holds besides, or `d` held already, is not brought.
fn brought_xdata_layers(d: &Drawing, name: &str, copied: &[crate::cmd::merge::CopiedBlock], own: &HashSet<Handle>) -> BTreeSet<String> {
    let blocks = std::iter::once(name).chain(copied.iter().map(|b| b.to.as_str())).filter_map(|n| d.block(n));
    let drawn = blocks.flat_map(|b| b.entities.iter()).map(|e| e.common.xdata.as_slice());
    let kept = d.foreign.objects.iter().filter(|o| !own.contains(&o.handle)).map(|o| o.tags.as_slice());
    drawn.chain(kept).flat_map(cadcraft_doc::xdata_layer_names).map(str::to_string).collect()
}

/// Put back the source layers `brought` names: the dictionaries copied after the unused layers were
/// dropped can name one.
fn restore_xdata_layers(d: &mut Drawing, src: &Drawing, brought: &BTreeSet<String>) {
    let named: HashSet<String> = brought.iter().map(|n| n.to_ascii_lowercase()).collect();
    // Each name once, without a scan of a table for each; a layer's whatever the case of its letters.
    let mut have: HashSet<String> = d.layers.iter().map(|l| name_key(&l.name)).collect();
    let mut types: HashSet<String> = d.linetypes.iter().map(|t| t.name.to_ascii_lowercase()).collect();
    let mut styles: HashSet<String> = d.text_styles.iter().map(|t| t.name.to_ascii_lowercase()).collect();
    // In the source's order, so the table is the same every time.
    for l in src.layers.iter().filter(|l| named.contains(&l.name.to_ascii_lowercase())) {
        if !have.insert(name_key(&l.name)) {
            continue;
        }
        if !types.contains(&l.linetype.to_ascii_lowercase())
            && let Some(t) = src.linetype(&l.linetype)
        {
            for style in t.pattern.iter().filter_map(|e| e.style.as_deref()) {
                if let Some(s) = src.text_style(style)
                    && styles.insert(style.to_ascii_lowercase())
                {
                    d.text_styles.push(s.clone());
                }
            }
            types.insert(l.linetype.to_ascii_lowercase());
            d.linetypes.push(t.clone());
        }
        d.layers.push(l.clone());
    }
}

/// Copy the blocks of `src` that `renames` names into `d` under their new names, each object under
/// a fresh handle ([`adopt`]), but for the one named `made` here, which the caller defines.
pub(in crate::cmd) fn copy_blocks(d: &mut Drawing, src: &Drawing, renames: &Renames, made: Option<&str>) -> Vec<crate::cmd::merge::CopiedBlock> {
    let mut copied = Vec::new();
    for (from, to) in renames.exact.iter().filter(|(_, to)| Some(to.as_str()) != made) {
        let Some(b) = src.blocks.get(from) else { continue };
        let mut nb = (**b).clone();
        nb.name = to.clone();
        crate::cmd::merge::remap_array_refs(&mut nb, renames);
        nb.entities = Default::default();
        let mut objects = BTreeMap::new();
        let mut ents = Vec::new();
        for e in b.entities.iter() {
            let c = adopt(d, src, e, renames);
            objects.insert(e.handle, c.handle);
            ents.push(c);
        }
        super::wblock::relink(&mut ents, &objects);
        ents.into_iter().for_each(|e| nb.entities.push(e));
        d.blocks.insert(to.clone(), Arc::new(nb));
        copied.push(crate::cmd::merge::CopiedBlock { from: from.clone(), to: to.clone(), objects });
    }
    copied
}

/// The tables a drawing merge adds to, in an order where removing the unused entries of one
/// frees the next (blocks free layers, layers free linetypes, dimension styles free text styles).
const MERGED: [Kind; 8] =
    [Kind::Blocks, Kind::Dimstyles, Kind::MleaderStyles, Kind::MlineStyles, Kind::TableStyles, Kind::Layers, Kind::Linetypes, Kind::TextStyles];

/// The names (lower case) in one of those tables.
fn names_of(d: &Drawing, kind: Kind) -> BTreeSet<String> {
    let lower = |it: &mut dyn Iterator<Item = &String>| it.map(|n| n.to_ascii_lowercase()).collect::<BTreeSet<String>>();
    match kind {
        Kind::Blocks => lower(&mut d.blocks.keys()),
        Kind::Dimstyles => lower(&mut d.dim_styles.iter().map(|t| &t.name)),
        Kind::MleaderStyles => lower(&mut d.mleader_styles.iter().map(|t| &t.name)),
        Kind::MlineStyles => lower(&mut d.mline_styles.iter().map(|t| &t.name)),
        Kind::TableStyles => lower(&mut d.table_styles.iter().map(|t| &t.name)),
        Kind::Layers => lower(&mut d.layers.iter().map(|t| &t.name)),
        Kind::Linetypes => lower(&mut d.linetypes.iter().map(|t| &t.name)),
        Kind::TextStyles => lower(&mut d.text_styles.iter().map(|t| &t.name)),
        _ => BTreeSet::new(),
    }
}

/// The names in the merged tables, by kind.
struct TableNames(Vec<(Kind, BTreeSet<String>)>);

impl TableNames {
    fn of(d: &Drawing) -> Self {
        TableNames(MERGED.iter().map(|k| (*k, names_of(d, *k))).collect())
    }
}

/// The blocks `roots` and every block they need, through nested references, dimension blocks,
/// multileader block content, dimension arrowheads and what an array keeps, each by its name in the
/// block table (another block's name can differ from it only in case).
fn reachable(d: &Drawing, roots: Vec<String>) -> BTreeSet<String> {
    reachable_by(d, roots, |_| true)
}

/// [`reachable`] that looks inside a block only when `follow` says so for its name; the names it
/// does not follow are still in the result.
fn reachable_by(d: &Drawing, roots: Vec<String>, follow: impl Fn(&str) -> bool) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let keys: HashMap<*const Block, &String> = d.blocks.iter().map(|(k, b)| (Arc::as_ptr(b), k)).collect();
    let mut todo = roots;
    // Each block is walked once, so this ends, cycles included.
    while let Some(n) = todo.pop() {
        let Some(b) = d.block(&n) else { continue };
        let Some(key) = keys.get(&Arc::as_ptr(b)) else { continue };
        if !seen.insert((*key).clone()) || !follow(&n) {
            continue;
        }
        todo.extend(b.entities.iter().flat_map(|e| object_blocks(e)));
        todo.extend(array_blocks(b));
    }
    seen
}

/// The blocks the objects `ents` of `src` need ([`reachable`]), going into the blocks `follow`
/// names only: those it does not follow are in the result but what they hold is not.
pub(in crate::cmd) fn blocks_shown_by<'a>(
    src: &Drawing,
    ents: impl Iterator<Item = &'a Arc<Entity>>,
    follow: impl Fn(&str) -> bool,
) -> BTreeSet<String> {
    reachable_by(src, ents.flat_map(|e| object_blocks(e)).collect(), follow)
}

/// The blocks the objects `ents` of `src` need ([`reachable`]): the ones they refer to, what
/// those need, and the arrowheads of the dimension styles of `src`.
pub(in crate::cmd) fn needed_blocks<'a>(src: &Drawing, ents: impl Iterator<Item = &'a Entity>) -> BTreeSet<String> {
    let mut roots: Vec<String> = ents.flat_map(object_blocks).collect();
    roots.extend(src.dim_styles.iter().flat_map(style_arrows));
    reachable(src, roots)
}

/// Remove the blocks, layers, linetypes and styles that were not in the drawing `before` and that
/// nothing uses (PURGE's scan), in an order where removing one frees the next. `keep` is the
/// block just defined: nothing refers to it yet, so it and the blocks it needs stay. Nothing goes
/// from a drawing too big for that scan: an unused entry stays, but a used one would be lost.
fn drop_unused_new(d: &mut Drawing, before: &TableNames, keep: &str) {
    if !scan_reads_everything(d) {
        return;
    }
    // Removing a dimension style frees its arrowhead block, which an earlier table already
    // scanned: scan again until a pass removes nothing (a chain is never longer than the tables).
    for _ in 0..MERGED.len() {
        if !drop_unused_pass(d, before, keep) {
            break;
        }
    }
}

/// One scan of the merged tables; `true` when it removed something.
fn drop_unused_pass(d: &mut Drawing, before: &TableNames, keep: &str) -> bool {
    let mut removed = false;
    for (kind, old) in &before.0 {
        // Nothing was added to this table: nothing to scan for.
        if names_of(d, *kind).is_subset(old) {
            continue;
        }
        let keep_blocks = if matches!(kind, Kind::Blocks) { reachable(d, vec![keep.to_string()]) } else { BTreeSet::new() };
        let fresh: BTreeSet<String> = candidates(d, *kind)
            .into_iter()
            .filter(|n| !old.contains(&n.to_ascii_lowercase()) && !keep_blocks.contains(n))
            .map(|n| n.to_ascii_lowercase())
            .collect();
        let gone = |name: &str| fresh.contains(&name.to_ascii_lowercase());
        removed |= !fresh.is_empty();
        match kind {
            Kind::Blocks => d.blocks.retain(|k, _| !gone(k)),
            Kind::Dimstyles => d.dim_styles.retain(|t| !gone(&t.name)),
            Kind::MleaderStyles => d.mleader_styles.retain(|t| !gone(&t.name)),
            Kind::MlineStyles => d.mline_styles.retain(|t| !gone(&t.name)),
            Kind::TableStyles => d.table_styles.retain(|t| !gone(&t.name)),
            Kind::Layers => d.layers.retain(|t| !gone(&t.name)),
            Kind::Linetypes => d.linetypes.retain(|t| !gone(&t.name)),
            Kind::TextStyles => d.text_styles.retain(|t| !gone(&t.name)),
            _ => {}
        }
    }
    removed
}

/// Add the source's layers, linetypes and styles that this drawing doesn't have (a name that
/// exists keeps this drawing's definition).
pub(in crate::cmd) fn merge_tables(d: &mut Drawing, src: &Drawing) {
    use crate::cmd::merge::merge_named as merge;
    merge(&mut d.layers, &src.layers, |l| &l.name);
    merge(&mut d.linetypes, &src.linetypes, |l| &l.name);
    merge(&mut d.text_styles, &src.text_styles, |t| &t.name);
    merge(&mut d.dim_styles, &src.dim_styles, |t| &t.name);
    merge(&mut d.mleader_styles, &src.mleader_styles, |t| &t.name);
    merge(&mut d.table_styles, &src.table_styles, |t| &t.name);
    merge(&mut d.mline_styles, &src.mline_styles, |t| &t.name);
}

/// A copy of a source entity for this drawing: a fresh handle and block references renamed. Its
/// links to other source objects still name those ([`super::wblock::relink`] moves them along).
pub(in crate::cmd) fn adopt(d: &mut Drawing, src: &Drawing, e: &Entity, renames: &Renames) -> Entity {
    let mut e = e.clone();
    let old = e.handle;
    e.handle = d.new_handle();
    super::roomtag::cut(&mut e);
    // An attribute definition keeps its field: its extension dictionary and the objects in it.
    if matches!(e.kind, EntityKind::AttDef(_))
        && let Some(root) = src.foreign.entities.get(&old).and_then(|x| x.xdict)
    {
        let tree = src.foreign.tree(root);
        let fresh: Vec<Handle> = (0..tree.len() + 2).map(|_| d.new_handle()).collect();
        let foreign = Arc::make_mut(&mut d.foreign);
        foreign.adopt_tree(&src.foreign, &tree, &fresh, e.handle);
        foreign.entities.entry(e.handle).or_default().xdict = fresh.first().copied();
    }
    rename_object_blocks(&mut e, renames);
    if let EntityKind::Unknown(u) = &mut e.kind
        && is_proxy(&u.dxf_type)
    {
        adopt_proxy(d, &src.foreign, &mut u.tags);
    }
    e
}

/// Replace block reference `h` by the objects of its block (an exploded insertion).
pub(super) fn explode_insert(s: &mut Session, h: Handle) -> Result<Vec<Handle>> {
    let space = s.space();
    let e = s.doc()?.entity(h).map(|e| (**e).clone()).ok_or_else(|| EngineError::Other("no such object".into()))?;
    let Some(mut parts) = explode_kind(s.doc()?, &e) else {
        s.echo("The block reference can't be exploded and was inserted whole.");
        return Ok(vec![h]);
    };
    let d = s.doc_mut()?;
    keep_skewed(d, h, &mut parts, &mut Default::default());
    d.remove_entity(h);
    Ok(push_pieces(d, &space, parts))
}

/// The JSON INSERT parameters with `file` defined as a block and `*name` as `explode: true`, and,
/// when a file was defined, how many links in its blocks' extension dictionaries were removed.
pub(super) fn json_params(s: &mut Session, p: &Value) -> Result<(Value, Option<usize>)> {
    let mut p = p.clone();
    let mut name = str_param(&p, "name").map(str::trim).map(str::to_string);
    let mut cleared = None;
    if let Some(n) = name.as_deref().and_then(|n| n.strip_prefix('*')) {
        name = Some(n.trim().to_string());
        p["explode"] = json!(true);
    }
    if let Some(path) = str_param(&p, "file").map(str::to_string) {
        let n = name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| stem(&path));
        let (n, c) = FileRef { name: n, path, explicit: true }.define(s, bool_or(&p, "explode", false))?;
        name = Some(n);
        cleared = Some(c);
    }
    if let Some(n) = name {
        p["name"] = json!(n);
    }
    Ok((p, cleared))
}

#[cfg(test)]
mod tests {
    use super::super::referenced_block;
    use super::*;

    #[test]
    fn file_names_become_block_names() {
        assert_eq!(stem("C:\\parts\\bolt.dxf"), "bolt");
        assert_eq!(stem("/parts/nut.v2.DWG"), "nut.v2");
        assert_eq!(stem("washer"), "washer");
        let s = Session::new();
        let f = file_ref(&s, "M8=parts/bolt.dwg", true).unwrap();
        assert_eq!((f.name.as_str(), f.path.as_str(), f.explicit), ("M8", "parts/bolt.dwg", true));
        let f = file_ref(&s, "bolt=", true).unwrap();
        assert_eq!((f.name.as_str(), f.path.as_str()), ("bolt", "bolt"));
        assert_eq!(file_ref(&s, "C:\\parts\\bolt.dxf", true).map(|f| f.name), Some("bolt".into()));
        assert!(file_ref(&s, "BOLT", true).is_none());
        let f = file_ref(&s, "dir=foo/part one.dwg", false).unwrap();
        assert_eq!((f.name.as_str(), f.path.as_str(), f.explicit), ("part one", "dir=foo/part one.dwg", false));
    }

    /// A block holding very many references still reaches every block it needs.
    #[test]
    fn a_block_of_many_references_keeps_all_it_needs() {
        let reference = |handle: u64, block: &str| {
            let insert: cadcraft_doc::Insert = serde_json::from_value(json!({ "block": block, "insert": [0, 0, 0] })).unwrap();
            Entity::new(Handle(handle), EntityKind::Insert(insert))
        };
        let mut big = Block::new("Big");
        big.entities.push(reference(0x100, "Deep"));
        for i in 0..100_001 {
            big.entities.push(reference(0x200 + i, "Leaf"));
        }
        let mut d = Drawing::default();
        d.blocks.insert("Big".into(), Arc::new(big));
        d.blocks.insert("Deep".into(), Arc::new(Block::new("Deep")));
        d.blocks.insert("Leaf".into(), Arc::new(Block::new("Leaf")));
        assert!(reachable(&d, vec!["Big".into()]).contains("Deep"));
    }

    /// A drawing with very many references does not lose the arrowhead of a merged dimension
    /// style: the arrowheads are the last thing PURGE's walk looks at.
    #[test]
    fn many_references_keep_a_merged_arrowhead() {
        let mut d = Drawing::new_metric();
        d.blocks.insert("Leaf".into(), Arc::new(Block::new("Leaf")));
        for i in 0..100_001 {
            let insert: cadcraft_doc::Insert = serde_json::from_value(json!({ "block": "Leaf", "insert": [0, 0, 0] })).unwrap();
            d.model.push(Entity::new(Handle(0x200 + i), EntityKind::Insert(insert)));
        }
        let before = TableNames::of(&d);
        d.blocks.insert("Tip".into(), Arc::new(Block::new("Tip")));
        d.dim_styles.push(cadcraft_doc::DimStyle { name: "Late".into(), arrow_block: "Tip".into(), ..Default::default() });
        d.header.set_str("DIMSTYLE", "Late");
        d.blocks.insert("Merged".into(), Arc::new(Block::new("Merged")));
        drop_unused_new(&mut d, &before, "Merged");
        assert!(d.block("Tip").is_some());
    }

    /// Past the purge scan's limit nothing is called unused: a merged block's dimension style and
    /// layer stay even when the scan never reaches its objects.
    #[test]
    fn a_drawing_too_big_for_the_scan_keeps_what_was_merged() {
        let mut s = Session::new();
        s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [4, 0], "at": [2, 2] })).unwrap();
        let mut dim = (**s.doc().unwrap().model.iter().next().unwrap()).clone();
        dim.common.layer = "Late".into();
        if let EntityKind::Dimension(dm) = &mut dim.kind {
            dm.style = "Late".into();
        }
        // One definition under many names: millions of objects for the scan, thousands in memory.
        let mut filler = Block::new("Filler");
        for i in 0..10_000 {
            filler.entities.push(Entity::new(Handle(0x1000 + i), dim.kind.clone()));
        }
        let filler = Arc::new(filler);
        let mut d = Drawing::new_metric();
        for i in 0..501 {
            d.blocks.insert(format!("F{i:03}"), filler.clone());
        }
        let before = TableNames::of(&d);
        assert!(!scan_reads_everything(&d));
        d.layers.push(cadcraft_doc::Layer { name: "Late".into(), ..Default::default() });
        d.dim_styles.push(cadcraft_doc::DimStyle { name: "Late".into(), ..Default::default() });
        // Sorted after every filler, so past the limit.
        let mut merged = Block::new("Z");
        merged.entities.push(dim);
        d.blocks.insert("Z".into(), Arc::new(merged));
        drop_unused_new(&mut d, &before, "Z");
        assert!(d.layers.iter().any(|l| l.name == "Late"));
        assert!(d.dim_styles.iter().any(|t| t.name == "Late"));
        // Nor is a layer taken out as a second spelling: its objects may be past the limit too.
        d.layers.push(cadcraft_doc::Layer { name: "Été".into(), ..Default::default() });
        let own = d.layers.len();
        d.layers.push(cadcraft_doc::Layer { name: "été".into(), ..Default::default() });
        let mut on = (**filler.entities.iter().next().unwrap()).clone();
        on.handle = Handle(0x5000);
        on.common.layer = "été".into();
        Arc::make_mut(d.blocks.get_mut("Z").unwrap()).entities.push(on);
        crate::cmd::drop_xdata_respellings(&mut d, own, &[]);
        assert!(d.layers.iter().any(|l| l.name == "été"));
    }

    #[test]
    fn inserted_file_brings_its_mline_styles() {
        let mut src = Drawing::default();
        src.mline_styles.push(cadcraft_doc::MLineStyle { name: "WALL".into(), ..Default::default() });
        let mut d = Drawing::default();
        merge_tables(&mut d, &src);
        assert!(d.mline_styles.iter().any(|m| m.name == "WALL"));
        // A style this drawing already has keeps its own definition.
        let before = d.mline_styles.len();
        merge_tables(&mut d, &src);
        assert_eq!(d.mline_styles.len(), before);
    }

    /// The allocated outer name also stays clear of the source's own block
    /// names: taking `B1` for the outer block would shadow the source's `B1`
    /// (its INSERTs would reference the outer block, or define_from would
    /// refuse it as self-referencing).
    #[test]
    fn defining_under_a_layout_name_avoids_source_block_names() {
        let mut src = Drawing::new_metric();
        let mut inner = Block::new("B1");
        inner.description = "the source B1".into();
        src.blocks.insert("B1".into(), Arc::new(inner));
        src.model.push(Entity::new(Handle(0x901), EntityKind::Insert(cadcraft_doc::Insert { block: "B1".into(), ..Default::default() })));
        let mut s = Session::new();
        let mut second = cadcraft_doc::Layout::new("Second", 2);
        second.block_name = Some("B".into());
        s.doc_mut().unwrap().layouts.push(second);
        let (defined, _) = define_from(&mut s, &src, "B", false, None).unwrap();
        assert_eq!(defined, "B2", "B1 is the source's own block");
        let d = s.doc().unwrap();
        assert_eq!(d.block("B1").unwrap().description, "the source B1");
        let outer = d.block("B2").unwrap();
        assert!(
            outer.entities.iter().any(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block == "B1")),
            "the outer block's INSERT still names B1"
        );
    }

    /// Nor does the outer name supply a block that is missing: a reference to `B1`, here or in the
    /// source, would start drawing the new block.
    #[test]
    fn defining_under_a_layout_name_avoids_names_that_are_only_referenced() {
        for incoming in [false, true] {
            let mut src = Drawing::new_metric();
            let mut s = Session::new();
            let mut second = cadcraft_doc::Layout::new("Second", 2);
            second.block_name = Some("B".into());
            s.doc_mut().unwrap().layouts.push(second);
            let d = if incoming { &mut src } else { s.doc_mut().unwrap() };
            d.model.push(reference(0x903, "B1"));
            d.header.set("DIMSTYLE", cadcraft_doc::HVal::Str("Missing".into()));
            d.header.set("DIMLDRBLK", cadcraft_doc::HVal::Str("b2".into()));
            let (defined, _) = define_from(&mut s, &src, "B", false, None).unwrap();
            assert_ne!(defined, "B1", "incoming={incoming}");
            assert!(s.doc().unwrap().block("B2").is_none(), "incoming={incoming}: the leader arrow is still missing");
            assert!(s.doc().unwrap().block("B1").is_none(), "incoming={incoming}: the missing block is still missing");
        }
    }

    /// A layout-held name at the block-name length limit allocates a truncated
    /// candidate that itself passes validation (the suffix fits within 255).
    #[test]
    fn defining_under_a_long_layout_name_stays_within_the_name_limit() {
        let long = "B".repeat(255);
        let mut src = Drawing::new_metric();
        src.model.push(Entity::new(
            Handle(0x902),
            EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
        ));
        let mut s = Session::new();
        let mut second = cadcraft_doc::Layout::new("Second", 2);
        second.block_name = Some(long.clone());
        s.doc_mut().unwrap().layouts.push(second);
        let (defined, _) = define_from(&mut s, &src, &long, false, None).unwrap();
        assert!(super::super::valid_block_name(&defined), "allocated name {defined:?} is valid");
        assert!(defined.len() <= 255 && defined != long, "allocated name fits and differs: {} bytes", defined.len());
        assert!(s.doc().unwrap().block(&defined).is_some());
    }

    /// Defining a block under a name a layout holds would write two definitions
    /// under it: the outer block takes a free name instead (and returns it).
    #[test]
    fn defining_under_a_layout_name_allocates_a_free_name() {
        let mut src = Drawing::new_metric();
        src.model.push(Entity::new(
            Handle(0x900),
            EntityKind::Line(cadcraft_doc::Line { a: cadcraft_doc::geom::Vec3::ZERO, b: cadcraft_doc::geom::Vec3::new(1.0, 0.0, 0.0) }),
        ));
        let mut s = Session::new();
        let mut second = cadcraft_doc::Layout::new("Second", 2);
        second.block_name = Some("B".into());
        s.doc_mut().unwrap().layouts.push(second);
        let (defined, _) = define_from(&mut s, &src, "B", false, None).unwrap();
        assert_ne!(defined, "B", "the outer block does not take the layout's name");
        let d = s.doc().unwrap();
        assert!(d.block(&defined).is_some(), "the block is defined under {defined}");
        assert!(d.block("B").is_none(), "no user block under the layout's name");
        assert_eq!(d.layouts.iter().find(|l| l.name == "Second").unwrap().block_name.as_deref(), Some("B"));
    }

    /// A block reference, for the fixtures below.
    fn reference(handle: u64, block: &str) -> Entity {
        let insert: cadcraft_doc::Insert = serde_json::from_value(json!({ "block": block, "insert": [0, 0, 0] })).unwrap();
        Entity::new(Handle(handle), EntityKind::Insert(insert))
    }

    /// An anonymous block `*U1` that its description tells apart.
    fn anonymous(description: &str) -> Arc<Block> {
        let mut b = Block::new("*U1");
        b.description = description.into();
        Arc::new(b)
    }

    /// Takes `model`, whose `*U1` is the file's, into a drawing with a `*U1` of its own, and says
    /// which of the two the one object of block "Part" refers to.
    fn colliding_block_after_import(model: Entity) -> String {
        let mut src = Drawing::new_metric();
        src.blocks.insert("*U1".into(), anonymous("from the file"));
        src.model.push(model);
        let mut s = Session::new();
        s.doc_mut().unwrap().blocks.insert("*U1".into(), anonymous("from the drawing"));
        define_from(&mut s, &src, "Part", true, None).unwrap();
        let d = s.doc().unwrap();
        let part = d.block("Part").unwrap();
        let to = part.entities.iter().next().and_then(|e| referenced_block(e)).unwrap();
        d.block(&to).unwrap().description.clone()
    }

    /// A block picked from a library drawing keeps its associative array: the parameters, and the
    /// source and replacement blocks no object of the block names, under the names they get here.
    #[test]
    fn a_picked_array_block_keeps_its_array_and_the_blocks_it_names() {
        use cadcraft_doc::{ArrayKind, ArrayParams, RectArray, ReplacedItem};
        let mut src = Drawing::new_metric();
        src.blocks.insert("*U1".into(), anonymous("from the file"));
        src.blocks.insert("Source".into(), Arc::new(Block::new("Source")));
        let mut array = Block::new("Grid");
        let rect = RectArray { cols: 2, rows: 2, col_spacing: 1.0, row_spacing: 1.0, axis_angle: 0.0, row_elevation: 0.0 };
        array.array = Some(ArrayParams {
            source: "Source".into(),
            kind: ArrayKind::Rect(rect),
            levels: 1,
            level_spacing: 0.0,
            replaced: vec![ReplacedItem { i: 0, j: 0, level: 0, block: "*U1".into() }],
            editing: None,
        });
        src.blocks.insert("Grid".into(), Arc::new(array.clone()));
        src.model = array.entities.clone();
        let mut s = Session::new();
        s.doc_mut().unwrap().blocks.insert("*U1".into(), anonymous("from the drawing"));
        define_from(&mut s, &src, "Grid", true, Some("Grid")).unwrap();
        let d = s.doc().unwrap();
        let a = d.block("Grid").unwrap().array.as_ref().expect("the array stays");
        assert!(d.block(&a.source).is_some(), "the source block comes along");
        let replaced = &a.replaced[0].block;
        assert_ne!(replaced, "*U1", "the drawing's own *U1 is not taken for the replacement");
        assert_eq!(d.block(replaced).unwrap().description, "from the file");
    }

    /// A picked array block can't take the name of its own source block: the array would use itself
    /// as its source, so the import is refused and the drawing stays as it was.
    #[test]
    fn a_picked_array_block_refuses_the_name_of_its_source() {
        use cadcraft_doc::{ArrayKind, ArrayParams, RectArray};
        let mut src = Drawing::new_metric();
        src.blocks.insert("Source".into(), Arc::new(Block::new("Source")));
        let mut array = Block::new("Grid");
        let rect = RectArray { cols: 2, rows: 2, col_spacing: 1.0, row_spacing: 1.0, axis_angle: 0.0, row_elevation: 0.0 };
        array.array = Some(ArrayParams {
            source: "Source".into(),
            kind: ArrayKind::Rect(rect),
            levels: 1,
            level_spacing: 0.0,
            replaced: Vec::new(),
            editing: None,
        });
        src.blocks.insert("Grid".into(), Arc::new(array));
        let mut s = Session::new();
        let err = define_from(&mut s, &src, "Source", true, Some("Grid")).unwrap_err();
        assert!(err.to_string().contains("references itself"), "{err}");
        assert!(s.doc().unwrap().block("Source").is_none(), "nothing is defined");
    }

    /// Only the arrays the new block needs can make it reference itself: an array block of the
    /// file that its model space does not use, whose source draws a block named like the file, is
    /// copied along without harm; one that the model space uses is refused.
    #[test]
    fn an_unused_array_does_not_make_a_file_reference_itself() {
        use cadcraft_doc::{ArrayKind, ArrayParams, RectArray};
        let build = |used: bool| {
            let mut src = Drawing::new_metric();
            let mut source = Block::new("*U1");
            source.entities.push(reference(0x40, "chair"));
            src.blocks.insert("*U1".into(), Arc::new(source));
            let mut array = Block::new("*U2");
            let rect = RectArray { cols: 2, rows: 2, col_spacing: 1.0, row_spacing: 1.0, axis_angle: 0.0, row_elevation: 0.0 };
            array.array = Some(ArrayParams {
                source: "*U1".into(),
                kind: ArrayKind::Rect(rect),
                levels: 1,
                level_spacing: 0.0,
                replaced: Vec::new(),
                editing: None,
            });
            src.blocks.insert("*U2".into(), Arc::new(array));
            let line: cadcraft_doc::Line = serde_json::from_value(json!({ "a": [0, 0, 0], "b": [1, 0, 0] })).unwrap();
            src.model.push(if used { reference(0x41, "*U2") } else { Entity::new(Handle(0x41), EntityKind::Line(line)) });
            src
        };
        let mut s = Session::new();
        define_from(&mut s, &build(false), "chair", false, None).unwrap();
        assert!(s.doc().unwrap().block("chair").is_some(), "the file is inserted");
        let mut s = Session::new();
        let err = define_from(&mut s, &build(true), "chair", false, None).unwrap_err();
        assert!(err.to_string().contains("references itself"), "{err}");
    }

    /// A block that only an unused dimension style's arrowhead needs is copied, then dropped with
    /// the style when a block comes from a library drawing: its record's extension dictionary is
    /// not left behind, where a later block of that name would pick it up.
    #[test]
    fn the_block_library_leaves_no_dictionary_of_a_dropped_block() {
        use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
        let mut src = Drawing::new_metric();
        src.blocks.insert("Arrow".into(), Arc::new(Block::new("Arrow")));
        src.dim_styles.push(cadcraft_doc::DimStyle { name: "Lonely".into(), arrow_block: "Arrow".into(), ..Default::default() });
        let line: cadcraft_doc::Line = serde_json::from_value(json!({ "a": [0, 0, 0], "b": [1, 0, 0] })).unwrap();
        src.model.push(Entity::new(Handle(0x50), EntityKind::Line(line)));
        let f = Arc::make_mut(&mut src.foreign);
        f.records.insert(("BLOCK_RECORD".into(), "ARROW".into()), ForeignExtra { xdict: Some(Handle(0x60)), ..Default::default() });
        let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
        f.objects.push(ForeignObject { handle: Handle(0x60), kind: "DICTIONARY".into(), tags: vec![tag(5, "60"), tag(3, "X"), tag(360, "61")] });
        f.objects.push(ForeignObject { handle: Handle(0x61), kind: "XRECORD".into(), tags: vec![tag(5, "61"), tag(330, "60"), tag(1, "data")] });
        let mut s = Session::new();
        define_from(&mut s, &src, "Part", true, None).unwrap();
        let d = s.doc().unwrap();
        assert!(d.block("Arrow").is_none(), "the arrowhead's block is dropped with its unused style");
        assert!(!d.foreign.records.contains_key(&("BLOCK_RECORD".to_string(), "ARROW".to_string())));
        assert!(d.foreign.objects.is_empty(), "no copied dictionary is left behind");

        // Defined with everything (INSERT of a file), the block and its dictionary stay.
        let mut s = Session::new();
        define_from(&mut s, &src, "Part", false, None).unwrap();
        let d = s.doc().unwrap();
        assert!(d.foreign.records.get(&("BLOCK_RECORD".to_string(), "ARROW".to_string())).and_then(|x| x.xdict).is_some());
    }

    /// A kept block's dictionary that names an object of a dropped block: the link is cleared and
    /// counted, not left on a copy that is gone.
    #[test]
    fn the_block_library_clears_a_link_to_a_dropped_blocks_object() {
        use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
        let mut src = Drawing::new_metric();
        let line: cadcraft_doc::Line = serde_json::from_value(json!({ "a": [0, 0, 0], "b": [1, 0, 0] })).unwrap();
        let mut arrow = Block::new("Arrow");
        arrow.entities.push(Entity::new(Handle(0x51), EntityKind::Line(line)));
        src.blocks.insert("Arrow".into(), Arc::new(arrow));
        src.blocks.insert("Kept".into(), Arc::new(Block::new("Kept")));
        src.dim_styles.push(cadcraft_doc::DimStyle { name: "Lonely".into(), arrow_block: "Arrow".into(), ..Default::default() });
        src.model.push(reference(0x50, "Kept"));
        let f = Arc::make_mut(&mut src.foreign);
        f.records.insert(("BLOCK_RECORD".into(), "KEPT".into()), ForeignExtra { xdict: Some(Handle(0x60)), ..Default::default() });
        let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
        f.objects.push(ForeignObject { handle: Handle(0x60), kind: "DICTIONARY".into(), tags: vec![tag(5, "60"), tag(3, "X"), tag(360, "61")] });
        f.objects.push(ForeignObject { handle: Handle(0x61), kind: "XRECORD".into(), tags: vec![tag(5, "61"), tag(330, "60"), tag(340, "51")] });
        for (only_needed, cleared) in [(true, 1), (false, 0)] {
            let mut s = Session::new();
            assert_eq!(define_from(&mut s, &src, "Part", only_needed, None).unwrap().1, cleared, "only what is needed: {only_needed}");
            let d = s.doc().unwrap();
            assert_eq!(d.block("Arrow").is_none(), only_needed);
            let link = d.foreign.objects.iter().flat_map(|o| &o.tags).find(|t| t.code == 340).map(|t| t.value.clone());
            let copy = d.block("Arrow").and_then(|b| b.entities.iter().next().map(|e| e.handle.hex()));
            assert_eq!(link, Some(copy.unwrap_or_else(|| "0".into())));
        }
    }

    /// A kept block's dictionary whose XDATA names a layer nothing else uses: the layer comes, with
    /// its linetype and that linetype's text style.
    #[test]
    fn the_block_library_brings_the_layers_a_dictionarys_xdata_names() {
        use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
        let mut src = Drawing::new_metric();
        src.blocks.insert("Kept".into(), Arc::new(Block::new("Kept")));
        src.model.push(reference(0x50, "Kept"));
        let mut style = src.text_styles[0].clone();
        style.name = "InLinetype".into();
        src.text_styles.push(style);
        let dash = cadcraft_doc::DashElement { style: Some("InLinetype".into()), ..cadcraft_doc::DashElement::dash(1.0) };
        src.linetypes.push(cadcraft_doc::Linetype { name: "WithText".into(), description: String::new(), pattern: vec![dash] });
        src.layers.push(cadcraft_doc::Layer { name: "Linked".into(), linetype: "WithText".into(), ..Default::default() });
        let f = Arc::make_mut(&mut src.foreign);
        f.records.insert(("BLOCK_RECORD".into(), "KEPT".into()), ForeignExtra { xdict: Some(Handle(0x60)), ..Default::default() });
        let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
        f.objects.push(ForeignObject { handle: Handle(0x60), kind: "DICTIONARY".into(), tags: vec![tag(5, "60"), tag(3, "X"), tag(360, "61")] });
        f.objects.push(ForeignObject {
            handle: Handle(0x61),
            kind: "XRECORD".into(),
            tags: vec![tag(5, "61"), tag(330, "60"), tag(1001, "DEMOAPP"), tag(1003, "Linked")],
        });
        let mut s = Session::new();
        define_from(&mut s, &src, "Part", true, None).unwrap();
        let d = s.doc().unwrap();
        assert!(d.layer("Linked").is_some() && d.linetype("WithText").is_some() && d.text_style("InLinetype").is_some());
    }

    /// The drawing's `Étage` and the file's `étage` are one name in a saved file: the layer is not
    /// put back beside it for a dictionary's XDATA.
    #[test]
    fn the_block_library_puts_back_no_second_spelling_of_a_layer() {
        use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
        let mut src = Drawing::new_metric();
        src.blocks.insert("Kept".into(), Arc::new(Block::new("Kept")));
        src.model.push(reference(0x50, "Kept"));
        src.layers.push(cadcraft_doc::Layer { name: "étage".into(), ..Default::default() });
        let f = Arc::make_mut(&mut src.foreign);
        f.records.insert(("BLOCK_RECORD".into(), "KEPT".into()), ForeignExtra { xdict: Some(Handle(0x60)), ..Default::default() });
        let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
        f.objects.push(ForeignObject { handle: Handle(0x60), kind: "DICTIONARY".into(), tags: vec![tag(5, "60"), tag(3, "X"), tag(360, "61")] });
        f.objects.push(ForeignObject {
            handle: Handle(0x61),
            kind: "XRECORD".into(),
            tags: vec![tag(5, "61"), tag(330, "60"), tag(1001, "DEMOAPP"), tag(1003, "étage")],
        });
        // Named by an object's own XDATA too, which keeps a layer through the dropping of unused ones.
        for own in [false, true] {
            let mut src = src.clone();
            if own {
                src.model.modify_each(|_| Some(()), |e, ()| e.common.xdata = vec![tag(1001, "DEMOAPP"), tag(1003, "étage")]);
                src.blocks.insert(
                    "Kept".into(),
                    Arc::new({
                        let mut b = Block::new("Kept");
                        let mut line = Entity::new(Handle(0x70), reference(0, "Nothing").kind);
                        line.common.xdata = vec![tag(1001, "DEMOAPP"), tag(1003, "étage")];
                        b.entities.push(line);
                        b
                    }),
                );
            }
            let mut s = Session::new();
            s.doc_mut().unwrap().ensure_layer("Étage");
            define_from(&mut s, &src, "Part", true, None).unwrap();
            let d = s.doc().unwrap();
            assert!(d.layer("Étage").is_some() && d.layer("étage").is_none(), "{own}");
            let kept = d.foreign.objects.iter().flat_map(|o| &o.tags).filter(|t| t.code == 1003).map(|t| t.value.as_str());
            let drawn = d.blocks.values().flat_map(|b| b.entities.iter()).flat_map(|e| &e.common.xdata).filter(|t| t.code == 1003);
            let named: Vec<&str> = kept.chain(drawn.map(|t| t.value.as_str())).collect();
            assert!(!named.is_empty() && named.iter().all(|n| *n == "Étage"), "{named:?}");
        }
    }

    /// A block the drawing already has is not brought: what the file's definition of it names
    /// renames nothing here.
    #[test]
    fn the_block_library_reads_no_names_from_a_block_the_drawing_has() {
        let named = |value: &str| {
            let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
            vec![tag(1001, "DEMOAPP"), tag(1003, value)]
        };
        let line = |handle: u64| {
            let mut e = Entity::new(Handle(handle), reference(0, "Nothing").kind);
            e.common.xdata = named("étage");
            e
        };
        let mut src = Drawing::new_metric();
        src.layers.push(cadcraft_doc::Layer { name: "étage".into(), ..Default::default() });
        let mut kept = Block::new("Kept");
        kept.entities.push(line(0x70));
        src.blocks.insert("Kept".into(), Arc::new(kept));
        src.model.push(reference(0x50, "Kept"));
        let mut s = Session::new();
        let d = s.doc_mut().unwrap();
        d.ensure_layer("Étage");
        d.blocks.insert("Kept".into(), Arc::new(Block::new("Kept")));
        let own = d.new_handle();
        d.model.push(line(own.0));
        define_from(&mut s, &src, "Part", true, None).unwrap();
        assert_eq!(s.doc().unwrap().entity(own).unwrap().common.xdata, named("étage"));
    }

    /// Block names are case-insensitive, so `*u1` is the file's `*U1` and takes its new name.
    #[test]
    fn a_renamed_block_is_found_whatever_the_case_of_the_reference() {
        assert_eq!(colliding_block_after_import(reference(0x500, "*u1")), "from the file");
    }

    /// The block content of a multileader takes the new name like any other reference.
    #[test]
    fn a_multileader_follows_its_renamed_block() {
        let EntityKind::Insert(content) = reference(0x500, "*U1").kind else { return };
        let mut m: cadcraft_doc::MLeader =
            serde_json::from_value(json!({ "leaders": [], "landing": [0, 0, 0], "dogleg": 0.0, "text": null })).unwrap();
        m.block = Some(content);
        assert_eq!(colliding_block_after_import(Entity::new(Handle(0x501), EntityKind::MLeader(m))), "from the file");
    }

    /// An arrowhead override given as a number names its block: the block comes along, and the
    /// override is left as given when the block keeps its name.
    #[test]
    fn a_numeric_arrowhead_override_brings_its_block() {
        let mut s = Session::new();
        s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [4, 0], "at": [2, 2] })).unwrap();
        let mut dim = (**s.doc().unwrap().model.iter().next().unwrap()).clone();
        if let EntityKind::Dimension(dm) = &mut dim.kind {
            dm.overrides.insert("DIMBLK1".into(), json!(45));
        }
        let mut src = Drawing::new_metric();
        src.blocks.insert("45".into(), Arc::new(Block::new("45")));
        src.model.push(dim);
        let mut t = Session::new();
        define_from(&mut t, &src, "Part", true, None).unwrap();
        let d = t.doc().unwrap();
        assert!(d.block("45").is_some());
        let e = d.block("Part").unwrap().entities.iter().next().unwrap().clone();
        let EntityKind::Dimension(dm) = &e.kind else { panic!("not a dimension") };
        assert_eq!(dm.overrides["DIMBLK1"], json!(45));
    }

    /// The kept data has one record for both spellings: its dictionary goes to the block whose
    /// objects it links to.
    #[test]
    fn a_dictionary_follows_the_spelling_whose_objects_it_names() {
        use cadcraft_doc::RawTag;
        use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
        for (owner, other, linked) in [("TAG", "tag", "71"), ("tag", "TAG", "72")] {
            let mut src = Drawing::new_metric();
            for (h, name) in [(0x71, "TAG"), (0x72, "tag")] {
                let mut b = Block::new(name);
                b.entities.push(Entity::new(Handle(h), EntityKind::Circle(cadcraft_doc::Circle { center: Default::default(), radius: 1.0 })));
                src.blocks.insert(name.into(), Arc::new(b));
                src.model.push(reference(h + 0x100, name));
            }
            let f = Arc::make_mut(&mut src.foreign);
            f.records.insert(("BLOCK_RECORD".into(), "TAG".into()), ForeignExtra { xdict: Some(Handle(0x60)), ..Default::default() });
            let tags = [(5, "60"), (100, "AcDbDictionary"), (3, "NOTE"), (330, linked)];
            let tags = tags.iter().map(|(code, value)| RawTag { code: *code, value: (*value).into() }).collect();
            f.objects.push(ForeignObject { handle: Handle(0x60), kind: "DICTIONARY".into(), tags });
            let mut s = Session::new();
            define_from(&mut s, &src, "Part", false, None).unwrap();
            let d = s.doc().unwrap();
            let names: Vec<String> = d.block("Part").unwrap().entities.iter().filter_map(|e| referenced_block(e)).collect();
            let has = |spelling: &str| {
                let name = &names[usize::from(spelling == "tag")];
                d.foreign.records.get(&("BLOCK_RECORD".to_string(), name.to_ascii_uppercase())).is_some_and(|x| x.xdict.is_some())
            };
            assert!(has(owner) && !has(other), "{owner}: {names:?}");
            // Without the block it belongs to, it is nobody's.
            src.model = Default::default();
            src.model.push(reference(0x200, other));
            let mut s = Session::new();
            define_from(&mut s, &src, "Part", true, None).unwrap();
            let d = s.doc().unwrap();
            assert!(d.blocks.contains_key(other) && !d.blocks.contains_key(owner));
            assert!(d.foreign.records.values().all(|x| x.xdict.is_none()), "{other} has the dictionary of {owner}");
        }
    }

    /// The block picked from a library is made once: what its attribute definitions keep has no
    /// second copy that nothing names.
    #[test]
    fn a_picked_block_leaves_no_kept_data_behind() {
        use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
        let mut src = Drawing::new_metric();
        let mut b = Block::new("Title");
        let def: cadcraft_doc::Attrib =
            serde_json::from_value(json!({ "tag": "DATE", "text": { "insert": [0, 0, 0], "height": 1, "value": "" } })).unwrap();
        b.entities.push(Entity::new(Handle(0x71), EntityKind::AttDef(def)));
        src.model = b.entities.clone();
        src.blocks.insert("Title".into(), Arc::new(b));
        let f = Arc::make_mut(&mut src.foreign);
        f.entities.insert(Handle(0x71), ForeignExtra { xdict: Some(Handle(0x60)), ..Default::default() });
        f.objects.push(ForeignObject { handle: Handle(0x60), kind: "DICTIONARY".into(), tags: Vec::new() });
        let mut s = Session::new();
        define_from(&mut s, &src, "Title", true, Some("Title")).unwrap();
        let d = s.doc().unwrap();
        let def = d.block("Title").unwrap().entities.iter().next().unwrap().handle;
        assert_eq!(d.foreign.objects.len(), 1);
        assert_eq!(d.foreign.entities.keys().collect::<Vec<_>>(), [&def]);
    }

    /// An array names blocks that it does not draw: its source when every item is replaced, and a
    /// replacement outside its grid, for when it grows.
    #[test]
    fn an_array_brings_the_blocks_it_does_not_draw() {
        use cadcraft_doc::{ArrayKind, ArrayParams, RectArray, ReplacedItem};
        let mut src = Drawing::new_metric();
        for name in ["Source", "Drawn", "Outside", "Unused"] {
            src.blocks.insert(name.into(), Arc::new(Block::new(name)));
        }
        let grid = RectArray { cols: 1, rows: 1, col_spacing: 20.0, row_spacing: 0.0, axis_angle: 0.0, row_elevation: 0.0 };
        let mut b = Block::new("*U1");
        b.array = Some(ArrayParams {
            source: "Source".into(),
            kind: ArrayKind::Rect(grid),
            levels: 1,
            level_spacing: 0.0,
            replaced: [(0, "Drawn"), (5, "Outside")].map(|(i, block)| ReplacedItem { i, j: 0, level: 0, block: block.into() }).into(),
            editing: None,
        });
        b.entities.push(reference(0x90, "Drawn"));
        src.blocks.insert("*U1".into(), Arc::new(b));
        src.model.push(reference(0x100, "*U1"));
        let mut s = Session::new();
        define_from(&mut s, &src, "Part", true, None).unwrap();
        let d = s.doc().unwrap();
        assert!(["Source", "Drawn", "Outside"].iter().all(|n| d.blocks.contains_key(*n)), "{:?}", d.blocks.keys());
        assert!(!d.blocks.contains_key("Unused"));
    }

    /// Arrowheads are references too: a dimension style that came along and a dimension's override
    /// follow the renamed block, and a style this drawing already had keeps its own.
    #[test]
    fn arrowheads_follow_a_renamed_block() {
        let mut s = Session::new();
        s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [4, 0], "at": [2, 2] })).unwrap();
        let mut dim = (**s.doc().unwrap().model.iter().next().unwrap()).clone();
        if let EntityKind::Dimension(dm) = &mut dim.kind {
            dm.style = "Came".into();
            dm.overrides.insert("DIMBLK1".into(), json!("*U1"));
        }
        let style = |name: &str| cadcraft_doc::DimStyle { name: name.into(), arrow_block: "*U1".into(), ..Default::default() };
        let mut src = Drawing::new_metric();
        src.blocks.insert("*U1".into(), anonymous("from the file"));
        src.dim_styles.extend([style("Came"), style("Own")]);
        src.model.push(dim);
        let mut t = Session::new();
        let d = t.doc_mut().unwrap();
        d.blocks.insert("*U1".into(), anonymous("from the drawing"));
        d.dim_styles.push(style("Own"));
        define_from(&mut t, &src, "Part", true, None).unwrap();

        let d = t.doc().unwrap();
        let of = |name: &str| d.block(name).unwrap().description.clone();
        let arrow = |name: &str| d.dim_styles.iter().find(|st| st.name == name).unwrap().arrow_block.clone();
        assert_eq!(of(&arrow("Came")), "from the file");
        assert_eq!(of(&arrow("Own")), "from the drawing");
        let e = d.block("Part").unwrap().entities.iter().next().unwrap().clone();
        let EntityKind::Dimension(dm) = &e.kind else { return };
        assert_eq!(of(dm.overrides["DIMBLK1"].as_str().unwrap()), "from the file");
    }

    /// What the objects of an imported block name comes along, directly or through another table:
    /// a leader's dimension style, a dimension's text style override, the text style in a linetype,
    /// an attribute's layer and multiline text style, here on a block reference and on a
    /// multileader's block content. What nothing names stays out.
    #[test]
    fn an_import_keeps_every_style_and_layer_its_objects_name() {
        let mut s = Session::new();
        s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [4, 0], "at": [2, 2] })).unwrap();
        let mut dim = (**s.doc().unwrap().model.iter().next().unwrap()).clone();
        if let EntityKind::Dimension(dm) = &mut dim.kind {
            dm.overrides.insert("DIMTXSTY".into(), json!("InOverride"));
        }
        let attrib = |style: &str, layer: &str| {
            let mut a: cadcraft_doc::Attrib = serde_json::from_value(json!({
                "tag": "A",
                "text": { "insert": [0, 0, 0], "height": 1.0, "value": "1" },
                "multiline": { "mtext": { "insert": [0, 0, 0], "height": 1.0, "contents": "1", "style": style }, "readAs": "1" },
            }))
            .unwrap();
            a.props.layer = Some(layer.into());
            a
        };
        let mut placed = reference(0x500, "Inner");
        if let EntityKind::Insert(i) = &mut placed.kind {
            i.attribs.push(attrib("InAttribute", "OnAttribute"));
        }
        let EntityKind::Insert(mut content) = reference(0x501, "Inner").kind else { return };
        content.attribs.push(attrib("InContent", "OnContent"));
        let mut multileader: cadcraft_doc::MLeader =
            serde_json::from_value(json!({ "leaders": [], "landing": [0, 0, 0], "dogleg": 0.0, "text": null })).unwrap();
        multileader.block = Some(content);
        let leader: cadcraft_doc::Leader = serde_json::from_value(json!({ "vertices": [], "style": "ForLeader" })).unwrap();
        let line = cadcraft_doc::Line { a: cadcraft_geom::Vec3::ZERO, b: cadcraft_geom::Vec3::new(1.0, 0.0, 0.0) };
        let mut line = Entity::new(Handle(0x502), EntityKind::Line(line));
        line.common.linetype = "WithText".into();

        let mut src = Drawing::new_metric();
        src.blocks.insert("Inner".into(), Arc::new(Block::new("Inner")));
        for name in ["InOverride", "InAttribute", "InContent", "InLinetype", "Spare"] {
            let mut t = src.text_styles[0].clone();
            t.name = name.into();
            src.text_styles.push(t);
        }
        for name in ["OnAttribute", "OnContent", "Unused"] {
            src.layers.push(cadcraft_doc::Layer { name: name.into(), ..Default::default() });
        }
        let dash = cadcraft_doc::DashElement { style: Some("InLinetype".into()), ..cadcraft_doc::DashElement::dash(1.0) };
        src.linetypes.push(cadcraft_doc::Linetype { name: "WithText".into(), description: String::new(), pattern: vec![dash] });
        src.dim_styles.push(cadcraft_doc::DimStyle { name: "ForLeader".into(), ..Default::default() });
        src.model.push(dim);
        src.model.push(placed);
        src.model.push(Entity::new(Handle(0x503), EntityKind::MLeader(multileader)));
        src.model.push(Entity::new(Handle(0x504), EntityKind::Leader(leader)));
        src.model.push(line);
        let mut t = Session::new();
        define_from(&mut t, &src, "Part", true, None).unwrap();

        let d = t.doc().unwrap();
        let styles: Vec<&str> = d.text_styles.iter().map(|t| t.name.as_str()).collect();
        for name in ["InOverride", "InAttribute", "InContent", "InLinetype"] {
            assert!(styles.contains(&name), "{name}: {styles:?}");
        }
        assert!(!styles.contains(&"Spare"), "{styles:?}");
        let layers: Vec<&str> = d.layers.iter().map(|l| l.name.as_str()).collect();
        assert!(layers.contains(&"OnAttribute") && layers.contains(&"OnContent"), "{layers:?}");
        assert!(!layers.contains(&"Unused"), "{layers:?}");
        assert!(d.dim_styles.iter().any(|st| st.name == "ForLeader"));
    }

    /// The text style of a table style's cell style is in use.
    #[test]
    fn a_table_style_keeps_its_cell_styles_text_style() {
        let mut d = Drawing::new_metric();
        let mut t = d.text_styles[0].clone();
        t.name = "InCell".into();
        d.text_styles.push(t);
        let mut cell = cadcraft_doc::TableStyle::default().cell_style("Data");
        cell.text_style = "InCell".into();
        d.table_styles[0].cell_styles.push(cell);
        assert!(!candidates(&d, Kind::TextStyles).iter().any(|n| n == "InCell"));
    }

    /// A linetype of the file stays when a dimension style that came along names it, and stays out
    /// when only a style that did not come along does.
    #[test]
    fn a_linetype_follows_the_dimension_style_that_names_it() {
        let mut s = Session::new();
        s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [4, 0], "at": [2, 2] })).unwrap();
        let mut dim = (**s.doc().unwrap().model.iter().next().unwrap()).clone();
        if let EntityKind::Dimension(dm) = &mut dim.kind {
            dm.style = "Used".into();
        }
        let mut src = Drawing::new_metric();
        for name in ["Kept", "Left"] {
            let mut lt = src.linetypes[0].clone();
            lt.name = name.into();
            src.linetypes.push(lt);
        }
        src.dim_styles.push(cadcraft_doc::DimStyle { name: "Used".into(), dim_linetype: "Kept".into(), ..Default::default() });
        src.dim_styles.push(cadcraft_doc::DimStyle { name: "Spare".into(), ext_linetype1: "Left".into(), ..Default::default() });
        src.model.push(dim);
        let mut t = Session::new();
        define_from(&mut t, &src, "Part", true, None).unwrap();
        let d = t.doc().unwrap();
        assert!(d.linetypes.iter().any(|l| l.name == "Kept"));
        assert!(!d.dim_styles.iter().any(|st| st.name == "Spare"));
        assert!(!d.linetypes.iter().any(|l| l.name == "Left"));
    }
}
