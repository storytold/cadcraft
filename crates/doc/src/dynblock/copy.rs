//! Saving a dynamic block under another name (BSAVEAS): the copy gets its own evaluation graph,
//! made from the original's objects with new handles, and its own copies of the block's objects
//! (no two blocks share a handle), so references to either change as AutoCAD would change them.

use std::collections::{HashMap, HashSet};

use crate::foreign::{ForeignExtra, ForeignObject};
use crate::{Drawing, EntityKind, EntityStore, Handle, RawTag};

use super::write::{ETAG, dict_entry, guid, record_handle, strip_app};
use super::{MAX_NODES, dynamic_block};

/// Exclusive limit on owned objects copied by one transfer.
const MAX_COPIED: usize = 8 * MAX_NODES;

/// Group codes whose values are handles: the object's own (5), owners and pointers (320 to 369)
/// and other DXF handle groups, including 480 and 481.
fn is_handle_code(code: i32) -> bool {
    code == 5 || crate::foreign::is_handle_group(code)
}

/// The owner of an object: its first 330 group outside the `{ACAD_REACTORS` ... `}` groups.
fn owner_of(o: &ForeignObject) -> Option<Handle> {
    let mut inside = false;
    for t in &o.tags {
        match t.code {
            102 => inside = t.value.starts_with('{'),
            330 if !inside => return Handle::parse_hex(&t.value),
            _ => {}
        }
    }
    None
}

/// `root` and the objects it owns, directly or not (at most [`MAX_COPIED`]).
fn children_by_owner(d: &Drawing) -> HashMap<Handle, Vec<Handle>> {
    let mut children: HashMap<Handle, Vec<Handle>> = HashMap::new();
    for o in &d.foreign.objects {
        if let Some(owner) = owner_of(o) {
            children.entry(owner).or_default().push(o.handle);
        }
    }
    children
}

fn descendants(children: &HashMap<Handle, Vec<Handle>>, root: Handle) -> Vec<Handle> {
    let mut out = vec![root];
    let mut seen: HashSet<Handle> = HashSet::from([root]);
    let mut at = 0;
    while let Some(h) = out.get(at).copied() {
        at += 1;
        for c in children.get(&h).into_iter().flatten() {
            if out.len() < MAX_COPIED && seen.insert(*c) {
                out.push(*c);
            }
        }
    }
    out
}

fn owned_subtree(d: &Drawing, root: Handle) -> Vec<Handle> {
    descendants(&children_by_owner(d), root)
}

/// The graph and the extension dictionaries owned by the block's entities, with all their
/// owned objects. Refuse an incomplete or oversized copy before changing the drawing.
fn whole_subtrees(d: &Drawing, root: Handle, store: &EntityStore) -> Result<Vec<Handle>, String> {
    owned_subtrees(d, std::iter::once(root).chain(store.iter().filter_map(|e| d.foreign.entities.get(&e.handle)?.xdict)))
}

/// Walk all transferable roots together. Clipboard preflight uses this very same bounded walk.
fn owned_subtrees(d: &Drawing, roots: impl IntoIterator<Item = Handle>) -> Result<Vec<Handle>, String> {
    let mut roots = roots.into_iter().peekable();
    if roots.peek().is_none() {
        return Ok(Vec::new());
    }
    let children = children_by_owner(d);
    let objects: HashMap<Handle, &ForeignObject> = d.foreign.objects.iter().map(|o| (o.handle, o)).collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |h, out: &mut Vec<Handle>| -> Result<(), String> {
        if seen.insert(h) {
            if out.len() + 1 >= MAX_COPIED {
                return Err(format!("The transfer has {MAX_COPIED} or more owned objects; it can't be copied."));
            }
            if !objects.contains_key(&h) {
                return Err("An owned object to be copied is missing.".into());
            }
            out.push(h);
        }
        Ok(())
    };
    for h in roots {
        add(h, &mut out)?;
    }
    let mut at = 0;
    while let Some(h) = out.get(at).copied() {
        at += 1;
        for &child in children.get(&h).into_iter().flatten() {
            add(child, &mut out)?;
        }
        // Dictionary entries and field children can also be recorded as owned pointers.
        if let Some(o) = objects.get(&h) {
            for child in o.tags.iter().filter(|t| matches!(t.code, 350 | 360)).filter_map(|t| Handle::parse_hex(&t.value)) {
                if objects.contains_key(&child) {
                    add(child, &mut out)?;
                }
            }
        }
    }
    Ok(out)
}

/// The handle `h` names, as `map` has it.
fn mapped(map: &HashMap<Handle, Handle>, value: &str) -> Option<Handle> {
    Handle::parse_hex(value).and_then(|h| map.get(&h)).copied()
}

/// Every handle in `tags` that `map` has, as the new one.
fn retarget(tags: &mut [RawTag], map: &HashMap<Handle, Handle>) {
    for t in tags.iter_mut().filter(|t| is_handle_code(t.code) || t.code == 1005) {
        if let Some(n) = mapped(map, &t.value) {
            t.value = n.hex();
        }
    }
}

/// The objects of `store` again with new handles (added to `map`).
fn rehandle(d: &mut Drawing, store: &EntityStore, map: &mut HashMap<Handle, Handle>) -> EntityStore {
    for e in store.iter() {
        let n = d.new_handle();
        map.insert(e.handle, n);
    }
    remap_handles(store, map)
}

