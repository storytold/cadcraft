//! Blocks: BLOCK, INSERT, ATTDEF, ATTEDIT (programmatic), WBLOCK, BASE, PURGE, block listing, the
//! Block Editor.

pub(crate) mod bedit;
pub(in crate::cmd) mod purge;

use std::sync::Arc;

use cadcraft_doc::{Attrib, Block, Drawing, Entity, EntityKind, Handle, Insert};
use cadcraft_geom::{Vec2, Vec3};
use serde_json::{Value, json};

use super::helpers::v3;
use super::machines::{SelOutcome, SelectPhase, number};
use super::{CommandSpec, bad, bool_or, f64_or, find_command, ok, point_param, point_req, point_value, str_param, targets};

use super::has_doc;
use crate::{Accept, AttribAsk, AttribEntry, EngineError, Input, Interactive, Origin, Prompt, Result, Session, Step};

mod attdef;
pub(crate) use attdef::valid_tag;
pub(crate) mod attedit;
mod attin;
mod burst;
mod description;
mod dyngrip;
mod extract;
pub(crate) mod refedit;
pub(crate) mod roomtag;
pub(in crate::cmd) mod wblock;
pub(crate) use wblock::renumber;
mod xclip;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("block", "Make...", run_block)
            .menu(&["Draw", "Block", "Make..."])
            .alias(&["b", "bmake"])
            .params("{name, base: [x,y], handles?, keep?: \"convert\"|\"retain\"|\"delete\" (default \"convert\"), description? (up to 255 characters, one line), annotative?}")
            .interactive(|_| Ok(Box::new(BlockM::default()))),
        // -BLOCK erases the selected objects once the block is defined.
        CommandSpec::new("-block", "Create Block", run_dash_block)
            .alias(&["-b"])
            .params("{name, base: [x,y], handles?, keep?: \"delete\"|\"retain\"|\"convert\" (default \"delete\"), description? (up to 255 characters, one line)}")
            .interactive(|_| Ok(Box::new(BlockM { dash: true, ..BlockM::default() }))),
        CommandSpec::new("insert", "Block...", run_insert)
            .menu(&["Insert", "Block..."])
            .alias(&["i", "-insert", "ddinsert"])
            .params("{name (\"*NAME\": exploded), file?: DXF/DWG path (defines or redefines block `name`, default the file name, from its model space; base point $INSBASE), at: [x,y], scale?: number | [x, y], rotation? (degrees), basePoint?: [x,y] (block coordinates), attribs?: {TAG: value}, explode?: bool}")
            .interactive(|s| Ok(Box::new(InsertM { person: s.command_origin() == Origin::Person, ..InsertM::default() }))),
        roomtag::spec(),
        CommandSpec::new("blockspalette", "Blocks Palette", run_blockspalette)
            .params("{references?: bool (default true; counting reads every object)} → {blocks: [{name, description, references?}], truncated} (the app opens the Blocks palette instead)")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("minsert", "Multiple Insert", run_minsert)
            .params("{name, file?: DXF/DWG path (as INSERT), at: [x,y], scale?: number | [x, y], rotation? (degrees), basePoint?: [x,y], attribs?: {TAG: value}, rows?: 1..32767 (default 1), columns?: 1..32767 (default 1), rowSpacing?, columnSpacing? (along the reference's own axes, not scaled with it)}")
            .interactive(|s| Ok(Box::new(InsertM { minsert: true, person: s.command_origin() == Origin::Person, ..InsertM::default() }))),
        CommandSpec::new("attdef", "Define Attributes...", attdef::run_attdef)
            .menu(&["Draw", "Block", "Define Attributes..."])
            .alias(&["att", "-attdef"])
            .params(
                "{tag, prompt? (default: the tag), default?, at | below: true (one line under the previous definition, with its text settings), \
                 height? (default: the style's fixed height, else TEXTSIZE), rotation? (degrees), \
                 justify?: L|C|R|A|M|F|TL|TC|TR|ML|MC|MR|BL|BC|BR, end? (A and F: the baseline's second endpoint; \
                 default: the tag's own width along rotation), style? (default: the current style), \
                 invisible?, constant?, verify?, preset?, lockPosition?}",
            )
            .interactive(|_| Ok(Box::new(attdef::AttdefM::default()))),
        attedit::attedit_spec(),
        attedit::dash_attedit_spec(),
        wblock::wblock_spec(),
        wblock::dash_wblock_spec(),
        CommandSpec::new("wblockpick", "Write Block Pick", run_wblockpick)
            .params("{mode: \"objects\"|\"base\"}")
            .interactive(|_| Ok(Box::new(WblockPickM::default()))),
        CommandSpec::new("base", "Base", run_base).menu(&["Draw", "Block", "Base"]).params("{at: [x,y]}"),
        CommandSpec::new("blocks.dynamic", "Dynamic Block Data", run_dynamic)
            .params("{name (a block, or \"*Model_Space\" for a drawing that is a dynamic block's own)} → {parameters, actions, other} | null (not a dynamic block)")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("blocks.reference", "Dynamic Block Reference", run_reference)
            .params("{handle (a block reference)} → {definition, values (by parameter graph id), properties: [{name, value, choices}]} | null (not a dynamic block reference)")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("blocks.reference.set", "Set Dynamic Property", run_reference_set)
            .params("{handle (a dynamic block reference), name (a custom property as Properties names it: a visibility state, a lookup, a distance, \"Position1 X\", an angle or a flip state), value (lengths in drawing units, angles in degrees; a flip state by name or 0/1)} → {properties}")
            .enabled(has_doc),
        CommandSpec::new("blocks.reference.grips", "Dynamic Block Grips", dyngrip::run_grips)
            .params("{handle} → [{node, part: base|end|at|basex-endy|basey-endx, shape: linear|point|list|rotation|flip, at: [x,y], dir: [x,y], property, choices?}] (empty: not a dynamic block reference)")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("blocks.reference.grip", "Drag Dynamic Grip", dyngrip::run_grip)
            .params("{handle, node (the parameter's graph id), part: base|end|at|basex-endy|basey-endx, to: [x,y] (drawing coordinates)} → {properties}: a distance's arrow changes the distance (snapped to its values), a position's square moves it, a rotation's circle turns its angle, a polar or XY parameter's squares move its base, end or corners")
            .enabled(has_doc),
        CommandSpec::new("purge", "Purge", purge::run)
            .alias(&["pu", "-purge"])
            .params("{type?: all|blocks|dimstyles|groups|layers|linetypes|mleaderstyles|tablestyles|textstyles|zerolength|emptytext (default all: every named type), names?: \"A*,B\" (default *)} → purged")
            .interactive(|_| Ok(Box::new(purge::PurgeM::default()))),
        CommandSpec::new("blocks.list", "List Blocks", run_list)
            .params("{includeAnonymous?: bool (default false: the `*`-named definitions a drawing makes for its own objects stay hidden)} → {blocks: [{name, entities, base, description, dynamic, anonymous, refs (references in every space and definition)}]}")
            .enabled(has_doc)
            .noundo(),
        battman::battman_spec(),
        CommandSpec::new("blockdef.entities", "Block Definition Entities", run_blockdef_entities)
            .params("{name} | {insert: handle (a block reference: its definition)} , type?, layer?, limit? (default 500), offset? \
                     → {count, returned, offset, block: {name, base, anonymous, entities}, insert?: {handle, at, scale, rotation}, entities: [...]}: \
                     the definition's own objects, read-only — anonymous definitions (*U…) too, which the Block Editor refuses")
            .enabled(has_doc)
            .noundo(),
        CommandSpec::new("attribs", "Attribute States", run_attribs)
            .params("{handle (a block reference)} | {block: name (every reference of it, in the model space and the layouts)} , tag? (one tag) \
                     → {count, references: [{handle, block, attribs: [{tag, defined (the definition declares it), present (the reference shows it), \
                     value (null: declared but not on the reference; \"\": set to empty; else the value), constant, invisible, source: \"definition\" | \"instance\"}]}]}")
            .enabled(has_doc)
            .noundo(),
        attribs::attdisp_spec(),
        attribs::attsync_spec(),
        burst::burst_spec(),
        blockreplace::blockreplace_spec(),
        extract::dataextraction_spec(),
        extract::eattext_spec(),
        extract::attout_spec(),
        attin::attin_spec(),
        description::description_spec(),
    ]
    .into_iter()
    .chain(attribs::attdisp_menu_specs())
    .chain(xref::specs())
    .chain(library::specs())
    .chain(refedit::specs())
    .chain(xclip::specs())
    .chain(bedit::specs())
    .collect()
}

pub(crate) fn valid_block_name(n: &str) -> bool {
    !n.trim().is_empty() && n.len() <= 255 && !n.starts_with('*') && !n.chars().any(|c| "<>/\\\":;?*|,=`".contains(c))
}

/// The block an entity draws, if any: a block reference's block, a dimension's block or a
/// multileader's block content.
pub(crate) fn referenced_block(e: &Entity) -> Option<String> {
    match &e.kind {
        EntityKind::Insert(i) => Some(i.block.clone()),
        EntityKind::Dimension(dm) => dm.block.clone(),
        EntityKind::MLeader(m) => m.block.as_ref().map(|b| b.block.clone()),
        _ => None,
    }
}

/// The attributes an object carries: a block reference's, or those of a multileader's block content.
pub(crate) fn object_attribs(e: &Entity) -> &[Attrib] {
    match &e.kind {
        EntityKind::Insert(i) => &i.attribs,
        EntityKind::MLeader(m) => m.block.as_ref().map_or(&[][..], |b| b.attribs.as_slice()),
        _ => &[],
    }
}

