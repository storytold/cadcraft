//! RENAME for blocks and the remaining named tables, and -RENAME's prompts.

use std::collections::HashSet;
use std::sync::Arc;

use cadcraft_doc::foreign::{Foreign, carry_renamed_kept_groups};
use cadcraft_doc::{ArrayParams, Drawing, Entity, EntityKind, EntityStore, Handle};
use serde_json::json;

use super::super::bad;
use crate::cmd::blocks::purge::{DIM_LINETYPE_VARS, is_arrow_override, is_linetype_override, leader_override_arrows, override_arrows, override_name};
use crate::cmd::blocks::{block_entry, xref};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

pub(super) fn valid_name(n: &str) -> bool {
    !n.trim().is_empty() && n.len() <= 255 && !n.starts_with('*') && !n.chars().any(|c| "<>/\\\":;?*|,=`".contains(c))
}

/// Handles in `store` whose entity `uses` the old name.
fn users(store: &EntityStore, uses: &dyn Fn(&Entity) -> bool) -> Vec<Handle> {
    store.iter().filter(|e| uses(e)).map(|e| e.handle).collect()
}

/// Apply `fix` to every entity that `uses` the old name: model space, layouts, block definitions and
/// the objects REFSET Remove took out of a block's REFEDIT.
fn repoint_entities(d: &mut Drawing, uses: &dyn Fn(&Entity) -> bool, fix: &dyn Fn(&mut Entity)) -> Result<()> {
    repoint_entities_in(d, uses, fix, false)
}

/// Whether a block definition's contents are in the file that is saved: not an xref's (the writer
/// empties them) nor an xref-dependent block's.
fn saved_block(b: &cadcraft_doc::Block) -> bool {
    b.xref_path.is_none() && !cadcraft_doc::foreign::xref_dependent(&b.name)
}

/// [`repoint_entities`], leaving the contents of xref blocks as their file has them when
/// `own_blocks_only`.
fn repoint_entities_in(d: &mut Drawing, uses: &dyn Fn(&Entity) -> bool, fix: &dyn Fn(&mut Entity), own_blocks_only: bool) -> Result<()> {
    let mut hs = users(&d.model, uses);
    hs.extend(d.layouts.iter().flat_map(|l| users(&l.entities, uses)));
    for h in hs {
        d.modify_entity(h, fix)?;
    }
    for block in d.blocks.values_mut().filter(|b| !own_blocks_only || saved_block(b)) {
        let hs = users(&block.entities, uses);
        if !hs.is_empty() {
            let b = Arc::make_mut(block);
            for h in hs {
                b.entities.modify(h, fix);
            }
        }
    }
    released(d).iter_mut().filter(|e| uses(e)).for_each(fix);
    Ok(())
}

/// [`repoint_entities`] for a name an entity's own data holds.
fn repoint(d: &mut Drawing, uses: &dyn Fn(&EntityKind) -> bool, fix: &dyn Fn(&mut EntityKind)) -> Result<()> {
    repoint_entities(d, &|e| uses(&e.kind), &|e| fix(&mut e.kind))
}

/// Point everything that names linetype `from` at `to`: layers and their saved copies, CELTYPE,
/// the header's dimension variables, dimension and multiline styles, and objects with the names
/// inside them (the ones PURGE counts: attributes, dimension and leader overrides and a
/// multiline's copy of its style). Names are compared as the table does, spaces included: a file
/// can define both `Gap` and ` Gap `.
pub(super) fn linetype_uses(d: &mut Drawing, from: &str, to: &str) -> Result<()> {
    let fix = |n: &mut String| {
        if n.eq_ignore_ascii_case(from) {
            *n = to.to_string();
        }
    };
    d.layers.iter_mut().for_each(|l| fix(&mut l.linetype));
    d.layer_states.iter_mut().flat_map(|s| s.layers.iter_mut()).for_each(|l| fix(&mut l.linetype));
    crate::cmd::layer::rename_linetype_in_copies(d, from, to);
    // The dimension variables with their style: one left behind would count as an override of it.
    for var in std::iter::once("CELTYPE").chain(DIM_LINETYPE_VARS) {
        if d.header.str(var, "").eq_ignore_ascii_case(from) {
            d.header.set_str(var, to);
        }
    }
    for t in d.dim_styles.iter_mut() {
        [&mut t.dim_linetype, &mut t.ext_linetype1, &mut t.ext_linetype2].into_iter().for_each(fix);
    }
    d.mline_styles.iter_mut().flat_map(|t| t.elements.iter_mut()).for_each(|e| fix(&mut e.linetype));
    // Which objects `repoint` changes is decided with the same full-name comparison: an object
    // taken in without a name to change would still be copied (`modify_entity`), and REFEDIT
    // takes that for an edit outside its working set.
    let override_is =
        |v: &serde_json::Value| v.as_str().map(str::to_string).or_else(|| override_name(v)).is_some_and(|n| n.eq_ignore_ascii_case(from));
    let overrides_use = |o: &serde_json::Map<String, serde_json::Value>| o.iter().any(|(k, v)| is_linetype_override(k) && override_is(v));
    let uses = |e: &Entity| {
        e.common.linetype.eq_ignore_ascii_case(from)
            || super::super::blocks::object_attribs(e).iter().any(|a| a.props.linetype.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(from)))
            || match &e.kind {
                EntityKind::Dimension(dm) => overrides_use(&dm.overrides),
                EntityKind::Leader(l) => overrides_use(&l.overrides),
                EntityKind::MLine(m) => m.def.elements.iter().any(|el| el.linetype.eq_ignore_ascii_case(from)),
                _ => false,
            }
    };
    let in_overrides = |o: &mut serde_json::Map<String, serde_json::Value>| {
        for (_, v) in o.iter_mut().filter(|(k, _)| is_linetype_override(k)) {
            if override_is(v) {
                *v = json!(to);
            }
        }
    };
    let repoint = |e: &mut Entity| {
        fix(&mut e.common.linetype);
        let attribs = match &mut e.kind {
            EntityKind::Insert(i) => &mut i.attribs[..],
            EntityKind::MLeader(m) => m.block.as_mut().map_or(&mut [][..], |b| &mut b.attribs[..]),
            EntityKind::Dimension(dm) => return in_overrides(&mut dm.overrides),
            EntityKind::Leader(l) => return in_overrides(&mut l.overrides),
            EntityKind::MLine(m) => {
                m.def.elements.iter_mut().for_each(|e| fix(&mut e.linetype));
                return;
            }
            _ => return,
        };
        attribs.iter_mut().filter_map(|a| a.props.linetype.as_mut()).for_each(fix);
    };
    repoint_entities(d, &uses, &repoint)
}

