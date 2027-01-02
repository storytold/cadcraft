//! The names blocks take in a DWG.
//!
//! A drawing can hold two blocks whose names differ only in the case of their letters (`TAG` and
//! `tag`): a DXF of another program can, and each reference draws the one it spells. A DWG finds
//! a block by its name without case, so it would keep one of the two, and every reference to the
//! other would draw the wrong block. The DWG gets the second under a free name (`tag_2`), and the
//! references to it follow; a standard arrowhead (`_Dot`) gets underscores instead of a number
//! (`_Dot_`), as it is known by its letters and digits. The open drawing keeps its names.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::foreign::{Foreign, ForeignKey, is_handle_group};
use cadcraft_doc::{DimStyle, Drawing, EntityKind, Handle, Layer, Layout, Linetype};
use serde_json::Value;

/// The longest part of a name a number is added to, in bytes: the whole stays within the 255 a
/// block name may have.
const MAX_BASE: usize = 240;

/// `name` as a DWG compares it (`acadrust::tables::normalize_name`): each letter in upper case
/// when that is one letter, and a letter outside ASCII never turned into an ASCII one.
fn folded(name: &str) -> String {
    let upper = |c: char| {
        let mut up = c.to_uppercase();
        match (up.next(), up.next()) {
            (Some(u), None) if c.is_ascii() || !u.is_ascii() => u,
            _ => c,
        }
    };
    name.chars().map(upper).collect()
}

/// The blocks a DWG can't hold under their own names, and the names it holds them under. Of the
/// names a DWG takes for one, an xref's stays, as its layers and linetypes have it before theirs
/// (`site|WALLS`), else the first in name order. Blocks a file doesn't keep (an xref's own) and
/// the paper spaces are left out.
pub(super) fn renames(d: &Drawing) -> BTreeMap<String, String> {
    let mut taken = HashSet::new();
    let mut second = Vec::new();
    let is_xref = |name: &&String| d.blocks.get(*name).is_some_and(|b| b.xref_path.is_some());
    let (xrefs, others): (Vec<_>, Vec<_>) = d.blocks.keys().filter(|n| !crate::dxf_xref::dependent(n)).partition(is_xref);
    for name in xrefs.into_iter().chain(others) {
        let key = folded(name);
        if !key.starts_with("*PAPER_SPACE") && !taken.insert(key) {
            second.push(name);
        }
    }
    if second.is_empty() {
        return BTreeMap::new();
    }
    // The block of a layout has a name too, which no new name may take.
    taken.extend(Layout::block_record_names(&d.paper_space_layouts()).iter().map(|n| folded(n)));
    // Nor may one take the layers and linetypes an xref had that is gone (`site_2|WALLS`).
    let symbols = d.layers.iter().map(|l| &l.name).chain(d.linetypes.iter().map(|t| &t.name));
    taken.extend(symbols.filter_map(|n| Some(folded(n.split_once('|')?.0))));
    // Nor one that an object names and no block has: the object would draw this one.
    let named = RefCell::new(HashSet::new());
    let note = |name: &str| {
        named.borrow_mut().insert(folded(name));
        None
    };
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(d.blocks.values().map(|b| &b.entities));
    for e in stores.flat_map(|s| s.iter()) {
        repointed(&e.kind, &note);
    }
    // The arrowheads of the styles and the header, and the blocks of the arrays: `apart` repoints
    // these too.
    for style in &d.dim_styles {
        for arrow in [&style.arrow_block, &style.arrow_block1, &style.arrow_block2, &style.leader_arrow_block] {
            note(arrow.trim());
        }
    }
    for var in ["DIMBLK", "DIMBLK1", "DIMBLK2", "DIMLDRBLK"] {
        if let Some(name) = d.header.get(var).and_then(|v| v.as_str()) {
            note(name.trim());
        }
    }
    for array in d.blocks.values().filter_map(|b| b.array.as_ref()) {
        for name in std::iter::once(&array.source).chain(array.replaced.iter().map(|r| &r.block)) {
            note(name.trim());
        }
    }
    taken.extend(named.into_inner());
    // The next number to try per base: the ones below it are taken, so many names of one base
    // cost one search between them.
    let mut next: HashMap<String, usize> = HashMap::new();
    let mut out = BTreeMap::new();
    for name in second {
        // A generated name is a prefix and a number (`*U7`).
        let generated = name.starts_with('*');
        let base = if generated { name.trim_end_matches(|c: char| c.is_ascii_digit()) } else { name };
        let base = &base[..base.floor_char_boundary(MAX_BASE)];
        // A standard arrowhead is known by its letters and digits (`Arrowhead::parse`), so a number
        // would make it another one (`_Dot_2` is not `_Dot`, `_Origin_2` is `_Origin2`): its new
        // name only adds underscores (`_Dot_`, `_Dot__`).
        let arrow = !generated && crate::dxf_ext::arrow_block_name(name).is_some();
        let number = next.entry(folded(base)).or_insert(2);
        let to = loop {
            let to = if generated {
                format!("{base}{number}")
            } else if arrow {
                let added = *number - 1;
                // The name stays within the 255 bytes; only its letters and digits count.
                let kept = if name.len() + added <= 255 { name.clone() } else { name.chars().filter(char::is_ascii_alphanumeric).collect() };
                format!("{kept}{}", "_".repeat(added))
            } else {
                format!("{base}_{number}")
            };
            *number += 1;
            if taken.insert(folded(&to)) {
                break to;
            }
        };
        out.insert(name.clone(), to);
    }
    out
}