/// Whether any of `ents` refers to block `name`, directly or through nested block references,
/// dimension blocks and multileader block content.
pub(crate) fn references_block(d: &cadcraft_doc::Drawing, ents: &[Entity], name: &str) -> bool {
    blocks_reach(d, ents.iter().filter_map(referenced_block).collect(), name)
}

/// Whether any of the blocks `todo` is block `name` or contains it, at any depth.
pub(crate) fn blocks_reach(d: &cadcraft_doc::Drawing, mut todo: Vec<String>, name: &str) -> bool {
    // Definitions are compared by identity: names can differ only by case.
    let target = d.block(name).map(std::ptr::from_ref);
    let mut seen = std::collections::HashSet::new();
    while let Some(b) = todo.pop() {
        let Some(blk) = d.block(&b) else {
            if b.eq_ignore_ascii_case(name) {
                return true;
            }
            continue;
        };
        if target == Some(std::ptr::from_ref(blk)) {
            return true;
        }
        if seen.insert(std::ptr::from_ref(blk)) {
            todo.extend(blk.entities.iter().filter_map(|e| referenced_block(e)));
        }
    }
    false
}

/// What BLOCK does with the selected objects once the block is defined (the dialog's Convert to
/// block, Retain and Delete).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keep {
    /// Replace the objects by a reference to the new block.
    Convert,
    /// Leave the objects in the drawing.
    Retain,
    /// Erase the objects.
    Delete,
}

impl Keep {
    /// The `keep` parameter's documented values, in any case; `None` for anything else.
    pub(crate) fn parse(value: &str) -> Option<Keep> {
        match value.trim().to_ascii_lowercase().as_str() {
            "convert" => Some(Keep::Convert),
            "retain" => Some(Keep::Retain),
            "delete" => Some(Keep::Delete),
            _ => None,
        }
    }
}

/// The `keep` parameter of `cmd`, `default` when absent. A value that is not documented is an
/// error (issue #935: a misspelt value used to erase the objects without converting them).
fn keep_param(cmd: &str, p: &Value, default: Keep) -> Result<Keep> {
    match str_param(p, "keep") {
        None => Ok(default),
        Some(v) => Keep::parse(v).ok_or_else(|| bad(cmd, format!("`keep` must be \"convert\", \"retain\" or \"delete\", not {v:?}"))),
    }
}

/// The table entry selected by the drawing's block lookup, including its write key.
pub(crate) fn block_entry<'a>(d: &'a Drawing, name: &str) -> Option<(&'a String, &'a Arc<Block>)> {
    d.blocks.get_key_value(name).or_else(|| {
        let block = d.block(name)?;
        d.blocks.iter().find(|(_, candidate)| std::ptr::eq(*candidate, block))
    })
}

/// Create a block from entities. Returns the insert handle when converting.
pub(crate) fn make_block(s: &mut Session, name: &str, base: Vec2, hs: &[Handle], keep: Keep, description: &str) -> Result<Option<Handle>> {
    if !valid_block_name(name) {
        return Err(bad("block", "invalid block name"));
    }
    let d = s.doc()?;
    let name = block_entry(d, name).map_or(name, |(key, _)| key).to_owned();
    let name = name.as_str();
    // Converting or deleting moves the selection into the definition, so a directly selected
    // locked picture would leave its space while still locked. Retain only copies, which the
    // lock allows. A block reference whose definition holds a locked picture is a parent.
    if keep != Keep::Retain {
        let locked: Vec<Handle> = hs.iter().copied().filter(|h| d.entity(*h).is_some_and(|e| crate::image_lock::is_locked(e))).collect();
        if !locked.is_empty() {
            return Err(crate::image_lock::refusal(&locked));
        }
    }
    let mut ents: Vec<Entity> = hs.iter().filter_map(|h| d.entity(*h).map(|e| (**e).clone())).collect();
    if ents.is_empty() {
        return Err(bad("block", "no objects selected"));
    }
    if references_block(d, &ents, name) {
        return Err(bad("block", format!("Block \"{name}\" references itself.")));
    }
    if d.refedit.as_ref().is_some_and(|r| r.block == name) {
        return Err(bad("block", format!("Block \"{name}\" is being edited in place; finish with REFCLOSE first.")));
    }
    if let Some(why) = roomtag::invalid_redefinition(d, name, ents.iter()) {
        return Err(bad("block", why));
    }
    let mut b = Block::new(name);
    b.base = v3(base);
    b.description = description.to_string();
    let doc = s.doc_mut()?;
    renumber(doc, &mut ents);
    for e in ents {
        b.entities.push(e);
    }
    doc.blocks.insert(name.to_string(), Arc::new(b));
    match keep {
        Keep::Retain => {}
        Keep::Convert => {
            for h in hs {
                doc.remove_entity(*h);
            }
        }
        // As after ERASE, OOPS brings them back.
        Keep::Delete => {
            super::modify::erase_kept(s, hs)?;
        }
    }
    s.set_selection(Vec::new());
    if keep == Keep::Convert {
        let h = insert(s, name, base, 1.0, 0.0, &serde_json::Map::new())?;
        return Ok(Some(h));
    }
    Ok(None)
}

/// Insert a block reference, filling attributes from `values` (else their defaults).
pub(crate) fn insert(s: &mut Session, name: &str, at: Vec2, scale: f64, rotation: f64, values: &serde_json::Map<String, Value>) -> Result<Handle> {
    insert_with(s, name, at, Vec2::new(scale, scale), rotation, None, values)
}

/// The block reference INSERT places: X/Y/Z scale factors, and an optional base point (in block
/// coordinates) that lands on `at` instead of the block's own base point.
fn insert_entity(blk: &Block, at: Vec2, scale: Vec3, rotation: f64, base: Option<Vec2>) -> Insert {
    let mut ins = Insert {
        block: blk.name.clone(),
        insert: v3(at),
        scale,
        rotation,
        attribs: Vec::new(),
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    };
    if let Some(b) = base {
        let landed = ins.transform(blk.base.xy()).apply(b);
        ins.insert = v3(at + (at - landed));
    }
    ins
}

/// MINSERT's rectangular array of a block reference: rows and columns, and the distances between
/// them along the reference's rotated axes (not scaled with it). One row and one column is a plain
/// reference.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    rows: u32,
    cols: u32,
    row_spacing: f64,
    col_spacing: f64,
}

impl Grid {
    const ONE: Grid = Grid { rows: 1, cols: 1, row_spacing: 0.0, col_spacing: 0.0 };
    /// The most rows or columns MINSERT takes, as AutoCAD 2024 asks for them.
    const MAX: u32 = 32767;

    /// A distance is kept only along an axis with more than one copy: AutoCAD 2024 asks for no
    /// other and stores 0 for it (one row of three columns: 44 = 20, 45 = 0).
    fn new(rows: u32, cols: u32, row_spacing: f64, col_spacing: f64) -> Grid {
        Grid { rows, cols, row_spacing: if rows > 1 { row_spacing } else { 0.0 }, col_spacing: if cols > 1 { col_spacing } else { 0.0 } }
    }

    fn apply(self, ins: &mut Insert) {
        (ins.rows, ins.cols, ins.row_spacing, ins.col_spacing) = (self.rows, self.cols, self.row_spacing, self.col_spacing);
    }
}

/// [`insert`] with separate X/Y scale factors (Z as X) and an optional base point (see
/// [`insert_entity`]).
pub(crate) fn insert_with(
    s: &mut Session,
    name: &str,
    at: Vec2,
    scale: Vec2,
    rotation: f64,
    base: Option<Vec2>,
    values: &serde_json::Map<String, Value>,
) -> Result<Handle> {
    insert_scaled(s, name, at, Vec3::new(scale.x, scale.y, scale.x), rotation, base, &|_, ad| attedit::value_for(values, &ad.tag), Grid::ONE)
}

/// [`insert_with`] with a Z scale factor of its own, and MINSERT's grid. A grid has the one set
/// of attributes (AutoCAD 2024 asks for their values once). `value` gives an attribute's value
/// from its definition and the definition's place among the block's objects (two definitions
/// can share a tag); `None` keeps the definition's default.
#[allow(clippy::too_many_arguments)]
fn insert_scaled(
    s: &mut Session,
    name: &str,
    at: Vec2,
    scale: Vec3,
    rotation: f64,
    base: Option<Vec2>,
    value: &dyn Fn(usize, &Attrib) -> Option<String>,
    grid: Grid,
) -> Result<Handle> {
    let blk = s.doc()?.block(name).filter(|b| b.name != crate::blockedit::OUTSIDE).cloned();
    let blk = blk.ok_or_else(|| EngineError::Other(format!("Block \"{name}\" not found.")))?;
    s.add_entity(EntityKind::Insert(new_reference(&blk, at, scale, rotation, base, value, grid)))
}

/// The reference [`insert_scaled`] adds.
fn new_reference(
    blk: &Block,
    at: Vec2,
    scale: Vec3,
    rotation: f64,
    base: Option<Vec2>,
    value: &dyn Fn(usize, &Attrib) -> Option<String>,
    grid: Grid,
) -> Insert {
    let mut ins = insert_entity(blk, at, scale, rotation, base);
    grid.apply(&mut ins);
    let m = ins.transform(blk.base.xy());
    for (i, e) in blk.entities.iter().enumerate() {
        if let EntityKind::AttDef(ad) = &e.kind {
            if ad.constant {
                continue;
            }
            let mut t = ad.text.clone();
            let mut k = EntityKind::Text(t.clone());
            k.transform(&m);
            if let EntityKind::Text(tt) = k {
                t = tt;
            }
            t.value = value(i, ad).unwrap_or_else(|| ad.text.value.clone());
            ins.attribs.push(Attrib {
                tag: ad.tag.clone(),
                text: t,
                invisible: ad.invisible,
                constant: false,
                prompt: String::new(),
                props: Default::default(),
                multiline: ad.multiline.as_ref().map(|ml| ml.transformed(&m)),
                modes: ad.modes.for_reference(),
            });
        }
    }
    ins
}

