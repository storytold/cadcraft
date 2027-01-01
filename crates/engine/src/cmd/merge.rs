//! Bringing another drawing's symbol tables and blocks into this one (INSERT of a file, IMPORT,
//! paste, COMPARE export).
//!
//! Both drawings are hostile input, so the work is linear in their sizes: names are looked up in a
//! set built once per table, and a generated block name continues from the last one allocated for
//! its prefix instead of probing every taken number again (CWE-407).

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::dynblock::{ObjectIndex, dynamic_block_in, made_from, made_from_xdata, representation, same_parameters, set_representation};
use cadcraft_doc::foreign::{Foreign, ForeignKey, ForeignObject, is_handle_group};
use cadcraft_doc::{Drawing, Entity, EntityKind, Handle};

use crate::{Result, Session};

/// The names the copied source blocks take, found as `Drawing::block` finds a block: a reference
/// may spell a name differently from its definition.
#[derive(Default)]
pub(crate) struct Renames {
    pub(crate) exact: BTreeMap<String, String>,
    upper: BTreeMap<String, String>,
}

impl Renames {
    pub(crate) fn new(exact: BTreeMap<String, String>) -> Self {
        let mut upper = BTreeMap::new();
        for (from, to) in &exact {
            upper.entry(from.to_ascii_uppercase()).or_insert_with(|| to.clone());
        }
        Renames { exact, upper }
    }

    pub(crate) fn get(&self, name: &str) -> Option<&String> {
        self.exact.get(name).or_else(|| self.upper.get(&name.to_ascii_uppercase()))
    }

    /// For the command line: each block that got a free name because the source has another one
    /// whose name differs only in case ([`block_renames`]), with that name in `d`.
    pub(crate) fn case_notes(&self, d: &Drawing) -> Vec<String> {
        const MAX_NOTES: usize = 20;
        let mut spellings: HashMap<String, usize> = HashMap::new();
        for from in self.exact.keys() {
            *spellings.entry(from.to_ascii_uppercase()).or_default() += 1;
        }
        let renamed = |from: &str, to: &str| {
            !from.starts_with('*') && !from.eq_ignore_ascii_case(to) && spellings.get(&from.to_ascii_uppercase()).is_some_and(|n| *n > 1)
        };
        let mut all = self.exact.iter().filter(|(from, to)| renamed(from, to) && d.blocks.contains_key(*to));
        let mut notes: Vec<String> = all
            .by_ref()
            .take(MAX_NOTES)
            .map(|(from, to)| format!("Block \"{from}\" was renamed \"{to}\": another block's name differs from it only in case."))
            .collect();
        let more = all.count();
        if more > 0 {
            notes.push(format!("Blocks renamed for the same reason, not listed: {more}."));
        }
        notes
    }

    /// A case-insensitive destination match can belong to another source definition.
    pub(crate) fn copied_definition(&self, source: &Drawing, name: &str) -> bool {
        source.block(name).is_some_and(|block| self.exact.contains_key(&block.name))
    }
}

/// Add the entries of `theirs` whose names `ours` lacks (compared without letter case; a name that
/// exists keeps `ours`' definition). Returns how many were added.
pub(crate) fn merge_named<T: Clone>(ours: &mut Vec<T>, theirs: &[T], name: fn(&T) -> &str) -> usize {
    let mut have: HashSet<String> = ours.iter().map(|o| name(o).to_ascii_uppercase()).collect();
    let mut added = 0;
    for t in theirs {
        if have.insert(name(t).to_ascii_uppercase()) {
            ours.push(t.clone());
            added += 1;
        }
    }
    added
}

/// Which blocks of `src` to copy into `d`, and under which name: a new name keeps its own, a
/// generated (anonymous `*…`) block whose name is taken gets a fresh generated name, and a named
/// block `d` already has (or `defining`, the block being defined from `src`) keeps `d`'s
/// definition (not copied). Of blocks of `src` whose names differ only in case, the first keeps
/// its name and each other one gets a free name, a number added to its own (`tag_2`): a DWG file
/// holds one block per name without regard to case.
pub(crate) fn block_renames(d: &Drawing, src: &Drawing, defining: Option<&str>) -> BTreeMap<String, String> {
    block_renames_of(d, src, &[], defining, None, |_| true)
}

/// The longest part of a name a number is added to, in bytes.
const MAX_BASE: usize = 240;

/// [`block_renames`] of the blocks of `src` that `need` accepts. `picked` is the block of `src`
/// that `defining` is made from: another spelling of its name is another block, not `defining`.
/// For a paste, `src` holds just the definitions and `clipboard` the objects that use them.
pub(crate) fn block_renames_of(
    d: &Drawing,
    src: &Drawing,
    clipboard: &[cadcraft_doc::Entity],
    defining: Option<&str>,
    picked: Option<&str>,
    need: impl Fn(&str) -> bool,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut taken: BTreeSet<String> = d.blocks.keys().map(|k| k.to_ascii_uppercase()).collect();
    // The names whose definition stays the one here; `taken` also gets those given below.
    let mut kept = taken.clone();
    if let Some(name) = defining {
        taken.insert(name.to_ascii_uppercase());
        match picked.filter(|p| p.eq_ignore_ascii_case(name)) {
            Some(p) => {
                out.insert(p.to_string(), name.to_string());
            }
            None => {
                kept.insert(name.to_ascii_uppercase());
            }
        }
    }
    // Preserved layout block names are taken too: an incoming block under one of
    // them would be written twice (the layout's record and the block definition)
    // and both definitions would route into the layout on reopen.
    let layout_names: std::collections::HashSet<String> = {
        // In the writer's layout order, so the reserved set is the one the
        // writer emits (active layout first, then tab order).
        let layouts = d.paper_space_layouts();
        cadcraft_doc::Layout::block_record_names(&layouts).iter().map(|n| n.to_ascii_uppercase()).collect()
    };
    taken.extend(layout_names.iter().cloned());
    // Scan the objects once, and only if a name actually needs a suffix.
    let avoid = std::cell::LazyCell::new(|| reserved_names(d, src, clipboard));
    // The next number to try per generated prefix: numbers below it are taken.
    let mut next: HashMap<String, usize> = HashMap::new();
    for (name, b) in &src.blocks {
        let upper = name.to_ascii_uppercase();
        if upper.starts_with("*MODEL_SPACE") || upper.starts_with("*PAPER_SPACE") || out.contains_key(name) || !need(name) {
            continue;
        }
        let generated = b.anonymous || name.starts_with('*') || upper.starts_with("$TD_AUDIT_GENERATED_(") || layout_names.contains(&upper);
        let to = if !taken.contains(&upper) {
            name.clone()
        } else if generated || !kept.contains(&upper) {
            // A name of the user's is kept whole: `m8` becomes `m8_2`.
            let (prefix, mark, from) =
                if generated { (name.chars().take_while(|c| !c.is_ascii_digit()).collect(), "", 1) } else { (name.clone(), "_", 2) };
            // With its number it fits the 255 bytes a block name may have. Names that are the
            // same up to there share one search.
            let base = format!("{}{mark}", &prefix[..prefix.floor_char_boundary(MAX_BASE)]);
            let cursor = next.entry(base.to_ascii_uppercase()).or_insert(from);
            // No last number: only finitely many names are occupied or reserved, so a free one
            // comes up, and a needed definition is never left out for want of a name.
            loop {
                let candidate = format!("{base}{cursor}");
                *cursor += 1;
                let folded = candidate.to_ascii_uppercase();
                if !taken.contains(&folded) && !avoid.contains(&folded) {
                    break candidate;
                }
            }
        } else {
            continue;
        };
        taken.insert(to.to_ascii_uppercase());
        out.insert(name.clone(), to);
    }
    out
}

