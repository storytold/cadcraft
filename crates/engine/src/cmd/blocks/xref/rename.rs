//! RENAME of an xref: its dependent symbols `from|name` become `to|name`, as the next load calls
//! them. Under the old name they would no longer be known as the xref's: they could be renamed
//! ([`crate::cmd::blocks::refedit::check_rename`]), and Detach would leave them behind.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::foreign::ForeignKey;
use cadcraft_doc::{Attrib, DimStyle, Drawing, Entity, EntityKind, NamedList, RawTag, TableStyle, Text, TextStyle};
use serde_json::{Map, Value};

use super::bind::{TABLES, names};
use super::load::{Sym, dim_style_linetypes, has_prefix, rename_refs, shown_alike};
use crate::cmd::blocks::purge::{DIM_LINETYPE_VARS, is_arrow_override, override_name};

/// The header variables that can name a dependent symbol, besides [`DIM_LINETYPE_VARS`].
const HEADER_VARS: [&str; 12] = [
    "CLAYER",
    "CELTYPE",
    "TEXTSTYLE",
    "DIMSTYLE",
    "CMLEADERSTYLE",
    "CTABLESTYLE",
    "INSNAME",
    "DIMTXSTY",
    "DIMBLK",
    "DIMBLK1",
    "DIMBLK2",
    "DIMLDRBLK",
];

/// The kinds of kept data that go by a dependent symbol's name.
const KEPT: [&str; 8] = ["LAYER", "LTYPE", "STYLE", "DIMSTYLE", "BLOCK_RECORD", "BLOCK", "ENDBLK", "NOD/ACAD_MLEADERSTYLE"];

/// Where the names that start with an xref's prefix go.
struct Moved<'a> {
    /// `from|`.
    prefix: String,
    to: &'a str,
}

impl<'a> Moved<'a> {
    fn new(from: &str, to: &'a str) -> Self {
        Moved { prefix: format!("{from}|"), to }
    }

    /// The new name of `name`, if it is the xref's.
    fn name(&self, name: &str) -> Option<String> {
        let rest = name.get(self.prefix.len()..).filter(|_| has_prefix(name, &self.prefix))?;
        Some(format!("{}|{rest}", self.to))
    }

    fn set(&self, name: &mut String) {
        if let Some(new) = self.name(name) {
            *name = new;
        }
    }
}

/// Why xref `from` of `d` takes no new name at all now.
pub(crate) fn edit_refusal(d: &Drawing, from: &str) -> Option<String> {
    // The edit keeps objects as they were, under the old names: Discard and REFSET bring them back.
    d.refedit.is_some().then(|| {
        format!("xref block `{from}` cannot be renamed during REFEDIT: its symbols are renamed across the drawing; end the edit first (REFCLOSE)")
    })
}

/// Why xref `from` of `d` can't be renamed `to` now.
pub(crate) fn refusal(d: &Drawing, from: &str, to: &str) -> Option<String> {
    if let Some(why) = edit_refusal(d, from) {
        return Some(why);
    }
    if shown_alike(d, from).is_some() {
        return None;
    }
    let moved = Moved::new(from, to);
    TABLES.into_iter().find_map(|sym| {
        let all = names(d, sym);
        let have: HashSet<String> = all.iter().map(|n| n.to_ascii_uppercase()).collect();
        // A new name with the old prefix is one that only changes case.
        let taken =
            all.iter().filter_map(|n| moved.name(n)).find(|new| !has_prefix(new, &moved.prefix) && have.contains(&new.to_ascii_uppercase()))?;
        Some(format!("`{taken}` already exists, so xref `{from}` cannot be renamed `{to}`"))
    })
}