/// The objects REFSET Remove took out of the working set of a block's REFEDIT: copies apart from
/// the drawing, which REFCLOSE Save writes into the block. None for an xref's edit: the names in
/// them can be its file's own.
pub(super) fn released(d: &mut Drawing) -> &mut [Entity] {
    match &mut d.refedit {
        Some(r) if r.xref.is_none() => &mut r.released,
        _ => &mut [],
    }
}

/// Rename a block definition; inserts everywhere (nested ones and those with attributes
/// included), associative arrays, INSNAME and the arrowheads of dimension styles, dimensions,
/// leaders and the dimension variables follow, and so do the objects REFSET Remove took out of
/// a block's REFEDIT. Variables inherited from the current xref style keep their names. An xref's
/// dependent symbols take the new name too ([`xref::rename`]).
pub(super) fn block(s: &mut Session, from: &str, to: &str) -> Result<()> {
    let to = to.trim().to_string();
    if !valid_name(&to) {
        return Err(bad("rename", "invalid block name"));
    }
    let before = s.state()?.doc.clone();
    let (key, block) = block_entry(&before, from).ok_or_else(|| bad("rename", "no such block"))?;
    if key.starts_with('*') || block.anonymous {
        return Err(bad("rename", "an anonymous block cannot be renamed"));
    }
    // A new block open in the Block Editor is in no table before it is saved.
    let edited = s.state()?.edited_key();
    if taken(&before, "block", key, &to) || edited.is_some_and(|e| e != key && e.eq_ignore_ascii_case(&to)) {
        return Err(bad("rename", format!("a block `{to}` already exists")));
    }
    // REFCLOSE writes the file, then loads the xref again by the names the edit began with.
    if before.refedit.as_ref().is_some_and(|r| r.xref.as_ref().is_some_and(|x| x.xref.eq_ignore_ascii_case(key) || r.block == *key)) {
        return Err(bad("rename", format!("xref block `{key}` is being edited in place; finish with REFCLOSE first")));
    }
    let is_xref = block.xref_path.is_some();
    if is_xref && let Some(why) = xref::rename::refusal(&before, key, &to) {
        return Err(bad("rename", why));
    }
    let d = s.doc_mut()?;
    // While the xref still goes by its old name.
    let notes = if is_xref { xref::rename::symbols(d, &before, key, &to) } else { Vec::new() };
    let mut b = d.blocks.remove(key).ok_or_else(|| bad("rename", "no such block"))?;
    // Retained records have a case-insensitive key. While another spelling remains, only what came
    // with this one moves.
    let twin = d.block(key).is_some();
    Foreign::rename_block(&mut d.foreign, key, &to, twin);
    Arc::make_mut(&mut b).name = to.clone();
    d.blocks.insert(to.clone(), b);
    // Resolve aliases against the original table, before the rename changes their meaning.
    let belongs = |name: &str| name.eq_ignore_ascii_case(key) && before.block(name).is_some_and(|b| std::ptr::eq(b, block));
    let uses = |k: &EntityKind| match k {
        EntityKind::Insert(i) => belongs(&i.block),
        EntityKind::Dimension(dm) => dm.block.as_deref().is_some_and(belongs),
        EntityKind::MLeader(m) => m.block.as_ref().is_some_and(|b| belongs(&b.block)),
        EntityKind::Unknown(u) => u.drawn_block().is_some_and(belongs),
        _ => false,
    };
    let fix = |k: &mut EntityKind| match k {
        EntityKind::Insert(i) => i.block = to.clone(),
        EntityKind::Dimension(dm) => dm.block = Some(to.clone()),
        EntityKind::MLeader(m) => m.block.iter_mut().for_each(|b| b.block = to.clone()),
        EntityKind::Unknown(u) => u.set_drawn_block(&to),
        _ => {}
    };
    repoint(d, &uses, &fix)?;
    // Built-in heads are rendering instructions too. A user block named _DOT can
    // be renamed, but its arrow uses still need the dot symbol.
    let builtin = cadcraft_render::Arrowhead::parse(key) != cadcraft_render::Arrowhead::ClosedFilled;
    let arrow = |name: &str| !builtin && belongs(name.trim());
    // Not in an xref: a name there can be a block of the xref's own file, and REFCLOSE writes the
    // working set of an xref edited in place to that file. An object REFSET added is this drawing's
    // and names its blocks; it stays here after a Discard or a Remove. (A Save doesn't take the
    // block along into the file, under the old name or the new.)
    let edited = before.refedit.as_ref().filter(|r| r.xref.is_some());
    let copies: HashSet<Handle> = edited.map(|r| r.items.iter().filter(|i| !i.imported).map(|i| i.copy).collect()).unwrap_or_default();
    let uses = |e: &Entity| match &e.kind {
        _ if copies.contains(&e.handle) => false,
        EntityKind::Dimension(dm) => override_arrows(dm).any(|n| arrow(&n)),
        EntityKind::Leader(l) => leader_override_arrows(l).any(|n| arrow(&n)),
        _ => false,
    };
    let fix = |e: &mut Entity| {
        let overrides = match &mut e.kind {
            EntityKind::Dimension(dm) => &mut dm.overrides,
            EntityKind::Leader(l) => &mut l.overrides,
            _ => return,
        };
        for (_, v) in overrides.iter_mut().filter(|(k, _)| is_arrow_override(k)) {
            if override_name(v).is_some_and(|n| arrow(&n)) {
                *v = json!(to);
            }
        }
    };
    repoint_entities_in(d, &uses, &fix, true)?;
    for b in d.blocks.values_mut() {
        let named = |a: &ArrayParams| belongs(&a.source) || a.replaced.iter().any(|r| belongs(&r.block));
        if b.array.as_ref().is_some_and(named)
            && let Some(a) = &mut Arc::make_mut(b).array
        {
            for name in std::iter::once(&mut a.source).chain(a.replaced.iter_mut().map(|r| &mut r.block)) {
                if belongs(name) {
                    name.clone_from(&to);
                }
            }
        }
    }
    if is_xref {
        carry_renamed_kept_groups(d, &before);
    }
    crate::blockedit::renamed(d, key, &to);
    // The block being edited in place: REFCLOSE saves it under its new name.
    if let Some(r) = &mut d.refedit
        && belongs(&r.block)
    {
        r.block.clone_from(&to);
    }
    if belongs(&d.header.str("INSNAME", "")) {
        d.header.set_str("INSNAME", &to);
    }
    // Keep arrowheads inherited from an xref's style, which keeps its own names below.
    // Compare the pre-rename values the same way new dimensions identify overrides.
    let xref_overrides = before
        .dim_style(&before.header.str("DIMSTYLE", "Standard"))
        .filter(|ds| cadcraft_doc::foreign::xref_dependent(&ds.name))
        .map(|_| before.dim_overrides());
    for &(var, field) in cadcraft_doc::DIMVARS.iter().filter(|(var, _)| matches!(*var, "DIMBLK" | "DIMBLK1" | "DIMBLK2" | "DIMLDRBLK")) {
        if xref_overrides.as_ref().is_none_or(|o| o.contains_key(field))
            && d.header.get(var).and_then(|v| override_name(&json!(v))).is_some_and(|n| arrow(&n))
        {
            d.header.set_str(var, &to);
        }
    }
    for ds in &mut d.dim_styles {
        if cadcraft_doc::foreign::xref_dependent(&ds.name) {
            continue;
        }
        for a in [&mut ds.arrow_block, &mut ds.arrow_block1, &mut ds.arrow_block2, &mut ds.leader_arrow_block] {
            if arrow(a) {
                *a = to.clone();
            }
        }
    }
    notes.into_iter().for_each(|n| s.echo(n));
    Ok(())
}