/// Names a generated block must leave alone. Even without a definition, a reference in either
/// drawing would start drawing the new block if we gave it that name.
pub(crate) fn reserved_names(d: &Drawing, src: &Drawing, clipboard: &[cadcraft_doc::Entity]) -> HashSet<String> {
    use super::blocks::purge::{all_entities, object_blocks};

    // Generated destinations also stay clear of every source name, processed or
    // not: renaming `B` onto a later source block's own `B1` would then shadow
    // that block (its INSERTs would draw `B`'s geometry instead of its own).
    let mut avoid: HashSet<String> = src.blocks.keys().map(|k| k.to_ascii_uppercase()).collect();
    // Nor may one be the name before the `|` of anything that detaching an xref takes away, here or
    // in the source: an xref under it would take that for its own.
    for x in [d, src] {
        let symbols = x.blocks.keys().chain(x.layers.iter().map(|l| &l.name)).chain(x.linetypes.iter().map(|t| &t.name));
        let styles = x.text_styles.iter().map(|t| &t.name).chain(x.dim_styles.iter().map(|t| &t.name));
        let styles = styles.chain(x.mleader_styles.iter().map(|t| &t.name)).chain(x.table_styles.iter().map(|t| &t.name));
        avoid.extend(symbols.chain(styles).filter_map(|n| Some(n.split_once('|')?.0.to_ascii_uppercase())));

        // New dimensions and leaders take their arrows from the header. Read it directly:
        // the clipboard can omit the current style, in which case dim_overrides() is empty.
        for var in ["DIMBLK", "DIMBLK1", "DIMBLK2", "DIMLDRBLK"] {
            if let Some(value) = x.header.get(var)
                && let Some(name) = super::blocks::purge::override_name(&serde_json::json!(value))
            {
                avoid.insert(name.to_ascii_uppercase());
            }
        }
        for st in &x.dim_styles {
            let arrows = [&st.arrow_block, &st.arrow_block1, &st.arrow_block2, &st.leader_arrow_block];
            avoid.extend(arrows.into_iter().map(|n| n.trim().to_ascii_uppercase()));
        }
        for a in x.blocks.values().filter_map(|b| b.array.as_ref()) {
            avoid.insert(a.source.to_ascii_uppercase());
            avoid.extend(a.replaced.iter().map(|r| r.block.to_ascii_uppercase()));
        }
    }
    let objects = all_entities(d).chain(all_entities(src)).map(AsRef::as_ref).chain(clipboard);
    avoid.extend(objects.flat_map(object_blocks).map(|n| n.to_ascii_uppercase()));
    avoid
}

/// Point the dimension styles the source brought at their renamed arrowhead blocks. The styles
/// this drawing already had (`own`, lower-case names) name this drawing's blocks.
pub(crate) fn rename_style_arrows(d: &mut Drawing, own: &BTreeSet<String>, renames: &Renames) {
    for st in d.dim_styles.iter_mut().filter(|t| !own.contains(&t.name.to_ascii_lowercase())) {
        for arrow in [&mut st.arrow_block, &mut st.arrow_block1, &mut st.arrow_block2, &mut st.leader_arrow_block] {
            if let Some(n) = renames.get(arrow.trim()) {
                arrow.clone_from(n);
            }
        }
    }
}

/// A block copied from another drawing, for [`adopt_record_xdicts`]: its name there, its name
/// here, and its objects there with the handles of their copies here.
pub(crate) struct CopiedBlock {
    pub from: String,
    pub to: String,
    pub objects: BTreeMap<Handle, Handle>,
}

/// The block-name kinds of kept data's record roles: their names follow a block's rename.
const BLOCK_ROLES: [&str; 3] = ["BLOCK_RECORD", "BLOCK", "ENDBLK"];