/// The objects of `store` again with the handles `map` gives them: each one's element tag names
/// the object itself, and a hatch's sources are the new copies.
pub fn remap_handles(store: &EntityStore, map: &HashMap<Handle, Handle>) -> EntityStore {
    let mut out = EntityStore::new();
    for e in store.iter() {
        let mut c = (**e).clone();
        c.handle = map.get(&e.handle).copied().unwrap_or(e.handle);
        for t in c.common.xdata.iter_mut().filter(|t| t.code == 1005) {
            if let Some(n) = mapped(map, &t.value) {
                t.value = n.hex();
            }
        }
        remap_hatch_sources(&mut c.kind, map);
        out.push(c);
    }
    out
}

fn remap_hatch_sources(kind: &mut EntityKind, map: &HashMap<Handle, Handle>) {
    if let EntityKind::Hatch(h) = kind {
        for l in &mut h.loops {
            for s in &mut l.sources {
                if let Some(new) = map.get(s) {
                    *s = *new;
                }
            }
        }
    }
}

/// The kept extras of the objects of `store`, for their new handles, including their own
/// extension dictionaries and references to objects copied with the block.
fn entity_extras(d: &Drawing, store: &EntityStore, map: &HashMap<Handle, Handle>) -> Vec<(Handle, ForeignExtra)> {
    store
        .iter()
        .filter_map(|e| {
            let mut x = d.foreign.entities.get(&e.handle)?.clone();
            x.xdict = x.xdict.and_then(|h| map.get(&h).copied());
            x.reactors = x.reactors.iter().filter_map(|r| map.get(r).copied()).collect();
            retarget(&mut x.xdata, map);
            retarget(&mut x.props, map);
            retarget(&mut x.tail, map);
            Some((map.get(&e.handle).copied()?, x))
        })
        .collect()
}

/// The applications whose record xdata make a block dynamic.
const DYNAMIC_APPS: [&str; 3] = ["AcDbDynamicBlockTrueName", "AcDbDynamicBlockGUID", ETAG];

/// Block `name`'s (upper case) dynamic data removed: the objects its extension dictionary owns
/// and its record's dynamic data. What a redefined block's old graph would point at is gone.
fn remove_definition(d: &mut Drawing, name: &str) {
    let key = ("BLOCK_RECORD".to_string(), name.to_string());
    let Some(xdict) = d.foreign.records.get(&key).and_then(|x| x.xdict) else { return };
    let owned: HashSet<Handle> = owned_subtree(d, xdict).into_iter().collect();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    f.objects.retain(|o| !owned.contains(&o.handle));
    let empty = f.records.get_mut(&key).is_some_and(|x| {
        x.xdict = None;
        DYNAMIC_APPS.iter().for_each(|app| strip_app(&mut x.xdata, app));
        x.is_empty()
    });
    if empty {
        f.records.remove(&key);
    }
}

/// Block `name`'s dynamic data in `d` as `host` has it (BSAVEAS leaves the edited block as it
/// was: the editor's changes to its graph belong to the copy only).
pub fn restore_definition(d: &mut Drawing, host: &Drawing, name: &str) {
    let name = name.trim().to_ascii_uppercase();
    remove_definition(d, &name);
    let key = ("BLOCK_RECORD".to_string(), name);
    let Some(record) = host.foreign.records.get(&key) else { return };
    let owned: HashSet<Handle> = record.xdict.map(|x| owned_subtree(host, x)).unwrap_or_default().into_iter().collect();
    let objects: Vec<ForeignObject> = host.foreign.objects.iter().filter(|o| owned.contains(&o.handle)).cloned().collect();
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    f.objects.extend(objects);
    f.records.insert(key, record.clone());
}

/// Block record xdata `xdata` with the dynamic block's true name and GUID replaced.
fn rename_in_xdata(xdata: &mut [RawTag], name: &str, guid: &str) {
    let mut app = String::new();
    for t in xdata {
        match t.code {
            1001 => app = t.value.to_ascii_uppercase(),
            1000 if app == "ACDBDYNAMICBLOCKTRUENAME" => t.value = name.to_string(),
            1000 if app == "ACDBDYNAMICBLOCKGUID" => t.value = guid.to_string(),
            _ => {}
        }
    }
}