/// Rename a multileader style, a table style, a named view or a named UCS.
pub(super) fn simple(s: &mut Session, table: &str, from: &str, to: &str) -> Result<()> {
    let to = to.trim().to_string();
    if !valid_name(&to) {
        return Err(bad("rename", "invalid name"));
    }
    let editing_block = s.state()?.edited_key().is_some();
    if matches!(table, "mleaderstyle" | "tablestyle") && from.eq_ignore_ascii_case("Standard") {
        return Err(bad("rename", "the Standard style cannot be renamed"));
    }
    if table == "ucs"
        && let Some(why) = drawing_wide_refusal(s, table)
    {
        return Err(bad("rename", why));
    }
    let d = s.doc_mut()?;
    let mut names: Vec<&mut String> = match table {
        "mleaderstyle" => d.mleader_styles.iter_mut().map(|t| &mut t.name).collect(),
        "tablestyle" => d.table_styles.iter_mut().map(|t| &mut t.name).collect(),
        "view" => d.views.iter_mut().map(|t| &mut t.name).collect(),
        "ucs" => d.ucss.iter_mut().map(|t| &mut t.name).collect(),
        // A saved viewport configuration, every tile of it; never the one shown (`*Active`).
        "vport" => d.vports.iter_mut().filter(|v| !v.is_active()).map(|t| &mut t.name).collect(),
        _ => return Err(bad("rename", "unsupported table")),
    };
    if !to.eq_ignore_ascii_case(from) && names.iter().any(|n| n.eq_ignore_ascii_case(&to)) {
        return Err(bad("rename", format!("`{to}` already exists")));
    }
    let n = names.iter_mut().find(|n| n.eq_ignore_ascii_case(from)).ok_or_else(|| bad("rename", format!("no {table} `{from}`")))?;
    let old = std::mem::replace(&mut **n, to.clone());
    let kind = match table {
        "mleaderstyle" => "NOD/ACAD_MLEADERSTYLE",
        "tablestyle" => "NOD/ACAD_TABLESTYLE",
        "view" => "VIEW",
        // Saving the block puts the drawing's own configurations back, under their old names.
        "vport" if editing_block => return Ok(()),
        "vport" => "VPORT",
        _ => "UCS",
    };
    Foreign::rename_shared(&mut d.foreign, &[kind], &old, &to);
    let current = match table {
        "mleaderstyle" => "CMLEADERSTYLE",
        "tablestyle" => "CTABLESTYLE",
        "ucs" => {
            crate::cmd::ucs::follow_rename(d, &old, &to);
            // A layout viewport names its own UCS and the one an orthographic UCS is based on.
            let is = |n: &Option<String>| n.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&old));
            let uses = |k: &EntityKind| matches!(k, EntityKind::Viewport(v) if v.ucs.as_ref().is_some_and(|u| is(&u.named) || is(&u.base)));
            let fix = |k: &mut EntityKind| {
                if let EntityKind::Viewport(v) = k
                    && let Some(u) = &mut v.ucs
                {
                    [&mut u.named, &mut u.base].into_iter().filter(|n| is(n)).for_each(|n| *n = Some(to.clone()));
                }
            };
            return repoint(d, &uses, &fix);
        }
        _ => return Ok(()),
    };
    if d.header.str(current, "Standard").eq_ignore_ascii_case(&old) {
        d.header.set_str(current, &to);
    }
    let uses = |k: &EntityKind| match k {
        EntityKind::MLeader(m) => table == "mleaderstyle" && m.style.eq_ignore_ascii_case(&old),
        EntityKind::Table(t) => table == "tablestyle" && t.style.eq_ignore_ascii_case(&old),
        _ => false,
    };
    let fix = |k: &mut EntityKind| match k {
        EntityKind::MLeader(m) => m.style = to.clone(),
        EntityKind::Table(t) => t.style = to.clone(),
        _ => {}
    };
    // The tables as they were read have the style under its new name too: they are no edited ones.
    let named = |t: &cadcraft_doc::foreign::KeptTable| table == "tablestyle" && t.table.style.eq_ignore_ascii_case(&old);
    if d.foreign.tables.values().any(|t| named(t)) {
        for t in Arc::make_mut(&mut d.foreign).tables.values_mut().filter(|t| named(t)) {
            Arc::make_mut(t).table.style.clone_from(&to);
        }
    }
    repoint(d, &uses, &fix)
}

