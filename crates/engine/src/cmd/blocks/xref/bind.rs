//! Binding external references: XREF Bind makes a loaded xref part of the host drawing (a normal
//! block), XBIND copies single dependent symbols into it.
//!
//! A dependent symbol `xref|name` becomes `xref$0$name` (the first free number; XBIND uses an
//! equal definition it meets before that) when bound, or plain `name` with XREF Bind's Insert type
//! (a host symbol of that name is then used instead). Block reuse tries the exact name first,
//! then the first case-insensitive match in name order. Unnamed blocks such as `*U1`, blocks
//! named like an attached xref and blocks whose namesake would make a block insert itself get
//! free names on collision. Unnamed block numbering skips names reserved by the same Insert bind.
//! Names of nested xrefs (`xref|nested|name`) bind with every `|` written `$0$`.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::foreign::Foreign;
use cadcraft_doc::{Block, Drawing, Entity, EntityKind, EntityStore, Handle, MAX_BLOCK_DEPTH, Named, NamedList, TextStyle, XrefStatus};
use serde::Serialize;
use serde_json::Value;

use super::load::{Sym, dim_style_linetypes, has_prefix, rename_refs};
use crate::cmd::{bad, blocks::roomtag};

/// The xref a dependent name belongs to and the rest of the name (`xref|rest`).
fn split(name: &str) -> Option<(&str, &str)> {
    name.split_once('|').filter(|(k, r)| !k.is_empty() && !r.is_empty())
}

/// What bound objects name instead of a linetype the xref's file names but doesn't define: they draw
/// the same, and `xref|name` would find a linetype of another xref attached under that name later.
const UNDEFINED_LINETYPE: &str = "Continuous";

/// Whether table `sym` of `d` has a symbol called `name`.
fn taken(d: &Drawing, sym: Sym, name: &str) -> bool {
    taken_with(d, sym, name, None)
}

/// [`taken`], answering for blocks from `blocks` (the upper-cased names of `d`'s blocks, kept
/// current by the caller) when given: a lookup that misses scans every block, which a bind
/// naming thousands of blocks would repeat for each.
fn taken_with(d: &Drawing, sym: Sym, name: &str, blocks: Option<&HashSet<String>>) -> bool {
    if let (Sym::Block, Some(set)) = (sym, blocks) {
        return set.contains(&name.to_ascii_uppercase());
    }
    match sym {
        Sym::Layer => d.layer(name).is_some(),
        Sym::Linetype => d.linetype(name).is_some(),
        Sym::Style => d.text_style(name).is_some(),
        Sym::DimStyle => d.dim_style(name).is_some(),
        Sym::Block => d.block(name).is_some(),
        Sym::MLeaderStyle => d.mleader_styles.iter().any(|t| t.name.eq_ignore_ascii_case(name)),
        Sym::TableStyle => d.table_styles.iter().any(|t| t.name.eq_ignore_ascii_case(name)),
    }
}

/// The bound name of `key|rest`: `key$n$rest` with the first free `n`, or `rest` (Insert type).
fn bound_name(d: &Drawing, sym: Sym, key: &str, rest: &str, insert: bool, blocks: Option<&HashSet<String>>) -> String {
    let rest = rest.replace('|', "$0$");
    if insert {
        return rest;
    }
    first_free_bound_name(d, sym, key, &rest, blocks).unwrap_or_else(|| format!("{key}$${rest}"))
}

/// Find a free numbered name; `rest` has already had nested separators flattened.
fn first_free_bound_name(d: &Drawing, sym: Sym, key: &str, rest: &str, blocks: Option<&HashSet<String>>) -> Option<String> {
    (0..10_000).map(|n| format!("{key}${n}${rest}")).find(|c| !taken_with(d, sym, c, blocks))
}

/// Whether block name `name` is one a program gave (`*U1`, `*D2`…, also after a nested xref's
/// name): a number of its file, so another file's block of that name is another block. A name a
/// user gives can't have a `*`. A block whose name is blank in the file is one too: reading names it
/// `$TD_AUDIT_GENERATED_(…)` after its handle.
fn unnamed(name: &str) -> bool {
    name.contains('*') || name.contains("$TD_AUDIT_GENERATED_(")
}

/// A free name like `name` (`*U1`) with another number. Both the local and xref-prefixed names
/// must be free of existing blocks and planned destinations, compared with ASCII case folding.
/// `next` keeps the next number to try for each kind of name.
fn free_unnamed(name: &str, prefix: &str, blocks: &HashSet<String>, planned: &HashSet<String>, next: &mut HashMap<String, usize>) -> String {
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = next.entry(stem.to_ascii_uppercase()).or_insert(0);
    loop {
        *number += 1;
        let free = format!("{stem}{number}");
        if [free.clone(), format!("{prefix}{free}")].iter().all(|n| {
            let upper = n.to_ascii_uppercase();
            !blocks.contains(&upper) && !planned.contains(&upper)
        }) {
            return free;
        }
    }
}