fn run_block(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("block", "`name` is required"))?.to_string();
    let base = point_param(p, "base").unwrap_or(Vec2::ZERO);
    let hs = targets(s, p)?;
    let keep = keep_param("block", p, Keep::Convert)?;
    let description = str_param(p, "description").unwrap_or("");
    description::check_text("block", description)?;
    let r = make_block(s, &name, base, &hs, keep, description)?;
    // An annotative block: its references (the converted selection too) are annotative.
    if bool_or(p, "annotative", false) {
        let d = s.doc_mut()?;
        let cur = d.current_anno_scale();
        let key = block_entry(d, &name).map(|(key, _)| key.clone());
        if let Some(b) = key.and_then(|key| d.blocks.get_mut(&key)) {
            Arc::make_mut(b).annotative = true;
        }
        if let Some(h) = r {
            d.modify_entity(h, |e| cadcraft_doc::set_annotative(e, true, &cur))?;
        }
    }
    Ok(json!({ "block": name, "insert": r.map(|h| h.hex()) }))
}

/// BLOCKSPALETTE as a JSON call: the drawing's own blocks (no anonymous, layout or xref blocks)
/// with their descriptions and how many objects draw each (block references, dimensions and
/// multileader block content). The app opens the palette instead.
fn run_blockspalette(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let counting = bool_or(p, "references", true);
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    if counting {
        let mut count = |store: &cadcraft_doc::EntityStore| {
            for e in store.iter() {
                if let Some(block) = referenced_block(e) {
                    let n = counts.entry(block.to_ascii_lowercase()).or_insert(0);
                    *n = n.saturating_add(1);
                }
            }
        };
        count(&d.model);
        d.layouts.iter().for_each(|l| count(&l.entities));
        d.blocks.values().for_each(|b| count(&b.entities));
    }
    let (blocks, truncated) = library::library_blocks(d);
    let list: Vec<Value> = blocks
        .iter()
        .map(|b| {
            let mut block = json!({ "name": b.name, "description": b.description });
            if counting {
                block["references"] = json!(counts.get(&b.name.to_ascii_lowercase()).copied().unwrap_or(0));
            }
            block
        })
        .collect();
    Ok(json!({ "blocks": list, "truncated": truncated }))
}

fn run_insert(s: &mut Session, p: &Value) -> Result<Value> {
    insert_json(s, p, "insert", Grid::ONE)
}

/// MINSERT's JSON form: INSERT's parameters and the grid.
fn run_minsert(s: &mut Session, p: &Value) -> Result<Value> {
    // A whole number, as the array commands' JSON counts are: 2.0 and 1e2 are refused too.
    let count = |key: &str| -> Result<u32> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(1),
            Some(v) => v
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| (1..=Grid::MAX).contains(n))
                .ok_or_else(|| bad("minsert", format!("`{key}` must be an integer between 1 and {}", Grid::MAX))),
        }
    };
    // A distance given must be a number: `"15"` is refused, not taken as 0.
    let spacing = |key: &str| -> Result<f64> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(0.0),
            Some(v) => v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad("minsert", format!("`{key}` must be a number"))),
        }
    };
    let grid = Grid::new(count("rows")?, count("columns")?, spacing("rowSpacing")?, spacing("columnSpacing")?);
    insert_json(s, p, "minsert", grid)
}

/// INSERT's and MINSERT's JSON form.
fn insert_json(s: &mut Session, p: &Value, cmd: &str, grid: Grid) -> Result<Value> {
    let (p, cleared) = insert_file::json_params(s, p)?;
    let p = &p;
    let name = str_param(p, "name").ok_or_else(|| bad(cmd, "`name` is required"))?.to_string();
    let at = point_req(cmd, p, "at")?;
    let scale = scale_param(cmd, p)?;
    let rot = f64_or(p, "rotation", 0.0).to_radians();
    let vals = p.get("attribs").and_then(Value::as_object).cloned().unwrap_or_default();
    let h = insert_scaled(s, &name, at, scale, rot, point_param(p, "basePoint"), &|_, ad| attedit::value_for(&vals, &ad.tag), grid)?;
    if cmd == "insert" && bool_or(p, "explode", false) {
        // The EXPLODE command body, not `execute`: INSERT records the one undo step.
        let explode = find_command("explode").ok_or_else(|| EngineError::UnknownCommand("explode".into()))?;
        return (explode.run)(s, &json!({ "handles": [h.hex()] })).map(|r| with_cleared(r, cleared));
    }
    Ok(with_cleared(attedit::inserted(s, h, &vals, json!({ "handle": h.hex() })), cleared))
}

/// `scale`: one factor, or [x, y] for different X and Y scale factors.
fn scale_param(cmd: &str, p: &Value) -> Result<Vec3> {
    let scale = match p.get("scale") {
        Some(v) if v.is_array() => point_value(v).ok_or_else(|| bad(cmd, "`scale` must be a number or [x, y]"))?,
        _ => {
            let f = f64_or(p, "scale", 1.0);
            Vec2::new(f, f)
        }
    };
    if scale.x == 0.0 || scale.y == 0.0 {
        return Err(bad(cmd, "scale cannot be 0"));
    }
    Ok(Vec3::new(scale.x, scale.y, scale.x))
}

/// A result of INSERT of a file with `clearedReferences`, as IMPORT reports it: how many links in
/// the file's blocks' extension dictionaries pointed at objects that were not copied.
fn with_cleared(mut r: Value, cleared: Option<usize>) -> Value {
    if let (Some(n), Some(o)) = (cleared, r.as_object_mut()) {
        o.insert("clearedReferences".into(), json!(n));
    }
    r
}

/// The current text style (TEXTSTYLE).
fn current_text_style(s: &Session) -> String {
    s.doc().map(|d| d.header.str("TEXTSTYLE", "Standard")).unwrap_or_else(|_| "Standard".into())
}

/// A text style's name as the table spells it, with the width factor, the oblique angle and the
/// Backwards and Upside down effects an attribute definition takes from it (the renderer uses the
/// entity's own values).
type StyleValues = (String, f64, f64, (bool, bool));

/// The [`StyleValues`] of the style named `name`. `None` when the drawing has no such style.
fn style_values(s: &Session, name: &str) -> Result<Option<StyleValues>> {
    Ok(s.doc()?.text_style(name).map(|t| (t.name.clone(), t.width_factor, t.oblique, (t.backwards, t.upside_down))))
}

/// The current text style (TEXTSTYLE) with its width factor and oblique angle.
fn current_style_values(s: &Session) -> StyleValues {
    let name = current_text_style(s);
    style_values(s, &name).ok().flatten().unwrap_or((name, 1.0, 0.0, (false, false)))
}

/// The named text style with its width factor and oblique angle, or the error both the JSON form
/// and the typed `Style` option give for a style the drawing doesn't have.
fn resolve_style(s: &Session, name: &str) -> Result<StyleValues> {
    style_values(s, name)?.ok_or_else(|| bad("attdef", format!("no text style \"{name}\"")))
}

/// An optional string parameter: absent or null is `None`, a string is `Some`, anything else is
/// an error rather than being ignored.
fn opt_str_param<'a>(cmd: &str, p: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(v)) => Ok(Some(v)),
        Some(v) => Err(bad(cmd, format!("`{key}` must be a string, got {v}"))),
    }
}

fn run_base(s: &mut Session, p: &Value) -> Result<Value> {
    let at = point_req("base", p, "at")?;
    s.doc_mut()?.header.set("INSBASE", cadcraft_doc::HVal::Point(v3(at)));
    ok()
}

/// Direct references to each block, from every space and every definition: `name` → how many
/// block references point at it (a MINSERT grid counts per cell, nested references where they
/// sit). Anonymous definitions are referenced too — a reader reaches them by name, which is what
/// this count is for.
fn reference_counts(d: &cadcraft_doc::Drawing) -> std::collections::BTreeMap<String, u64> {
    let mut refs: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    let count = |i: &Insert, refs: &mut std::collections::BTreeMap<String, u64>| {
        let name = d.block(&i.block).map_or_else(|| i.block.clone(), |b| b.name.clone());
        let copies = u64::from(i.cols.max(1)).saturating_mul(u64::from(i.rows.max(1)));
        let v = refs.entry(name).or_default();
        *v = v.saturating_add(copies);
    };
    let stores = d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).chain(d.blocks.values().flat_map(|b| b.entities.iter()));
    for e in stores {
        if let EntityKind::Insert(i) = &e.kind {
            count(i, &mut refs);
        } else if let Some(name) = referenced_block(e) {
            // A dimension's or multileader's block content is a reference too: a definition only
            // they name is in use, not unused.
            let name = d.block(&name).map_or_else(|| name, |b| b.name.clone());
            let v = refs.entry(name).or_default();
            *v = v.saturating_add(1);
        }
    }
    refs
}

fn run_list(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let include_anonymous = bool_or(p, "includeAnonymous", false);
    // One object index for the whole listing: rebuilding it per block multiplies the block count
    // by the drawing's kept object count (CWE-407).
    let objects = cadcraft_doc::dynblock::ObjectIndex::new(d);
    let refs = reference_counts(d);
    let block = |b: &Block| {
        let dynamic = cadcraft_doc::dynblock::is_dynamic_block_in(d, &objects, &b.name);
        json!({
            "name": b.name, "entities": b.entities.len(), "base": [b.base.x, b.base.y],
            "description": b.description, "dynamic": dynamic,
            "anonymous": b.anonymous, "refs": refs.get(&b.name).copied().unwrap_or(0),
        })
    };
    let blocks = d.blocks.values().filter(|b| include_anonymous || !b.anonymous).map(|b| block(b)).collect::<Vec<_>>();
    Ok(json!({ "count": blocks.len(), "blocks": blocks }))
}