/// The drawing a DWG is written from: `d` with every block under a name of its own ([`renames`]).
/// `None` when the names are apart already.
pub(super) fn apart(d: &Drawing) -> Option<Drawing> {
    let names = renames(d);
    if names.is_empty() {
        return None;
    }
    // The new name of the block a reference draws, if it has one.
    let new = |name: &str| {
        let key = if d.blocks.contains_key(name) { name } else { &d.block(name)?.name };
        names.get(key).cloned()
    };
    let mut out = d.clone();
    // The handles given out here are the file's: the open drawing goes on where it was.
    out.detach_floor();
    for (from, to) in names.iter().rev() {
        if let Some(mut block) = out.blocks.remove(from) {
            Arc::make_mut(&mut block).name.clone_from(to);
            out.blocks.insert(to.clone(), block);
        }
        // What is kept for a block goes by its name without ASCII case: where another block still
        // has that name, also one that gets its new name after this, only what is known to be this
        // one's follows it. So what is not known goes to the first of them, hence the order.
        let twin = out.blocks.keys().any(|n| n.eq_ignore_ascii_case(from));
        Foreign::rename_block(&mut out.foreign, from, to, twin);
    }
    for var in ["DIMBLK", "DIMBLK1", "DIMBLK2", "DIMLDRBLK"] {
        if let Some(to) = out.header.get(var).and_then(|v| new(v.as_str()?.trim())) {
            out.header.set_str(var, &to);
        }
    }
    for style in &mut out.dim_styles {
        for arrow in [&mut style.arrow_block, &mut style.arrow_block1, &mut style.arrow_block2, &mut style.leader_arrow_block] {
            if let Some(to) = new(arrow.trim()) {
                *arrow = to;
            }
        }
    }
    // The xrefs that still have their layers under their own names.
    let mut xrefs: Vec<&String> = d.blocks.iter().filter(|(n, b)| b.xref_path.is_some() && !crate::dxf_xref::dependent(n)).map(|(n, _)| n).collect();
    for (from, to) in &names {
        if d.blocks.get(from).is_some_and(|b| b.xref_path.is_some()) {
            xrefs.retain(|n| *n != from);
            layers_of_xref(&mut out, from, to, xrefs.iter().any(|n| n.eq_ignore_ascii_case(from)));
        }
    }
    let take = |e: &cadcraft_doc::Entity| repointed(&e.kind, &new);
    out.model.modify_each(take, |e, kind| e.kind = kind);
    for layout in &mut out.layouts {
        layout.entities.modify_each(take, |e, kind| e.kind = kind);
    }
    for block in out.blocks.values_mut() {
        let array =
            block.array.as_ref().is_some_and(|a| std::iter::once(&a.source).chain(a.replaced.iter().map(|r| &r.block)).any(|n| new(n).is_some()));
        if !array && !block.entities.iter().any(|e| take(e).is_some()) {
            continue;
        }
        let block = Arc::make_mut(block);
        block.entities.modify_each(take, |e, kind| e.kind = kind);
        let Some(array) = &mut block.array else { continue };
        for name in std::iter::once(&mut array.source).chain(array.replaced.iter_mut().map(|r| &mut r.block)) {
            if let Some(to) = new(name) {
                *name = to;
            }
        }
    }
    Some(out)
}