/// Give each block copied from `src` its block record's extension dictionary, where a dynamic
/// block keeps its parameters (#1614): the dictionary and the kept objects under it are copied
/// under new handles ([`Foreign::adopt_linked_tree`]), the root owned by the copy's record.
///
/// Every handle in them ([`cadcraft_doc::foreign::is_handle_group`]) is pointed at this drawing's
/// counterpart or cleared: an object of any block in `copied`, or of the dictionary of any of
/// them, or one of `others` (objects of the source's model space that were copied too, with their
/// copies' handles), at that object's copy; a record (a copied block's, a layer, a style) at the record of the
/// same role and name here, by [`role_handle`]'s allow-list: a copied block (under its new name),
/// or a named block, layer, linetype, text style or dimension style this drawing has. Anything
/// else is cleared, so nothing keeps a handle of `src`, which would name whatever has that number
/// here. An object two dictionaries own is copied once, and both name that copy.
///
/// The copied block references (among the blocks' objects and `others`) that show a dynamic block
/// with values of their own keep doing so (#4163): each gets a copy of what says so
/// ([`representation`]), and the generated block it shows names the dynamic block again. A
/// reference whose dynamic block is not in this drawing, or is a plain block or one with other
/// parameters here, or whose representation can't be copied whole for it alone, gets none and
/// shows its generated block as it is.
/// Returns how many references were cleared. A block whose record has no dictionary gets none, and
/// loses one kept here under its name for a block that is gone ([`forget_record_xdict`]).
pub(crate) fn adopt_record_xdicts(d: &mut Drawing, src: &Drawing, copied: &[CopiedBlock], others: &BTreeMap<Handle, Handle>) -> usize {
    for b in copied {
        forget_record_xdict(d, &b.to);
    }
    let record = |b: &CopiedBlock| src.foreign.records.get(&(BLOCK_ROLES[0].to_string(), b.from.to_ascii_uppercase()));
    let record_xdict = |b: &CopiedBlock| record(b).and_then(|x| x.xdict);
    // Every copied object's new handle, the trees' included, before any tree is copied: a link
    // from one block's dictionary to another copied block's object follows it whichever block
    // comes first. An object two trees share keeps the handle of its first copy here.
    let mut links: BTreeMap<Handle, Handle> = others.iter().map(|(k, v)| (*k, *v)).collect();
    links.extend(copied.iter().flat_map(|b| b.objects.iter().map(|(k, v)| (*k, *v))));
    // The copied objects with an extension dictionary: some may be references to dynamic blocks.
    // Every copy, as two blocks can hold the same object (an array's source block and its copy with
    // another base point); those `links` names come first.
    let mut extended: Vec<(Handle, Handle)> = others
        .iter()
        .chain(copied.iter().flat_map(|b| &b.objects))
        .filter(|(h, _)| src.foreign.entities.get(h).is_some_and(|x| x.xdict.is_some()))
        .map(|(k, v)| (*k, *v))
        .collect();
    extended.sort_by_key(|(from, to)| links.get(from) != Some(to));
    if extended.is_empty() && !copied.iter().any(|b| record_xdict(b).is_some()) {
        return 0;
    }
    // Built once per drawing: the lookups stay linear in the number of kept objects and records
    // however many blocks are copied (CWE-407).
    let index = src.foreign.object_index();
    let owners = record_owners(&index, src, copied, record_xdict);
    let owns = |b: &CopiedBlock| owners.get(&b.from.to_ascii_uppercase()).is_none_or(|from| *from == b.from);
    let record = |b: &CopiedBlock| record(b).filter(|_| owns(b));
    let xdict = |b: &CopiedBlock| record(b).and_then(|x| x.xdict);
    let renamed: HashMap<String, String> =
        copied.iter().filter(|b| owns(b)).map(|b| (b.from.to_ascii_uppercase(), b.to.to_ascii_uppercase())).collect();
    let mut ours: HashMap<ForeignKey, Handle> = d.foreign.targets.iter().map(|(h, k)| (k.clone(), *h)).collect();
    let names = OwnNames::of(d);
    // Each record's root first, so that a tree that reaches another block's root (an unusual file)
    // names the copy that block's record gets instead of making one of its own.
    let mut roots = Vec::new();
    for b in copied {
        let Some(root) = xdict(b).filter(|r| index.contains_key(r)) else { continue };
        let own = (BLOCK_ROLES[0].to_string(), b.to.to_ascii_uppercase());
        let Some(owner) = role_handle(d, &names, &mut ours, own.clone(), true) else { continue };
        // Two records that name one dictionary share its copy.
        let shared = links.contains_key(&root);
        let copy = *links.entry(root).or_insert_with(|| d.new_handle());
        Arc::make_mut(&mut d.foreign).records.entry(own).or_default().xdict = Some(copy);
        if !shared {
            roots.push(Root { root, copy, owner });
        }
    }
    let shown: Vec<_> =
        extended.into_iter().filter_map(|(from, to)| Some((representation(&src.foreign, |h| index.get(&h).copied(), from)?, to))).collect();
    let named = shown.iter().map(|(rep, _)| rep.definition).chain(copied.iter().filter_map(|b| record(b).and_then(made_from))).collect();
    let usable = usable_definitions(d, src, &renamed, named);
    let mut represented = Vec::new();
    // The reference that got the copy of each representation. The later ones of the same original
    // get copies of that one, so that each changes on its own. `None`: the representation is not
    // copied, as it would share objects a change writes to. It is cut short
    // ([`Foreign::MAX_TREE`]), or has some of the objects (`owned`) of one copied before it.
    let mut first: HashMap<Handle, Option<Handle>> = HashMap::new();
    let mut owned: HashSet<Handle> = HashSet::new();
    let mut again = Vec::new();
    for (rep, to) in shown {
        let Some(here) = dynamic_here(d, &names, &mut ours, &renamed, &usable, rep.definition) else { continue };
        if let Some(holder) = first.get(&rep.root) {
            again.extend(holder.map(|h| (h, to)));
            continue;
        }
        let tree = Foreign::tree_in(&index, rep.root);
        let whole = tree.len() < Foreign::MAX_TREE && !tree.iter().any(|h| owned.contains(h));
        first.insert(rep.root, whole.then_some(to));
        if !whole {
            continue;
        }
        owned.extend(tree);
        links.insert(rep.definition, here);
        represented.push(represent(d, &mut links, &mut roots, rep.root, to));
    }
    for b in copied {
        if let Some(definition) = record(b).and_then(made_from)
            && let Some(here) = dynamic_here(d, &names, &mut ours, &renamed, &usable, definition)
        {
            let own = (BLOCK_ROLES[0].to_string(), b.to.to_ascii_uppercase());
            Arc::make_mut(&mut d.foreign).records.entry(own).or_default().xdata = made_from_xdata(here);
        }
    }
    let trees = trees_under(d, &index, &roots, &mut links);
    // Each linked record once, however many links name it.
    let roles: BTreeMap<Handle, ForeignKey> = trees
        .iter()
        .flat_map(|t| t.objects.iter())
        .filter_map(|h| index.get(h))
        .flat_map(|o| o.tags.iter())
        .filter(|t| is_handle_group(t.code))
        .filter_map(|t| Handle::parse_hex(t.value.trim()))
        .filter(|h| !links.contains_key(h))
        .filter_map(|h| Some((h, src.foreign.targets.get(&h)?.clone())))
        .collect();
    for (h, role) in roles {
        if let Some(here) = counterpart(d, &names, &mut ours, &renamed, role) {
            links.insert(h, here);
        }
    }
    let f = Arc::make_mut(&mut d.foreign);
    let mut cleared = 0;
    for t in trees {
        cleared += f.adopt_linked_tree(&src.foreign, &index, &t.objects, &t.fresh, t.owner, &links);
    }
    for r in represented {
        set_representation(f, r.reference, r.xdict, r.root);
    }
    copy_representations_in(d, &again);
    cleared
}

/// Give copies of this drawing's own block references (`copies`: (original, copy)) what says
/// which dynamic block their originals show and with which values ([`representation`]): without
/// it a copy is a plain reference to the generated block its original shows (#4163). Everything
/// it names outside itself (the dynamic block's record) is in this drawing and stays.
///
/// It walks all the drawing keeps, so a command that makes many copies calls it once for them all
/// (CWE-407).
pub(crate) fn copy_representations(s: &mut Session, copies: &[(Handle, Handle)]) -> Result<()> {
    let kept = &s.doc()?.foreign;
    if copies.iter().any(|(from, _)| kept.entities.get(from).is_some_and(|x| x.xdict.is_some())) {
        copy_representations_in(s.doc_mut()?, copies);
    }
    Ok(())
}

fn copy_representations_in(d: &mut Drawing, copies: &[(Handle, Handle)]) {
    if copies.is_empty() {
        return;
    }
    let kept = d.foreign.clone();
    let index = kept.object_index();
    // Each original's extension dictionary and the objects its representation is made of. Each is
    // looked at once, however many copies it has.
    let representation_of = |from: Handle| {
        let rep = representation(&kept, |h| index.get(&h).copied(), from)?;
        let tree = Foreign::tree_in(&index, rep.root);
        // Cut short, the copy would share the rest with its original and change it: it stays a
        // plain reference instead.
        (tree.len() < Foreign::MAX_TREE).then_some((kept.entities.get(&from)?.xdict?, tree))
    };
    let distinct: BTreeSet<Handle> = copies.iter().map(|(from, _)| *from).collect();
    let originals: BTreeMap<Handle, (Handle, Vec<Handle>)> = distinct.into_iter().filter_map(|from| Some((from, representation_of(from)?))).collect();
    if originals.is_empty() {
        return;
    }
    let used: BTreeSet<Handle> = originals.values().flat_map(|(_, tree)| tree.iter().copied()).collect();
    let taken = Foreign { objects: used.iter().filter_map(|h| index.get(h)).map(|o| ForeignObject::clone(o)).collect(), ..Foreign::default() };
    // Let go before the drawing's kept data changes: held here, all of it would be copied first.
    drop(index);
    drop(kept);
    let index = taken.object_index();
    let mut links: BTreeMap<Handle, Handle> = taken
        .objects
        .iter()
        .flat_map(|o| &o.tags)
        .filter(|t| is_handle_group(t.code))
        .filter_map(|t| Handle::parse_hex(t.value.trim()))
        .map(|h| (h, h))
        .collect();
    for (from, to) in copies {
        let Some((xdict, tree)) = originals.get(from) else { continue };
        let own = d.new_handle();
        let fresh: Vec<Handle> = (0..tree.len() + 2).map(|_| d.new_handle()).collect();
        let Some(root) = fresh.first() else { continue };
        links.extend([(*from, *to), (*xdict, own)]);
        let f = Arc::make_mut(&mut d.foreign);
        f.adopt_linked_tree(&taken, &index, tree, &fresh, own, &links);
        set_representation(f, *to, own, *root);
    }
}