/// An entity anywhere in the drawing: in a space ([`cadcraft_doc::Drawing::entity`]), or inside a
/// block definition — `blockdef.entities` reports the handles of a definition's own entities, and
/// a reference there (an attributed insert of its own) is a fair subject for `attribs` too.
fn entity_anywhere(d: &cadcraft_doc::Drawing, h: Handle) -> Option<&std::sync::Arc<Entity>> {
    d.entity(h).or_else(|| d.blocks.values().flat_map(|b| b.entities.iter()).find(|e| e.handle == h))
}

/// BLOCKDEF.ENTITIES: a block definition's own objects, read-only — including the anonymous ones
/// (`*U…`) the Block Editor refuses to open. Given a reference's handle (`insert`), the
/// definition it shows, with where the reference places it.
fn run_blockdef_entities(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "blockdef.entities";
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let count = |k: &str, default: usize| -> Result<usize> {
        given(k).map_or(Ok(default), |v| {
            v.as_u64().map(|n| usize::try_from(n).unwrap_or(usize::MAX)).ok_or_else(|| bad(CMD, format!("`{k}` must be a whole number, 0 or more")))
        })
    };
    let ty = given("type").map(|v| v.as_str().map(str::to_ascii_lowercase).ok_or_else(|| bad(CMD, "`type` must be a string"))).transpose()?;
    let layer = given("layer").map(|v| v.as_str().map(str::to_ascii_lowercase).ok_or_else(|| bad(CMD, "`layer` must be a string"))).transpose()?;
    let limit = count("limit", 500)?;
    let offset = count("offset", 0)?;
    let d = s.doc()?;
    let (name, insert) = if let Some(v) = given("insert") {
        let h = v
            .as_str()
            .and_then(Handle::parse_hex)
            .or_else(|| v.as_u64().map(Handle))
            .ok_or_else(|| bad(CMD, format!("`insert`: {v} is not an object handle")))?;
        let e = entity_anywhere(d, h).ok_or_else(|| bad(CMD, format!("no object {}", h.hex())))?;
        let EntityKind::Insert(i) = &e.kind else { return Err(bad(CMD, "`insert` must be a block reference")) };
        (
            i.block.clone(),
            Some(json!({ "handle": h.hex(), "at": [i.insert.x, i.insert.y], "scale": [i.scale.x, i.scale.y], "rotation": i.rotation.to_degrees() })),
        )
    } else if let Some(v) = given("name") {
        (v.as_str().ok_or_else(|| bad(CMD, "`name` must be a string"))?.to_string(), None)
    } else {
        return Err(bad(CMD, "`name` or `insert` is required"));
    };
    let block = d.block(&name).ok_or_else(|| bad(CMD, format!("Block \"{name}\" not found.")))?;
    let matches: Vec<_> = block
        .entities
        .iter()
        .filter(|e| ty.as_ref().is_none_or(|t| e.kind.type_name().to_ascii_lowercase() == *t || e.kind.dxf_name().to_ascii_lowercase() == *t))
        .filter(|e| layer.as_ref().is_none_or(|l| e.common.layer.to_ascii_lowercase() == *l))
        .collect();
    let page: Vec<Value> = matches.iter().skip(offset).take(limit).map(|e| super::inquiry::entity_summary(d, e)).collect();
    let mut out = json!({
        "count": matches.len(), "returned": page.len(), "offset": offset,
        "block": { "name": block.name, "base": [block.base.x, block.base.y], "anonymous": block.anonymous, "entities": block.entities.len() },
        "entities": page,
    });
    if let (Some(i), Some(o)) = (insert, out.as_object_mut()) {
        o.insert("insert".into(), i);
    }
    Ok(out)
}

/// ATTRIBS: the attributes of a block reference (or of every reference of a block) as three
/// states, not two — a tag the definition declares but the reference does not carry (value `null`)
/// reads differently from one set to the empty string, and both from one the definition never
/// declared (defined false: an instance attribute past its definition's sync).
fn run_attribs(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "attribs";
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let tag_filter = given("tag").map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(CMD, "`tag` must be a string"))).transpose()?;
    let d = s.doc()?;
    let refs: Vec<Handle> = if let Some(v) = given("handle") {
        let h = v
            .as_str()
            .and_then(Handle::parse_hex)
            .or_else(|| v.as_u64().map(Handle))
            .ok_or_else(|| bad(CMD, format!("`handle`: {v} is not an object handle")))?;
        vec![h]
    } else if let Some(v) = given("block") {
        let name = v.as_str().ok_or_else(|| bad(CMD, "`block` must be a string"))?;
        d.model
            .iter()
            .chain(d.layouts.iter().flat_map(|l| l.entities.iter()))
            .filter(|e| matches!(&e.kind, EntityKind::Insert(i) if i.block.eq_ignore_ascii_case(name)))
            .map(|e| e.handle)
            .collect()
    } else {
        return Err(bad(CMD, "`handle` or `block` is required"));
    };
    let mut out: Vec<Value> = Vec::new();
    for h in refs {
        let Some(e) = entity_anywhere(d, h) else { return Err(bad(CMD, format!("no object {}", h.hex()))) };
        let EntityKind::Insert(i) = &e.kind else { return Err(bad(CMD, format!("object {} is not a block reference", h.hex()))) };
        let def = d.block(&i.block);
        let attdefs: Vec<&Attrib> = def
            .map(|b| b.entities.iter().filter_map(|e| if let EntityKind::AttDef(a) = &e.kind { Some(a) } else { None }).collect())
            .unwrap_or_default();
        let mut attribs: Vec<Value> = Vec::new();
        for a in &attdefs {
            let tag_matches = tag_filter.as_ref().is_none_or(|t| a.tag.eq_ignore_ascii_case(t));
            if !tag_matches {
                continue;
            }
            let instance = i.attribs.iter().find(|x| x.tag.eq_ignore_ascii_case(&a.tag));
            let (value, source) = if a.constant {
                // A constant attribute is the definition's own value; references don't carry it.
                (a.text.value.clone(), "definition")
            } else {
                match instance {
                    Some(x) => (x.text.value.clone(), "instance"),
                    None => (String::new(), "none"),
                }
            };
            let present = source != "none";
            // An instance attribute carries its own visibility: a definition redefined since does
            // not say what the reference shows.
            let invisible = instance.map(|x| x.invisible).unwrap_or(a.invisible);
            attribs.push(json!({
                "tag": a.tag, "defined": true, "present": present,
                "value": if present { json!(value) } else { Value::Null },
                "constant": a.constant, "invisible": invisible, "source": source,
            }));
        }
        for x in &i.attribs {
            let tag_matches = tag_filter.as_ref().is_none_or(|t| x.tag.eq_ignore_ascii_case(t));
            if !tag_matches || attdefs.iter().any(|a| a.tag.eq_ignore_ascii_case(&x.tag)) {
                continue;
            }
            // The reference carries a tag its definition no longer declares.
            attribs.push(json!({
                "tag": x.tag, "defined": false, "present": true, "value": x.text.value,
                "constant": x.constant, "invisible": x.invisible, "source": "instance",
            }));
        }
        if attribs.is_empty() {
            continue;
        }
        out.push(json!({ "handle": h.hex(), "block": i.block, "attribs": attribs }));
    }
    Ok(json!({ "count": out.len(), "references": out }))
}

/// A dynamic block's parameters and actions as read from the file (null for a block that has
/// none).
fn run_dynamic(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").ok_or_else(|| bad("blocks.dynamic", "`name` is required"))?;
    let d = s.doc()?;
    if d.block(name).is_none() && !name.trim().eq_ignore_ascii_case("*Model_Space") {
        return Err(bad("blocks.dynamic", format!("no block `{name}`")));
    }
    serde_json::to_value(cadcraft_doc::dynblock::dynamic_block(d, name)).map_err(|e| bad("blocks.dynamic", e.to_string()))
}

/// The dynamic block a block reference shows, the values it was given and its custom properties
/// (null for any other reference).
fn run_reference(s: &mut Session, p: &Value) -> Result<Value> {
    let h = super::curves::handle_param(p, "handle").ok_or_else(|| bad("blocks.reference", "`handle` is required"))?;
    let d = s.doc()?;
    match d.entity(h).map(|e| &e.kind) {
        Some(EntityKind::Insert(_)) => {}
        Some(_) => return Err(bad("blocks.reference", "`handle` is not a block reference")),
        None => return Err(bad("blocks.reference", format!("no object {}", h.hex()))),
    }
    let (Some(r), Some((_, properties))) = (cadcraft_doc::dynblock::reference(d, h), cadcraft_doc::dynblock::custom_properties(d, h)) else {
        return Ok(Value::Null);
    };
    Ok(json!({ "definition": r.definition, "values": r.values, "properties": properties }))
}

/// Change a custom property of a dynamic block reference (one undo step).
fn run_reference_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "blocks.reference.set";
    let h = super::curves::handle_param(p, "handle").ok_or_else(|| bad(cmd, "`handle` is required"))?;
    let name = str_param(p, "name").ok_or_else(|| bad(cmd, "`name` is required"))?;
    let value = match p.get("value") {
        Some(Value::String(v)) => v.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err(bad(cmd, "`value` is required")),
    };
    if !matches!(s.doc()?.entity(h).map(|e| &e.kind), Some(EntityKind::Insert(_))) {
        return Err(bad(cmd, "`handle` is not a block reference"));
    }
    if super::curves::is_locked(s, h) {
        return Err(bad(cmd, "the reference is on a locked layer"));
    }
    let mut d = s.doc()?.clone();
    cadcraft_doc::dynblock::set_property(&mut d, h, name, &value).map_err(|e| bad(cmd, e))?;
    let properties = cadcraft_doc::dynblock::custom_properties(&d, h).map(|(_, p)| p).unwrap_or_default();
    *s.doc_mut()? = d;
    Ok(json!({ "properties": properties }))
}