/// Make block `to` a copy of dynamic block `from` (BSAVEAS): `store`, the objects it is saved
/// with, get new handles; the copy has its own evaluation graph and objects, made from the
/// original's with new handles, and its own true name and GUID. What `to` had of dynamic data goes
/// first (a block replaced by one that isn't dynamic keeps none). Returns the complete map of
/// fresh handles, including owned dictionary objects so editor XDATA can follow them too.
/// A static source does not get new handles; nothing changes when `from` is `to`.
/// Refused, changing nothing, when `from` has too many objects to copy whole.
pub fn copy_definition(d: &mut Drawing, from: &str, to: &str, store: &mut EntityStore) -> Result<HashMap<Handle, Handle>, String> {
    let (from_name, to_name) = (from.trim().to_ascii_uppercase(), to.trim().to_ascii_uppercase());
    let key = |n: &str| ("BLOCK_RECORD".to_string(), n.to_string());
    if from_name == to_name {
        return Ok(HashMap::new());
    }
    let source = d.foreign.records.get(&key(&from_name)).cloned();
    let owned = match source.as_ref().and_then(|s| s.xdict) {
        Some(xdict) if dynamic_block(d, from).is_some() => Some(whole_subtrees(d, xdict, store)?),
        _ => None,
    };
    remove_definition(d, &to_name);
    let (Some(source), Some(owned)) = (source, owned) else { return Ok(HashMap::new()) };
    let Some(xdict) = source.xdict else { return Ok(HashMap::new()) };
    let graph = dict_entry(d, xdict, "ACAD_ENHANCEDBLOCK");
    let owned_set: HashSet<Handle> = owned.iter().copied().collect();
    let mut map: HashMap<Handle, Handle> = owned.iter().map(|h| (*h, d.new_handle())).collect();
    let old_record = d.foreign.targets.iter().find(|(_, (k, n))| k == "BLOCK_RECORD" && *n == from_name).map(|(h, _)| *h);
    let new_record = record_handle(d, &to_name);
    map.extend(old_record.map(|h| (h, new_record)));
    let entities = rehandle(d, store, &mut map);
    let extras = entity_extras(d, store, &map);
    let copies: Vec<ForeignObject> = d
        .foreign
        .objects
        .iter()
        .filter(|o| owned_set.contains(&o.handle))
        .map(|o| {
            let mut c = o.clone();
            retarget(&mut c.tags, &map);
            c.handle = map.get(&o.handle).copied().unwrap_or(o.handle);
            c
        })
        .collect();
    let mut record = source;
    record.xdict = map.get(&xdict).copied();
    retarget(&mut record.xdata, &map);
    let new_graph = graph.and_then(|g| map.get(&g).copied()).unwrap_or(new_record);
    rename_in_xdata(&mut record.xdata, to.trim(), &guid(to.trim(), new_graph));
    let f = std::sync::Arc::make_mut(&mut d.foreign);
    f.objects.extend(copies);
    f.records.insert(key(&to_name), record);
    f.entities.extend(extras);
    *store = entities;
    Ok(map)
}

/// Retarget XDATA and associative hatch sources only on entities adopted by the current transfer.
/// The map must be complete:
/// one entity can name another copied later, or an object in a copied extension dictionary.
/// The numeric element IDs (1071) are not handles and must stay as they were.
fn remap_transferred_links(dst: &mut Drawing, targets: &HashSet<Handle>, map: &HashMap<Handle, Handle>, relinked: bool) {
    if targets.is_empty() {
        return;
    }
    let take = |e: &crate::Entity| {
        if !targets.contains(&e.handle) {
            return None;
        }
        let mut roomtag = false;
        let xdata = e.common.xdata.iter().any(|t| {
            if t.code == 1001 {
                roomtag = t.value.eq_ignore_ascii_case("CADCRAFT_ROOMTAG");
            }
            t.code == 1005 && !(relinked && roomtag) && mapped(map, &t.value).is_some_and(|h| h.hex() != t.value)
        });
        let hatch = match &e.kind {
            EntityKind::Hatch(h) => h.loops.iter().any(|l| l.sources.iter().any(|s| map.get(s).is_some_and(|new| new != s))),
            _ => false,
        };
        (xdata || (!relinked && hatch)).then_some(())
    };
    let update = |store: &mut EntityStore| {
        store.modify_each(take, |e, ()| {
            let mut roomtag = false;
            for t in &mut e.common.xdata {
                if t.code == 1001 {
                    roomtag = t.value.eq_ignore_ascii_case("CADCRAFT_ROOMTAG");
                }
                if t.code == 1005
                    && !(relinked && roomtag)
                    && let Some(h) = mapped(map, &t.value)
                {
                    t.value = h.hex();
                }
            }
            if !relinked {
                remap_hatch_sources(&mut e.kind, map);
            }
        });
    };
    update(&mut dst.model);
    for layout in dst.layouts.iter_mut() {
        update(&mut layout.entities);
    }
    for block in dst.blocks.values_mut() {
        if block.entities.iter().any(|e| take(e).is_some()) {
            update(&mut std::sync::Arc::make_mut(block).entities);
        }
    }
}

fn transfer_record(src: &Drawing, extra: &ForeignExtra) -> bool {
    extra.xdata.iter().any(|t| {
        t.code == 1001
            && (t.value.to_ascii_uppercase().starts_with("ACDBBLOCKREP") || DYNAMIC_APPS.iter().any(|app| t.value.eq_ignore_ascii_case(app)))
    }) || extra.xdict.and_then(|h| dict_entry(src, h, "ACAD_ENHANCEDBLOCK")).is_some()
}

/// Resolve shared records for block names differing only in case.
fn transfer_record_owners<'a>(src: &'a Drawing, blocks: &'a std::collections::BTreeMap<String, String>) -> HashMap<String, &'a str> {
    let mut first = HashMap::new();
    for from in blocks.keys() {
        let upper = from.to_ascii_uppercase();
        if src.foreign.records.get(&("BLOCK_RECORD".into(), upper.clone())).is_some_and(|x| x.xdict.is_some() || transfer_record(src, x)) {
            first.entry(upper).or_insert(from.as_str());
        }
    }
    let mut spellings: HashMap<String, Vec<&str>> = HashMap::new();
    for name in src.blocks.keys() {
        let upper = name.to_ascii_uppercase();
        if first.contains_key(&upper) {
            spellings.entry(upper).or_default().push(name.as_str());
        }
    }
    let mut owners = HashMap::new();
    if !spellings.values().any(|names| names.len() > 1) {
        return owners;
    }
    let index = src.foreign.object_index();
    for (upper, names) in spellings.into_iter().filter(|(_, names)| names.len() > 1) {
        let Some(&fallback) = first.get(&upper) else { continue };
        let tree = src
            .foreign
            .records
            .get(&("BLOCK_RECORD".into(), upper.clone()))
            .and_then(|x| x.xdict)
            .map(|root| crate::foreign::Foreign::tree_in(&index, root))
            .unwrap_or_default();

        let links: HashSet<Handle> = tree
            .iter()
            .filter_map(|h| index.get(h))
            .flat_map(|o| o.tags.iter())
            .filter(|t| crate::foreign::is_handle_group(t.code))
            .filter_map(|t| Handle::parse_hex(t.value.trim()))
            .collect();

        let linked = names.into_iter().find(|name| src.blocks.get(*name).is_some_and(|b| b.entities.iter().any(|e| links.contains(&e.handle))));

        owners.insert(upper, linked.unwrap_or(fallback));
    }
    owners
}