/// The host's settings for the layers of xref `from` (`site|WALLS`), for the xref under its new
/// name `to`: the layers and their linetypes, what the viewports and the layer states set for
/// them, and what is kept for them. Two xrefs whose names differ only in the case of ASCII letters
/// have one set of layers between them in the open drawing (`shared`), so `to` gets a copy;
/// otherwise the layers are the xref's own and take its new name, also where the host names them.
fn layers_of_xref(d: &mut Drawing, from: &str, to: &str, shared: bool) {
    let its = |name: &str| {
        let (xref, own) = name.split_once('|')?;
        xref.eq_ignore_ascii_case(from).then(|| format!("{to}|{own}"))
    };
    rename_or_copy(&mut d.linetypes, shared, |t: &Linetype| Some(Linetype { name: its(&t.name)?, ..t.clone() }));
    let layer = |l: &Layer| Some(Layer { name: its(&l.name)?, linetype: its(&l.linetype).unwrap_or_else(|| l.linetype.clone()), ..l.clone() });
    rename_or_copy(&mut d.layers, shared, layer);
    for state in &mut d.layer_states {
        rename_or_copy(&mut state.layers, shared, layer);
        if let Some(current) = its(&state.current).filter(|_| !shared) {
            state.current = current;
        }
    }
    let in_viewport = |e: &cadcraft_doc::Entity| {
        let EntityKind::Viewport(v) = &e.kind else { return None };
        if !v.frozen_layers.iter().chain(v.layer_colors.iter().map(|(l, _)| l)).any(|l| its(l).is_some()) {
            return None;
        }
        let mut v = v.clone();
        rename_or_copy(&mut v.frozen_layers, shared, |l| its(l));
        rename_or_copy(&mut v.layer_colors, shared, |(l, color)| Some((its(l)?, *color)));
        Some(EntityKind::Viewport(v))
    };
    for layout in &mut d.layouts {
        layout.entities.modify_each(in_viewport, |e, kind| e.kind = kind);
    }
    let role = |(kind, name): &ForeignKey| {
        let kept = kind == "LAYER" || kind == "LTYPE";
        Some((kind.clone(), its(name).filter(|_| kept)?.to_ascii_uppercase()))
    };
    if shared {
        copy_kept(d, role);
        return;
    }
    // The host can draw on them, and give their linetypes to its own layers.
    let follow = |name: &mut String| {
        if let Some(renamed) = its(name) {
            *name = renamed;
        }
    };
    d.layers.iter_mut().chain(d.layer_states.iter_mut().flat_map(|s| &mut s.layers)).for_each(|l| follow(&mut l.linetype));
    d.dim_styles.iter_mut().for_each(|s| [&mut s.dim_linetype, &mut s.ext_linetype1, &mut s.ext_linetype2].into_iter().for_each(follow));
    for var in ["CLAYER", "CELTYPE"] {
        if let Some(renamed) = d.header.get(var).and_then(|v| its(v.as_str()?)) {
            d.header.set_str(var, &renamed);
        }
    }
    let on_them = |e: &cadcraft_doc::Entity| {
        let used = |name: &Option<String>| name.as_deref().is_some_and(|n| its(n).is_some());
        let attribs = if let EntityKind::Insert(i) = &e.kind { &i.attribs[..] } else { &[] };
        let definition = if let EntityKind::AttDef(a) = &e.kind { Some(a) } else { None };
        let in_attribs = attribs.iter().chain(definition).any(|a| used(&a.props.layer) || used(&a.props.linetype));
        let overrides = match &e.kind {
            EntityKind::Dimension(dm) => Some(&dm.overrides),
            EntityKind::Leader(l) => Some(&l.overrides),
            _ => None,
        };
        let in_overrides = overrides.into_iter().flatten().any(|(key, v)| linetype_field(key) && v.as_str().is_some_and(|n| its(n).is_some()));
        (in_attribs || in_overrides || its(&e.common.layer).is_some() || its(&e.common.linetype).is_some()).then_some(())
    };
    let renamed = |e: &mut cadcraft_doc::Entity, (): ()| {
        follow(&mut e.common.layer);
        follow(&mut e.common.linetype);
        let props = |a: &mut cadcraft_doc::Attrib| a.props.layer.iter_mut().chain(&mut a.props.linetype).for_each(follow);
        let overrides = match &mut e.kind {
            EntityKind::Insert(i) => return i.attribs.iter_mut().for_each(props),
            EntityKind::AttDef(a) => return props(a),
            EntityKind::Dimension(dm) => &mut dm.overrides,
            EntityKind::Leader(l) => &mut l.overrides,
            _ => return,
        };
        for (key, value) in overrides {
            if let Value::String(name) = value
                && linetype_field(key)
            {
                follow(name);
            }
        }
    };
    d.model.modify_each(on_them, renamed);
    for layout in &mut d.layouts {
        layout.entities.modify_each(on_them, renamed);
    }
    for block in d.blocks.values_mut() {
        if block.entities.iter().any(|e| on_them(e).is_some()) {
            Arc::make_mut(block).entities.modify_each(on_them, renamed);
        }
    }
    if d.foreign.records.keys().chain(d.foreign.targets.values()).any(|k| role(k).is_some()) {
        let kept = Arc::make_mut(&mut d.foreign);
        kept.records = std::mem::take(&mut kept.records).into_iter().map(|(k, extra)| (role(&k).unwrap_or(k), extra)).collect();
        for target in kept.targets.values_mut() {
            if let Some(renamed) = role(target) {
                *target = renamed;
            }
        }
    }
}