// ---------------- interactive ----------------

/// -BLOCK's JSON form: BLOCK with the selection erased unless `keep` says otherwise.
fn run_dash_block(s: &mut Session, p: &Value) -> Result<Value> {
    let mut p = p.clone();
    if let Some(o) = p.as_object_mut() {
        o.entry("keep").or_insert_with(|| json!("delete"));
    }
    run_block(s, &p)
}

/// BLOCK / -BLOCK at the command line. BLOCK converts the selection to a reference to the new
/// block (the dialog's default); -BLOCK erases it.
#[derive(Default)]
struct BlockM {
    /// -BLOCK: erase the selection.
    dash: bool,
    /// A name already in use, waiting for the answer to "Redefine it?".
    existing: Option<String>,
    name: Option<String>,
    base: Option<Vec2>,
    sel: SelectPhase,
}

impl Interactive for BlockM {
    fn name(&self) -> &'static str {
        "BLOCK"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match (&self.name, self.base) {
            (None, _) => match &self.existing {
                Some(n) => Prompt::new(format!("Block \"{n}\" already exists. Redefine it?"), super::curves::KW).kw(&["Yes", "No"]).default("N"),
                None => Prompt::new("Enter block name", Accept::TEXT).kw(&["?"]),
            },
            (Some(_), None) => Prompt::new("Specify insertion base point", Accept::POINT).kw(&["Annotative"]),
            _ => self.sel.prompt(),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match (&self.name, self.base) {
            (None, _) if self.existing.is_some() => {
                // Yes redefines the block; No (the default) asks for another name.
                let yes = matches!(&i, Input::Keyword(k) | Input::Text(k) if k.trim().to_ascii_lowercase().starts_with('y'));
                self.name = self.existing.take().filter(|_| yes);
                Ok(Step::Continue)
            }
            (None, _) => {
                if let Input::Text(t) = i {
                    let n = t.trim().to_string();
                    if n == "?" {
                        let names: Vec<String> = s.doc()?.blocks.values().filter(|b| !b.anonymous).map(|b| b.name.clone()).collect();
                        s.echo(format!("Defined blocks: {}", if names.is_empty() { "(none)".into() } else { names.join(", ") }));
                    } else if !valid_block_name(&n) {
                        s.echo("Invalid block name.");
                    } else if s.doc()?.block(&n).is_some() {
                        self.existing = Some(n);
                    } else {
                        self.name = Some(n);
                    }
                }
                Ok(Step::Continue)
            }
            (Some(_), None) => {
                if let Input::Point(p) = i {
                    self.base = Some(p);
                    self.sel = SelectPhase::begin(s);
                    if self.sel.done {
                        let picked = self.sel.picked.clone();
                        return self.finish(s, &picked);
                    }
                }
                Ok(Step::Continue)
            }
            _ => match self.sel.feed(s, &i)? {
                SelOutcome::More => Ok(Step::Continue),
                SelOutcome::Empty => Ok(Step::Cancel),
                SelOutcome::Done(hs) => self.finish(s, &hs),
            },
        }
    }
}

impl BlockM {
    fn finish(&mut self, s: &mut Session, hs: &[Handle]) -> Result<Step> {
        let (Some(name), Some(base)) = (self.name.clone(), self.base) else { return Ok(Step::Cancel) };
        // A definition that can't be made (e.g. one that would reference itself) ends the command.
        let keep = if self.dash { Keep::Delete } else { Keep::Convert };
        if let Err(e) = make_block(s, &name, base, hs, keep, "") {
            s.echo(e.to_string());
            return Ok(Step::Done);
        }
        s.echo(format!("Block \"{name}\" defined with {} object(s).", hs.len()));
        Ok(Step::Done)
    }
}

// ── WBLOCKPICK ────────────────────────────────────────────────────────────────

/// The result kept for the Write Block dialog after a WBLOCKPICK session ends.
pub struct WblockPicks {
    /// Selected handles (mode "objects") — empty for a "base" pick.
    pub handles: Vec<Handle>,
    /// Base point picked (mode "base") — `None` for an "objects" pick.
    pub base: Option<Vec2>,
}

fn run_wblockpick(_s: &mut Session, _p: &Value) -> Result<Value> {
    ok()
}

/// Which pick session WBLOCKPICK is running.
#[derive(Default)]
enum WblockPickMode {
    /// Waiting for the mode keyword ("objects" or "base").
    #[default]
    Waiting,
    Objects(SelectPhase),
    Base,
}

#[derive(Default)]
struct WblockPickM {
    mode: WblockPickMode,
}

impl Interactive for WblockPickM {
    fn name(&self) -> &'static str {
        "WBLOCKPICK"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match &self.mode {
            WblockPickMode::Waiting => Prompt::new("Enter pick mode", Accept::TEXT).kw(&["Objects", "Base"]),
            WblockPickMode::Objects(sel) => sel.prompt(),
            WblockPickMode::Base => Prompt::new("Specify insertion base point", Accept::POINT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match &mut self.mode {
            WblockPickMode::Waiting => {
                match &i {
                    Input::Keyword(k) | Input::Text(k) => {
                        let k = k.to_ascii_lowercase();
                        if k.starts_with('o') {
                            self.mode = WblockPickMode::Objects(SelectPhase::default());
                        } else {
                            self.mode = WblockPickMode::Base;
                        }
                    }
                    Input::Cancel | Input::Enter => return Ok(Step::Cancel),
                    _ => {}
                }
                Ok(Step::Continue)
            }
            WblockPickMode::Objects(sel) => {
                if matches!(i, Input::Cancel) {
                    return Ok(Step::Cancel);
                }
                match sel.feed(s, &i)? {
                    SelOutcome::More => Ok(Step::Continue),
                    SelOutcome::Empty => Ok(Step::Cancel),
                    SelOutcome::Done(hs) => {
                        s.wblock_picks = Some(WblockPicks { handles: hs, base: None });
                        Ok(Step::Done)
                    }
                }
            }
            WblockPickMode::Base => match i {
                Input::Cancel => Ok(Step::Cancel),
                Input::Point(p) => {
                    s.wblock_picks = Some(WblockPicks { handles: Vec::new(), base: Some(p) });
                    Ok(Step::Done)
                }
                _ => Ok(Step::Continue),
            },
        }
    }
}

pub(in crate::cmd) mod insert_file;
pub(crate) mod library;
pub(crate) mod xref;

/// Where the command-line INSERT is in its prompt sequence.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum InsStage {
    #[default]
    Name,
    /// A file whose block already exists: redefine it from the file?
    Redefine,
    Point,
    /// Basepoint: a new base point, picked on the block dropped where it was (at the cursor).
    BasePoint,
    /// Scale preset before the insertion point.
    PresetScale,
    /// X, Y or Z scale preset (0, 1, 2) before the insertion point: that axis alone.
    PresetAxis(usize),
    /// Rotate preset before the insertion point.
    PresetRotation,
    XScale,
    Corner,
    YScale,
    /// XYZ: the Z scale factor, after X and Y.
    ZScale,
    Rotation,
    /// MINSERT: the number of rows, then of columns.
    Rows,
    Cols,
    /// MINSERT: the distance between rows, or a unit cell's first corner.
    RowSpacing,
    /// MINSERT: the unit cell's opposite corner (its width between columns, its height between
    /// rows).
    Cell(Vec2),
    ColSpacing,
    /// The second of two points a preset or the column spacing takes after a point (AutoCAD 2024
    /// asks "Specify second point:"), from the first.
    Second(TwoPoints, Vec2),
    Attribs,
    /// A Verify attribute asked again.
    Verify,
}

/// What two points give: a preset scale factor (all axes, or one) or the column spacing by their
/// distance, the preset rotation by their direction.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TwoPoints {
    Scale,
    Axis(usize),
    Rotation,
    ColSpacing,
}

// AutoCAD 2024's messages at INSERT's and MINSERT's scale, rotation and spacing prompts (measured):
// a scale factor of 0; anything else that isn't a number where two points give a distance or an
// angle, where a point gives the distance from the insertion point, and where only a number does.
const NONZERO: &str = "Value must be nonzero.";
/// Exploded INSERT's scale factor, which must be positive.
const POSITIVE: &str = "Value must be positive and nonzero.";
const TWO_POINTS: &str = "Requires numeric distance or two points.";
const ANGLE_TWO_POINTS: &str = "Requires valid numeric angle or two points.";
const SECOND_POINT: &str = "Requires numeric distance or second point.";
const NUMERIC: &str = "Requires numeric value.";

/// An attribute INSERT asks for. The answer stays with its definition, not its tag: two
/// definitions can share a tag, and each keeps the answer given at its own prompt.
#[derive(Clone, Default)]
struct AttAsk {
    /// The definition's place among the block's objects.
    def: usize,
    tag: String,
    prompt: String,
    default: String,
    /// Verify: asked again once every value is in.
    verify: bool,
    /// The value given, once asked.
    value: Option<String>,
}

impl AttAsk {
    /// The attributes INSERT asks for in block `b`, in its order: not constant, not Preset.
    fn of(b: &Block) -> Vec<AttAsk> {
        b.entities
            .iter()
            .enumerate()
            .filter_map(|(def, e)| {
                if let EntityKind::AttDef(a) = &e.kind {
                    (!a.constant && !a.modes.preset).then(|| AttAsk {
                        def,
                        tag: a.tag.clone(),
                        prompt: a.prompt.clone(),
                        default: a.text.value.clone(),
                        verify: a.modes.verify,
                        value: None,
                    })
                } else {
                    None
                }
            })
            .collect()
    }