/// Give the dependent symbols of xref `from`, and everything that names one, the prefix `to|`.
/// Called while the xref still goes by `from`. Returns the messages to show.
pub(crate) fn symbols(d: &mut Drawing, before: &Drawing, from: &str, to: &str) -> Vec<String> {
    // Symbols shared with an xref named alike that shows them stay with that one.
    if shown_alike(d, from).is_some() {
        return Vec::new();
    }
    let moved = Moved::new(from, to);
    let notes = layers(d, &moved);
    tables(d, &moved);
    blocks(d, &before.table_styles, &moved);
    for var in HEADER_VARS.into_iter().chain(DIM_LINETYPE_VARS) {
        if let Some(new) = moved.name(&d.header.str(var, "")) {
            d.header.set_str(var, &new);
        }
    }
    d.proxy_layers.iter_mut().chain(&mut d.proxy_linetypes).for_each(|n| moved.set(n));
    kept(d, &moved);
    notes
}

/// What names a layer by the layer's own name follows it: layer states, the copies LAYERP and
/// LAYUNISO keep, viewports and traced hatches.
fn layers(d: &mut Drawing, moved: &Moved) -> Vec<String> {
    let in_table = d.layers.iter().map(|l| &l.name);
    let in_states = d.layer_states.iter().flat_map(|s| s.layers.iter().map(|l| &l.name).chain([&s.current]));
    let viewports = d.layouts.iter().flat_map(|l| l.entities.iter()).filter_map(|e| match &e.kind {
        EntityKind::Viewport(v) => Some(v.frozen_layers.iter().chain(v.layer_colors.iter().map(|(l, _)| l))),
        _ => None,
    });
    let renames: HashMap<String, String> =
        in_table.chain(in_states).chain(viewports.flatten()).filter_map(|n| Some((n.to_ascii_lowercase(), moved.name(n)?))).collect();
    if renames.is_empty() {
        return Vec::new();
    }
    crate::cmd::layer::rename_in_states(d, &renames);
    crate::cmd::layer::bind_in_viewports(d, &renames, &HashMap::new());
    crate::cmd::hatch::rename_traced_layers(d, &renames)
}

/// The table records other than blocks, and the names they hold.
fn tables(d: &mut Drawing, moved: &Moved) {
    crate::cmd::layer::rename_linetypes_in_copies(d, |l| moved.name(&l.linetype));
    for l in d.layers.iter_mut() {
        moved.set(&mut l.name);
        moved.set(&mut l.linetype);
    }
    d.layer_states.iter_mut().flat_map(|s| s.layers.iter_mut()).for_each(|l| moved.set(&mut l.linetype));
    for t in d.linetypes.iter_mut() {
        moved.set(&mut t.name);
        t.pattern.iter_mut().filter_map(|e| e.style.as_mut()).for_each(|s| moved.set(s));
    }
    d.text_styles.iter_mut().for_each(|t| moved.set(&mut t.name));
    for t in d.dim_styles.iter_mut() {
        moved.set(&mut t.name);
        moved.set(&mut t.text_style);
        dim_style_linetypes(t).into_iter().for_each(|n| moved.set(n));
        [&mut t.arrow_block, &mut t.arrow_block1, &mut t.arrow_block2, &mut t.leader_arrow_block].into_iter().for_each(|n| moved.set(n));
    }
    for t in d.mleader_styles.iter_mut() {
        moved.set(&mut t.name);
        moved.set(&mut t.text_style);
    }
    for t in d.table_styles.iter_mut() {
        table_style(t, moved);
    }
    d.mline_styles.iter_mut().flat_map(|t| t.elements.iter_mut()).for_each(|e| moved.set(&mut e.linetype));
}

/// Rename a table style and the text styles it uses, both in the table and in retained snapshots.
fn table_style(t: &mut TableStyle, moved: &Moved) {
    moved.set(&mut t.name);
    t.cell_styles.iter_mut().for_each(|c| moved.set(&mut c.text_style));
}