/// Materials that can't be renamed: `Global`, taken for one of the standard items the Rename
/// dialog's help says can't be renamed ("You can't rename some standard items",
/// help.autodesk.com GUID-D6330A0F-E738-47B3-BAA3-6F5AB93600AC; it names only layer 0 and
/// Continuous, so Global is our inference), and the logical `ByLayer` and `ByBlock`, as for
/// linetypes.
const STANDARD_MATERIALS: &[&str] = &["Global", "ByLayer", "ByBlock"];

/// `ByLayer` or `ByBlock`: a logical value, not a name of its own.
fn logical(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case("bylayer") || name.trim().eq_ignore_ascii_case("byblock")
}

/// A new material or plot style name: one the other types take, not `ByLayer` or `ByBlock`, and
/// without control characters. Saving to DXF writes a line break in a name as a space, so a name
/// holding one would be saved as another, which may be a name the drawing already has.
fn valid_style_name(name: &str) -> bool {
    valid_name(name) && !logical(name) && !name.chars().any(char::is_control)
}

/// The drawing's materials (kept from its file: CADCraft doesn't model them), by name.
fn material_names(d: &Drawing) -> Vec<String> {
    d.foreign.materials().into_iter().map(|(n, _)| n.trim().to_string()).collect()
}

/// The plot style names a dictionary entry's role carries, among the roles a file kept
/// ([`Foreign::names`]): saving writes one entry per name.
const PLOT_STYLE_ROLE: &[&str] = &["NOD/ACAD_PLOTSTYLENAME"];