    /// The same definition, asked for at the same place in the block.
    fn same_as(&self, other: &AttAsk) -> bool {
        (self.def, &self.tag, &self.prompt, self.verify) == (other.def, &other.tag, &other.prompt, other.verify)
    }
}

#[derive(Default)]
struct InsertM {
    /// Collect insertion answers for ROOMTAG, which places the reference and its link together.
    collect_only: bool,
    stage: InsStage,
    name: Option<String>,
    at: Option<Vec2>,
    base: Option<Vec2>,
    x_scale: Option<f64>,
    scale: Option<Vec2>,
    /// The Z scale factor when given (a preset or XYZ); otherwise the X factor's size. AutoCAD
    /// keeps a Z factor typed at XYZ's Z prompt as given, and stores the size of any other.
    z_scale: Option<f64>,
    /// X/Y/Z presets given so far.
    axes: [Option<f64>; 3],
    /// XYZ at the X scale prompt: X, Y and Z are asked in turn.
    xyz: bool,
    /// Where the block was dropped to pick a Basepoint on it.
    dropped: Option<Vec2>,
    rotation: Option<f64>,
    /// The attributes asked for, in the block's order, each with its answer.
    attdefs: Vec<AttAsk>,
    /// How many of `attdefs` have their value.
    asked: usize,
    /// ATTDIA 1 and a person started the command: the values are asked for in the Edit
    /// Attributes dialog. A script, LISP routine or JSON call that opened INSERT has nobody to
    /// answer a dialog, so it asks at the command line, even after the program is done.
    dialog: bool,
    /// A person started this command ([`Session::command_origin`]), fixed for its whole life:
    /// only then may ATTDIA 1 open the dialog.
    person: bool,
    /// Verify attributes asked again so far.
    verified: usize,
    /// `*name`: insert the block's objects (one uniform scale factor, no attribute values).
    explode: bool,
    /// The file waiting for the Redefine answer.
    file: Option<insert_file::FileRef>,
    /// MINSERT: after the rotation, the grid's rows and columns and the distances between them.
    minsert: bool,
    rows: Option<u32>,
    cols: Option<u32>,
    row_spacing: Option<f64>,
    col_spacing: Option<f64>,
}

impl InsertM {
    /// After the insertion point or a scale/rotation answer: the next prompt still needed.
    fn advance(&mut self, s: &mut Session) -> Result<Step> {
        self.stage = if self.scale.is_none() {
            if self.explode { InsStage::PresetScale } else { InsStage::XScale }
        } else if self.rotation.is_none() {
            InsStage::Rotation
        } else if let Some(g) = self.grid_stage() {
            g
        } else {
            InsStage::Attribs
        };
        if self.stage == InsStage::Attribs && self.asked == 0 && !self.attdefs.is_empty() {
            s.echo("Enter attribute values");
        }
        // Then the Verify attributes are asked again, with the values typed.
        if self.stage == InsStage::Attribs && self.asked >= self.attdefs.len() && self.verified < self.verifying().len() {
            if self.verified == 0 {
                s.echo("Verify attribute values");
            }
            self.stage = InsStage::Verify;
            return Ok(Step::Continue);
        }
        if self.stage == InsStage::Attribs && self.asked >= self.attdefs.len() && self.collect_only {
            return Ok(Step::Done);
        }
        if self.stage == InsStage::Attribs
            && self.asked >= self.attdefs.len()
            && let (Some(n), Some(a), Some(sc), Some(r)) = (self.name.clone(), self.at, self.scale, self.rotation)
        {
            // The answers belong to the definitions they were asked for. A block redefined since
            // (a JSON `block` call while INSERT asks) may hold others at those places: insert
            // nothing rather than give its attributes answers meant for other definitions.
            let now = s.doc()?.block(&n).map(|b| AttAsk::of(b)).unwrap_or_default();
            if !self.attdefs.is_empty() && !(now.len() == self.attdefs.len() && now.iter().zip(&self.attdefs).all(|(a, b)| a.same_as(b))) {
                s.echo(format!("Block \"{n}\" was redefined while its attribute values were asked for; nothing was inserted."));
                return Ok(Step::Cancel);
            }
            let asked = &self.attdefs;
            let by_def = |i: usize, _: &Attrib| asked.iter().find(|a| a.def == i).and_then(|a| a.value.clone());
            let h = insert_scaled(s, &n, a, self.scale3(sc), r, self.base, &by_def, self.grid())?;
            if self.explode {
                insert_file::explode_insert(s, h)?;
            }
            // Written here, not when the name is given: a cancelled INSERT leaves the drawing as
            // it was, so it takes no undo step that would undo nothing visible.
            s.doc_mut()?.header.set_str("INSNAME", &n);
            return Ok(Step::Done);
        }
        Ok(Step::Continue)
    }

    /// MINSERT's next grid prompt, if any is left (as AutoCAD 2024 asks them): the rows, the
    /// columns, then the distance between rows when there is more than one row and between
    /// columns when there is more than one column. A unit cell gives both distances.
    fn grid_stage(&self) -> Option<InsStage> {
        if !self.minsert {
            return None;
        }
        let (Some(rows), Some(cols)) = (self.rows, self.cols) else {
            return Some(if self.rows.is_none() { InsStage::Rows } else { InsStage::Cols });
        };
        if rows > 1 && self.row_spacing.is_none() {
            Some(InsStage::RowSpacing)
        } else if cols > 1 && self.col_spacing.is_none() {
            Some(InsStage::ColSpacing)
        } else {
            None
        }
    }

    /// The reference of `b` the preview draws with the cursor at `c`.
    fn reference_at(&self, b: &Block, c: Vec2) -> Insert {
        // Picking a new base point: the block sits at its definition position.
        if self.stage == InsStage::BasePoint {
            return insert_entity(b, self.dropped.unwrap_or(b.base.xy()), Vec3::new(1.0, 1.0, 1.0), 0.0, None);
        }
        let at = self.at.unwrap_or(c);
        let scale = self.scale.unwrap_or_else(|| match (self.stage, self.x_scale) {
            (InsStage::XScale | InsStage::Corner, _) => Self::corner(at, c).unwrap_or(Vec2::new(1.0, 1.0)),
            (_, Some(x)) => Vec2::new(x, x),
            _ => Vec2::new(1.0, 1.0),
        });
        let rot = self.rotation.unwrap_or(if self.stage == InsStage::Rotation { at.angle_to(c) } else { 0.0 });
        let mut ins = insert_entity(b, at, self.scale3(scale), rot, self.base);
        self.grid().apply(&mut ins);
        ins
    }

    /// The grid answered so far (one copy for INSERT).
    fn grid(&self) -> Grid {
        Grid::new(self.rows.unwrap_or(1), self.cols.unwrap_or(1), self.row_spacing.unwrap_or(0.0), self.col_spacing.unwrap_or(0.0))
    }

    /// The Verify attributes asked for.
    fn verifying(&self) -> Vec<&AttAsk> {
        self.attdefs.iter().filter(|a| a.verify).collect()
    }

    /// The Verify attribute asked again now.
    fn verifying_now(&mut self) -> Option<&mut AttAsk> {
        self.attdefs.iter_mut().filter(|a| a.verify).nth(self.verified)
    }

    /// Block `name` chosen: collect its attribute prompts and ask for the insertion point. Constant
    /// and Preset attributes take their values without asking, and so do all of them with ATTREQ 0.
    fn choose(&mut self, s: &mut Session, name: &str) -> Result<()> {
        let Some(b) = s.doc()?.block(name).cloned() else {
            s.echo(format!("Block \"{name}\" not found."));
            return Ok(());
        };
        // A program cannot click the dialog: it asks at the command line, as ATTDIA 0 does.
        self.dialog = s.settings.attdia && self.person;
        self.attdefs = if self.explode || !s.settings.attreq { Vec::new() } else { AttAsk::of(&b) };
        self.asked = 0;
        self.name = Some(b.name.clone());
        self.stage = InsStage::Point;
        Ok(())
    }

    /// Define the block from a file, then choose it; a file that can't be read is reported. The
    /// definition comes before the insertion point and stays when INSERT is then cancelled, as in
    /// AutoCAD 2027.
    fn choose_file(&mut self, s: &mut Session, f: &insert_file::FileRef) -> Result<()> {
        match f.define(s, self.explode) {
            // The removed links, if any, are told on the command line.
            Ok((name, _)) => self.choose(s, &name),
            Err(e) => {
                s.echo(e.to_string());
                Ok(())
            }
        }
    }

    /// X/Y scale factors with Z: as given, else the X factor's size (AutoCAD 2024: X -1 with Y
    /// as X stores Z +1).
    /// X and Y from a corner: XYZ still asks Z, which defaults to the size of X.
    fn corner_scale(&mut self, s: &mut Session, sc: Vec2) -> Result<Step> {
        self.scale = Some(sc);
        if self.xyz {
            self.x_scale = Some(sc.x);
            self.stage = InsStage::ZScale;
            return Ok(Step::Continue);
        }
        self.advance(s)
    }

    fn scale3(&self, sc: Vec2) -> Vec3 {
        Vec3::new(sc.x, sc.y, self.z_scale.unwrap_or(sc.x.abs()))
    }

    /// Scale factors from an opposite corner: the X and Y distances from the insertion point.
    fn corner(a: Vec2, p: Vec2) -> Result<Vec2> {
        let d = p - a;
        if d.x.abs() < 1e-12 || d.y.abs() < 1e-12 {
            return Err(EngineError::Other("The corner must not be level with the insertion point.".into()));
        }
        Ok(d)
    }

    /// The Scale preset `f` for every axis.
    fn preset_scale(&mut self, s: &mut Session, f: f64) -> Result<Step> {
        self.scale = Some(Vec2::new(f, f));
        self.z_scale = Some(f.abs());
        // An axis preset after it changes that axis alone (Scale -3 then X 2: 2/-3/3).
        self.axes = [Some(f), Some(f), Some(f.abs())];
        // Exploded insertion asks its one scale factor after the insertion point.
        if self.at.is_some() {
            return self.advance(s);
        }
        self.stage = InsStage::Point;
        Ok(Step::Continue)
    }