/// The dependent blocks themselves, and the objects and arrays of the whole drawing.
fn blocks(d: &mut Drawing, old_styles: &NamedList<TableStyle>, moved: &Moved) {
    let dependent: Vec<String> = names(d, Sym::Block).into_iter().filter(|n| has_prefix(n, &moved.prefix)).collect();
    let taken: Vec<_> = dependent.into_iter().filter_map(|old| Some((d.blocks.remove(&old)?, old))).collect();
    for (mut b, old) in taken {
        let Some(new) = moved.name(&old) else { continue };
        Arc::make_mut(&mut b).name.clone_from(&new);
        d.blocks.insert(new.clone(), b);
        crate::blockedit::renamed(d, &old, &new);
    }
    // Only the objects that name one are changed.
    let take = |e: &Entity| {
        let mut new = e.clone();
        let changed = repoint(&mut new, moved);
        let kept_changed = repoint_kept_table(e, &mut new, old_styles, &d.table_styles, moved);
        (changed || kept_changed).then_some(new)
    };
    let put = |e: &mut Entity, new: Entity| *e = new;
    d.model.modify_each(take, put);
    for layout in d.layouts.iter_mut() {
        layout.entities.modify_each(take, put);
    }
    for block in d.blocks.values_mut() {
        let array = block
            .array
            .as_ref()
            .is_some_and(|a| std::iter::once(&a.source).chain(a.replaced.iter().map(|r| &r.block)).any(|n| moved.name(n).is_some()));
        if !array && !block.entities.iter().any(|e| take(e).is_some()) {
            continue;
        }
        let block = Arc::make_mut(block);
        block.entities.modify_each(take, put);
        if let Some(a) = &mut block.array {
            std::iter::once(&mut a.source).chain(a.replaced.iter_mut().map(|r| &mut r.block)).for_each(|n| moved.set(n));
        }
    }
}

/// A table whose only changes are symbol names can still use the display block and raw groups
/// it was read with. Check validity against the drawing's style table before moving the names.
fn repoint_kept_table(old: &Entity, new: &mut Entity, old_styles: &NamedList<TableStyle>, new_styles: &NamedList<TableStyle>, moved: &Moved) -> bool {
    let (EntityKind::Table(before), EntityKind::Table(after)) = (&old.kind, &mut new.kind) else { return false };
    let Some(snapshot) = &mut after.kept else { return false };
    let Some(kept) = before.kept_for(&old.common.layer, old_styles.by_name(&before.style)) else {
        // A preexisting mismatch can disappear, for example if the new layer name coincides
        // with the layer the table was read on. Do not make the stale snapshot eligible for save.
        if after.kept_for(&new.common.layer, new_styles.by_name(&after.style)).is_some() {
            after.kept = None;
            return true;
        }
        return false;
    };
    let mut style = kept.style.clone();
    if let Some(t) = &mut style {
        table_style(t, moved);
    }
    let display: Vec<_> = kept
        .block
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let mut new = e.clone();
            repoint(&mut new, moved).then_some((i, new))
        })
        .collect();
    // A cell's text-style override is stored by name, independently of its display entity.
    // Codes within application-defined groups have the application's meaning.
    let mut in_app = false;
    let cell_renames: Vec<_> = kept
        .groups
        .iter()
        .enumerate()
        .filter_map(|(i, g)| match g.code {
            102 => {
                in_app = g.value.trim_start().starts_with('{');
                None
            }
            7 if !in_app => Some((i, moved.name(&g.value)?)),
            _ => None,
        })
        .collect();
    if kept.layer == new.common.layer && kept.model.style == after.style && style == kept.style && display.is_empty() && cell_renames.is_empty() {
        return false;
    }
    let snapshot = Arc::make_mut(snapshot);
    snapshot.layer.clone_from(&new.common.layer);
    snapshot.model.style.clone_from(&after.style);
    snapshot.style = style;
    for (i, name) in cell_renames {
        snapshot.groups[i].value = name;
    }
    for (i, e) in display {
        snapshot.block[i] = e;
    }
    true
}

/// DXF xdata group 1003 names a layer. Group 1000 strings have their own meaning to the app.
fn xdata_layers(tags: &mut [RawTag]) -> impl Iterator<Item = &mut String> {
    tags.iter_mut().filter(|t| t.code == 1003).map(|t| &mut t.value)
}