/// Why a drawing-wide rename of `table` (`material`, `plotstyle` or `ucs`) can't run now: the Block
/// Editor works on a copy of the drawing and saves only part of it back into its host, and REFEDIT
/// keeps what is outside its working set as it is (its guard looks at objects, not at the material
/// dictionary, the layers, the saved layer states or the current UCS names and UCS Previous
/// histories) and REFCLOSE Discard is no rollback. A rename there would commit in part, so it is
/// refused until the editor is closed. (A UCS rename is allowed in the Block Editor on the current
/// drawing, which saves the whole editor drawing.)
fn drawing_wide_refusal(s: &Session, table: &str) -> Option<String> {
    let what = match table {
        "material" => "Materials",
        "ucs" => "UCSs",
        _ => "Plot styles",
    };
    // A UCS rename is split only by a block definition's editor (it puts the host's layouts back over
    // its copy); BEDIT on the current drawing saves the whole editor drawing, so it is no boundary.
    let partial = |st: &crate::DocState| table != "ucs" || st.edited_key().is_some();
    if let Some(block) = s.state().ok().filter(|st| partial(st)).and_then(|st| st.block_editor()) {
        return Some(format!(
            "{what} cannot be renamed while the Block Editor is open (editing \"{block}\"): the rename is drawing-wide; close it first (BCLOSE)."
        ));
    }
    s.doc().ok()?.refedit.is_some().then(|| {
        format!("{what} cannot be renamed during REFEDIT: the rename is drawing-wide, not limited to the working set; end the edit first (REFCLOSE).")
    })
}

/// Why a material of the file that has no one MATERIAL object holding one name can't be renamed
/// (`Foreign::can_rename_material`): no new name changes that.
fn material_unrenamable(name: &str) -> String {
    format!("material `{name}` cannot be renamed: its MATERIAL object or name was not found")
}

/// Rename a material: its `ACAD_MATERIAL` dictionary key and its MATERIAL object's name. Objects
/// and layers name a material by handle, so nothing else changes.
pub(super) fn material(s: &mut Session, from: &str, to: &str) -> Result<()> {
    if let Some(why) = drawing_wide_refusal(s, "material") {
        return Err(bad("rename", why));
    }
    let to = to.trim().to_string();
    if !valid_style_name(&to) {
        return Err(bad("rename", "invalid material name"));
    }
    if STANDARD_MATERIALS.iter().any(|n| from.trim().eq_ignore_ascii_case(n)) {
        return Err(bad("rename", format!("the {} material cannot be renamed", from.trim())));
    }
    // Checked on the drawing as it is: a refused rename records no undo step.
    let names = material_names(s.doc()?);
    let old = any_named(names.iter(), from.trim()).ok_or_else(|| bad("rename", format!("no material `{}`", from.trim())))?;
    let taken = names.iter().map(String::as_str).chain(STANDARD_MATERIALS.iter().copied()).any(|n| n.eq_ignore_ascii_case(&to));
    if taken && !to.eq_ignore_ascii_case(&old) {
        return Err(bad("rename", format!("a material `{to}` already exists")));
    }
    if old == to {
        return Ok(());
    }
    // A dictionary entry without one MATERIAL object holding one name of its own (in its
    // `AcDbMaterial` subclass) is refused before the drawing is touched: no half rename, no step.
    if !s.doc()?.foreign.can_rename_material(&old) {
        return Err(bad("rename", material_unrenamable(&old)));
    }
    if !Arc::make_mut(&mut s.doc_mut()?.foreign).rename_material(&old, &to) {
        return Err(bad("rename", format!("material `{old}` was not renamed")));
    }
    Ok(())
}

/// Whether the drawing uses colour-dependent plot styles (PSTYLEMODE 1, the default, and what a
/// drawing made in CADCraft has: only a file read with PSTYLEMODE 0 has named ones). Their styles
/// aren't renamed, by analogy with the plot style table editor's help ("You cannot rename plot
/// styles in a color-dependent plot style table", help.autodesk.com
/// GUID-79BA202E-41F5-4B30-838D-81193935CC52), which is about renaming a style in a table.
fn colour_dependent(d: &Drawing) -> bool {
    d.header.i64("PSTYLEMODE", 1) != 0
}