/// Every table's symbol names, for one table at a time.
pub(super) fn names(d: &Drawing, sym: Sym) -> Vec<String> {
    match sym {
        Sym::Layer => d.layers.iter().map(|t| t.name.clone()).collect(),
        Sym::Linetype => d.linetypes.iter().map(|t| t.name.clone()).collect(),
        Sym::Style => d.text_styles.iter().map(|t| t.name.clone()).collect(),
        Sym::DimStyle => d.dim_styles.iter().map(|t| t.name.clone()).collect(),
        Sym::Block => d.blocks.keys().cloned().collect(),
        Sym::MLeaderStyle => d.mleader_styles.iter().map(|t| t.name.clone()).collect(),
        Sym::TableStyle => d.table_styles.iter().map(|t| t.name.clone()).collect(),
    }
}

/// What the host's file keeps for dependent symbol `old` (xdata, extension dictionary, reactors)
/// follows it to `new`. With `merge` the kept data of the host's own `new` stays and `old`'s goes;
/// kept references to `old` name `new` either way.
fn rename_kept(d: &mut Drawing, sym: Sym, old: &str, new: &str, merge: bool) {
    let kind = match sym {
        Sym::Layer => "LAYER",
        Sym::Linetype => "LTYPE",
        Sym::Style => "STYLE",
        Sym::DimStyle => "DIMSTYLE",
        // A block's contents come from the referenced file on every load, so the host's data for
        // it doesn't describe them; multileader and table styles aren't table records.
        Sym::Block | Sym::MLeaderStyle | Sym::TableStyle => return,
    };
    let key = (kind.to_string(), old.trim().to_ascii_uppercase());
    if merge && d.foreign.records.contains_key(&key) {
        Arc::make_mut(&mut d.foreign).records.remove(&key);
    }
    if merge {
        // The host's own symbol keeps its file handle: the dependent one's is given up.
        Foreign::release_handles(&mut d.foreign, |k| *k == key);
    }
    Foreign::rename_shared(&mut d.foreign, &[kind], old, new);
}

/// Rename symbol `old` of table `sym` to `new`, or drop it (`merge`: `new` already exists, Insert type).
fn rename_symbol(d: &mut Drawing, sym: Sym, old: &str, new: &str, merge: bool) {
    macro_rules! table {
        ($v:expr) => {{
            if merge {
                $v.retain(|t| !t.name.eq_ignore_ascii_case(old));
            } else if let Some(t) = $v.iter_mut().find(|t| t.name.eq_ignore_ascii_case(old)) {
                t.name = new.to_string();
            }
        }};
    }
    rename_kept(d, sym, old, new, merge);
    match sym {
        Sym::Layer => {
            table!(d.layers);
            // An Insert bind can name an xref's layer Defpoints, which never plots.
            if let Some(l) = d.layer_mut(new) {
                l.plot &= !cadcraft_doc::Layer::never_plots(&l.name);
            }
        }
        Sym::Linetype => table!(d.linetypes),
        Sym::Style => table!(d.text_styles),
        Sym::DimStyle => table!(d.dim_styles),
        Sym::MLeaderStyle => table!(d.mleader_styles),
        Sym::TableStyle => table!(d.table_styles),
        Sym::Block => {
            if let Some(b) = d.blocks.remove(old)
                && !merge
            {
                let mut b = (*b).clone();
                b.name = new.to_string();
                b.anonymous = new.starts_with('*');
                d.blocks.insert(new.to_string(), Arc::new(b));
            }
        }
    }
}

pub(super) const TABLES: [Sym; 7] = [Sym::Linetype, Sym::Style, Sym::Layer, Sym::DimStyle, Sym::MLeaderStyle, Sym::TableStyle, Sym::Block];

/// The blocks of the xrefs `keys` that get a numbered name in an Insert bind. No block gives way to
/// an attached xref's own block, whether this command binds that xref or not, nor to a definition
/// that would make a block insert itself. The other blocks' Insert names are reserved too: a nested
/// block may need `site$0$site`.
fn insert_renames(d: &Drawing, keys: &[String]) -> crate::Result<HashMap<String, String>> {
    let selected: HashSet<_> = keys.iter().map(|k| k.to_ascii_uppercase()).collect();
    let roots: HashSet<_> = super::xrefs(d).map(|b| b.name.to_ascii_uppercase()).collect();
    let mut taken = HashSet::new();
    let mut clashes = Vec::new();
    // In block name order, the first spelling in each xref keeps the flattened name.
    // Other xrefs can still share it. Unnamed blocks have their own numbering in bind_one.
    let mut seen = HashSet::new();
    for old in d.blocks.keys() {
        if let Some((key, rest)) = split(old)
            && selected.contains(&key.to_ascii_uppercase())
        {
            let upper = bound_name(d, Sym::Block, key, rest, true, None).to_ascii_uppercase();
            // Every spelling counts as seen, one that reads as unnamed too.
            let first = seen.insert((key.to_ascii_uppercase(), upper.clone()));
            if roots.contains(&upper) || (!first && !unnamed(rest)) {
                clashes.push(old);
            } else {
                taken.insert(upper);
            }
        } else {
            taken.insert(old.to_ascii_uppercase());
        }
    }
    let mut renames = HashMap::new();
    // Numbering a block that closed a loop keeps its objects, which can close another one. Each
    // further round numbers blocks that gave way until then, so the rounds end.
    loop {
        for old in clashes {
            let Some((key, rest)) = split(old) else { continue };
            let name = bound_name(d, Sym::Block, key, rest, true, None);
            let new = first_free_bound_name(d, Sym::Block, key, &name, Some(&taken))
                .ok_or_else(|| bad("-xref", format!("no free local name for \"{old}\"")))?;
            taken.insert(new.to_ascii_uppercase());
            renames.insert(old.clone(), new);
        }
        clashes = looping_reuses(d, keys, &renames);
        if clashes.is_empty() {
            return Ok(renames);
        }
    }
}