/// A kept object to copy with everything under it: itself, the handle its copy takes, and what
/// owns the copy.
struct Root {
    root: Handle,
    copy: Handle,
    owner: Handle,
}

/// What a [`Root`] brings along: the objects, the root first, and the handles their copies take
/// (two more follow, as [`Foreign::adopt_linked_tree`] asks).
struct Tree {
    owner: Handle,
    objects: Vec<Handle>,
    fresh: Vec<Handle>,
}

/// A copied reference and the handles of what makes it a dynamic block's: its extension
/// dictionary and the representation in it.
struct Represented {
    reference: Handle,
    xdict: Handle,
    root: Handle,
}

/// Plan the copy of representation `root` for the copied reference `reference`.
fn represent(d: &mut Drawing, links: &mut BTreeMap<Handle, Handle>, roots: &mut Vec<Root>, root: Handle, reference: Handle) -> Represented {
    let xdict = d.new_handle();
    let shared = links.contains_key(&root);
    let copy = *links.entry(root).or_insert_with(|| d.new_handle());
    if !shared {
        roots.push(Root { root, copy, owner: xdict });
    }
    Represented { reference, xdict, root: copy }
}

/// The trees under `roots`, whose objects' new handles `links` gets.
fn trees_under(d: &mut Drawing, index: &BTreeMap<Handle, &ForeignObject>, roots: &[Root], links: &mut BTreeMap<Handle, Handle>) -> Vec<Tree> {
    let mut trees = Vec::new();
    for r in roots {
        // The root, then what no earlier tree took: an object two dictionaries own (the format
        // allows one owner) is copied once, and the later dictionary's entry follows `links` to it.
        let mut objects = Foreign::tree_in(index, r.root);
        objects.retain(|h| *h == r.root || !links.contains_key(h));
        let fresh: Vec<Handle> = std::iter::once(r.copy).chain((1..objects.len() + 2).map(|_| d.new_handle())).collect();
        for (h, f) in objects.iter().zip(&fresh) {
            links.entry(*h).or_insert(*f);
        }
        trees.push(Tree { owner: r.owner, objects, fresh });
    }
    trees
}

/// The kept data has one record for names that differ only in case. For each name of a block of
/// `copied` that `src` has in several spellings, the block of `src` the record is taken for: the one
/// whose objects its dictionary links to, else the first in `copied`.
fn record_owners<'a>(
    index: &BTreeMap<Handle, &ForeignObject>,
    src: &'a Drawing,
    copied: &'a [CopiedBlock],
    record: impl Fn(&CopiedBlock) -> Option<Handle>,
) -> HashMap<String, &'a str> {
    let mut first: HashMap<String, &CopiedBlock> = HashMap::new();
    for b in copied.iter().filter(|b| record(b).is_some()) {
        first.entry(b.from.to_ascii_uppercase()).or_insert(b);
    }
    let mut spellings: HashMap<String, Vec<&'a str>> = HashMap::new();
    for name in src.blocks.keys() {
        let upper = name.to_ascii_uppercase();
        if first.contains_key(&upper) {
            spellings.entry(upper).or_default().push(name);
        }
    }
    let mut owners = HashMap::new();
    for (upper, names) in spellings.into_iter().filter(|(_, names)| names.len() > 1) {
        let Some(b) = first.get(&upper) else { continue };
        let tree = record(b).filter(|r| index.contains_key(r)).map(|r| Foreign::tree_in(index, r)).unwrap_or_default();
        let links = tree.iter().filter_map(|h| index.get(h)).flat_map(|o| o.tags.iter()).filter(|t| is_handle_group(t.code));
        let links: HashSet<Handle> = links.filter_map(|t| Handle::parse_hex(t.value.trim())).collect();
        let linked = names.into_iter().find(|n| src.blocks.get(*n).is_some_and(|b| b.entities.iter().any(|e| links.contains(&e.handle))));
        owners.insert(upper, linked.unwrap_or(&b.from));
    }
    owners
}

/// Take the extension dictionary from the kept record of block `name`, whose definition is new.
/// PURGE removes a block and leaves its kept record, so without this a later block of that name
/// would take over the old block's dictionary.
pub(crate) fn forget_record_xdict(d: &mut Drawing, name: &str) {
    let key = (BLOCK_ROLES[0].to_string(), name.to_ascii_uppercase());
    if d.foreign.records.get(&key).is_some_and(|x| x.xdict.is_some())
        && let Some(x) = Arc::make_mut(&mut d.foreign).records.get_mut(&key)
    {
        x.xdict = None;
    }
}

/// The names (upper case) [`role_handle`] looks links up in, gathered once so that each link costs
/// a lookup and not a walk of the table (CWE-407).
struct OwnNames {
    blocks: HashSet<String>,
    layers: HashSet<String>,
    linetypes: HashSet<String>,
    text_styles: HashSet<String>,
    dim_styles: HashSet<String>,
}

impl OwnNames {
    fn of(d: &Drawing) -> Self {
        let upper = |it: &mut dyn Iterator<Item = &String>| it.map(|n| n.to_ascii_uppercase()).collect::<HashSet<String>>();
        OwnNames {
            blocks: upper(&mut d.blocks.keys()),
            layers: upper(&mut d.layers.iter().map(|l| &l.name)),
            linetypes: upper(&mut d.linetypes.iter().map(|l| &l.name)),
            text_styles: upper(&mut d.text_styles.iter().map(|t| &t.name)),
            dim_styles: upper(&mut d.dim_styles.iter().map(|t| &t.name)),
        }
    }
}

/// Point a copied block's array parameters at the renamed blocks: the source
/// (needed for ARRAYEDIT reset even when every item is a replacement, where no
/// surviving item names it) and any replaced items' blocks.
pub(crate) fn remap_array_refs(b: &mut cadcraft_doc::Block, renames: &Renames) {
    if let Some(array) = &mut b.array {
        if let Some(n) = renames.get(&array.source) {
            array.source = n.clone();
        }
        for item in &mut array.replaced {
            if let Some(n) = renames.get(&item.block) {
                item.block = n.clone();
            }
        }
    }
}

/// Point the blocks object `e` names (`purge::object_blocks`) at their renamed blocks.
pub(crate) fn rename_object_blocks(e: &mut Entity, renames: &Renames) {
    let rename = |name: &mut String| {
        if let Some(n) = renames.get(name) {
            name.clone_from(n);
        }
    };
    match &mut e.kind {
        EntityKind::Insert(i) => rename(&mut i.block),
        EntityKind::Dimension(dm) => {
            dm.block.iter_mut().for_each(rename);
            rename_override_arrows(&mut dm.overrides, renames);
        }
        EntityKind::Leader(l) => rename_override_arrows(&mut l.overrides, renames),
        EntityKind::MLeader(m) => m.block.iter_mut().for_each(|b| rename(&mut b.block)),
        EntityKind::Unknown(u) => {
            if let Some(n) = u.dimension_block().and_then(|b| renames.get(b)) {
                u.set_dimension_block(n);
            }
        }
        _ => {}
    }
}