/// The plot style names a drawing of named plot styles holds, borrowed, in the order a name's
/// spelling is taken from: `Normal`, which every such drawing has and which isn't renamed (by
/// analogy with "You cannot rename the NORMAL style", the same page), then those its layers,
/// saved layer states and objects (block definitions' included, an xref's not) name. CPLOTSTYLE, a header
/// value, comes after them in [`plot_styles_named`]. Saving writes the `ACAD_PLOTSTYLENAME`
/// dictionary from these. Styles a table defines that nothing names are not among them. Every
/// value held is yielded, `ByLayer`, `ByBlock` and empty ones too: [`plot_styles_named`] skips
/// those, which are not names.
fn plot_style_names(d: &Drawing) -> impl Iterator<Item = &str> {
    // An xref's blocks are left out: the writer empties them, so a name only they hold is not in the
    // drawing that is saved (its layers are saved, and so are among the layers below).
    let own_blocks = d.blocks.values().filter(|b| saved_block(b));
    let entities = d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).chain(own_blocks.flat_map(|b| b.entities.iter()));
    let layers = d.layers.iter().chain(d.layer_states.iter().flat_map(|s| s.layers.iter()));
    std::iter::once(cadcraft_doc::NORMAL_STYLE).chain(layers.map(|l| l.plot_style.as_str())).chain(entities.map(|e| e.common.plot_style.as_str()))
}

/// For each of `names` (any case), the spelling of the first plot style name the drawing holds
/// that matches it, or `None`: one walk of the drawing, which stops once every name is found, and
/// a copy only of a name found. A drawing can hold many objects, nearly all `ByLayer`.
fn plot_styles_named<const N: usize>(d: &Drawing, names: [&str; N]) -> [Option<String>; N] {
    let mut out: [Option<String>; N] = std::array::from_fn(|_| None);
    let current = d.header.str("CPLOTSTYLE", "ByLayer");
    for held in plot_style_names(d).chain(std::iter::once(current.as_str())) {
        let held = held.trim();
        if held.is_empty() || logical(held) {
            continue;
        }
        for (name, found) in names.iter().zip(out.iter_mut()) {
            if found.is_none() && held.eq_ignore_ascii_case(name.trim()) {
                *found = Some(held.to_string());
            }
        }
        if out.iter().all(Option::is_some) {
            break;
        }
    }
    out
}

/// Why a plot style that only a role kept for a preserved object holds can't be renamed: nothing
/// modelled names it, so there is no layer, object or saved layer state to rename, and the name
/// stays taken (a rename onto it is refused).
fn kept_only(name: &str) -> String {
    format!("plot style `{name}` is held only by data kept from the file, and cannot be renamed")
}

/// Rename a plot style of a drawing of named plot styles wherever the drawing names it: layers,
/// objects (in block definitions too), the layers of saved layer states and CPLOTSTYLE. The plot
/// style tables are left as they are (STYLESMANAGER edits them): an object whose new name the
/// table it plots with lacks plots with that table's Normal style, and one whose new name the
/// table defines plots with that style. What the file kept for objects CADCraft doesn't model
/// names the style by the dictionary entry's role, which follows the new name.
pub(super) fn plotstyle(s: &mut Session, from: &str, to: &str) -> Result<()> {
    if let Some(why) = drawing_wide_refusal(s, "plotstyle") {
        return Err(bad("rename", why));
    }
    let to = to.trim().to_string();
    if !valid_style_name(&to) {
        return Err(bad("rename", "invalid plot style name"));
    }
    // Checked on the drawing as it is: a refused rename records no undo step.
    let d = s.doc()?;
    if colour_dependent(d) {
        return Err(bad("rename", "the drawing uses colour-dependent plot styles, which cannot be renamed"));
    }
    if from.trim().eq_ignore_ascii_case(cadcraft_doc::NORMAL_STYLE) || logical(from) {
        return Err(bad("rename", format!("the {} plot style cannot be renamed", from.trim())));
    }
    let [old, taken] = plot_styles_named(d, [from.trim(), &to]);
    let Some(old) = old else {
        return Err(bad(
            "rename",
            if d.foreign.names(PLOT_STYLE_ROLE, from) { kept_only(from.trim()) } else { format!("no plot style `{}`", from.trim()) },
        ));
    };
    // Also by what the file kept: saving resolves a preserved object's plot style by the name of
    // its dictionary entry's role, so a role already named `to` would be given the same name.
    if !to.eq_ignore_ascii_case(&old) && (taken.is_some() || d.foreign.names(PLOT_STYLE_ROLE, &to)) {
        let kept = taken.is_none();
        return Err(bad("rename", format!("a plot style `{to}` already exists{}", if kept { " (held by data kept from the file)" } else { "" })));
    }
    if old == to {
        return Ok(());
    }
    let d = s.doc_mut()?;
    let named = |n: &str| n.trim().eq_ignore_ascii_case(&old);
    let fix = |n: &mut String| {
        if named(n) {
            *n = to.clone();
        }
    };
    d.layers.iter_mut().for_each(|l| fix(&mut l.plot_style));
    d.layer_states.iter_mut().flat_map(|s| s.layers.iter_mut()).for_each(|l| fix(&mut l.plot_style));
    if named(&d.header.str("CPLOTSTYLE", "ByLayer")) {
        d.header.set_str("CPLOTSTYLE", &to);
    }
    Foreign::rename_shared(&mut d.foreign, PLOT_STYLE_ROLE, &old, &to);
    repoint_entities_in(d, &|e| named(&e.common.plot_style), &|e| fix(&mut e.common.plot_style), true)
}

// ---------------- -RENAME prompts ----------------