/// Point what object `e` names at the new names. Returns whether it named any.
fn repoint(e: &mut Entity, moved: &Moved) -> bool {
    let changed = Cell::new(false);
    let to = |name: &str| {
        let new = moved.name(name);
        changed.set(changed.get() || new.is_some());
        new
    };
    // What `rename_refs` leaves as it is, which a host object can name too.
    let set = |name: &mut String| {
        if let Some(new) = to(name) {
            *name = new;
        }
    };
    let refs = |e: &mut Entity| {
        rename_refs(e, &|_, n| to(n));
        xdata_layers(&mut e.common.xdata).for_each(set);
    };
    refs(e);
    let multiline = |a: &mut Attrib| {
        if let Some(m) = &mut a.multiline {
            set(&mut m.mtext.style);
        }
    };
    let overrides = |o: &mut Map<String, Value>| {
        for (key, value) in o.iter_mut() {
            if (DimStyle::field_name(key) == Some("textStyle") || is_arrow_override(key))
                && let Some(new) = override_name(value).and_then(|n| to(&n))
            {
                *value = new.into();
            }
        }
    };
    match &mut e.kind {
        EntityKind::AttDef(a) => multiline(a),
        EntityKind::Insert(i) => i.attribs.iter_mut().for_each(multiline),
        EntityKind::MLeader(m) => m.block.iter_mut().flat_map(|b| &mut b.attribs).for_each(multiline),
        EntityKind::Dimension(dm) => overrides(&mut dm.overrides),
        EntityKind::Leader(l) => overrides(&mut l.overrides),
        EntityKind::Tolerance(t) => set(&mut t.style),
        EntityKind::Unknown(u) => {
            if let Some(new) = u.dimension_block().and_then(to) {
                u.set_dimension_block(&new);
            }
            u.graphics.iter_mut().for_each(refs);
        }
        _ => {}
    }
    changed.get()
}

/// The host's kept record data follows the renamed symbols. Xdata on any kept record may also
/// name a layer that moved. Fitting records keep the measurements and style properties as read.
fn kept(d: &mut Drawing, moved: &Moved) {
    let role = |(kind, name): &ForeignKey| {
        let new = moved.name(name).filter(|_| KEPT.contains(&kind.as_str()))?;
        Some((kind.clone(), new.to_ascii_uppercase()))
    };
    let xdata_moves = |t: &RawTag| t.code == 1003 && has_prefix(&t.value, &moved.prefix);
    let fits_move = |(text, style): &(Text, Arc<TextStyle>)| has_prefix(&text.style, &moved.prefix) || has_prefix(&style.name, &moved.prefix);
    if d.foreign.text_fits.values().flatten().any(fits_move) {
        let mut styles = HashMap::new();
        for (text, style) in Arc::make_mut(&mut d.foreign).text_fits.values_mut().flatten() {
            moved.set(&mut text.style);
            if let Some(name) = moved.name(&style.name) {
                // The same captured style can be shared by many texts. Key by the snapshot,
                // since pasted text can carry a different style under the same name.
                *style = styles.entry(Arc::as_ptr(style)).or_insert_with(|| Arc::new(TextStyle { name, ..(**style).clone() })).clone();
            }
        }
    }
    let foreign = &d.foreign;
    if !foreign.records.keys().chain(foreign.targets.values()).any(|k| role(k).is_some())
        && !foreign.records.values().flat_map(|x| &x.xdata).any(xdata_moves)
    {
        return;
    }
    let kept = Arc::make_mut(&mut d.foreign);
    kept.records = std::mem::take(&mut kept.records)
        .into_iter()
        .map(|(k, mut extra)| {
            xdata_layers(&mut extra.xdata).for_each(|name| moved.set(name));
            (role(&k).unwrap_or(k), extra)
        })
        .collect();
    for target in kept.targets.values_mut() {
        if let Some(renamed) = role(target) {
            *target = renamed;
        }
    }
}