    /// One axis preset: the others are 1, and no scale factors are asked after the point.
    fn preset_axis(&mut self, ax: usize, f: f64) -> Result<Step> {
        if let Some(a) = self.axes.get_mut(ax) {
            *a = Some(f);
        }
        let [x, y, z] = self.axes.map(|a| a.unwrap_or(1.0));
        self.scale = Some(Vec2::new(x, y));
        self.z_scale = Some(z.abs());
        self.stage = InsStage::Point;
        Ok(Step::Continue)
    }

    fn preset_rotation(&mut self, r: f64) -> Result<Step> {
        self.rotation = Some(r);
        self.stage = InsStage::Point;
        Ok(Step::Continue)
    }

    /// The second of two points (AutoCAD 2024, measured): their distance is a preset scale factor
    /// (0 refused) or the column spacing (0 taken), their direction the preset rotation. Enter
    /// keeps a preset's default and is refused for the spacing, as anything else is; a refusal asks
    /// the first prompt again.
    fn second_point(&mut self, s: &mut Session, what: TwoPoints, a: Vec2, i: Input) -> Result<Step> {
        let (first, refused) = match what {
            TwoPoints::Scale => (InsStage::PresetScale, TWO_POINTS),
            TwoPoints::Axis(ax) => (InsStage::PresetAxis(ax), TWO_POINTS),
            TwoPoints::Rotation => (InsStage::PresetRotation, ANGLE_TWO_POINTS),
            TwoPoints::ColSpacing => (InsStage::ColSpacing, TWO_POINTS),
        };
        self.stage = first;
        match (what, i) {
            (TwoPoints::ColSpacing, Input::Point(b)) => {
                self.col_spacing = Some(a.dist(b));
                self.advance(s)
            }
            (TwoPoints::Rotation, Input::Point(b)) => self.preset_rotation(a.angle_to(b)),
            (TwoPoints::Rotation, Input::Enter) => self.preset_rotation(0.0),
            (TwoPoints::Scale | TwoPoints::Axis(_), Input::Point(b)) if a.dist(b) == 0.0 => Err(EngineError::Other(NONZERO.into())),
            (TwoPoints::Scale, Input::Point(b)) => self.preset_scale(s, a.dist(b)),
            (TwoPoints::Scale, Input::Enter) => self.preset_scale(s, 1.0),
            (TwoPoints::Axis(ax), Input::Point(b)) => self.preset_axis(ax, a.dist(b)),
            (TwoPoints::Axis(ax), Input::Enter) => self.preset_axis(ax, 1.0),
            _ => Err(EngineError::Other(refused.into())),
        }
    }
}

/// A distance typed at MINSERT's grid prompts: any finite number, negative or 0 too.
fn distance(t: &str) -> Result<f64> {
    number(t).filter(|v| v.is_finite()).ok_or_else(|| EngineError::Other("Requires a distance.".into()))
}

/// A scale factor typed at `t`: 0 gets AutoCAD 2024's "Value must be nonzero.", anything that
/// isn't a number the prompt's own message.
fn nonzero(t: &str, not_a_number: &str) -> Result<f64> {
    let v = number(t).ok_or_else(|| EngineError::Other(not_a_number.into()))?;
    if v == 0.0 {
        return Err(EngineError::Other(NONZERO.into()));
    }
    Ok(v)
}