/// Prompt keyword, `rename` table, noun.
const TYPES: &[(&str, &str, &str)] = &[
    ("Block", "block", "block"),
    ("Dimstyle", "dimstyle", "dimension style"),
    ("LAyer", "layer", "layer"),
    ("LType", "linetype", "linetype"),
    ("Material", "material", "material"),
    ("multileadeRstyle", "mleaderstyle", "multileader style"),
    ("Plotstyle", "plotstyle", "plot style"),
    ("textStyle", "style", "text style"),
    ("Tablestyle", "tablestyle", "table style"),
    ("Ucs", "ucs", "ucs"),
    ("VIew", "view", "view"),
    ("VPort", "vport", "viewport configuration"),
];

/// The noun in "Cannot find …" and "Invalid … name.": AutoCAD 2024 writes "UCS" there, "ucs" in
/// its prompts and in "A ucs named … already exists." (measured).
fn title(noun: &str) -> &str {
    if noun == "ucs" { "UCS" } else { noun }
}

/// Keyword-only: spaces separate inputs.
const KW: Accept = Accept { point: false, number: false, text: false, select: false, enter: true };
/// A name: Space ends the input.
const NAME: Accept = Accept { number: true, ..Accept::TEXT };

fn any_named<'a>(mut names: impl Iterator<Item = &'a String>, name: &str) -> Option<String> {
    names.find(|n| n.eq_ignore_ascii_case(name)).cloned()
}

/// The name as the drawing spells it of the `table` entry named `name` (without regard to case).
fn stored(d: &Drawing, table: &str, name: &str) -> Option<String> {
    match table {
        "block" => block_entry(d, name).map(|(key, _)| key.clone()),
        "layer" => d.layer(name).map(|t| t.name.clone()),
        "linetype" => d.linetype(name).map(|t| t.name.clone()),
        "style" => d.text_style(name).map(|t| t.name.clone()),
        "dimstyle" => d.dim_style(name).map(|t| t.name.clone()),
        "mleaderstyle" => any_named(d.mleader_styles.iter().map(|t| &t.name), name),
        "tablestyle" => any_named(d.table_styles.iter().map(|t| &t.name), name),
        "view" => any_named(d.views.iter().map(|t| &t.name), name),
        "ucs" => any_named(d.ucss.iter().map(|t| &t.name), name),
        "vport" => any_named(d.vports.iter().filter(|v| !v.is_active()).map(|t| &t.name), name),
        "material" => any_named(material_names(d).iter(), name),
        "plotstyle" => {
            let [held] = plot_styles_named(d, [name]);
            held
        }
        _ => Some(name.to_string()),
    }
}

fn taken(d: &Drawing, table: &str, old: &str, name: &str) -> bool {
    if table == "block" {
        // A first match can be the source itself while a case-distinct sibling also exists.
        name != old && d.blocks.keys().any(|key| key != old && key.eq_ignore_ascii_case(name))
    } else {
        !name.eq_ignore_ascii_case(old) && exists(d, table, name)
    }
}

/// Whether a new name is taken: by an entry of `table`, by a standard material a file may lack, or
/// (plot styles) by a role the file kept for a preserved object.
fn exists(d: &Drawing, table: &str, name: &str) -> bool {
    stored(d, table, name).is_some()
        || (table == "material" && STANDARD_MATERIALS.iter().any(|n| n.eq_ignore_ascii_case(name.trim())))
        || (table == "plotstyle" && d.foreign.names(PLOT_STYLE_ROLE, name))
}

#[derive(Default)]
enum Stage {
    #[default]
    Type,
    Old(usize),
    New(usize, String),
}

#[derive(Default)]
pub(in crate::cmd) struct RenameM {
    stage: Stage,
}

fn text(i: &Input) -> Option<String> {
    match i {
        Input::Text(t) | Input::Keyword(t) => Some(t.trim().to_string()).filter(|t| !t.is_empty()),
        _ => None,
    }
}

