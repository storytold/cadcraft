use super::{Block, Color, Common, Drawing, Entity, EntityKind, EntityStore, Handle, HashMap, Line, MText, Solid, Table, Vec2, Vec3, dxf_ext};

/// What happens to the dimension blocks read from a file (#495): a dimension that still names
/// its block is written with that block, under its name, and `*D` blocks nothing else
/// references are not written again. The block a dimension names may have any name: other
/// programs don't always use `*D` (#3299).
pub(super) struct DimBlockPlan {
    /// Dimension (model or paper space) → the read block whose name and handles it reuses.
    pub(super) reuse: HashMap<Handle, std::sync::Arc<Block>>,
    /// Upper-case names of blocks not written as ordinary blocks: `*D` blocks and the blocks
    /// dimensions name, when nothing else uses them.
    pub(super) skip: std::collections::HashSet<String>,
}

fn is_dim_block(name: &str) -> bool {
    name.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("*D"))
}

/// The read block, not named `*D`, that a dimension block definition named `name` is written
/// from (#3299): its record and block properties are written as read.
pub(super) fn kept_named_dim_block<'a>(d: &'a Drawing, name: &str) -> Option<&'a Block> {
    d.block(name).filter(|_| !is_dim_block(name)).map(|b| b.as_ref())
}

pub(super) fn dim_block_plan(d: &Drawing) -> DimBlockPlan {
    let spaces: Vec<&EntityStore> = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).collect();
    // Block names other objects use: inserts and multileader contents anywhere, and dimensions
    // inside block definitions (their blocks are written as read).
    let mut used = std::collections::HashSet::new();
    let note = |e: &Entity, dims: bool, used: &mut std::collections::HashSet<String>| match &e.kind {
        EntityKind::Insert(i) => {
            used.insert(i.block.to_ascii_uppercase());
        }
        EntityKind::MLeader(m) => used.extend(m.block.as_ref().map(|b| b.block.to_ascii_uppercase())),
        EntityKind::Dimension(dm) if dims => used.extend(dm.block.as_ref().map(|n| n.to_ascii_uppercase())),
        // A dimension kept as read (LARGE_RADIAL_DIMENSION, ARC_DIMENSION) is written with the
        // block it names, which AutoCAD needs to read it (#1161).
        EntityKind::Unknown(u) => used.extend(u.dimension_block().map(str::to_ascii_uppercase)),
        _ => {}
    };
    for e in spaces.iter().flat_map(|s| s.iter()) {
        note(e, false, &mut used);
    }
    for e in d.blocks.values().flat_map(|b| b.entities.iter()) {
        note(e, true, &mut used);
    }
    // Blocks the dimensions of model and paper space still name, whatever their names.
    let named: std::collections::HashSet<String> = spaces
        .iter()
        .flat_map(|s| s.iter())
        .filter_map(|e| if let EntityKind::Dimension(dm) = &e.kind { dm.block.as_ref().map(|n| n.to_ascii_uppercase()) } else { None })
        .collect();
    let skip =
        d.blocks.keys().map(|n| n.to_ascii_uppercase()).filter(|n| is_dim_block(n) || named.contains(n)).filter(|n| !used.contains(n)).collect();
    let mut plan = DimBlockPlan { reuse: HashMap::new(), skip };
    let mut claimed = std::collections::HashSet::new();
    for e in spaces.iter().flat_map(|s| s.iter()) {
        let EntityKind::Dimension(dm) = &e.kind else { continue };
        let Some(b) = dm.block.as_deref().and_then(|n| d.block(n)) else { continue };
        let key = b.name.to_ascii_uppercase();
        if plan.skip.contains(&key) && claimed.insert(key) {
            plan.reuse.insert(e.handle, b.clone());
        }
    }
    plan
}

/// Give regenerated dimension geometry the handles of the block it replaces, in order; the rest
/// keep handle 0 and get fresh ones.
pub(super) fn reuse_handles(ents: &mut [Entity], old: &Block, taken: &mut std::collections::HashSet<Handle>) {
    let mut handles = old.entities.iter().map(|e| e.handle).filter(|h| h.0 != 0);
    for e in ents.iter_mut() {
        match handles.by_ref().find(|h| taken.insert(*h)) {
            Some(h) => e.handle = h,
            None => break,
        }
    }
}

/// Rows and columns written for a table (bounded like the renderer).
pub(super) fn table_size(t: &Table) -> (usize, usize) {
    (t.row_heights.len().min(10_000), t.col_widths.len().min(10_000))
}