/// Refuse a clipboard payload that cannot carry all of its owned objects. The definitions
/// drawing contains only reachable blocks; a paste can adopt any subset of these blocks.
pub fn validate_transfer(src: &Drawing, entities: impl IntoIterator<Item = Handle>) -> Result<(), String> {
    let roots = src
        .blocks
        .keys()
        .filter_map(|name| src.foreign.records.get(&("BLOCK_RECORD".to_string(), name.to_ascii_uppercase())))
        .filter(|extra| extra.xdict.is_some() || transfer_record(src, extra))
        .filter_map(|extra| extra.xdict)
        .chain(
            entities
                .into_iter()
                .chain(src.blocks.values().flat_map(|b| b.entities.iter().map(|e| e.handle)))
                .filter_map(|h| src.foreign.entities.get(&h)?.xdict),
        );
    owned_subtrees(src, roots).map(|_| ())
}

/// Carry dynamic definitions and per-insert values between drawings, translating the
/// source handles only after every block and entity has received its destination handle.
pub fn transfer(
    src: &Drawing,
    dst: &mut Drawing,
    blocks: &std::collections::BTreeMap<String, String>,
    handles: HashMap<Handle, Handle>,
) -> Result<usize, String> {
    transfer_impl(src, dst, blocks, handles, false, true).map(|(cleared, _)| cleared)
}

/// Transfer dictionaries when the engine has already relinked hatch associations.
/// Room-label XDATA is handled by the engine's room-label relinker, not by this transfer.
pub fn transfer_relinked(
    src: &Drawing,
    dst: &mut Drawing,
    blocks: &std::collections::BTreeMap<String, String>,
    handles: HashMap<Handle, Handle>,
) -> Result<usize, String> {
    transfer_impl(src, dst, blocks, handles, true, true).map(|(cleared, _)| cleared)
}

/// Transfer clipboard dictionaries, returning the complete handle map. The engine relinks
/// entity associations and XDATA itself so same-drawing references are retained and foreign
/// references without a destination are cleared, without remapping a handle twice.
pub fn transfer_for_clipboard(
    src: &Drawing,
    dst: &mut Drawing,
    blocks: &std::collections::BTreeMap<String, String>,
    handles: HashMap<Handle, Handle>,
) -> Result<HashMap<Handle, Handle>, String> {
    transfer_impl(src, dst, blocks, handles, true, false).map(|(_, handles)| handles)
}