/// Point the arrowhead blocks a dimension's or a leader's `overrides` name at their renamed
/// blocks. Only a block that was renamed changes the value: a number naming a block that kept
/// its name stays as it was given.
fn rename_override_arrows(overrides: &mut serde_json::Map<String, serde_json::Value>, renames: &Renames) {
    for (key, value) in overrides.iter_mut() {
        if crate::cmd::blocks::purge::is_arrow_override(key)
            && let Some(b) = crate::cmd::blocks::purge::override_name(value)
            && let Some(n) = renames.get(&b).filter(|n| **n != b)
        {
            *value = serde_json::json!(n);
        }
    }
}

/// The handle this drawing names the counterpart of a source record by ([`role_handle`]), given the
/// record's role there: a copied block's under the name it has here (`renamed`, upper case).
fn counterpart(
    d: &mut Drawing,
    names: &OwnNames,
    ours: &mut HashMap<ForeignKey, Handle>,
    renamed: &HashMap<String, String>,
    (kind, name): ForeignKey,
) -> Option<Handle> {
    let (name, copy) = match renamed.get(&name) {
        Some(to) if BLOCK_ROLES.contains(&kind.as_str()) => (to.clone(), true),
        _ => (name, false),
    };
    role_handle(d, names, ours, (kind, name), copy)
}

/// Those of `definitions` (records of `src`'s dynamic blocks) a copied reference can be a state of
/// here, with their roles: a block copied from `src`, or this drawing's own of that name when it is
/// dynamic too and has the same parameters. Under others the reference's values would mean
/// something else, and its next change would redraw it from them.
fn usable_definitions(d: &Drawing, src: &Drawing, renamed: &HashMap<String, String>, definitions: BTreeSet<Handle>) -> HashMap<Handle, ForeignKey> {
    let block = |h: &Handle| src.foreign.targets.get(h).filter(|r| r.0 == BLOCK_ROLES[0]);
    // Every kept object is indexed once, and only when a block of this drawing has to be compared.
    let indexes = OnceCell::new();
    definitions
        .into_iter()
        .filter_map(|h| {
            let role = block(&h)?;
            let usable = renamed.contains_key(&role.1) || {
                let (a, b) = indexes.get_or_init(|| (ObjectIndex::new(src), ObjectIndex::new(d)));
                same_parameters(&dynamic_block_in(src, a, &role.1)?, &dynamic_block_in(d, b, &role.1)?)
            };
            usable.then(|| (h, role.clone()))
        })
        .collect()
}

/// The handle this drawing names `src`'s dynamic block by, whose record is `definition` there, when
/// it is one of the [`usable_definitions`] and has its dictionary here.
fn dynamic_here(
    d: &mut Drawing,
    names: &OwnNames,
    ours: &mut HashMap<ForeignKey, Handle>,
    renamed: &HashMap<String, String>,
    usable: &HashMap<Handle, ForeignKey>,
    definition: Handle,
) -> Option<Handle> {
    let role = usable.get(&definition)?;
    let here = (role.0.clone(), renamed.get(&role.1).unwrap_or(&role.1).clone());
    d.foreign.records.get(&here)?.xdict?;
    counterpart(d, names, ours, renamed, role.clone())
}