/// The blocks of the xrefs `keys` that an Insert bind with `renames` would drop for another
/// definition which leads back to a block referring to them: a block would then insert itself.
fn looping_reuses<'a>(d: &'a Drawing, keys: &[String], renames: &HashMap<String, String>) -> Vec<&'a String> {
    let blocks: Vec<(&String, &Arc<Block>)> = d.blocks.iter().collect();
    // Blocks by their names as they are, and by the upper-cased ones: the first in name order.
    let mut exact: HashMap<&str, usize> = HashMap::new();
    let mut folded: HashMap<String, usize> = HashMap::new();
    // Each xref's blocks, in name order.
    let mut dependents: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, (name, _)) in blocks.iter().enumerate() {
        exact.insert(name.as_str(), i);
        folded.entry(name.to_ascii_uppercase()).or_insert(i);
        if let Some((key, _)) = split(name) {
            dependents.entry(key.to_ascii_uppercase()).or_default().push(i);
        }
    }
    // The definition each block ends up with, taken in the order the xrefs bind.
    let mut target: Vec<usize> = (0..blocks.len()).collect();
    for key in keys {
        for i in dependents.remove(&key.to_ascii_uppercase()).unwrap_or_default() {
            let Some(&(old, _)) = blocks.get(i) else { continue };
            let Some((key, rest)) = split(old).filter(|_| !renames.contains_key(old)) else { continue };
            let name = bound_name(d, Sym::Block, key, rest, true, None);
            let upper = name.to_ascii_uppercase();
            match exact.get(name.as_str()).or_else(|| folded.get(&upper)) {
                // An unnamed block gets a free number instead.
                Some(&to) if !unnamed(rest) => {
                    if let Some(t) = target.get_mut(i) {
                        *t = to;
                    }
                }
                Some(_) => {}
                None => {
                    folded.insert(upper, i);
                }
            }
        }
    }
    // What each remaining definition refers to, and the references that lead to another one.
    let mut edges = vec![Vec::new(); blocks.len()];
    let mut reuses = Vec::new();
    for (i, (_, block)) in blocks.iter().enumerate().filter(|(i, _)| target.get(*i) == Some(i)) {
        let drawn = block.entities.iter().filter_map(|e| crate::cmd::blocks::referenced_block(e));
        let kept = block.array.iter().flat_map(|a| std::iter::once(&a.source).chain(a.replaced.iter().map(|r| &r.block))).cloned();
        for name in drawn.chain(kept) {
            let Some(&named) = exact.get(name.as_str()).or_else(|| folded.get(&name.to_ascii_uppercase())) else { continue };
            let Some(&to) = target.get(named) else { continue };
            if let Some(out) = edges.get_mut(i) {
                out.push(to);
            }
            if to != named {
                reuses.push((named, i, to));
            }
        }
    }
    let component = components(&edges);
    reuses.retain(|&(_, from, to)| component.get(from) == component.get(to));
    reuses.sort_unstable();
    reuses.dedup_by_key(|r| r.0);
    reuses.into_iter().filter_map(|(named, ..)| blocks.get(named).map(|(name, _)| *name)).collect()
}

/// A label for each node of the graph `edges`, the same for two nodes when each reaches the other
/// (strongly connected components, without recursion: a file can nest blocks to any depth).
fn components(edges: &[Vec<usize>]) -> Vec<Option<usize>> {
    // The nodes in the order a depth-first walk finishes them.
    let mut order = Vec::with_capacity(edges.len());
    let mut seen = vec![false; edges.len()];
    for root in 0..edges.len() {
        let mut stack = vec![(root, false)];
        while let Some((node, done)) = stack.pop() {
            if done {
                order.push(node);
            } else if let Some(s) = seen.get_mut(node).filter(|s| !**s) {
                *s = true;
                stack.push((node, true));
                stack.extend(edges.get(node).into_iter().flatten().map(|&to| (to, false)));
            }
        }
    }
    let mut back = vec![Vec::new(); edges.len()];
    for (from, out) in edges.iter().enumerate() {
        for &to in out {
            if let Some(b) = back.get_mut(to) {
                b.push(from);
            }
        }
    }
    // The last finished first, against the edges.
    let mut component = vec![None; edges.len()];
    for root in order.into_iter().rev() {
        let mut todo = vec![root];
        while let Some(node) = todo.pop() {
            if let Some(c) = component.get_mut(node).filter(|c| c.is_none()) {
                *c = Some(root);
                todo.extend(back.get(node).into_iter().flatten());
            }
        }
    }
    component
}

/// A later xref can merge into a layer created by an earlier one in the same command.
#[derive(Default)]
struct ViewportNotes {
    source_by_target: HashMap<String, String>,
    differed: BTreeSet<String>,
}