/// The anonymous `*T` block of a table: cell fills, borders and texts as its cell styles draw
/// them, for readers that only draw the block.
///
/// The block is relative to its own origin: the ACAD_TABLE reference adds the insertion point.
pub(crate) fn table_block_entities(d: &Drawing, t: &Table, layer: &str) -> Vec<Entity> {
    let at_origin = Table { insert: Vec3::ZERO, ..t.clone() };
    let g = cadcraft_render::table_geometry(d, &at_origin);
    let c = Common { layer: layer.into(), color: Color::ByBlock, ..Common::default() };
    let mut out = Vec::new();
    for f in &g.fills {
        let [a, b, cc, dd] = f.corners.map(|p| p.to3(0.0));
        // SOLID corners go 1, 2, 4, 3.
        out.push(Entity {
            handle: Handle(0),
            common: Common { color: f.color, ..c.clone() },
            kind: EntityKind::Solid(Solid { corners: [a, b, dd, cc] }),
        });
    }
    for l in &g.lines {
        out.push(Entity {
            handle: Handle(0),
            common: Common { color: l.color, lineweight: l.lineweight, ..c.clone() },
            kind: EntityKind::Line(Line { a: l.a.to3(0.0), b: l.b.to3(0.0) }),
        });
    }
    let mut texts = Vec::new();
    for cell in &g.texts {
        if !cell.text.is_empty() {
            let style = if d.text_style(&cell.style).is_some() { cell.style.clone() } else { "Standard".into() };
            texts.push(Entity {
                handle: Handle(0),
                common: Common { color: cell.color, ..c.clone() },
                kind: EntityKind::MText(MText {
                    insert: cell.at.to3(0.0),
                    height: cell.height,
                    width: cell.width,
                    attach: cell.attach,
                    rotation: cell.rotation,
                    style,
                    contents: cell.text.clone(),
                    line_spacing: 1.0,
                    line_spacing_exact: false,
                    columns: None,
                    background: None,
                }),
            });
        }
    }
    out.extend(texts);
    out.extend(g.blocks.iter().flat_map(|b| cell_block_entities(d, &b.block, &c)));
    out
}

/// A cell's block in a table's `*T` block: a block reference, or for a dynamic block shown in a
/// visibility state, copies of the objects the state shows and its attributes as text (a plain
/// reference would show the block's default state).
fn cell_block_entities(d: &Drawing, b: &cadcraft_doc::PlacedCellBlock, c: &Common) -> Vec<Entity> {
    if b.visibility.controlled.is_empty() {
        return vec![Entity { handle: Handle(0), common: c.clone(), kind: EntityKind::Insert(b.insert.clone()) }];
    }
    let Some(blk) = d.block(&b.insert.block) else { return Vec::new() };
    let m = b.insert.transform(blk.base.xy());
    let mut out = Vec::new();
    for be in blk.entities.iter() {
        if matches!(be.kind, EntityKind::AttDef(_)) || !b.visibility.shows(be) {
            continue;
        }
        let mut kind = be.kind.clone();
        kind.transform(&m);
        let layer = if be.common.layer == "0" { c.layer.clone() } else { be.common.layer.clone() };
        out.push(Entity { handle: Handle(0), common: Common { layer, visible: true, ..be.common.clone() }, kind });
    }
    for a in b.insert.attribs.iter().filter(|a| !a.invisible && !a.text.value.trim().is_empty()) {
        out.push(Entity { handle: Handle(0), common: c.clone(), kind: EntityKind::Text(a.text.clone()) });
    }
    out
}

/// Our own geometry for an arrowhead block: unit size, tip at the origin, pointing along +X.
pub(super) fn arrow_block_entities(kind: cadcraft_render::Arrowhead) -> Vec<Entity> {
    let g = cadcraft_render::arrowhead(kind, Vec2::ZERO, Vec2::X, 1.0);
    let c = Common { layer: "0".into(), color: Color::ByBlock, ..Common::default() };
    let mut out = Vec::new();
    for l in &g.lines {
        for seg in l.windows(2) {
            if let [a, b] = seg {
                out.push(Entity { handle: Handle(0), common: c.clone(), kind: EntityKind::Line(Line { a: a.to3(0.0), b: b.to3(0.0) }) });
            }
        }
    }
    for t in g.tris.chunks(3) {
        if let [a, b, cc] = t {
            out.push(Entity {
                handle: Handle(0),
                common: c.clone(),
                kind: EntityKind::Solid(Solid { corners: [a.to3(0.0), b.to3(0.0), cc.to3(0.0), cc.to3(0.0)] }),
            });
        }
    }
    out
}

/// Whether the entities of the block `name` are the arrowhead block CADCraft writes for that
/// standard arrow name ([`arrow_block_entities`]): the same lines and solids with the same
/// properties (layer 0, ByBlock). Any other content (AutoCAD's own `_Dot`, a user's
/// redefinition, an older CADCraft's geometry) is the file's.
pub(crate) fn is_generated_arrow(name: &str, entities: &[&Entity]) -> bool {
    let Some((_, kind)) = dxf_ext::arrow_block_name(name) else { return false };
    let ours = arrow_block_entities(kind);
    ours.len() == entities.len() && ours.iter().zip(entities).all(|(a, b)| a.kind == b.kind && a.common == b.common)
}