impl Interactive for InsertM {
    fn name(&self) -> &'static str {
        if self.minsert { "MINSERT" } else { "INSERT" }
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let at = self.at.unwrap_or_default();
        match self.stage {
            InsStage::Name => {
                let last = s.doc().map(|d| d.header.str("INSNAME", "")).unwrap_or_default();
                let p = Prompt::new("Enter block name", Accept::TEXT).kw(&["?"]);
                if last.is_empty() { p } else { p.default(last) }
            }
            InsStage::Redefine => {
                let name = self.file.as_ref().map(|f| f.name.clone()).unwrap_or_default();
                Prompt::new(format!("Block \"{name}\" already exists. Redefine it?"), super::curves::KW).kw(&["Yes", "No"]).default("N")
            }
            InsStage::Point => Prompt::new("Specify insertion point", Accept::POINT).kw(&["Basepoint", "Scale", "X", "Y", "Z", "Rotate"]),
            InsStage::BasePoint => Prompt::new("Specify base point", Accept::POINT),
            // Exploded, after the insertion point, it takes a number only.
            InsStage::PresetScale if self.at.is_some() => Prompt::new("Specify scale factor for XYZ axes", Accept::NUMBER).default("1"),
            InsStage::PresetScale if self.collect_only => {
                Prompt::new("Specify scale factor for XYZ axes", Accept::POINT_OR_NUMBER).default(self.scale.map_or(1.0, |v| v.x).to_string())
            }
            InsStage::PresetScale => Prompt::new("Specify scale factor for XYZ axes", Accept::POINT_OR_NUMBER).default("1"),
            InsStage::PresetAxis(i) => {
                Prompt::new(format!("Specify {} scale factor", ["X", "Y", "Z"][i.min(2)]), Accept::POINT_OR_NUMBER).default("1")
            }
            // Typed text is read as before (`<<45` the angle, not an override for a point); a point
            // still comes from a click or LISP.
            InsStage::PresetRotation => Prompt::new("Specify rotation angle", Accept::NUMBER).default("0"),
            // Text is read here, not taken as a distance along the rubber band: the core console
            // refuses 5 at this prompt (measured).
            InsStage::Second(_, a) => Prompt::new("Specify second point", Accept::POINT_OR_NUMBER).base(a),
            InsStage::XScale if self.xyz => Prompt::new("Specify X scale factor", Accept::POINT_OR_NUMBER).kw(&["Corner"]).default("1").base(at),
            InsStage::XScale => {
                Prompt::new("Enter X scale factor, specify opposite corner", Accept::POINT_OR_NUMBER).kw(&["Corner", "XYZ"]).default("1").base(at)
            }
            InsStage::Corner => Prompt::new("Specify opposite corner", Accept::POINT).base(at),
            InsStage::YScale => Prompt::new("Enter Y scale factor", Accept::NUMBER).default("use X scale factor"),
            InsStage::ZScale => Prompt::new("Specify Z scale factor or", Accept::POINT_OR_NUMBER).default("use X scale factor").base(at),
            InsStage::Rotation => Prompt::new("Specify rotation angle", Accept::POINT_OR_NUMBER).default("0").base(at),
            InsStage::Rows => Prompt::new("Enter number of rows (---)", Accept::NUMBER).default("1"),
            InsStage::Cols => Prompt::new("Enter number of columns (|||)", Accept::NUMBER).default("1"),
            InsStage::RowSpacing => Prompt::new("Enter distance between rows or specify unit cell (---)", Accept::POINT_OR_NUMBER),
            InsStage::Cell(a) => Prompt::new("Specify opposite corner", Accept::POINT).corner(a),
            InsStage::ColSpacing => Prompt::new("Specify distance between columns (|||)", Accept::POINT_OR_NUMBER),
            InsStage::Attribs => {
                let AttAsk { prompt, default, .. } = self.attdefs.get(self.asked).cloned().unwrap_or_default();
                let p = Prompt::new(if prompt.is_empty() { "Enter attribute value".into() } else { prompt }, Accept::TEXT);
                // No default shown when there is none ("Value:", AutoCAD 2024), not "<>".
                if default.is_empty() { p } else { p.default(default) }
            }
            InsStage::Verify => {
                let (prompt, typed) =
                    self.verifying().get(self.verified).map(|a| (a.prompt.clone(), a.value.clone().unwrap_or_default())).unwrap_or_default();
                Prompt::new(if prompt.is_empty() { "Enter attribute value".into() } else { prompt }, Accept::TEXT).default(typed)
            }
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match self.stage {
            InsStage::Name => {
                let n = match i {
                    Input::Text(t) => t.trim().to_string(),
                    Input::Enter => s.doc()?.header.str("INSNAME", ""),
                    _ => return Ok(Step::Continue),
                };
                if n == "?" {
                    let names: Vec<String> = s.doc()?.blocks.values().filter(|b| !b.anonymous).map(|b| b.name.clone()).collect();
                    s.echo(format!("Defined blocks: {}", names.join(", ")));
                    return Ok(Step::Continue);
                }
                // `*name`: insert exploded (INSERT only: a grid has no exploded form).
                self.explode = !self.minsert && n.starts_with('*');
                let n = if self.explode { n.strip_prefix('*').map_or(n.as_str(), str::trim).to_string() } else { n };
                match insert_file::file_ref(s, &n) {
                    Some(f) if f.ask_redefine(s) => {
                        self.file = Some(f);
                        self.stage = InsStage::Redefine;
                    }
                    Some(f) => self.choose_file(s, &f)?,
                    None => self.choose(s, &n)?,
                }
            }
            InsStage::Redefine => {
                // Yes defines the block from the file; No (the default) inserts the existing block.
                let Some(f) = self.file.take() else { return Ok(Step::Continue) };
                let yes = matches!(&i, Input::Keyword(k) | Input::Text(k) if k.trim().to_ascii_lowercase().starts_with('y'));
                if yes {
                    self.choose_file(s, &f)?;
                } else {
                    self.choose(s, &f.name)?;
                }
            }
            InsStage::Point => match i {
                Input::Point(p) => {
                    self.at = Some(p);
                    return self.advance(s);
                }
                Input::Keyword(k) if k == "Basepoint" => {
                    // AutoCAD drops the block where it is being dragged, at the cursor (the origin
                    // in a script: 2024 inserted (15, 5) for base point (612350.678, 2398770.432)
                    // and insertion point (612365.678, 2398775.432)).
                    self.dropped = Some(s.cursor);
                    self.stage = InsStage::BasePoint;
                }
                Input::Keyword(k) if k == "Scale" => self.stage = InsStage::PresetScale,
                Input::Keyword(k) if k == "X" => self.stage = InsStage::PresetAxis(0),
                Input::Keyword(k) if k == "Y" => self.stage = InsStage::PresetAxis(1),
                Input::Keyword(k) if k == "Z" => self.stage = InsStage::PresetAxis(2),
                Input::Keyword(k) if k == "Rotate" => self.stage = InsStage::PresetRotation,
                _ => {}
            },
            InsStage::BasePoint => {
                if let Input::Point(p) = i {
                    // From the dropped block to its own coordinates.
                    let def = s.doc()?.block(self.name.as_deref().unwrap_or_default()).map_or(Vec2::ZERO, |b| b.base.xy());
                    self.base = Some(def + (p - self.dropped.unwrap_or(def)));
                    self.stage = InsStage::Point;
                }
            }
            // Exploded, after the insertion point: a positive number only (AutoCAD 2024 refuses a
            // point and x with "Requires numeric value.", 0 and -2 with "Value must be positive and
            // nonzero.", measured).
            InsStage::PresetScale if self.at.is_some() => {
                return match i {
                    Input::Text(t) => {
                        let f = number(&t).ok_or_else(|| EngineError::Other(NUMERIC.into()))?;
                        let f = Some(f).filter(|f| *f > 0.0).ok_or_else(|| EngineError::Other(POSITIVE.into()))?;
                        self.preset_scale(s, f)
                    }
                    Input::Enter => self.preset_scale(s, 1.0),
                    _ => Err(EngineError::Other(NUMERIC.into())),
                };
            }
            // A point at a preset is the first of two (AutoCAD 2024, measured).
            InsStage::PresetScale => {
                return match i {
                    Input::Point(p) => {
                        self.stage = InsStage::Second(TwoPoints::Scale, p);
                        Ok(Step::Continue)
                    }
                    Input::Text(t) => self.preset_scale(s, nonzero(&t, TWO_POINTS)?),
                    Input::Enter if self.collect_only => {
                        self.stage = InsStage::Point;
                        Ok(Step::Continue)
                    }
                    Input::Enter => self.preset_scale(s, 1.0),
                    _ => Err(EngineError::Other(TWO_POINTS.into())),
                };
            }
            InsStage::PresetAxis(ax) => {
                return match i {
                    Input::Point(p) => {
                        self.stage = InsStage::Second(TwoPoints::Axis(ax), p);
                        Ok(Step::Continue)
                    }
                    Input::Text(t) => self.preset_axis(ax, nonzero(&t, TWO_POINTS)?),
                    Input::Enter => self.preset_axis(ax, 1.0),
                    _ => Err(EngineError::Other(TWO_POINTS.into())),
                };
            }
            InsStage::PresetRotation => {
                return match i {
                    Input::Point(p) => {
                        self.stage = InsStage::Second(TwoPoints::Rotation, p);
                        Ok(Step::Continue)
                    }
                    Input::Text(t) => {
                        let r = s.angle_settings().direction(&t).ok_or_else(|| EngineError::Other(ANGLE_TWO_POINTS.into()))?;
                        self.preset_rotation(r)
                    }
                    Input::Enter => self.preset_rotation(0.0),
                    _ => Err(EngineError::Other(ANGLE_TWO_POINTS.into())),
                };
            }
            InsStage::Second(what, a) => return self.second_point(s, what, a, i),
            InsStage::XScale => match i {
                Input::Keyword(k) if k == "Corner" => self.stage = InsStage::Corner,
                Input::Keyword(k) if k == "XYZ" => self.xyz = true,
                Input::Point(p) => {
                    let sc = Self::corner(self.at.unwrap_or_default(), p)?;
                    return self.corner_scale(s, sc);
                }
                Input::Text(t) => {
                    self.x_scale = Some(nonzero(&t, "Requires a non-zero number.")?);
                    self.stage = InsStage::YScale;
                }
                Input::Enter => {
                    self.x_scale = Some(1.0);
                    self.stage = InsStage::YScale;
                }
                _ => {}
            },
            InsStage::Corner => {
                if let Input::Point(p) = i {
                    let sc = Self::corner(self.at.unwrap_or_default(), p)?;
                    return self.corner_scale(s, sc);
                }
            }
            InsStage::YScale => {
                let x = self.x_scale.unwrap_or(1.0);
                // A number only: AutoCAD 2024 refuses a point here (measured).
                let y = match i {
                    Input::Text(t) => nonzero(&t, NUMERIC)?,
                    Input::Enter => x,
                    _ => return Err(EngineError::Other(NUMERIC.into())),
                };
                self.scale = Some(Vec2::new(x, y));
                if self.xyz {
                    self.stage = InsStage::ZScale;
                    return Ok(Step::Continue);
                }
                return self.advance(s);
            }
            // A point gives its distance from the insertion point (AutoCAD 2024, measured).
            InsStage::ZScale => {
                self.z_scale = Some(match i {
                    Input::Text(t) => nonzero(&t, SECOND_POINT)?,
                    Input::Enter => self.x_scale.unwrap_or(1.0).abs(),
                    Input::Point(p) => {
                        Some(self.at.unwrap_or_default().dist(p)).filter(|d| *d != 0.0).ok_or_else(|| EngineError::Other(NONZERO.into()))?
                    }
                    _ => return Err(EngineError::Other(SECOND_POINT.into())),
                });
                return self.advance(s);
            }
            InsStage::Rotation => {
                let a = self.at.unwrap_or_default();
                self.rotation = Some(match i {
                    Input::Point(p) => a.angle_to(p),
                    Input::Text(t) => s.angle_settings().direction(&t).ok_or_else(|| EngineError::Other("Requires an angle.".into()))?,
                    _ => 0.0,
                });
                return self.advance(s);
            }
            InsStage::Rows | InsStage::Cols => {
                // A whole number as typed: AutoCAD 2024 takes +3 and 03 here and refuses 5.0, 5.,
                // 1e1, 8/2, 3', 4.5 and a point (measured at the rows, and 5.0 and +3 at the columns).
                let n = match i {
                    Input::Text(t) => t.trim().parse::<u32>().ok().filter(|v| (1..=Grid::MAX).contains(v)),
                    Input::Enter => Some(1),
                    _ => None,
                }
                .ok_or_else(|| EngineError::Other(format!("Requires an integer between 1 and {}.", Grid::MAX)))?;
                if self.stage == InsStage::Rows {
                    self.rows = Some(n);
                } else {
                    self.cols = Some(n);
                }
                return self.advance(s);
            }
            InsStage::RowSpacing => match i {
                Input::Point(a) => self.stage = InsStage::Cell(a),
                Input::Text(t) => {
                    self.row_spacing = Some(distance(&t)?);
                    return self.advance(s);
                }
                _ => {}
            },
            InsStage::Cell(a) => {
                if let Input::Point(b) = i {
                    (self.col_spacing, self.row_spacing) = (Some(b.x - a.x), Some(b.y - a.y));
                    return self.advance(s);
                }
            }
            // A distance, or two points (AutoCAD 2024, measured): Enter is refused too.
            InsStage::ColSpacing => {
                return match i {
                    Input::Text(t) => {
                        self.col_spacing = Some(number(&t).filter(|v| v.is_finite()).ok_or_else(|| EngineError::Other(TWO_POINTS.into()))?);
                        self.advance(s)
                    }
                    Input::Point(p) => {
                        self.stage = InsStage::Second(TwoPoints::ColSpacing, p);
                        Ok(Step::Continue)
                    }
                    _ => Err(EngineError::Other(TWO_POINTS.into())),
                };
            }
            InsStage::Attribs => {
                let Some(ask) = self.attdefs.get_mut(self.asked) else {
                    return self.advance(s);
                };
                let v = match i {
                    Input::Text(t) => t,
                    // A canvas click is no answer to a text prompt: the dialog stays up and the
                    // attribute is asked for again, as Verify does. Enter keeps the default.
                    Input::Point(_) => return Ok(Step::Continue),
                    _ => ask.default.clone(),
                };
                ask.value = Some(v);
                self.asked += 1;
                return self.advance(s);
            }
            // Enter keeps the value typed.
            InsStage::Verify => {
                match i {
                    Input::Text(t) => {
                        if let Some(a) = self.verifying_now() {
                            a.value = Some(t);
                        }
                    }
                    Input::Enter => {}
                    // A click or anything else is no answer: the value is asked for again.
                    _ => return Ok(Step::Continue),
                }
                self.verified += 1;
                return self.advance(s);
            }
        }
        Ok(Step::Continue)
    }
    fn preview(&self, s: &Session, c: Vec2) -> Vec<EntityKind> {
        let (Some(n), Ok(d)) = (&self.name, s.doc()) else { return Vec::new() };
        let Some(b) = d.block(n) else { return Vec::new() };
        vec![EntityKind::Insert(self.reference_at(b, c))]
    }
    fn attribute_entry(&self) -> Option<AttribEntry> {
        // Only before the first answer: values typed at the command line go on there.
        if !self.dialog || self.stage != InsStage::Attribs || self.asked > 0 || self.attdefs.is_empty() {
            return None;
        }
        let rows = self
            .attdefs
            .iter()
            .map(|a| AttribAsk { tag: a.tag.clone(), prompt: a.prompt.clone(), default: a.default.clone(), verify: a.verify })
            .collect();
        Some(AttribEntry::idle(self.name.clone().unwrap_or_default(), rows))
    }
}

mod attribs;
mod battman;
mod blockreplace;