pub(super) fn bind(d: &mut Drawing, keys: &[String], insert: bool) -> crate::Result<Vec<String>> {
    let renames = insert.then(|| insert_renames(d, keys)).transpose()?;
    let planned = renames.iter().flat_map(HashMap::values).map(|name| name.to_ascii_uppercase()).collect();
    let mut notes = Vec::new();
    let mut viewports = ViewportNotes::default();
    for key in keys {
        notes.extend(bind_one(d, key, renames.as_ref(), &planned, &mut viewports)?);
    }
    let mut own = Vec::new();
    for target in viewports.differed {
        if let Some(source) = viewports.source_by_target.get(&target.to_ascii_lowercase()) {
            notes.push(format!("Layers bound into \"{target}\". Viewports keep the freeze and color of \"{source}\"."));
        } else {
            own.push(format!("\"{target}\""));
        }
    }
    if !own.is_empty() {
        notes.push(format!("Layers bound into an existing layer: {}. Viewports keep the freeze and color each such layer had, not those of the xref layer bound into it.", own.join(", ")));
    }
    Ok(notes)
}

/// XREF Bind: xref `key` (loaded) becomes a normal block, its dependent symbols the host's.
fn bind_one(
    d: &mut Drawing,
    key: &str,
    insert: Option<&HashMap<String, String>>,
    planned: &HashSet<String>,
    viewports: &mut ViewportNotes,
) -> crate::Result<Vec<String>> {
    let b = d.block(key).ok_or_else(|| bad("-xref", format!("no xref \"{key}\"")))?;
    if b.xref_path.is_none() {
        return Err(bad("-xref", format!("\"{key}\" is not an xref")));
    }
    if b.xref_status != XrefStatus::Loaded {
        return Err(bad("-xref", format!("xref \"{key}\" is not loaded")));
    }
    let key = b.name.clone();
    let prefix = format!("{key}|");
    if let Some(renames) = insert {
        let destination = |name: &str| {
            // Blocks getting a free name never give way to the host's.
            let rest = name.get(prefix.len()..).filter(|rest| has_prefix(name, &prefix) && !unnamed(rest) && !renames.contains_key(name))?;
            d.block(&bound_name(d, Sym::Block, &key, rest, true, None))
        };
        // Check the root and the dependent blocks that will survive the merge.
        let copied = d.blocks.values().filter(|b| has_prefix(&b.name, &prefix) && destination(&b.name).is_none());
        for e in std::iter::once(b).chain(copied).flat_map(|b| b.entities.iter()) {
            if let EntityKind::Insert(ins) = &e.kind
                && let Some(saved) = d.block(&ins.block)
                && let Some(current) = destination(&saved.name)
            {
                roomtag::check_reused_definition(d, e, saved, current).map_err(|why| bad("-xref", why))?;
            }
        }
    }
    // The bound names by the names as they are, and by the upper-cased ones: two blocks' names can
    // differ only in case.
    let mut map: HashMap<(Sym, String), String> = HashMap::new();
    let mut any_case: HashMap<(Sym, String), String> = HashMap::new();
    let mut bound_blocks = vec![key.clone()];
    let mut transferred_dim_styles = HashSet::new();
    let mut transferred_layers = HashSet::new();
    let mut renamed_layers: HashMap<String, String> = HashMap::new();
    // Every bound layer, those merged into a layer of the host too.
    let mut bound_layers: HashMap<String, String> = HashMap::new();
    let mut merged_layers: HashSet<String> = HashSet::new();
    let mut next_unnamed: HashMap<String, usize> = HashMap::new();
    for sym in TABLES {
        let mut blocks: Option<HashSet<String>> = (sym == Sym::Block).then(|| d.blocks.keys().map(|k| k.to_ascii_uppercase()).collect());
        for old in names(d, sym).into_iter().filter(|n| has_prefix(n, &prefix)) {
            let rest = old.get(prefix.len()..).unwrap_or_default();
            let mut new = match (sym, insert) {
                (Sym::Block, Some(renames)) => renames.get(&old).cloned().unwrap_or_else(|| bound_name(d, sym, &key, rest, true, None)),
                _ => bound_name(d, sym, &key, rest, insert.is_some(), blocks.as_ref()),
            };
            if let Some(set) = blocks.as_ref().filter(|set| set.contains(&new.to_ascii_uppercase()))
                && unnamed(rest)
            {
                new = free_unnamed(&new, &prefix, set, planned, &mut next_unnamed);
            }
            // Insert type: a host symbol of the bound name is used instead of the xref's.
            let merged = taken_with(d, sym, &new, blocks.as_ref());
            rename_symbol(d, sym, &old, &new, !new.eq_ignore_ascii_case(&old) && merged);
            if let Some(set) = &mut blocks {
                set.remove(&old.to_ascii_uppercase());
                set.insert(new.to_ascii_uppercase());
            }
            if sym == Sym::Block && !merged {
                bound_blocks.push(new.clone());
            }
            if sym == Sym::DimStyle && !merged {
                transferred_dim_styles.insert(new.clone());
            }
            if sym == Sym::Layer {
                bound_layers.insert(old.to_ascii_lowercase(), new.clone());
                if merged {
                    merged_layers.insert(new.to_ascii_lowercase());
                } else {
                    transferred_layers.insert(new.clone());
                    viewports.source_by_target.insert(new.to_ascii_lowercase(), old.clone());
                    renamed_layers.insert(old.to_ascii_lowercase(), new.clone());
                }
            }
            any_case.entry((sym, old.to_ascii_uppercase())).or_insert_with(|| new.clone());
            map.insert((sym, old), new);
        }
    }
    // As a reference finds its block: the exact name first.
    let get = |sym: Sym, n: &str| map.get(&(sym, n.to_string())).or_else(|| any_case.get(&(sym, n.to_ascii_uppercase()))).cloned();
    // Only transferred content gets the fallback for a missing definition. A host setting can
    // still name a linetype from a previously detached xref.
    let get_bound =
        |sym: Sym, n: &str| get(sym, n).or_else(|| (sym == Sym::Linetype && has_prefix(n, &prefix)).then(|| UNDEFINED_LINETYPE.to_string()));
    // Objects outside the bound blocks can name the renamed layers in their XDATA.
    d.rename_xdata_layers(|n| get(Sym::Layer, n));
    // The xref's layers that went into a layer the drawing already had, or into another of its own.
    let merged: HashMap<String, String> =
        bound_layers.iter().filter(|(old, _)| !renamed_layers.contains_key(*old)).map(|(old, new)| (old.clone(), new.clone())).collect();
    viewports.differed.extend(crate::cmd::layer::bind_in_viewports(d, &renamed_layers, &merged));
    crate::cmd::layer::rename_in_states(d, &renamed_layers);
    // An xref's layer merged into the host's is gone.
    crate::cmd::layer::forget_in_copies(d, |l| {
        let l = l.to_ascii_lowercase();
        bound_layers.contains_key(&l) && !renamed_layers.contains_key(&l)
    });
    let layer_linetype = |l: &cadcraft_doc::Layer| {
        if transferred_layers.contains(&l.name) { get_bound(Sym::Linetype, &l.linetype) } else { get(Sym::Linetype, &l.linetype) }
    };
    for l in d.layers.iter_mut().chain(d.layer_states.iter_mut().flat_map(|st| st.layers.iter_mut())) {
        if let Some(n) = layer_linetype(l) {
            l.linetype = n;
        }
    }
    // The copies of the layers LAYERP and LAYUNISO keep name the linetypes too.
    crate::cmd::layer::rename_linetypes_in_copies(d, layer_linetype);
    for t in &mut d.dim_styles {
        if let Some(n) = get(Sym::Style, &t.text_style) {
            t.text_style = n;
        }
        let transferred = transferred_dim_styles.contains(&t.name);
        for l in dim_style_linetypes(t) {
            let new = if transferred { get_bound(Sym::Linetype, l) } else { get(Sym::Linetype, l) };
            if let Some(n) = new {
                *l = n;
            }
        }
    }
    for t in &mut d.mleader_styles {
        if let Some(n) = get(Sym::Style, &t.text_style) {
            t.text_style = n;
        }
    }
    for name in &bound_blocks {
        if let Some(b) = d.blocks.get_mut(name) {
            let b = Arc::make_mut(b);
            let mut store = EntityStore::new();
            for e in b.entities.iter() {
                let mut e = (**e).clone();
                // Loaded objects keep source links for REFEDIT. Once bound they are host objects.
                roomtag::cut(&mut e);
                e.kind.forget_view_viewport();
                rename_refs(&mut e, &get_bound);
                store.push(e);
            }
            b.entities = store;
            // An array can name a block none of its objects refers to: the source once every item is
            // replaced, or the block of an item outside a smaller array. ARRAYEDIT brings them back.
            if let Some(a) = &mut b.array {
                for n in std::iter::once(&mut a.source).chain(a.replaced.iter_mut().map(|r| &mut r.block)) {
                    if let Some(to) = get(Sym::Block, n) {
                        *n = to;
                    }
                }
            }
        }
    }
    if let Some(b) = d.blocks.get_mut(&key) {
        let b = Arc::make_mut(b);
        b.xref_path = None;
        b.xref_overlay = false;
        b.xref_status = XrefStatus::NotLoaded;
    }
    roomtag::check_transferred_blocks(d, "-xref", &bound_blocks)?;
    // After clearing `xref_path` so the bound block itself passes the attached-xref filter.
    Ok(crate::cmd::hatch::reconcile_traced_layers(d, &bound_layers, &merged_layers, None))
}