/// The handle this drawing's kept data names the record `role` by (the one it has, else a new
/// one), for the kinds whose name means the same record in both drawings, else `None`, so a link
/// to it is cleared and counted. `copy`: the role is a block this copy made (it may have a
/// generated name). The allow-list:
/// - a block this copy made, or a named block this drawing has (a block name is the block, as for
///   INSERT); not a generated `*…` block or a space, whose name is no identity across drawings;
/// - a layer, linetype, text style or dimension style this drawing has (merged by name, the
///   drawing's own winning).
///
/// Everything else is not: a key that holds a handle of the source (an attribute), a group, a
/// layout, the named-object dictionary's entries, and any kind not listed here.
fn role_handle(d: &mut Drawing, names: &OwnNames, ours: &mut HashMap<ForeignKey, Handle>, role: ForeignKey, copy: bool) -> Option<Handle> {
    let upper = role.1.to_ascii_uppercase();
    let allowed = match role.0.as_str() {
        k if BLOCK_ROLES.contains(&k) => (copy || !upper.starts_with('*')) && names.blocks.contains(&upper),
        "LAYER" => names.layers.contains(&upper),
        "LTYPE" => names.linetypes.contains(&upper),
        "STYLE" => names.text_styles.contains(&upper),
        "DIMSTYLE" => names.dim_styles.contains(&upper),
        _ => false,
    };
    if !allowed {
        return None;
    }
    if let Some(h) = ours.get(&role) {
        return Some(*h);
    }
    let h = d.new_handle();
    Arc::make_mut(&mut d.foreign).targets.insert(h, role.clone());
    ours.insert(role, h);
    Some(h)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cadcraft_doc::{Block, Layer};

    use super::*;

    #[test]
    fn merge_keeps_ours_and_adds_the_rest_without_regard_to_case() {
        let mut ours = vec![Layer::new("Walls")];
        let theirs = vec![Layer::new("WALLS"), Layer::new("Doors"), Layer::new("doors")];
        assert_eq!(merge_named(&mut ours, &theirs, |l| &l.name), 1);
        assert_eq!(ours.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Walls", "Doors"]);
    }

    /// Many colliding anonymous blocks get consecutive names in one pass, not a rescan each.
    #[test]
    fn anonymous_collisions_take_consecutive_numbers() {
        let mut d = Drawing::new_imperial();
        let mut src = Drawing::new_imperial();
        for i in 1..=5000 {
            let mut b = Block::new(&format!("*U{i}"));
            b.anonymous = true;
            d.blocks.insert(b.name.clone(), Arc::new(b.clone()));
            src.blocks.insert(b.name.clone(), Arc::new(b));
        }
        let started = std::time::Instant::now();
        let renames = block_renames(&d, &src, None);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(renames.len(), 5000);
        assert_eq!(renames.get("*U1").map(String::as_str), Some("*U5001"));
        let distinct: HashSet<&String> = renames.values().collect();
        assert_eq!(distinct.len(), 5000);
        // Every new name is the next free number: nothing below 5001 is free, nothing above 10000 is needed.
        assert!(renames.values().all(|n| n.strip_prefix("*U").and_then(|i| i.parse::<u32>().ok()).is_some_and(|i| (5001..=10000).contains(&i))));
    }

    /// An ordinary incoming block whose name a destination layout holds is
    /// renamed like an anonymous one, not kept under the layout's name.
    #[test]
    fn blocks_colliding_with_layout_names_are_renamed() {
        let mut d = Drawing::new_imperial();
        let mut second = cadcraft_doc::Layout::new("Second", 2);
        second.block_name = Some("*D1".into());
        d.layouts.push(second);
        let mut src = Drawing::new_imperial();
        src.blocks.insert("*D1".into(), Arc::new(Block::new("*D1")));
        let renames = block_renames(&d, &src, None);
        assert_eq!(renames.get("*D1").map(String::as_str), Some("*D2"));
    }

    /// A renamed ordinary block's destination must not swallow a later source
    /// block's own name: with `B` layout-held and source blocks `B` and `B1`,
    /// `B` renames clear of `B1` and the original `B1` keeps its name.
    #[test]
    fn generated_destinations_avoid_unprocessed_source_names() {
        let mut d = Drawing::new_imperial();
        let mut second = cadcraft_doc::Layout::new("Second", 2);
        second.block_name = Some("B".into());
        d.layouts.push(second);
        let mut src = Drawing::new_imperial();
        src.blocks.insert("B".into(), Arc::new(Block::new("B")));
        src.blocks.insert("B1".into(), Arc::new(Block::new("B1")));
        let renames = block_renames(&d, &src, None);
        assert_eq!(renames.get("B").map(String::as_str), Some("B2"), "B renames clear of the source's own B1");
        assert_eq!(renames.get("B1").map(String::as_str), Some("B1"), "the original B1 keeps its name");
    }

    /// A second spelling gets a name free here and in the source, whatever the case, keeping the
    /// digits it has; a name this drawing has stays this drawing's block for both spellings.
    #[test]
    fn a_second_spelling_gets_a_free_name_unless_the_name_is_ours() {
        let named = |names: &[&str]| {
            let mut d = Drawing::new_imperial();
            d.blocks.extend(names.iter().map(|n| (n.to_string(), Arc::new(Block::new(n)))));
            d
        };
        let src = named(&["M8", "m8", "TAG", "Tag", "tag", "TAG_2", "Ours", "ours"]);
        let d = named(&["OURS", "TaG_3"]);
        let renames = Renames::new(block_renames(&d, &src, None));
        assert!(["M8", "TAG", "TAG_2"].iter().all(|n| renames.exact[*n] == *n));
        assert!(!renames.exact.contains_key("Ours") && !renames.exact.contains_key("ours"));
        let given = ["m8", "Tag", "tag"].map(|n| renames.exact[n].as_str());
        assert!(given.iter().zip(["m8", "Tag", "tag"]).all(|(to, from)| to.starts_with(from)), "{given:?}");
        let mut all: HashSet<String> =
            d.blocks.keys().chain(["M8", "TAG", "TAG_2"].map(String::from).iter()).map(|n| n.to_ascii_uppercase()).collect();
        assert!(given.iter().all(|n| all.insert(n.to_ascii_uppercase())), "{given:?}");
    }

    /// Names that are only referenced, however many of the numbers they use up, never cost a
    /// needed block its definition.
    #[test]
    fn a_second_spelling_is_named_past_a_million_referenced_numbers() {
        use cadcraft_doc::{ArrayKind, ArrayParams, RectArray, ReplacedItem};

        let replaced = (2..=1_000_000).map(|i| ReplacedItem { i, j: 0, level: 0, block: format!("TAG_{i}") }).collect();
        let kind = ArrayKind::Rect(RectArray { cols: 1, rows: 1, col_spacing: 1.0, row_spacing: 1.0, axis_angle: 0.0, row_elevation: 0.0 });
        let mut array = Block::new("*U1");
        array.array = Some(ArrayParams { source: "TAG".into(), kind, levels: 1, level_spacing: 0.0, replaced, editing: None });
        let mut d = Drawing::new_imperial();
        d.blocks.insert(array.name.clone(), Arc::new(array));
        let mut src = Drawing::new_imperial();
        for name in ["TAG", "tag"] {
            src.blocks.insert(name.into(), Arc::new(Block::new(name)));
        }
        let renames = block_renames(&d, &src, None);
        let to = renames.get("tag").expect("the second spelling still gets a name");
        assert_ne!(to.to_ascii_uppercase(), "TAG");
        assert!(!reserved_names(&d, &src, &[]).contains(&to.to_ascii_uppercase()), "{to} is referenced");
    }

    /// A generated-name block from the other file colliding with ours is renamed
    /// like an anonymous block, not silently dropped onto our definition.
    #[test]
    fn generated_name_collisions_are_renamed_like_anonymous_blocks() {
        let mut d = Drawing::new_imperial();
        let mut src = Drawing::new_imperial();
        d.blocks.insert("$TD_AUDIT_GENERATED_(1F3)".into(), Arc::new(Block::new("$TD_AUDIT_GENERATED_(1F3)")));
        src.blocks.insert("$TD_AUDIT_GENERATED_(1F3)".into(), Arc::new(Block::new("$TD_AUDIT_GENERATED_(1F3)")));
        let renames = block_renames(&d, &src, None);
        let renamed = renames.get("$TD_AUDIT_GENERATED_(1F3)").expect("the colliding generated block is renamed");
        assert_ne!(renamed, "$TD_AUDIT_GENERATED_(1F3)");
        assert!(renamed.starts_with("$TD_AUDIT_GENERATED_("), "renamed to {renamed}");
    }

    /// A generated destination for a name already at the 255-byte block-name
    /// limit truncates the prefix so the numeric suffix still fits.
    #[test]
    fn generated_destinations_fit_the_block_name_limit() {
        let long = "A".repeat(255);
        let mut d = Drawing::new_imperial();
        d.blocks.insert(long.clone(), Arc::new(Block::new(&long)));
        let mut src = Drawing::new_imperial();
        let mut b = Block::new(&long);
        b.anonymous = true;
        src.blocks.insert(long.clone(), Arc::new(b));
        let renames = block_renames(&d, &src, None);
        let to = renames.get(&long).expect("the colliding block is renamed");
        assert!(to.len() <= 255, "destination fits the limit: {} bytes", to.len());
        assert_ne!(to, &long);
    }

    /// A free name is not the one an earlier xref had, whose blocks and layers are still here: an
    /// xref that got it would take them for its own.
    #[test]
    fn a_free_name_leaves_the_symbols_of_another_xref_alone() {
        let mut d = Drawing::new_imperial();
        d.blocks.insert("site_2|Door".into(), Arc::new(Block::new("site_2|Door")));
        d.layers.push(Layer::new("SITE_3|WALLS"));
        let mut src = Drawing::new_imperial();
        for name in ["SITE", "site"] {
            src.blocks.insert(name.into(), Arc::new(Block::new(name)));
        }
        let renames = block_renames(&d, &src, None);
        assert_eq!(renames["SITE"], "SITE");
        assert!(!["site", "site_2", "site_3"].contains(&renames["site"].to_ascii_lowercase().as_str()), "{renames:?}");
    }

    /// Rename lookups resolve a differently-cased reference to the renamed
    /// definition (DXF names are case-insensitive; spellings survive reading).
    #[test]
    fn renames_resolve_case_insensitively() {
        let mut m = BTreeMap::new();
        m.insert("B".to_string(), "B1".to_string());
        let r = Renames::new(m);
        assert_eq!(r.get("B").map(String::as_str), Some("B1"));
        assert_eq!(r.get("b").map(String::as_str), Some("B1"));
        assert_eq!(r.get("C"), None);
    }

    /// Copied dimension styles follow block renames in their arrow fields;
    /// styles the destination already had keep naming its own blocks.
    #[test]
    fn style_arrows_follow_renames_except_own_styles() {
        let mut d = Drawing::new_imperial();
        d.dim_styles.first_mut().unwrap().arrow_block = "B".into();
        let mut copied = d.dim_styles.first().unwrap().clone();
        copied.name = "Copied".into();
        copied.arrow_block = "B".into();
        copied.arrow_block1 = "b".into();
        d.dim_styles.push(copied);
        let own: BTreeSet<String> = d.dim_styles.iter().take(1).map(|s| s.name.to_ascii_lowercase()).collect();
        let mut m = BTreeMap::new();
        m.insert("B".to_string(), "B1".to_string());
        let r = Renames::new(m);
        rename_style_arrows(&mut d, &own, &r);
        assert_eq!(d.dim_styles.len(), 2);
        assert_eq!(d.dim_styles[0].arrow_block, "B", "own style untouched");
        assert_eq!(d.dim_styles[1].arrow_block, "B1", "copied style follows the rename");
        assert_eq!(d.dim_styles[1].arrow_block1, "B1", "differently-cased reference follows too");
    }

    /// Only arrow overrides naming renamed blocks change; other values stay.
    #[test]
    fn override_arrows_follow_renames() {
        use serde_json::json;
        let mut m = BTreeMap::new();
        m.insert("B".to_string(), "B1".to_string());
        let r = Renames::new(m);
        let mut o = serde_json::Map::new();
        o.insert("arrowBlock1".to_string(), json!("B"));
        o.insert("arrowBlock2".to_string(), json!("b"));
        o.insert("dimtxsty".to_string(), json!("Standard"));
        rename_override_arrows(&mut o, &r);
        assert_eq!(o["arrowBlock1"], json!("B1"));
        assert_eq!(o["arrowBlock2"], json!("B1"));
        assert_eq!(o["dimtxsty"], json!("Standard"));
    }

    /// One block's dictionary naming another copied block's entity, and an object naming the
    /// dictionary of another copied block, follow those copies instead of being cleared.
    #[test]
    fn links_between_copied_blocks_follow_the_copies() {
        use cadcraft_doc::RawTag;
        use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
        let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
        let obj = |h: u64, kind: &str, tags: Vec<RawTag>| ForeignObject { handle: Handle(h), kind: kind.into(), tags };
        let mut src = Drawing::new_metric();
        let mut d = Drawing::new_metric();
        for name in ["A", "B"] {
            src.blocks.insert(name.into(), Arc::new(Block::new(name)));
            d.blocks.insert(name.into(), Arc::new(Block::new(name)));
        }
        let f = Arc::make_mut(&mut src.foreign);
        for (name, root) in [("A", 0x60), ("B", 0x70)] {
            f.records.insert(("BLOCK_RECORD".into(), name.into()), ForeignExtra { xdict: Some(Handle(root)), ..ForeignExtra::default() });
        }
        // A's record names B's entity 0x200; B's names A's dictionary 0x60 and A's entity 0x100.
        f.objects.push(obj(0x60, "DICTIONARY", vec![tag(5, "60"), tag(3, "X"), tag(360, "61")]));
        f.objects.push(obj(0x61, "XRECORD", vec![tag(5, "61"), tag(330, "60"), tag(340, "200")]));
        f.objects.push(obj(0x70, "DICTIONARY", vec![tag(5, "70"), tag(3, "Y"), tag(360, "71")]));
        f.objects.push(obj(0x71, "XRECORD", vec![tag(5, "71"), tag(330, "70"), tag(340, "60"), tag(1005, "100")]));
        let copied = [
            CopiedBlock { from: "A".into(), to: "A".into(), objects: BTreeMap::from([(Handle(0x100), Handle(0x9100))]) },
            CopiedBlock { from: "B".into(), to: "B".into(), objects: BTreeMap::from([(Handle(0x200), Handle(0x9200))]) },
        ];
        assert_eq!(adopt_record_xdicts(&mut d, &src, &copied, &BTreeMap::new()), 0, "nothing is cleared: everything named was copied");
        let root = |name: &str| d.foreign.records.get(&("BLOCK_RECORD".to_string(), name.to_string())).and_then(|x| x.xdict);
        let (Some(a), Some(_)) = (root("A"), root("B")) else { panic!("both records get a dictionary") };
        // The values of group `code` in the record under the copied dictionary entry `entry`.
        let values = |entry: &str, code: i32| -> Vec<String> {
            let by = |h: Option<Handle>| d.foreign.objects.iter().find(|o| Some(o.handle) == h);
            let dict = d.foreign.objects.iter().find(|o| o.tags.iter().any(|t| t.code == 3 && t.value == entry));
            let child = dict.and_then(|o| o.tags.iter().find(|t| t.code == 360)).and_then(|t| Handle::parse_hex(&t.value));
            by(child).map(|o| o.tags.iter().filter(|t| t.code == code).map(|t| t.value.clone()).collect()).unwrap_or_default()
        };
        assert_eq!(values("X", 340), [Handle(0x9200).hex()], "A's record names the copy of B's entity");
        assert_eq!(values("Y", 340), [a.hex()], "B's record names the copy of A's dictionary");
        assert_eq!(values("Y", 1005), [Handle(0x9100).hex()], "and the copy of A's entity");
    }

    /// An object both dictionaries own is copied once, owned as in the source, and both
    /// dictionaries name that one copy.
    #[test]
    fn an_object_two_dictionaries_own_is_copied_once() {
        use cadcraft_doc::RawTag;
        use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
        let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
        let obj = |h: u64, kind: &str, tags: Vec<RawTag>| ForeignObject { handle: Handle(h), kind: kind.into(), tags };
        let mut src = Drawing::new_metric();
        let mut d = Drawing::new_metric();
        for name in ["A", "B"] {
            src.blocks.insert(name.into(), Arc::new(Block::new(name)));
            d.blocks.insert(name.into(), Arc::new(Block::new(name)));
        }
        let f = Arc::make_mut(&mut src.foreign);
        for (name, root) in [("A", 0x60), ("B", 0x70)] {
            f.records.insert(("BLOCK_RECORD".into(), name.into()), ForeignExtra { xdict: Some(Handle(root)), ..ForeignExtra::default() });
        }
        f.objects.push(obj(0x60, "DICTIONARY", vec![tag(5, "60"), tag(3, "S"), tag(360, "80")]));
        f.objects.push(obj(0x70, "DICTIONARY", vec![tag(5, "70"), tag(3, "S"), tag(360, "80")]));
        f.objects.push(obj(0x80, "XRECORD", vec![tag(5, "80"), tag(330, "60"), tag(1, "shared")]));
        let copied = [
            CopiedBlock { from: "A".into(), to: "A".into(), objects: BTreeMap::new() },
            CopiedBlock { from: "B".into(), to: "B".into(), objects: BTreeMap::new() },
        ];
        assert_eq!(adopt_record_xdicts(&mut d, &src, &copied, &BTreeMap::new()), 0);
        let shared: Vec<&ForeignObject> = d.foreign.objects.iter().filter(|o| o.kind == "XRECORD").collect();
        assert_eq!(shared.len(), 1, "one copy");
        let copy = shared[0].handle.hex();
        let entry = |root: Option<Handle>| {
            let dict = d.foreign.objects.iter().find(|o| Some(o.handle) == root);
            dict.and_then(|o| o.tags.iter().find(|t| t.code == 360)).map(|t| t.value.clone())
        };
        let root = |name: &str| d.foreign.records.get(&("BLOCK_RECORD".to_string(), name.to_string())).and_then(|x| x.xdict);
        assert_eq!(entry(root("A")), Some(copy.clone()), "A's dictionary names the copy");
        assert_eq!(entry(root("B")), Some(copy), "and so does B's");
        let owner = shared[0].tags.iter().find(|t| t.code == 330).map(|t| t.value.clone());
        assert_eq!(owner, root("A").map(Handle::hex), "owned by A's dictionary, as in the source");
    }

    /// A block's dictionary that another block's dictionary also owns is copied once, whichever
    /// block comes first: the record and the other dictionary's entry name the same copy.
    #[test]
    fn a_dictionary_root_another_dictionary_owns_is_copied_once() {
        use cadcraft_doc::RawTag;
        use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
        let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
        let obj = |h: u64, kind: &str, tags: Vec<RawTag>| ForeignObject { handle: Handle(h), kind: kind.into(), tags };
        for order in [["A", "B"], ["B", "A"]] {
            let mut src = Drawing::new_metric();
            let mut d = Drawing::new_metric();
            let f = Arc::make_mut(&mut src.foreign);
            for (name, root) in [("A", 0x60), ("B", 0x70)] {
                f.records.insert(("BLOCK_RECORD".into(), name.into()), ForeignExtra { xdict: Some(Handle(root)), ..ForeignExtra::default() });
                d.blocks.insert(name.into(), Arc::new(Block::new(name)));
            }
            f.objects.push(obj(0x60, "DICTIONARY", vec![tag(5, "60"), tag(3, "X"), tag(360, "70")]));
            f.objects.push(obj(0x70, "DICTIONARY", vec![tag(5, "70"), tag(3, "Y"), tag(360, "71")]));
            f.objects.push(obj(0x71, "XRECORD", vec![tag(5, "71"), tag(330, "70"), tag(1, "data")]));
            let copied = order.map(|n| CopiedBlock { from: n.into(), to: n.into(), objects: BTreeMap::new() });
            assert_eq!(adopt_record_xdicts(&mut d, &src, &copied, &BTreeMap::new()), 0);
            assert_eq!(d.foreign.objects.len(), 3, "{order:?}: each object once");
            let root = |name: &str| d.foreign.records.get(&("BLOCK_RECORD".to_string(), name.to_string())).and_then(|x| x.xdict);
            let value = |h: Option<Handle>, code: i32| {
                let o = d.foreign.objects.iter().find(|o| Some(o.handle) == h);
                o.and_then(|o| o.tags.iter().find(|t| t.code == code)).and_then(|t| Handle::parse_hex(&t.value))
            };
            let b = root("B");
            assert!(b.is_some() && value(root("A"), 360) == b, "{order:?}: A's entry and B's record name one copy");
            assert_eq!(value(value(b, 360), 330), b, "{order:?}: and it owns B's data");
        }
    }

    /// What a copied dictionary's link to the source record (`kind`, `name`) becomes here, where
    /// this drawing's own kept data names the same key at 0x900, and how many links were cleared.
    fn link_to(d: &mut Drawing, kind: &str, name: &str) -> (String, usize) {
        use cadcraft_doc::RawTag;
        use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
        let tag = |code: i32, value: &str| RawTag { code, value: value.into() };
        let mut src = Drawing::new_metric();
        src.blocks.insert("A".into(), Arc::new(Block::new("A")));
        d.blocks.insert("A".into(), Arc::new(Block::new("A")));
        let f = Arc::make_mut(&mut src.foreign);
        f.records.insert(("BLOCK_RECORD".into(), "A".into()), ForeignExtra { xdict: Some(Handle(0x60)), ..ForeignExtra::default() });
        f.objects.push(ForeignObject { handle: Handle(0x60), kind: "DICTIONARY".into(), tags: vec![tag(5, "60"), tag(3, "X"), tag(360, "61")] });
        f.objects.push(ForeignObject { handle: Handle(0x61), kind: "XRECORD".into(), tags: vec![tag(5, "61"), tag(330, "60"), tag(340, "50")] });
        f.targets.insert(Handle(0x50), (kind.into(), name.into()));
        Arc::make_mut(&mut d.foreign).targets.insert(Handle(0x900), (kind.into(), name.into()));
        let copied = [CopiedBlock { from: "A".into(), to: "A".into(), objects: BTreeMap::new() }];
        let cleared = adopt_record_xdicts(d, &src, &copied, &BTreeMap::new());
        let link = d.foreign.objects.iter().find(|o| o.kind == "XRECORD").and_then(|o| o.tags.iter().find(|t| t.code == 340));
        (link.map(|t| t.value.clone()).unwrap_or_default(), cleared)
    }

    fn cleared(kind: &str, name: &str) {
        let (link, count) = link_to(&mut Drawing::new_metric(), kind, name);
        assert_eq!((link.as_str(), count), ("0", 1), "{kind} {name}: cleared and counted, not bound to this drawing's own");
    }

    fn bound(d: &mut Drawing, kind: &str, name: &str) {
        let (link, count) = link_to(d, kind, name);
        assert_eq!((link.as_str(), count), ("900", 0), "{kind} {name}: bound to this drawing's own");
    }

    /// An attribute's key holds its INSERT's handle in the source: here it would name the
    /// attribute of whatever INSERT has that number.
    #[test]
    fn a_link_to_an_attribute_is_cleared() {
        cleared("ATTRIB", "500/TAG/0");
    }

    #[test]
    fn a_link_to_an_anonymous_group_is_cleared() {
        cleared("NOD/ACAD_GROUP", "*A1");
    }

    #[test]
    fn a_link_to_a_paper_space_is_cleared() {
        cleared("BLOCK_RECORD", "*PAPER_SPACE0");
    }

    #[test]
    fn a_link_to_a_layout_is_cleared() {
        cleared("NOD/ACAD_LAYOUT", "LAYOUT1");
    }

    #[test]
    fn a_link_to_a_kind_not_on_the_allow_list_is_cleared() {
        cleared("SOMETHING_NEW", "X");
    }

    /// A generated block this drawing also has a block of that name for is not the source's.
    #[test]
    fn a_link_to_a_generated_block_not_copied_is_cleared() {
        let mut d = Drawing::new_metric();
        d.blocks.insert("*U1".into(), Arc::new(Block::new("*U1")));
        let (link, count) = link_to(&mut d, "BLOCK_RECORD", "*U1");
        assert_eq!((link.as_str(), count), ("0", 1));
    }

    #[test]
    fn a_link_to_a_named_block_binds_to_this_drawings_own() {
        let mut d = Drawing::new_metric();
        d.blocks.insert("OTHER".into(), Arc::new(Block::new("OTHER")));
        bound(&mut d, "BLOCK_RECORD", "OTHER");
    }

    #[test]
    fn a_link_to_a_layer_binds_to_this_drawings_own() {
        let mut d = Drawing::new_metric();
        d.layers.push(Layer::new("WALLS"));
        bound(&mut d, "LAYER", "WALLS");
    }

    #[test]
    fn a_link_to_a_linetype_binds_to_this_drawings_own() {
        let mut d = Drawing::new_metric();
        let mut lt = d.linetypes.first().cloned().expect("a new drawing has linetypes");
        lt.name = "DASHED2".into();
        d.linetypes.push(lt);
        bound(&mut d, "LTYPE", "DASHED2");
    }

    #[test]
    fn a_link_to_a_text_style_binds_to_this_drawings_own() {
        let mut d = Drawing::new_metric();
        d.text_styles.push(cadcraft_doc::TextStyle { name: "TS1".into(), ..Default::default() });
        bound(&mut d, "STYLE", "TS1");
    }

    /// Dimension styles merge by name like text styles (the drawing's own wins), so a link names
    /// the same style either way.
    #[test]
    fn a_link_to_a_dimension_style_binds_to_this_drawings_own() {
        let mut d = Drawing::new_metric();
        d.dim_styles.push(cadcraft_doc::DimStyle { name: "DS1".into(), ..Default::default() });
        bound(&mut d, "DIMSTYLE", "DS1");
    }

    /// An allowed kind this drawing lacks has nothing to bind to.
    #[test]
    fn a_link_to_a_layer_this_drawing_lacks_is_cleared() {
        cleared("LAYER", "NOWHERE");
    }
}