fn transfer_impl(
    src: &Drawing,
    dst: &mut Drawing,
    blocks: &std::collections::BTreeMap<String, String>,
    mut handles: HashMap<Handle, Handle>,
    relinked: bool,
    remap_xdata: bool,
) -> Result<(usize, HashMap<Handle, Handle>), String> {
    let owners = transfer_record_owners(src, blocks);
    let owns = |from: &str| owners.get(&from.to_ascii_uppercase()).is_none_or(|owner| *owner == from);
    let targets: HashSet<Handle> = handles.values().copied().collect();
    let key = |name: &str| ("BLOCK_RECORD".to_string(), name.to_ascii_uppercase());
    let mut records = Vec::new();
    let mut inserts = Vec::new();
    let mut roots = HashSet::new();
    for (from, to) in blocks {
        if !owns(from) {
            continue;
        }
        let Some(extra) = src.foreign.records.get(&key(from)) else { continue };
        if extra.xdict.is_none() && !transfer_record(src, extra) {
            continue;
        }
        roots.extend(extra.xdict);
        records.push((to.clone(), extra.clone()));
    }
    for (&old, &new) in &handles {
        let Some(extra) = src.foreign.entities.get(&old) else { continue };
        if extra.xdict.is_some() || extra.xdata.iter().any(|t| t.code == 1001 && t.value.eq_ignore_ascii_case(ETAG)) {
            roots.extend(extra.xdict);
            inserts.push((new, extra.clone()));
        }
    }
    if records.is_empty() && inserts.is_empty() {
        if remap_xdata {
            remap_transferred_links(dst, &targets, &handles, relinked);
        }
        return Ok((0, handles));
    }
    let owned: HashSet<Handle> = owned_subtrees(src, roots)?.into_iter().collect();
    // Resolve named records using the same allow-list as the engine's drawing merge.
    // Anonymous blocks are only equivalent when explicitly copied by this transfer.
    let renamed: HashMap<_, _> =
        blocks.iter().filter(|(from, _)| owns(from)).map(|(from, to)| (from.to_ascii_uppercase(), to.to_ascii_uppercase())).collect();
    let mut roles: HashMap<_, _> = dst.foreign.targets.iter().map(|(h, role)| (role.clone(), *h)).collect();
    let block_names: HashSet<_> = dst.blocks.keys().map(|n| n.to_ascii_uppercase()).collect();
    let layers: HashSet<_> = dst.layers.iter().map(|l| l.name.to_ascii_uppercase()).collect();
    let linetypes: HashSet<_> = dst.linetypes.iter().map(|l| l.name.to_ascii_uppercase()).collect();
    let styles: HashSet<_> = dst.text_styles.iter().map(|l| l.name.to_ascii_uppercase()).collect();
    let dims: HashSet<_> = dst.dim_styles.iter().map(|l| l.name.to_ascii_uppercase()).collect();
    for (old, (kind, name)) in &src.foreign.targets {
        let upper = name.to_ascii_uppercase();
        let block_role = matches!(kind.as_str(), "BLOCK_RECORD" | "BLOCK" | "ENDBLK");
        let renamed_to = block_role.then(|| renamed.get(&upper)).flatten();
        let to = renamed_to.unwrap_or(&upper);
        let allowed = match kind.as_str() {
            "BLOCK_RECORD" | "BLOCK" | "ENDBLK" => (renamed_to.is_some() || !to.starts_with('*')) && block_names.contains(to),
            "LAYER" => layers.contains(to),
            "LTYPE" => linetypes.contains(to),
            "STYLE" => styles.contains(to),
            "DIMSTYLE" => dims.contains(to),
            _ => false,
        };
        if allowed {
            let role = (kind.clone(), to.clone());
            let h = *roles.entry(role.clone()).or_insert_with(|| {
                let h = dst.new_handle();
                std::sync::Arc::make_mut(&mut dst.foreign).targets.insert(h, role);
                h
            });
            handles.insert(*old, h);
        }
    }
    for o in src.foreign.objects.iter().filter(|o| owned.contains(&o.handle)) {
        handles.insert(o.handle, dst.new_handle());
    }
    // A field's dictionary is copied with its entity. If needed, also install the drawing's
    // field-list object, referring only to fields adopted by this transfer.
    let field_list = if src.foreign.objects.iter().any(|o| owned.contains(&o.handle) && o.kind == "FIELD")
        && !dst.foreign.objects.iter().any(|o| o.kind == "FIELDLIST")
    {
        src.foreign.objects.iter().find(|o| o.kind == "FIELDLIST").map(|o| {
            let h = dst.new_handle();
            let nod = dst.new_handle();
            handles.insert(o.handle, h);
            (o, h, nod)
        })
    } else {
        None
    };
    let translate = |tags: &mut [RawTag]| {
        let mut cleared = 0;
        for t in tags.iter_mut().filter(|t| is_handle_code(t.code) || t.code == 1005) {
            if let Some(h) = Handle::parse_hex(&t.value) {
                if h != Handle(0) && !handles.contains_key(&h) {
                    cleared += 1;
                }
                t.value = handles.get(&h).copied().unwrap_or(Handle(0)).hex();
            }
        }
        cleared
    };
    let mut cleared = 0;
    let f = std::sync::Arc::make_mut(&mut dst.foreign);
    for o in src.foreign.objects.iter().filter(|o| owned.contains(&o.handle)) {
        let mut copy = o.clone();
        cleared += translate(&mut copy.tags);
        copy.handle = handles[&o.handle];
        if crate::foreign::old_visual_style(o) {
            f.style_sources.insert(copy.handle, src.foreign.style_source(o.handle));
        }
        f.objects.push(copy);
    }
    if let Some(list) = f.objects.iter_mut().find(|o| o.kind == "FIELDLIST") {
        for field in src.foreign.objects.iter().filter(|o| o.kind == "FIELD" && owned.contains(&o.handle)) {
            list.tags.push(super::write::tag(330, handles[&field.handle].hex()));
        }
    }
    if let Some((list, h, nod)) = field_list {
        let mut copy = list.clone();
        copy.handle = h;
        translate(&mut copy.tags);
        if let Some(t) = copy.tags.iter_mut().find(|t| t.code == 330) {
            t.value = nod.hex();
        }
        f.targets.insert(nod, ("NOD".into(), String::new()));
        f.dictionary.push(("ACAD_FIELDLIST".into(), h));
        f.objects.push(copy);
    }
    let remap_extra = |mut extra: ForeignExtra| {
        extra.xdict = extra.xdict.and_then(|h| handles.get(&h).copied());
        extra.reactors = extra.reactors.iter().filter_map(|h| handles.get(h).copied()).collect();
        translate(&mut extra.xdata);
        translate(&mut extra.props);
        translate(&mut extra.tail);
        extra
    };
    for (to, extra) in records {
        let mut x = remap_extra(extra);
        if let Some(dict) = x.xdict {
            rename_in_xdata(&mut x.xdata, &to, &guid(&to, dict));
        }
        f.records.insert(key(&to), x);
    }
    for (h, extra) in inserts {
        f.entities.insert(h, remap_extra(extra));
    }
    for class in &src.foreign.classes {
        let name = class.iter().find(|t| t.code == 1);
        if name.is_some() && !f.classes.iter().any(|c| c.iter().find(|t| t.code == 1) == name) {
            f.classes.push(class.clone());
        }
    }
    if remap_xdata {
        remap_transferred_links(dst, &targets, &handles, relinked);
    }
    Ok((cleared, handles))
}

#[cfg(test)]
mod copy_integrity_tests {
    use super::*;
    use crate::dynblock::{ParameterSpec, add_parameter};
    use crate::geom::Vec3;
    use crate::{Block, Entity, Insert, Line};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use super::super::write::tag;