/// XBIND table records can reuse an occupied numbered name only when `same` finds the existing
/// record and the new one equal, after dependencies have been bound. Use the existing spelling for
/// the comparison.
fn xbind_record<T: Named>(
    table: &mut NamedList<T>,
    key: &str,
    rest: &str,
    mut record: T,
    set_name: impl Fn(&mut T, String),
    same: impl Fn(&T, &T) -> bool,
) -> Option<String> {
    for n in 0..10_000 {
        let candidate = format!("{key}${n}${rest}");
        // Looked up through the table's index, which only a change (the push below) drops.
        if let Some(existing) = table.by_name(&candidate) {
            let actual = existing.name();
            set_name(&mut record, actual.to_string());
            if same(existing, &record) {
                return Some(actual.to_string());
            }
        } else {
            set_name(&mut record, candidate.clone());
            table.push(record);
            return Some(candidate);
        }
    }
    None
}

/// `kind` without what it holds of other objects' handles: a bound copy's objects get new ones, and
/// a save can drop them (a hatch whose boundary objects it can't name is no longer associative).
fn without_handles(kind: &EntityKind) -> EntityKind {
    let mut kind = kind.clone();
    match &mut kind {
        EntityKind::Hatch(h) => {
            h.associative = false;
            h.loops.iter_mut().for_each(|l| l.sources.clear());
        }
        EntityKind::Dimension(d) => d.assoc.clear(),
        EntityKind::Viewport(v) => v.clip = None,
        EntityKind::Unknown(u) => u.graphics.iter_mut().for_each(|g| g.handle = Handle::default()),
        _ => {}
    }
    kind
}