impl Interactive for RenameM {
    fn name(&self) -> &'static str {
        "-RENAME"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        let noun = |t: &usize| TYPES.get(*t).map_or("object", |(_, _, n)| *n);
        match &self.stage {
            Stage::Type => {
                let kws: Vec<&str> = TYPES.iter().map(|(k, _, _)| *k).collect();
                Prompt::new("Enter object type to rename", KW).kw(&kws)
            }
            Stage::Old(t) => Prompt::new(format!("Enter old {} name", noun(t)), NAME).quoted_names(),
            Stage::New(t, _) => Prompt::new(format!("Enter new {} name", noun(t)), NAME).quoted_names(),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        // No new name is an invalid one (AutoCAD 2024, measured for layers, blocks, views and
        // viewport configurations).
        if i == Input::Enter
            && let Stage::New(t, _) = &self.stage
            && let Some((_, _, noun)) = TYPES.get(*t)
        {
            s.echo(format!("Invalid {} name.", title(noun)));
            return Ok(Step::Done);
        }
        if matches!(i, Input::Cancel | Input::Enter) {
            return Ok(if i == Input::Cancel { Step::Cancel } else { Step::Done });
        }
        match std::mem::take(&mut self.stage) {
            Stage::Type => {
                let t = match &i {
                    Input::Keyword(k) => TYPES.iter().position(|(kw, _, _)| kw == k),
                    _ => None,
                };
                let Some(t) = t else { return Err(EngineError::Other("Invalid option keyword.".into())) };
                self.stage = Stage::Old(t);
                Ok(Step::Continue)
            }
            Stage::Old(t) => {
                let (Some(name), Some((_, table, noun))) = (text(&i), TYPES.get(t)) else {
                    self.stage = Stage::Old(t);
                    return Ok(Step::Continue);
                };
                if matches!(*table, "material" | "plotstyle" | "ucs")
                    && let Some(why) = drawing_wide_refusal(s, table)
                {
                    s.echo(why);
                    return Ok(Step::Done);
                }
                // A drawing of colour-dependent plot styles has none to rename (see `colour_dependent`).
                if *table == "plotstyle" && colour_dependent(s.doc()?) {
                    s.echo("This drawing uses colour-dependent plot styles, which cannot be renamed.");
                    return Ok(Step::Done);
                }
                // AutoCAD 2024 ends -RENAME on an old name it won't rename (measured): "Invalid … name."
                // for a viewport configuration or block whose name starts with "*" (*Active,
                // *Model_Space, an anonymous block's *U0) and for linetypes ByLayer and ByBlock;
                // "Cannot rename …" and "*Invalid*" for layer 0 and linetype Continuous. Materials
                // and plot styles ByLayer and ByBlock take the linetypes' message (not measured).
                let invalid = match *table {
                    "vport" | "block" => name.starts_with('*'),
                    "linetype" | "material" | "plotstyle" => logical(&name),
                    _ => false,
                };
                if invalid {
                    s.echo(format!("Invalid {} name.", title(noun)));
                    return Ok(Step::Done);
                }
                // Standard items take layer 0's message (not measured): material Global and plot
                // style Normal (see `STANDARD_MATERIALS` and `plot_style_names`).
                let fixed = match *table {
                    "layer" => name == "0",
                    "linetype" => name.eq_ignore_ascii_case("continuous"),
                    "material" => name.eq_ignore_ascii_case("global"),
                    "plotstyle" => name.eq_ignore_ascii_case(cadcraft_doc::NORMAL_STYLE),
                    _ => false,
                };
                if fixed {
                    s.echo(format!("Cannot rename {} \"{name}\".", title(noun)));
                    s.echo("*Invalid*");
                    return Ok(Step::Done);
                }
                // The old name as the drawing spells it: a new name in another case than that is a
                // rename, even when it is the old name as typed (AutoCAD 2024, measured; for
                // materials and plot styles as for the others, not measured).
                let name = match stored(s.doc()?, table, &name) {
                    Some(n) => n,
                    None => {
                        let kept = *table == "plotstyle" && s.doc()?.foreign.names(PLOT_STYLE_ROLE, &name);
                        s.echo(if kept { kept_only(&name) } else { format!("Cannot find {} \"{name}\".", title(noun)) });
                        return Ok(Step::Done);
                    }
                };
                // A material the file lists without one MATERIAL object holding one name: no new
                // name helps, so the command ends here rather than ask for one.
                if *table == "material" && !s.doc()?.foreign.can_rename_material(&name) {
                    s.echo(material_unrenamable(&name));
                    return Ok(Step::Done);
                }
                // Nor does one help an xref while REFEDIT is open.
                if *table == "block"
                    && s.doc()?.block(&name).is_some_and(|b| b.xref_path.is_some())
                    && let Some(why) = xref::rename::edit_refusal(s.doc()?, &name)
                {
                    s.echo(why);
                    return Ok(Step::Done);
                }
                self.stage = Stage::New(t, name);
                Ok(Step::Continue)
            }
            Stage::New(t, old) => {
                let (Some(name), Some((_, table, noun))) = (text(&i), TYPES.get(t)) else {
                    self.stage = Stage::New(t, old);
                    return Ok(Step::Continue);
                };
                // AutoCAD 2024's messages, each ending the command (measured; for materials and
                // plot styles, which also refuse ByLayer, ByBlock and control characters, not
                // measured).
                let valid = if matches!(*table, "material" | "plotstyle") { valid_style_name(&name) } else { valid_name(&name) };
                if !valid {
                    s.echo(format!("Invalid {} name.", title(noun)));
                    return Ok(Step::Done);
                }
                if taken(s.doc()?, table, &old, &name) {
                    s.echo(format!("A {noun} named \"{name}\" already exists."));
                    s.echo("*Invalid*");
                    return Ok(Step::Done);
                }
                if name == old {
                    return Ok(Step::Done);
                }
                match super::run_rename(s, &json!({ "table": table, "from": old, "to": name })) {
                    Ok(_) => Ok(Step::Done),
                    Err(e) => {
                        self.stage = Stage::New(t, old);
                        Err(EngineError::Other(match e {
                            EngineError::BadParams { msg, .. } => msg,
                            other => other.to_string(),
                        }))
                    }
                }
            }
        }
    }
}
