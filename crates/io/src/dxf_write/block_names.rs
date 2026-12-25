//! The names blocks take in a DWG.
//!
//! A drawing can hold two blocks whose names differ only in the case of their letters (`TAG` and
//! `tag`): a DXF of another program can, and each reference draws the one it spells. A DWG finds
//! a block by its name without case, so it would keep one of the two, and every reference to the
//! other would draw the wrong block. The DWG gets the second under a free name (`tag_2`), and the
//! references to it follow. The open drawing keeps its names.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::foreign::Foreign;
use cadcraft_doc::{DimStyle, Drawing, EntityKind, Layer, Layout, Linetype};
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
    // The next number to try per base: the ones below it are taken, so many names of one base
    // cost one search between them.
    let mut next: HashMap<String, usize> = HashMap::new();
    let mut out = BTreeMap::new();
    for name in second {
        // A generated name is a prefix and a number (`*U7`).
        let generated = name.starts_with('*');
        let base = if generated { name.trim_end_matches(|c: char| c.is_ascii_digit()) } else { name };
        let base = &base[..base.floor_char_boundary(MAX_BASE)];
        let number = next.entry(folded(base)).or_insert(2);
        let to = loop {
            let to = if generated { format!("{base}{number}") } else { format!("{base}_{number}") };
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
    for (from, to) in &names {
        if let Some(mut block) = out.blocks.remove(from) {
            Arc::make_mut(&mut block).name.clone_from(to);
            out.blocks.insert(to.clone(), block);
        }
    }
    // What is kept for a block goes by its name without ASCII case, and stays with the block that
    // still has that name.
    for (from, to) in &names {
        if !out.blocks.keys().any(|n| n.eq_ignore_ascii_case(from)) {
            Foreign::rename_shared(&mut out.foreign, &["BLOCK_RECORD", "BLOCK", "ENDBLK"], from, to);
        }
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
    for (from, to) in &names {
        if out.blocks.get(to).is_some_and(|b| b.xref_path.is_some()) {
            with_layers_of_xref(&mut out, from, to);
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

/// The host's settings for the layers of xref `from` (`site|WALLS`) for the xref as `to` too: two
/// xrefs whose names differ only in case have one set of layers between them in the open drawing.
fn with_layers_of_xref(d: &mut Drawing, from: &str, to: &str) {
    let its = |name: &str| {
        let (xref, layer) = name.split_once('|')?;
        (folded(xref) == folded(from)).then(|| format!("{to}|{layer}"))
    };
    let linetypes: Vec<Linetype> = d.linetypes.iter().filter_map(|t| Some(Linetype { name: its(&t.name)?, ..t.clone() })).collect();
    d.linetypes.extend(linetypes);
    let layer = |l: &Layer| Some(Layer { name: its(&l.name)?, linetype: its(&l.linetype).unwrap_or_else(|| l.linetype.clone()), ..l.clone() });
    let layers: Vec<Layer> = d.layers.iter().filter_map(layer).collect();
    d.layers.extend(layers);
    let in_viewport = |e: &cadcraft_doc::Entity| {
        let EntityKind::Viewport(v) = &e.kind else { return None };
        let frozen: Vec<String> = v.frozen_layers.iter().filter_map(|l| its(l)).collect();
        let colors: Vec<_> = v.layer_colors.iter().filter_map(|(l, color)| Some((its(l)?, *color))).collect();
        if frozen.is_empty() && colors.is_empty() {
            return None;
        }
        let mut v = v.clone();
        v.frozen_layers.extend(frozen);
        v.layer_colors.extend(colors);
        Some(EntityKind::Viewport(v))
    };
    for layout in &mut d.layouts {
        layout.entities.modify_each(in_viewport, |e, kind| e.kind = kind);
    }
}

/// `kind` with the blocks it refers to under their `new` names, or `None` when it refers to none
/// that has one.
fn repointed(kind: &EntityKind, new: &dyn Fn(&str) -> Option<String>) -> Option<EntityKind> {
    if !matches!(kind, EntityKind::Insert(_) | EntityKind::MLeader(_) | EntityKind::Dimension(_) | EntityKind::Leader(_)) {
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