/// Whether two records' or objects' data is equal, numbers within rounding: a save and reopen can
/// change the last digits of a computed one (a spline's control points, an xline's direction, a
/// text style's oblique angle, which DXF holds in degrees). With `zero_exact`, zero is only equal to
/// zero: a table record's number is stored as it was set, and zero can mean "not set" (a dimension
/// style's scale or tick size) where a tiny number is a real value.
fn same_data(a: &Value, b: &Value, zero_exact: bool) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) if zero_exact && (x == 0.0 || y == 0.0) => x == y,
            // Relative to the size only by a few dozen last digits: a wider margin takes a real
            // move far from the origin for rounding.
            (Some(x), Some(y)) => (x - y).abs() <= 1e-9_f64.max(64.0 * f64::EPSILON * x.abs().max(y.abs())),
            _ => a == b,
        },
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_data(a, b, zero_exact)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| same_data(a, b, zero_exact))),
        _ => a == b,
    }
}

/// Whether two table records hold the same data ([`same_data`], zero only equal to zero).
fn same_record<T: Serialize>(a: &T, b: &T) -> bool {
    matches!((serde_json::to_value(a), serde_json::to_value(b)), (Ok(a), Ok(b)) if same_data(&a, &b, true))
}

/// [`same_record`] for text styles, whatever height was last used with each: it changes nothing
/// drawn.
fn same_text_style(existing: &TextStyle, record: &TextStyle) -> bool {
    same_record(existing, &TextStyle { last_height: existing.last_height, ..record.clone() })
}

/// Whether two objects are the same apart from their handles, and apart from what a refresh does to
/// a room label's dead link and area (a copy it sealed and showed #### matches a freshly bound one).
fn same_object(a: &Entity, b: &Entity) -> bool {
    let (mut a, mut b) = (a.clone(), b.clone());
    roomtag::dead_alike(&mut a, &mut b);
    let data = |e: &Entity| serde_json::to_value((&e.common, without_handles(&e.kind))).ok();
    matches!((data(&a), data(&b)), (Some(a), Some(b)) if same_data(&a, &b, false))
}

/// Whether block `existing` is the definition made of `copy`'s properties and `objects`, whatever
/// its name and its objects' handles.
fn same_block(existing: &Block, copy: &Block, objects: &[Entity]) -> bool {
    existing.xref_path.is_none()
        && existing.base == copy.base
        && existing.units == copy.units
        && existing.explodable == copy.explodable
        && existing.annotative == copy.annotative
        && existing.scale_uniformly == copy.scale_uniformly
        && existing.description == copy.description
        && existing.array == copy.array
        && existing.entities.len() == objects.len()
        && existing.entities.iter().zip(objects).all(|(a, b)| same_object(a, b))
}

/// [`xbind_record`] for a block: `copy` is the definition without its `objects`, whose references
/// already name the bound dependencies.
fn xbind_block(d: &mut Drawing, key: &str, rest: &str, mut copy: Block, objects: Vec<Entity>) -> Option<String> {
    for n in 0..10_000 {
        let candidate = format!("{key}${n}${rest}");
        if let Some(existing) = d.block(&candidate) {
            if same_block(existing, &copy, &objects) {
                return Some(existing.name.clone());
            }
            continue;
        }
        for mut e in objects {
            e.handle = d.new_handle();
            copy.entities.push(e);
        }
        copy.name = candidate.clone();
        d.blocks.insert(candidate.clone(), Arc::new(copy));
        return Some(candidate);
    }
    None
}

/// XBIND: copy the requested symbols and their dependencies into numbered local names. Each takes
/// the first `xref$n$name` that is free or already holds an equal definition, so binding one again
/// adds nothing while its copy and the numbers before it are unchanged and taken. Dependencies
/// shared within a command are copied once.
pub(crate) fn xbind(d: &mut Drawing, sym: Sym, names: &[String]) -> Result<Vec<String>, String> {
    let mut copied = HashMap::new();
    names.iter().map(|n| xbind_in(d, sym, n, 0, &mut copied)).collect()
}

/// [`xbind_in`] for a linetype something being bound names, which its file can lack.
fn xbind_linetype(d: &mut Drawing, name: &str, depth: usize, copied: &mut HashMap<(Sym, String), String>) -> Result<String, String> {
    if taken(d, Sym::Linetype, name) { xbind_in(d, Sym::Linetype, name, depth + 1, copied) } else { Ok(UNDEFINED_LINETYPE.to_string()) }
}