/// Whether the dimension style override `key` names a linetype.
fn linetype_field(key: &str) -> bool {
    DimStyle::field_name(key).is_some_and(|f| matches!(f, "dimLinetype" | "extLinetype1" | "extLinetype2"))
}

/// Give what `list` holds and `new` renames its new name, or with `copy` add it under that name.
fn rename_or_copy<T>(list: &mut Vec<T>, copy: bool, new: impl Fn(&T) -> Option<T>) {
    if copy {
        let more: Vec<T> = list.iter().filter_map(new).collect();
        list.extend(more);
    } else {
        for item in list {
            if let Some(renamed) = new(item) {
                *item = renamed;
            }
        }
    }
}

/// Keep for each record `new` gives a second name what is kept for it: its data of other programs
/// and a copy of its extension dictionary, where a layer has what single viewports set for it. The
/// copy names what the first one does, but the records with a second name by that name.
fn copy_kept(d: &mut Drawing, new: impl Fn(&ForeignKey) -> Option<ForeignKey>) {
    let kept = Arc::clone(&d.foreign);
    let copies: Vec<_> = kept.records.iter().filter_map(|(k, extra)| Some((new(k)?, extra.clone()))).collect();
    if copies.is_empty() {
        return;
    }
    let objects = kept.object_index();
    let mut handles: BTreeMap<ForeignKey, Handle> = BTreeMap::new();
    for (key, mut extra) in copies {
        // What reacts to the first record knows nothing of the copy.
        extra.reactors.clear();
        if let Some(root) = extra.xdict.filter(|h| objects.contains_key(h)) {
            let tree = Foreign::tree_in(&objects, root);
            let fresh: Vec<Handle> = (0..tree.len() + 2).map(|_| d.new_handle()).collect();
            extra.xdict = fresh.first().copied();
            let named = tree.iter().filter_map(|h| objects.get(h)).flat_map(|o| &o.tags).filter(|t| is_handle_group(t.code));
            let mut links = BTreeMap::new();
            for h in named.filter_map(|t| Handle::parse_hex(t.value.trim())) {
                let to = match kept.targets.get(&h).and_then(&new) {
                    Some(role) => *handles.entry(role).or_insert_with(|| d.new_handle()),
                    None => h,
                };
                links.insert(h, to);
            }
            let owner = *handles.entry(key.clone()).or_insert_with(|| d.new_handle());
            Arc::make_mut(&mut d.foreign).adopt_linked_tree(&kept, &objects, &tree, &fresh, owner, &links);
        }
        Arc::make_mut(&mut d.foreign).records.insert(key, extra);
    }
    Arc::make_mut(&mut d.foreign).targets.extend(handles.into_iter().map(|(role, h)| (h, role)));
}