    fn line(h: Handle) -> Entity {
        Entity::new(h, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) }))
    }

    #[test]
    fn bsaveas_copies_owned_entity_dictionaries() {
        let mut d = Drawing::new_metric();
        d.blocks.insert("B".into(), Arc::new(Block::new("B")));
        add_parameter(&mut d, "B", &ParameterSpec::Point { at: Vec3::ZERO, label: None, label_at: Vec3::ZERO, grips: 1 }).unwrap();
        let (h, dict, child) = (d.new_handle(), d.new_handle(), d.new_handle());
        let mut store = EntityStore::new();
        let mut e = Entity::new(h, EntityKind::Insert(Insert { block: "Nested".into(), ..Default::default() }));
        e.common.xdata = vec![tag(1001, ETAG), tag(1071, 42), tag(1005, h.hex()), tag(1005, child.hex())];
        store.push(e);
        let (attr, field_dict, field) = (d.new_handle(), d.new_handle(), d.new_handle());
        let definition = serde_json::from_value(serde_json::json!({
            "tag": "A",
            "text": { "insert": [0, 0, 0], "height": 1.0, "value": "1" }
        }))
        .unwrap();
        store.push(Entity::new(attr, EntityKind::AttDef(definition)));
        let f = Arc::make_mut(&mut d.foreign);
        f.entities.insert(h, ForeignExtra { xdict: Some(dict), ..Default::default() });
        f.objects.push(ForeignObject {
            handle: dict,
            kind: "DICTIONARY".into(),
            tags: vec![tag(5, dict.hex()), tag(330, h.hex()), tag(3, "AcDbBlockRepresentation"), tag(360, child.hex())],
        });
        f.objects.push(ForeignObject {
            handle: child,
            kind: "XRECORD".into(),
            tags: vec![tag(5, child.hex()), tag(330, dict.hex()), tag(1001, ETAG), tag(1005, h.hex()), tag(1071, 42)],
        });
        f.entities.insert(attr, ForeignExtra { xdict: Some(field_dict), ..Default::default() });
        f.objects.push(ForeignObject {
            handle: field_dict,
            kind: "DICTIONARY".into(),
            tags: vec![tag(5, field_dict.hex()), tag(330, attr.hex()), tag(3, "ACAD_FIELD"), tag(360, field.hex())],
        });
        f.objects.push(ForeignObject {
            handle: field,
            kind: "FIELD".into(),
            tags: vec![tag(5, field.hex()), tag(330, field_dict.hex()), tag(331, h.hex())],
        });
        let old = d.foreign.clone();
        let map = copy_definition(&mut d, "B", "C", &mut store).unwrap();
        let (new_h, new_dict, new_child) = (map[&h], map[&dict], map[&child]);
        assert_ne!(h, new_h);
        assert_ne!(dict, new_dict);
        assert_ne!(child, new_child);
        assert_eq!(d.foreign.entities[&h], old.entities[&h]);
        assert_eq!(d.foreign.entities[&new_h].xdict, Some(new_dict));
        let object = |h| d.foreign.objects.iter().find(|o| o.handle == h).unwrap();
        assert_eq!(owner_of(object(new_dict)), Some(new_h));
        assert_eq!(owner_of(object(new_child)), Some(new_dict));
        assert_eq!(object(new_dict).tags[3].value, new_child.hex());
        assert_eq!(object(new_child).tags[3].value, new_h.hex());
        assert_eq!(object(new_child).tags[4].value, "42");
        let e = store.get(new_h).unwrap();
        assert_eq!(e.common.xdata[1].value, "42");
        assert_eq!(e.common.xdata[2].value, new_h.hex());
        assert_eq!(e.common.xdata[3].value, new_child.hex());
        assert_eq!(object(dict).tags[3].value, child.hex());
        assert_eq!(d.foreign.entities[&map[&attr]].xdict, Some(map[&field_dict]));
        assert_ne!(map[&field_dict], field_dict);
        assert_ne!(map[&field], field);
        assert_eq!(owner_of(object(map[&field_dict])), Some(map[&attr]));
        assert_eq!(owner_of(object(map[&field])), Some(map[&field_dict]));
        assert_eq!(object(map[&field]).tags[2].value, new_h.hex());
        assert_eq!(d.foreign.entities[&attr].xdict, Some(field_dict));
    }

    #[test]
    fn transfer_preserves_a_field_dictionary_with_its_element_tag() {
        let mut src = Drawing::new_metric();
        let mut dst = Drawing::new_metric();
        let (old, dict, field, list, nod) = (src.new_handle(), src.new_handle(), src.new_handle(), src.new_handle(), src.new_handle());
        let f = Arc::make_mut(&mut src.foreign);
        f.entities.insert(old, ForeignExtra { xdict: Some(dict), xdata: vec![tag(1001, ETAG), tag(1071, 42)], ..Default::default() });
        f.objects.extend([
            ForeignObject {
                handle: dict,
                kind: "DICTIONARY".into(),
                tags: vec![tag(5, dict.hex()), tag(330, old.hex()), tag(3, "ACAD_FIELD"), tag(360, field.hex())],
            },
            ForeignObject { handle: field, kind: "FIELD".into(), tags: vec![tag(5, field.hex()), tag(330, dict.hex()), tag(331, old.hex())] },
            ForeignObject { handle: list, kind: "FIELDLIST".into(), tags: vec![tag(5, list.hex()), tag(330, nod.hex()), tag(330, field.hex())] },
        ]);
        validate_transfer(&src, [old]).unwrap();
        for _ in 0..64 {
            dst.new_handle();
        }
        let new = dst.new_handle();
        let definition = serde_json::from_value(serde_json::json!({
            "tag": "A",
            "text": { "insert": [0, 0, 0], "height": 1.0, "value": "1" }
        }))
        .unwrap();
        dst.model.push(Entity::new(new, EntityKind::AttDef(definition)));
        transfer(&src, &mut dst, &BTreeMap::new(), HashMap::from([(old, new)])).unwrap();
        let extra = &dst.foreign.entities[&new];
        assert_eq!(extra.xdata[1].value, "42");
        let root = extra.xdict.unwrap();
        let object = |h| dst.foreign.objects.iter().find(|o| o.handle == h).unwrap();
        let copied_field = Handle::parse_hex(&object(root).tags[3].value).unwrap();
        assert_ne!(root, dict);
        assert_ne!(copied_field, field);
        assert_eq!(owner_of(object(root)), Some(new));
        assert_eq!(owner_of(object(copied_field)), Some(root));
        assert_eq!(object(copied_field).tags[2].value, new.hex());
        let copied_list = dst.foreign.dictionary.iter().find(|(n, _)| n == "ACAD_FIELDLIST").unwrap().1;
        assert_eq!(object(copied_list).tags[2].value, copied_field.hex());
        let next = dst.new_handle();
        let mut entity = dst.model.get(new).unwrap().as_ref().clone();
        entity.handle = next;
        dst.model.push(entity);
        transfer(&src, &mut dst, &BTreeMap::new(), HashMap::from([(old, next)])).unwrap();
        let list = dst.foreign.objects.iter().find(|o| o.handle == copied_list).unwrap();
        assert_eq!(list.tags.len(), 4);
        assert_ne!(list.tags[2].value, list.tags[3].value);
    }

    #[test]
    fn transfer_preflight_refuses_missing_roots_and_aggregate_overflow() {
        let mut src = Drawing::new_metric();
        let (a, b, first, second) = (src.new_handle(), src.new_handle(), src.new_handle(), src.new_handle());
        let f = Arc::make_mut(&mut src.foreign);
        f.entities.insert(a, ForeignExtra { xdict: Some(first), ..Default::default() });
        f.entities.insert(b, ForeignExtra { xdict: Some(second), ..Default::default() });
        assert!(validate_transfer(&src, [a]).is_err());
        let f = Arc::make_mut(&mut src.foreign);
        for h in [first, second] {
            f.objects.push(ForeignObject { handle: h, kind: "DICTIONARY".into(), tags: Vec::new() });
        }
        f.objects.extend((0..MAX_COPIED - 2).map(|i| ForeignObject {
            handle: Handle(0x100000 + i as u64),
            kind: "XRECORD".into(),
            tags: vec![tag(330, if i % 2 == 0 { first.hex() } else { second.hex() })],
        }));
        validate_transfer(&src, [a]).unwrap();
        validate_transfer(&src, [b]).unwrap();
        assert!(validate_transfer(&src, [a, b]).is_err());
        let mut dst = Drawing::new_metric();
        let (na, nb) = (dst.new_handle(), dst.new_handle());
        let before = dst.clone();
        assert!(transfer(&src, &mut dst, &BTreeMap::new(), HashMap::from([(a, na), (b, nb)])).is_err());
        assert_eq!(dst, before);
    }

    #[test]
    fn transfer_preserves_element_ids_and_retargets_only_adopted_entities() {
        let src = Drawing::new_metric();
        let mut dst = Drawing::new_metric();
        let old_a = Handle(0x1000);
        let old_b = Handle(0x1001);
        let (new_a, new_b, untouched) = (dst.new_handle(), dst.new_handle(), dst.new_handle());
        let mut a = line(new_a);
        a.common.xdata = vec![tag(1001, ETAG), tag(1071, 42), tag(1005, old_a.hex()), tag(1005, old_b.hex())];
        let mut b = line(new_b);
        b.common.xdata = vec![tag(1001, ETAG), tag(1071, 43), tag(1005, old_b.hex()), tag(1005, old_a.hex())];
        let mut other = line(untouched);
        other.common.xdata = a.common.xdata.clone();
        let original = other.common.xdata.clone();
        dst.model.push(a);
        dst.model.push(other);
        let mut block = Block::new("Imported");
        block.entities.push(b);
        dst.blocks.insert("Imported".into(), Arc::new(block));
        transfer(&src, &mut dst, &BTreeMap::new(), HashMap::from([(old_a, new_a), (old_b, new_b)])).unwrap();
        let a = dst.entity(new_a).unwrap();
        assert_eq!(a.common.xdata[1].value, "42");
        assert_eq!(a.common.xdata[2].value, new_a.hex());
        assert_eq!(a.common.xdata[3].value, new_b.hex());
        let b = dst.block("Imported").unwrap().entities.get(new_b).unwrap();
        assert_eq!(b.common.xdata[1].value, "43");
        assert_eq!(b.common.xdata[2].value, new_b.hex());
        assert_eq!(b.common.xdata[3].value, new_a.hex());
        assert_eq!(dst.entity(untouched).unwrap().common.xdata, original);
    }

    #[test]
    fn transfer_retargets_only_adopted_hatch_sources() {
        let src = Drawing::new_metric();
        let mut dst = Drawing::new_metric();
        let old_boundary = Handle(0x1000);
        let old_hatch = Handle(0x1001);
        let (boundary, hatch, untouched) = (dst.new_handle(), dst.new_handle(), dst.new_handle());
        let make = |h| {
            let kind = crate::Hatch {
                pattern: "SOLID".into(),
                solid: true,
                loops: vec![crate::HatchLoop { vertices: Vec::new(), outer: true, boundary_flags: None, sources: vec![old_boundary] }],
                scale: 1.0,
                angle: 0.0,
                associative: true,
                style: 0,
                elevation: 0.0,
                gradient: None,
                origin: Default::default(),
                background: None,
                pattern_lines: Vec::new(),
                pixel_size: None,
            };
            Entity::new(h, EntityKind::Hatch(kind))
        };
        dst.model.push(make(untouched));
        let mut b = Block::new("Imported");
        b.entities.push(line(boundary));
        b.entities.push(make(hatch));
        dst.blocks.insert("Imported".into(), Arc::new(b));
        transfer(&src, &mut dst, &BTreeMap::new(), HashMap::from([(old_boundary, boundary), (old_hatch, hatch)])).unwrap();
        let EntityKind::Hatch(imported) = &dst.block("Imported").unwrap().entities.get(hatch).unwrap().kind else { panic!("expected hatch") };
        assert_eq!(imported.loops[0].sources, [boundary]);
        let EntityKind::Hatch(existing) = &dst.entity(untouched).unwrap().kind else { panic!("expected hatch") };
        assert_eq!(existing.loops[0].sources, [old_boundary]);
    }

    #[test]
    fn clipboard_transfer_returns_handles_without_retargeting_entity_xdata() {
        let src = Drawing::new_metric();
        let mut dst = Drawing::new_metric();
        let old_a = Handle(0x1000);
        let new_a = dst.new_handle();
        let new_b = dst.new_handle();
        let old_b = new_a;
        let mut e = line(new_a);
        e.common.xdata = vec![tag(1001, ETAG), tag(1071, 42), tag(1005, old_a.hex()), tag(1005, old_b.hex())];
        let original = e.common.xdata.clone();
        dst.model.push(e);
        dst.model.push(line(new_b));
        let map = transfer_for_clipboard(&src, &mut dst, &BTreeMap::new(), HashMap::from([(old_a, new_a), (old_b, new_b)])).unwrap();
        assert_eq!((map[&old_a], map[&old_b]), (new_a, new_b));
        assert_eq!(dst.entity(new_a).unwrap().common.xdata, original);
    }

    #[test]
    fn transfer_relinked_does_not_retarget_hatches_or_room_labels_twice() {
        let src = Drawing::new_metric();
        let mut dst = Drawing::new_metric();
        let boundary = dst.new_handle();
        let hatch = dst.new_handle();
        let old_boundary = Handle(0x1000);
        // This source handle happens to equal the boundary's new handle.
        let old_hatch = boundary;
        let kind = crate::Hatch {
            pattern: "SOLID".into(),
            solid: true,
            loops: vec![crate::HatchLoop { vertices: Vec::new(), outer: true, boundary_flags: None, sources: vec![boundary] }],
            scale: 1.0,
            angle: 0.0,
            associative: true,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Default::default(),
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
        };
        let mut e = Entity::new(hatch, EntityKind::Hatch(kind));
        e.common.xdata = vec![tag(1001, "CADCRAFT_ROOMTAG"), tag(1005, old_hatch.hex()), tag(1001, ETAG), tag(1005, old_hatch.hex())];
        dst.model.push(line(boundary));
        dst.model.push(e);
        transfer_relinked(&src, &mut dst, &BTreeMap::new(), HashMap::from([(old_boundary, boundary), (old_hatch, hatch)])).unwrap();
        let e = dst.entity(hatch).unwrap();
        let EntityKind::Hatch(h) = &e.kind else { panic!("expected hatch") };
        assert_eq!(h.loops[0].sources, [boundary]);
        assert_eq!(e.common.xdata[1].value, old_hatch.hex());
        assert_eq!(e.common.xdata[3].value, hatch.hex());
    }

    #[test]
    fn transfer_retargets_xdata_after_allocating_foreign_handles() {
        let mut src = Drawing::new_metric();
        let mut dst = Drawing::new_metric();
        src.blocks.insert("B".into(), Arc::new(Block::new("B")));
        add_parameter(&mut src, "B", &ParameterSpec::Point { at: Vec3::ZERO, label: None, label_at: Vec3::ZERO, grips: 1 }).unwrap();
        let old = src.new_handle();
        let root = src.foreign.records[&("BLOCK_RECORD".into(), "B".into())].xdict.unwrap();
        // Destination handles must differ even if the two drawings start with the same seed.
        for _ in 0..64 {
            dst.new_handle();
        }
        let new = dst.new_handle();
        let mut entity = line(new);
        entity.common.xdata = vec![tag(1001, ETAG), tag(1071, 42), tag(1005, old.hex()), tag(1005, root.hex())];
        let mut block = Block::new("C");
        block.entities.push(entity);
        dst.blocks.insert("C".into(), Arc::new(block));
        transfer(&src, &mut dst, &BTreeMap::from([("B".into(), "C".into())]), HashMap::from([(old, new)])).unwrap();
        let new_root = dst.foreign.records[&("BLOCK_RECORD".into(), "C".into())].xdict.unwrap();
        assert_ne!(root, new_root);
        let mut store = dst.block("C").unwrap().entities.clone();
        let before = store.get(new).unwrap().common.xdata.clone();
        assert_eq!(before[1].value, "42");
        assert_eq!(before[2].value, new.hex());
        assert_eq!(before[3].value, new_root.hex());
        super::super::write::tag_elements(&mut dst, "C", &mut store);
        assert_eq!(store.get(new).unwrap().common.xdata, before);
    }
}