fn xbind_in(d: &mut Drawing, sym: Sym, name: &str, depth: usize, copied: &mut HashMap<(Sym, String), String>) -> Result<String, String> {
    if depth > MAX_BLOCK_DEPTH {
        return Err("blocks are nested too deeply".into());
    }
    let (key, rest) = split(name).ok_or_else(|| format!("\"{name}\" is not an xref-dependent name"))?;
    let loaded = d.block(key).is_some_and(|b| b.xref_path.is_some() && b.xref_status == XrefStatus::Loaded);
    if !loaded {
        return Err(format!("xref \"{key}\" is not loaded"));
    }
    if !taken(d, sym, name) {
        return Err(format!("no symbol \"{name}\""));
    }
    let source = (sym, name.to_ascii_uppercase());
    if let Some(new) = copied.get(&source) {
        return Ok(new.clone());
    }
    let rest = rest.replace('|', "$0$");
    let dep = |n: &str| n.contains('|');
    let new = match sym {
        Sym::Layer => {
            let Some(mut l) = d.layer(name).cloned() else { return Err(format!("no layer \"{name}\"")) };
            if dep(&l.linetype) {
                l.linetype = xbind_linetype(d, &l.linetype, depth, copied)?;
            }
            xbind_record(&mut d.layers, key, &rest, l, |t, new| t.name = new, same_record)
        }
        Sym::Linetype => {
            let Some(t) = d.linetype(name).cloned() else { return Err(format!("no linetype \"{name}\"")) };
            xbind_record(&mut d.linetypes, key, &rest, t, |t, new| t.name = new, same_record)
        }
        Sym::Style => {
            let Some(t) = d.text_style(name).cloned() else { return Err(format!("no text style \"{name}\"")) };
            xbind_record(&mut d.text_styles, key, &rest, t, |t, new| t.name = new, same_text_style)
        }
        Sym::DimStyle => {
            let Some(mut t) = d.dim_style(name).cloned() else { return Err(format!("no dimension style \"{name}\"")) };
            if dep(&t.text_style) {
                t.text_style = xbind_in(d, Sym::Style, &t.text_style, depth + 1, copied)?;
            }
            for l in dim_style_linetypes(&mut t) {
                if dep(l) {
                    *l = xbind_linetype(d, l, depth, copied)?;
                }
            }
            xbind_record(&mut d.dim_styles, key, &rest, t, |t, new| t.name = new, same_record)
        }
        Sym::Block => {
            let Some(b) = d.block(name).cloned() else { return Err(format!("no block \"{name}\"")) };
            // The dependent symbols its objects use are bound first.
            let used: RefCell<BTreeSet<(Sym, String)>> = RefCell::default();
            for e in b.entities.iter() {
                let mut e = (**e).clone();
                // What the object itself is on or uses must be there. A layer only its XDATA
                // names can be missing, with nothing to bind.
                let xdata = std::mem::take(&mut e.common.xdata);
                rename_refs(&mut e, &|s, n| {
                    if dep(n) {
                        used.borrow_mut().insert((s, n.to_string()));
                    }
                    None
                });
                for n in cadcraft_doc::xdata_layer_names(&xdata).filter(|n| dep(n) && taken(d, Sym::Layer, n)) {
                    used.borrow_mut().insert((Sym::Layer, n.to_string()));
                }
            }
            let mut map: HashMap<(Sym, String), String> = HashMap::new();
            for (s, n) in used.into_inner() {
                // A file can lack the style its tables or multileaders name, or a block its
                // dimensions, views or references name: they keep the name, as with XREF Bind.
                if matches!(s, Sym::MLeaderStyle | Sym::TableStyle | Sym::Block) && !taken(d, s, &n) {
                    continue;
                }
                let to = match s {
                    Sym::Linetype => xbind_linetype(d, &n, depth, copied)?,
                    _ => xbind_in(d, s, &n, depth + 1, copied)?,
                };
                map.insert((s, n.to_ascii_uppercase()), to);
            }
            let get = |s: Sym, n: &str| map.get(&(s, n.to_ascii_uppercase())).cloned();
            // Named after its dependencies: another block can have the same flattened name, and
            // only the renamed objects compare with an earlier copy.
            let mut copy = Block::new(key);
            copy.base = b.base;
            copy.description = b.description.clone();
            copy.explodable = b.explodable;
            copy.units = b.units;
            let objects = b
                .entities
                .iter()
                .map(|e| {
                    let mut e = (**e).clone();
                    roomtag::cut(&mut e);
                    e.kind.forget_view_viewport();
                    rename_refs(&mut e, &get);
                    e
                })
                .collect();
            xbind_block(d, key, &rest, copy, objects)
        }
        // Not bound by name, only with a block whose multileaders or tables use them.
        Sym::MLeaderStyle => {
            let Some(mut t) = d.mleader_styles.iter().find(|t| t.name.eq_ignore_ascii_case(name)).cloned() else {
                return Err(format!("no multileader style \"{name}\""));
            };
            if dep(&t.text_style) {
                t.text_style = xbind_in(d, Sym::Style, &t.text_style, depth + 1, copied)?;
            }
            let mut table = NamedList::from(std::mem::take(&mut d.mleader_styles));
            let new = xbind_record(&mut table, key, &rest, t, |t, new| t.name = new, same_record);
            d.mleader_styles = table.into();
            new
        }
        Sym::TableStyle => {
            let Some(t) = d.table_styles.by_name(name).cloned() else { return Err(format!("no table style \"{name}\"")) };
            xbind_record(&mut d.table_styles, key, &rest, t, |t, new| t.name = new, same_record)
        }
    }
    .ok_or_else(|| format!("no free local name for \"{name}\""))?;
    copied.insert(source, new.clone());
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_name_set_answers_as_the_scan_does() {
        let mut d = Drawing::new_imperial();
        for n in ["SITE$0$Plan", "Other"] {
            d.blocks.insert(n.into(), Arc::new(cadcraft_doc::Block::new(n)));
        }
        let set: HashSet<String> = d.blocks.keys().map(|k| k.to_ascii_uppercase()).collect();
        for n in ["site$0$plan", "SITE$0$Plan", "OTHER", "SITE$1$Plan", "nothing"] {
            assert_eq!(taken_with(&d, Sym::Block, n, Some(&set)), taken(&d, Sym::Block, n), "{n}");
        }
        assert_eq!(bound_name(&d, Sym::Block, "SITE", "plan", false, Some(&set)), "SITE$1$plan");
    }

    #[test]
    fn a_layer_bound_as_defpoints_does_not_plot() {
        let mut d = Drawing::new_imperial();
        d.layers.retain(|l| !l.name.eq_ignore_ascii_case("Defpoints"));
        d.ensure_layer("SITE|Defpoints");
        rename_symbol(&mut d, Sym::Layer, "SITE|Defpoints", "Defpoints", false);
        assert!(!d.layer("Defpoints").unwrap().plot);
    }

    #[test]
    fn rounding_is_not_a_move_far_from_the_origin() {
        let x = 1e12_f64;
        assert!(same_data(&x.into(), &x.next_up().into(), false));
        assert!(!same_data(&x.into(), &(x + 0.5).into(), false));
    }

    #[test]
    fn a_record_number_is_not_zero_unless_it_is() {
        let (zero, tiny): (Value, Value) = (0.0.into(), 1e-10.into());
        assert!(!same_data(&zero, &tiny, true));
        assert!(!same_data(&tiny, &zero, true));
        assert!(same_data(&zero, &(-0.0).into(), true));
        assert!(same_data(&tiny, &(1e-10 + 1e-20).into(), true));
        // Computed numbers (an xline's direction) still match across the origin.
        assert!(same_data(&zero, &tiny, false));
        let (a, b) = (cadcraft_doc::DimStyle { scale: 0.0, ..Default::default() }, cadcraft_doc::DimStyle { scale: 1e-10, ..Default::default() });
        assert!(!same_record(&a, &b));
        assert!(same_record(&a, &a.clone()));
    }

    #[test]
    fn a_sealed_room_label_is_the_copy_of_a_cut_one() {
        let label = |own: &str, area: &str| {
            let text = cadcraft_doc::Text {
                insert: cadcraft_geom::Vec3::ZERO,
                align_pt: None,
                height: 1.0,
                value: area.into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: Default::default(),
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            };
            let field = cadcraft_doc::Attrib {
                tag: "AREA".into(),
                text,
                invisible: false,
                constant: false,
                prompt: String::new(),
                props: Default::default(),
                multiline: None,
                modes: Default::default(),
            };
            let ins = cadcraft_doc::Insert { attribs: vec![field], ..Default::default() };
            let mut e = Entity::new(Handle(5), EntityKind::Insert(ins));
            let tag = |code, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
            cadcraft_doc::set_xdata_app(&mut e.common.xdata, "CADCRAFT_ROOMTAG", Some(&[tag(1005, "A"), tag(1000, own), tag(1000, "AREA")]));
            e
        };
        // Cut once by the first bind, sealed by a refresh, cut once again by the second bind.
        assert!(same_object(&label("-7", "20.00 m²"), &label("--7", "20.00 m²")));
        // The refresh also shows #### in the first copy's area.
        assert!(same_object(&label("--7", "####"), &label("-7", "20.00 m²")));
        assert!(same_object(&label("-7", "20.00 m²"), &label("--7", "####")));
        // A live link, another label's, or another area is not the same.
        assert!(!same_object(&label("7", "20.00 m²"), &label("-7", "20.00 m²")));
        assert!(!same_object(&label("7", "####"), &label("-7", "20.00 m²")));
        assert!(!same_object(&label("-8", "20.00 m²"), &label("--7", "20.00 m²")));
        assert!(!same_object(&label("--7", "30.00 m²"), &label("-7", "20.00 m²")));
    }

    #[test]
    fn bound_names() {
        let mut d = Drawing::new_imperial();
        assert_eq!(bound_name(&d, Sym::Layer, "SITE", "Walls", false, None), "SITE$0$Walls");
        d.ensure_layer("SITE$0$Walls");
        assert_eq!(bound_name(&d, Sym::Layer, "SITE", "walls", false, None), "SITE$1$walls");
        assert_eq!(bound_name(&d, Sym::Layer, "SITE", "Walls", true, None), "Walls");
        assert_eq!(bound_name(&d, Sym::Layer, "SITE", "TREES|Oak", false, None), "SITE$0$TREES$0$Oak");
        assert_eq!(split("A|b|c"), Some(("A", "b|c")));
        assert_eq!(split("|b"), None);
    }
}