/// `kind` with the blocks it refers to under their `new` names, or `None` when it refers to none
/// that has one.
fn repointed(kind: &EntityKind, new: &dyn Fn(&str) -> Option<String>) -> Option<EntityKind> {
    if !matches!(kind, EntityKind::Insert(_) | EntityKind::MLeader(_) | EntityKind::Dimension(_) | EntityKind::Leader(_) | EntityKind::Unknown(_)) {
        return None;
    }
    let mut kind = kind.clone();
    let mut changed = false;
    let mut fix = |name: &mut String| {
        if let Some(to) = new(name.trim()) {
            *name = to;
            changed = true;
        }
    };
    let overrides = match &mut kind {
        EntityKind::Insert(i) => {
            fix(&mut i.block);
            None
        }
        EntityKind::MLeader(m) => {
            m.block.iter_mut().for_each(|b| fix(&mut b.block));
            None
        }
        EntityKind::Dimension(dm) => {
            dm.block.iter_mut().for_each(&mut fix);
            Some(&mut dm.overrides)
        }
        EntityKind::Leader(l) => Some(&mut l.overrides),
        EntityKind::Unknown(u) => {
            if let Some(mut name) = u.drawn_block().map(str::to_string) {
                let before = name.clone();
                fix(&mut name);
                if name != before {
                    u.set_drawn_block(&name);
                }
            }
            None
        }
        _ => None,
    };
    for (key, value) in overrides.into_iter().flatten() {
        if let Value::String(name) = value
            && DimStyle::field_name(key).is_some_and(|f| f.starts_with("arrowBlock") || f == "leaderArrowBlock")
        {
            fix(name);
        }
    }
    changed.then_some(kind)
}

/// The note on the blocks a DWG of `d` has under other names, if there are any. Generated names
/// (`*U7`) are nobody's, so they are not mentioned.
pub(super) fn note(d: &Drawing) -> Option<String> {
    /// The most names one note lists.
    const LISTED: usize = 5;
    let mut names = renames(d);
    names.retain(|from, _| !from.starts_with('*'));
    let mut list = names.iter().take(LISTED).map(|(from, to)| format!("\"{from}\" as \"{to}\"")).collect::<Vec<_>>().join(", ");
    let blocks = match names.len() {
        0 => return None,
        1 => "1 block was",
        n => &format!("{n} blocks were"),
    };
    if names.len() > LISTED {
        list.push_str(&format!(" and {} more", names.len() - LISTED));
    }
    Some(format!("DWG: {blocks} saved under another name, because a DWG cannot hold names that differ only in upper and lower case: {list}."))
}
