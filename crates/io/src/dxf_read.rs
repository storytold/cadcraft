//! DXF → Drawing.

use std::collections::{HashMap, HashSet};

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::{
    Arc, AssocSnap, Attrib, AttribModes, AttribProps, Block, Circle, Common, DashElement, DimAssoc, DimKind, DimStyle, Dimension, Drawing, Ellipse,
    Entity, EntityKind, Face3d, Gradient, Group, HAlign, HVal, Handle, Hatch, HatchLoop, Helix, HelixConstrain, Insert, Layer, Layout, Leader, Line,
    Linetype, Lineweight, LwPolyline, MAX_FRAME_CHARS, MLeaderStyle, MText, MultilineAttrib, NamedView, PageSetup, Point, Polyline3d, RawTag,
    RayLine, Solid, Table, TableCell, Text, TextStyle, Tolerance, Transparency, Ucs, Unknown, VAlign, Viewport, ViewportUcs, VportConfig, VportTile,
    Wipeout,
};
use cadcraft_geom::{PolyVertex, Spline, Vec2, Vec3};
use craft_dxf::{Tag, record_slices, section_slices};

use cadcraft_doc::read_control::{ReadControl, ReadStage};

use crate::{IoError, Result};

mod common;
mod dimassoc;
mod document;
mod entities;
/// IMAGEFRAME's group 70 in a RASTERVARIABLES object (see the module's own comment).
mod frame;
mod hatch;
mod objects;
mod tables;
mod text;

use document::{
    HandlePolicy, append, apply_sortents, check_sections, count_skipped, drop_followed_attrib_layers, dropped_paper_views, out_of_memory,
    parse_entities, place_blocks, place_entities, read_blocks, read_objects, remap_blank_inserts, setup_layouts,
};
#[cfg(test)]
use entities::acad_table;
use entities::{entity, plot_style_names};
use objects::Objects;
use tables::{header, tables};

pub(crate) mod mtext_dxf;
pub(crate) use hatch::edge_loops as hatch_edge_loops;

/// A block record's properties (see [`Rx::block_props`]).
#[derive(Clone, Copy, Default)]
struct BlockProps {
    units: u8,
    explodable: bool,
    scale_uniformly: bool,
    annotative: bool,
}

/// Handle maps and references gathered while reading.
#[derive(Default)]
struct Rx {
    from_dwg: bool,
    /// STYLE record handle (upper case) → text style name.
    styles: HashMap<String, String>,
    /// BLOCK_RECORD handle (upper case) → block name.
    brs: HashMap<String, String>,
    /// Upper-case names BLOCK markers carry explicitly: generated blank-block
    /// names must avoid them (in the record index, block resolution and layout
    /// setup alike) or an explicit block is replaced by a blank one's geometry.
    explicit_block_names: HashSet<String>,
    /// LTYPE record handle (upper case) → linetype name (DIMLTYPE, DIMLTEX1, DIMLTEX2).
    ltypes: HashMap<String, String>,
    /// Upper-case dimension style name → the colours the drawing overrides it with.
    set_dim_colors: HashMap<String, Vec<&'static str>>,
    /// Upper-case block name → its BLOCK_RECORD's properties: units (70), explodable (280),
    /// scale uniformly (281) and annotative (`AcadAnnotative` xdata).
    block_props: HashMap<String, BlockProps>,
    /// Upper-case names of anonymous `*T` blocks drawn by ACAD_TABLE entities.
    table_blocks: std::collections::HashSet<String>,
    /// Upper-case block names used by INSERTs.
    inserted: std::collections::HashSet<String>,
    /// Tables whose style is known only by TABLESTYLE handle: (table, style handle, title and
    /// header row suppression of the table's own).
    table_style_fix: Vec<(Handle, String, crate::dxf_table::RowsOff, [Option<f64>; 3])>,
    /// Tables of other programs whose own groups and `*T` block are kept while unchanged (#4178):
    /// (table, upper-case block name, groups from `AcDbTable` on).
    table_keep: Vec<(Handle, String, Vec<cadcraft_doc::RawTag>)>,
    /// The block names of `table_keep`, and how many of them name each.
    table_keep_blocks: HashMap<String, usize>,
    /// Upper-case names of blocks whose records carry extended data or an extension dictionary,
    /// which a table's retained display block would drop.
    block_extras: std::collections::HashSet<String>,
    /// Upper-case names of blocks in which the reader skipped a record: what it read is not the
    /// whole block, so it is not a saved display block a table can keep (#4178).
    partial_blocks: std::collections::HashSet<String>,
    /// How many ACAD_TABLE entities of any kind name each (upper-case) block.
    table_block_claims: HashMap<String, usize>,
    /// Upper-case name of a `*T` block → its entities, for the tables in `table_keep`.
    table_block_ents: HashMap<String, Vec<cadcraft_doc::Entity>>,
    /// Multileaders' style handles and block attribute values, resolved with the objects.
    mleader_fix: Vec<(Handle, crate::dxf_mleader::Pending)>,
    /// Plot style name placeholder handle (upper case) → plot style name (`ACAD_PLOTSTYLENAME`).
    pstyles: HashMap<String, String>,
    /// Upper-case block name → associative array parameters from its BLOCK_RECORD.
    block_arrays: HashMap<String, cadcraft_doc::ArrayParams>,
    /// LAYER record handle (upper case) → layer name (VIEWPORT group 331/341 frozen layers).
    layers: HashMap<String, String>,
    /// Layer, linetype and text style names in the order of the file's tables, which proxy
    /// graphics refer to by index (the drawing's own tables are ordered differently).
    proxy_tables: cadcraft_doc::ProxyTables,
    /// UCS record handle (upper case) → UCS name (VIEWPORT groups 345 and 346).
    ucss: HashMap<String, String>,
    /// Upper-case UCS name → UCS name, for a viewport that names its UCS in CADCraft's xdata.
    ucs_names: HashMap<String, String>,
    /// Enclosing BLOCK's owner handle, the viewport's owner handle, paper flag and enclosing
    /// block (upper case) of each generated sheet viewport (PAPERVIEW) the reader dropped.
    paper_views_dropped: Vec<(Option<String>, Option<String>, bool, Option<String>)>,
    /// Upper-case name of the BLOCK whose entities are being read, if any.
    block: Option<String>,
    /// Owner handle (upper case) of that BLOCK, if any.
    block_owner: Option<String>,
    /// The points HATCH boundary curves may still be sampled into.
    curves: hatch::CurvePoints,
    /// LTYPE records read with only their first `MAX_LINETYPE_ELEMENTS` dash elements.
    linetypes_cut: usize,
    /// IMAGE entity handle, as read (a repeated one reassigned) → its IMAGEDEF handle (upper case).
    image_defs: HashMap<Handle, String>,
    /// For each HATCH, MTEXT and MULTILEADER entity read, under its final handle, where its
    /// record's groups are (their address): what is kept beside the model is taken from that
    /// record and no other. `None` outside a whole-file read.
    records_of: Option<HashMap<Handle, usize>>,
    /// Tests: refuse room for more than this many entities in one list, to grow it or to move it
    /// into the drawing, as an allocator out of memory refuses, so the error paths run without
    /// exhausting memory. `None` when reading.
    entities_refused_past: Option<usize>,
    /// The read's cancel flag and progress (#3830); a default one when nobody watches.
    control: ReadControl,
    /// Table, block, entity and object records read in the lists already finished, and in the
    /// whole file, for the progress shown (BLOCK and ENDBLK records count, in the total and as
    /// they are read).
    records_done: usize,
    records_total: usize,
}

// Tests: cancel the read once this many records have been read, as a person pressing Cancel
// partway through would, so the stop is tested at a known place rather than by racing a thread.
#[cfg(test)]
thread_local! {
    static CANCEL_AT_RECORD: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Cancel the read while its text is split into groups, which has no check inside.
    static CANCEL_IN_PARSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Cancel the read after its last check, as a cancel that comes during the final pass would.
    static CANCEL_AFTER_LAST_CHECK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Rx {
    /// How many records the readers let pass between two calls to [`Rx::check_record`] (each
    /// call looks at the control).
    const RECORDS_PER_CHECK: usize = 256;

    /// Report record `i` of the list being read and stop if the read was cancelled.
    fn check_record(&self, i: usize) -> Result<()> {
        #[cfg(test)]
        if CANCEL_AT_RECORD.with(std::cell::Cell::get).is_some_and(|at| self.records_done + i >= at) {
            self.control.cancel();
        }
        self.check()?;
        self.control.report(ReadStage::ReadingRecords, (self.records_done + i) as u64, self.records_total as u64);
        Ok(())
    }

    /// Stop if the read was cancelled.
    fn check(&self) -> Result<()> {
        if self.control.cancelled() { Err(IoError::Cancelled) } else { Ok(()) }
    }
}

/// Order `items` as the file's table lists them (`order`, names in any case), after the `pinned`
/// names: records the file doesn't have keep their order after the file's own. A file without
/// that table changes nothing.
fn keep_file_order<T>(items: &mut [T], name: impl Fn(&T) -> &str, order: &[String], pinned: &[&str]) {
    if order.is_empty() {
        return;
    }
    let mut place: HashMap<String, usize> = HashMap::new();
    for (i, n) in order.iter().enumerate() {
        place.entry(n.to_ascii_lowercase()).or_insert(i);
    }
    items.sort_by_key(|it| {
        let n = name(it);
        match pinned.iter().position(|p| p.eq_ignore_ascii_case(n)) {
            Some(i) => (0, i),
            None => place.get(&n.to_ascii_lowercase()).map_or((2, 0), |&i| (1, i)),
        }
    });
}

/// A dimension kept as read (LARGE_RADIAL_DIMENSION, ARC_DIMENSION) draws its `*D` block, as
/// AutoCAD does, in place of the proxy graphics it may carry: those can differ from what AutoCAD
/// shows (an exporter's picture without the arrowheads; #3438). Its graphics become one reference
/// to that block, with the dimension's handle, so it is drawn, measured and picked like a proxy.
/// A reference, not a copy of the contents: nested dimensions, the block's draw order and the
/// renderer's depth and size limits all apply as for any block reference.
fn draw_kept_dimensions_from_their_blocks(d: &mut Drawing) {
    let pictures = |store: &cadcraft_doc::EntityStore, d: &Drawing| -> Vec<(Handle, Entity)> {
        store
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Unknown(u) => {
                    let block = d.block(u.dimension_block()?)?;
                    // The block holds the dimension as drawn, in the dimension's coordinates: placed
                    // at its base point it draws where it is, as a DIMENSION's block does.
                    let reference = Insert { block: block.name.clone(), insert: block.base, ..Insert::default() };
                    // Everything ByBlock, so what the block gives ByBlock is the dimension's own.
                    let common = Common {
                        layer: "0".into(),
                        color: Color::ByBlock,
                        linetype: "ByBlock".into(),
                        lineweight: Lineweight::ByBlock,
                        transparency: Transparency::ByBlock,
                        plot_style: "ByBlock".into(),
                        ..Common::default()
                    };
                    (!block.entities.is_empty()).then(|| (e.handle, Entity { handle: e.handle, common, kind: EntityKind::Insert(reference) }))
                }
                _ => None,
            })
            .collect()
    };
    let apply = |store: &mut cadcraft_doc::EntityStore, found: Vec<(Handle, Entity)>| {
        for (h, reference) in found {
            store.modify(h, |e| {
                if let EntityKind::Unknown(u) = &mut e.kind {
                    u.graphics = vec![reference];
                }
            });
        }
    };
    let found = pictures(&d.model, d);
    apply(&mut d.model, found);
    for i in 0..d.layouts.len() {
        let found = pictures(&d.layouts[i].entities, d);
        apply(&mut d.layouts[i].entities, found);
    }
    let names: Vec<String> = d.blocks.keys().cloned().collect();
    for name in names {
        let found = d.blocks.get(&name).map(|b| pictures(&b.entities, d)).unwrap_or_default();
        if !found.is_empty()
            && let Some(b) = d.blocks.get_mut(&name)
        {
            apply(&mut std::sync::Arc::make_mut(b).entities, found);
        }
    }
}

/// Read a DXF file into a drawing.
pub fn read(bytes: &[u8]) -> Result<Drawing> {
    read_with_origin(bytes, false, &ReadControl::default())
}

/// The DWG bridge emits explicit viewport defaults that are absent from its source. `control`
/// gets the stages and can stop the read ([`crate::read_controlled`]).
pub(super) fn read_with_origin(bytes: &[u8], from_dwg: bool, control: &ReadControl) -> Result<Drawing> {
    read_budgeted(bytes, 4_000_000, hatch::MAX_READ_CURVE_POINTS, None, from_dwg, control)
}

/// The bytes before the last line: LF, CRLF and a lone CR all end a line, and no line follows a
/// final terminator, as [`craft_dxf`] splits them. The dangling group code of a cut DXF is that
/// last line (#3017).
fn before_last_line(b: &[u8]) -> &[u8] {
    let mut after_run = 0;
    let mut after_prev = 0;
    let mut i = 0;
    while i < b.len() {
        // A CR with an LF after it is one terminator; every other CR or LF is one of its own.
        let j = match b[i] {
            b'\r' if b.get(i + 1) == Some(&b'\n') => i + 2,
            b'\r' | b'\n' => i + 1,
            _ => {
                i += 1;
                continue;
            }
        };
        after_prev = after_run;
        after_run = j;
        i = j;
    }
    // Bytes after the final terminator make the last line; ending with one, the last line is the
    // one before it that the terminator closes.
    let start = if after_run < b.len() { after_run } else { after_prev };
    &b[..start]
}

/// A block definition read from BLOCKS: name, base point, description, entities (owner, paper
/// flag, entity), an xref's path and whether it is an overlay, and the owner's handle.
type BlockDef = (String, Vec3, String, Vec<(Option<String>, bool, Entity)>, Option<(String, bool)>, String);

/// A layout read from OBJECTS: name, tab order, paper block handle and page setup.
/// A LAYOUT object: name, tab order, block record, page setup, its limits (groups 10/11) and
/// its own flags (group 70 after the AcDbLayout marker).
type LayoutDef = (String, u32, String, PageSetup, Option<(Vec2, Vec2)>, Option<i64>);

/// The sections whose records are read one by one, counted for the progress shown and checked
/// for a cancel as they are read (#3830).
const RECORD_SECTIONS: [&str; 4] = ["TABLES", "BLOCKS", "ENTITIES", "OBJECTS"];

/// The next handle a file CADCraft wrote saved for itself (its `CADCRAFT_HANDSEED` record), read
/// from the raw OBJECTS section before anything is placed.
fn saved_own_seed(secs: &[craft_dxf::SectionRef<'_>]) -> Option<Handle> {
    let objects: Vec<_> = secs.iter().filter(|s| s.name == "OBJECTS").flat_map(|s| record_slices(s.tags)).collect();
    let record = objects
        .iter()
        .flat_map(|(_, t)| t.windows(2))
        .find(|w| w[0].code == 3 && w[0].str_ref() == Some(crate::dxf_ext::HANDSEED_KEY))
        .and_then(|w| w[1].str_ref())?;
    let (_, tags) = objects.iter().find(|(k, t)| k.as_str() == "XRECORD" && t.iter().any(|t| t.code == 5 && t.str_ref() == Some(record)))?;
    tags.iter().find(|t| t.code == 1).and_then(Tag::str_ref).and_then(|t| Handle::parse_hex(t.trim()))
}

/// Import DXF sections while sharing one materialized-table-cell budget and one hatch curve-point
/// budget across blocks and entity sections. `entities_refused_past` is for tests (see `Rx`).
fn read_budgeted(
    bytes: &[u8],
    mut table_cells_left: usize,
    curve_points: usize,
    entities_refused_past: Option<usize>,
    from_dwg: bool,
    control: &ReadControl,
) -> Result<Drawing> {
    // Splitting the text into groups (craft-dxf) has no check inside; it is checked around.
    control.stage(ReadStage::ParsingDxf);
    let parsed = craft_dxf::parse(bytes);
    #[cfg(test)]
    if CANCEL_IN_PARSE.with(std::cell::Cell::get) {
        control.cancel();
    }
    // A cancel that came while the text was split wins over the split's own failure.
    if control.cancelled() {
        return Err(IoError::Cancelled);
    }
    // A text file cut mid-pair (a save interrupted, a copy cut short) ends with a group code that
    // no value follows. The pairs before the cut are complete, so drop the dangling code and read
    // them, with a read note saying the file was truncated (#3017). Binary DXF and the DWG
    // bridge's text keep refusing a cut: there nothing says where the last complete pair ended.
    let (mut tags, cut) = match parsed {
        Ok(tags) => (tags, false),
        Err(craft_dxf::DxfError::Eof) if !from_dwg && !craft_dxf::is_binary(bytes) => {
            let cut = before_last_line(bytes);
            match craft_dxf::parse(cut) {
                Ok(tags) => (tags, true),
                Err(_) => return Err(IoError::Format("unexpected end of file".into())),
            }
        }
        Err(e) => return Err(IoError::Format(e.to_string())),
    };
    if from_dwg {
        crate::dxf_table::table_json_from_bridge(&mut tags);
    }
    let secs = section_slices(&tags);
    if secs.is_empty() {
        return Err(IoError::Format("no sections found".into()));
    }
    let mut d = Drawing::new_imperial();
    d.layouts.clear();
    if cut {
        d.read_notes.push("DXF: the file was cut inside a group code / value pair; the incomplete last pair was ignored".into());
    }
    // A file without $INSUNITS declares no units (#1209); only new drawings take the template's.
    d.header.set_i64("INSUNITS", 0);
    let mut rx = Rx {
        pstyles: plot_style_names(&secs),
        curves: hatch::CurvePoints { left: curve_points, cut: 0, given_back: 0 },
        entities_refused_past,
        from_dwg,
        records_of: Some(HashMap::new()),
        control: control.clone(),
        records_total: secs.iter().filter(|s| RECORD_SECTIONS.contains(&s.name)).map(|s| s.tags.iter().filter(|t| t.code == 0).count()).sum(),
        ..Rx::default()
    };
    control.report(ReadStage::ReadingRecords, 0, rx.records_total as u64);
    rx.explicit_block_names = secs
        .iter()
        .filter(|s| s.name == "BLOCKS")
        .flat_map(|s| record_slices(s.tags))
        .filter(|(k, _)| k == "BLOCK")
        .filter_map(|(_, tags)| tags.iter().find(|t| t.code == 2).and_then(Tag::str_ref))
        .filter(|n| !n.is_empty())
        .map(|n| n.to_ascii_uppercase())
        .collect();
    let mut blocks: Vec<BlockDef> = Vec::new();
    let mut layout_objs: Vec<LayoutDef> = Vec::new();
    let mut entities = Vec::new();
    // One set for every list: a generated handle must be unique across blocks and ENTITIES
    // (a *MODEL_SPACE block and an ENTITIES record both land in the model space).
    let mut seen_handles = HashSet::new();
    // Model/paper-space handles retain priority if an in-memory drawing or damaged DXF also
    // assigns one to a block entity. This preserves top-level references while letting block
    // handles be repaired before their deferred fixups are recorded.
    let mut reserved_entity_handles: HashSet<Handle> = HashSet::new();
    let entity_records = secs.iter().filter(|s| s.name == "ENTITIES").flat_map(|s| record_slices(s.tags));
    for h in entity_records.filter_map(|(_, tags)| tags.iter().find(|t| t.code == 5).and_then(Tag::str_ref).and_then(Handle::parse_hex)) {
        reserved_entity_handles.try_reserve(1).map_err(|_| out_of_memory(reserved_entity_handles.len().saturating_add(1), "entity handles"))?;
        reserved_entity_handles.insert(h);
    }
    let mut objs = Objects::default();
    // Every handle another program's file already uses is taken before anything gets a new one:
    // its $HANDSEED can be lower than its handles, and entities made while reading (the faces of
    // a polygon mesh) would otherwise get handles that records further on still have. A file
    // CADCraft wrote names its own next handle, above which its rebuilt records are numbered
    // (#495), so for it only the entity records are reserved. Handles in the reserved band are
    // reserved for allocation rather than followed (#913): a handle-less entity read before the
    // section that names one is placed would otherwise be given it and replace the record (#1276).
    let ours = secs.iter().any(|s| s.name == "OBJECTS" && s.tags.iter().any(|t| t.code == 3 && t.str_ref() == Some(crate::dxf_ext::HANDSEED_KEY)));
    if ours {
        // Entities numbered while reading (one with no handle, or one that repeats another's,
        // as BSAVEAS leaves two blocks) start at its saved seed too: xdata may keep handles
        // below it that name nothing, and a new entity must not take one (#4177).
        if let Some(h) = saved_own_seed(&secs) {
            d.bump_handseed(Handle(h.0.saturating_sub(1)));
        }
        // Its table and object records are numbered above its seed and rebuilt on save (#495),
        // so only its entities are reserved. Reading is section by section: an entity that has
        // no handle, or repeats one within its section, gets a fresh handle, and that must not
        // be one an entity of a later section still names. `BLOCK` and `ENDBLK` are structural
        // records, not entities, and are left out so they don't move the saved seed.
        for (kind, tags) in secs.iter().filter(|s| s.name == "BLOCKS" || s.name == "ENTITIES").flat_map(|s| record_slices(s.tags)) {
            if matches!(kind.as_str(), "BLOCK" | "ENDBLK") {
                continue;
            }
            if let Some(h) = tags.iter().find(|t| t.code == 5).and_then(Tag::str_ref).and_then(Handle::parse_hex) {
                d.bump_handseed(h);
                d.reserve_handle(h);
            }
        }
    } else {
        for s in &secs {
            let entity_section = s.name == "BLOCKS" || s.name == "ENTITIES";
            for t in s.tags.iter().filter(|t| t.code == 5 || t.code == 105) {
                if let Some(h) = t.str_ref().and_then(Handle::parse_hex) {
                    d.bump_handseed(h);
                    if entity_section {
                        d.reserve_handle(h);
                    }
                }
            }
        }
    }
    let mut skipped = std::collections::BTreeMap::new();
    check_sections(&tags, &mut skipped, &mut d.read_notes);
    for s in &secs {
        rx.check()?;
        match s.name {
            "HEADER" => header(s.tags, &mut d),
            "TABLES" => tables(s.tags, &mut d, &mut rx)?,
            "BLOCKS" => append(
                &mut blocks,
                read_blocks(s.tags, &mut d, &mut rx, &mut table_cells_left, &mut skipped, &mut seen_handles, &reserved_entity_handles)?,
                "block definitions",
            )?,
            // A damaged file may split its entities over several ENTITIES sections (#865).
            "ENTITIES" => {
                let mut n = 0;
                let list = parse_entities(
                    &record_slices(s.tags),
                    &mut d,
                    &mut rx,
                    &mut n,
                    &mut table_cells_left,
                    &mut HandlePolicy { seen: &mut seen_handles, reserved: &reserved_entity_handles, source_wins: true },
                )?;
                append(&mut entities, list, "entities")?;
                count_skipped(&mut skipped, "ENTITIES", n);
            }
            "OBJECTS" => read_objects(s.tags, &mut objs, &mut layout_objs, &mut rx)?,
            _ => {}
        }
    }
    // Proxy graphics name layers and linetypes by their place in the file's tables, and saving
    // writes them unchanged: the tables keep the file's order, with what CADCraft adds after it.
    keep_file_order(&mut d.layers, |l| &l.name, &rx.proxy_tables.layers, &[]);
    // Saving turns the graphics' layer indices from this order into the written table's, so
    // removing or adding layers doesn't move them (#3094).
    d.proxy_layers.clone_from(&rx.proxy_tables.layers);
    keep_file_order(&mut d.linetypes, |l| &l.name, &rx.proxy_tables.linetypes, &["ByBlock", "ByLayer"]);
    d.proxy_linetypes.clone_from(&rx.proxy_tables.linetypes);
    // A proxy text takes the first style on its font, so the styles keep the file's order too.
    let styles: Vec<String> = rx.proxy_tables.styles.iter().map(|(n, _)| n.clone()).collect();
    keep_file_order(&mut d.text_styles, |s| &s.name, &styles, &[]);
    // A file CADCraft wrote names its own next handle (#495): its table records and objects
    // are numbered above it and rebuilt on save, so following $HANDSEED would drift every save.
    let own_seed = objs.xrecord_text(crate::dxf_ext::HANDSEED_KEY).and_then(|t| Handle::parse_hex(t.trim()));
    let older_styles = objs.xrecord_text(crate::dxf_ext::OLDER_STYLES_KEY);
    let listed_styles = objs.xrecord_pointers(crate::dxf_ext::OLDER_STYLES_KEY);
    rx.check()?;
    control.stage(ReadStage::Finishing);
    let (paper_block_for, first_layout) = setup_layouts(&mut d, &mut layout_objs, &rx);
    // Resolve blank INSERT targets before attribute normalization, which
    // looks definitions up by the INSERT's block name.
    remap_blank_inserts(&mut blocks, &mut entities, &paper_block_for, &rx.brs, &rx.explicit_block_names);
    drop_followed_attrib_layers(&mut blocks, &mut entities);
    place_blocks(&mut d, blocks, &mut rx, &paper_block_for, &first_layout)?;
    rx.check()?;
    place_entities(&mut d, entities, &rx, &paper_block_for, &first_layout)?;
    rx.check()?;
    draw_kept_dimensions_from_their_blocks(&mut d);
    number_unknown_viewport_ids(&mut d, &dropped_paper_views(&rx, &paper_block_for, &first_layout));
    apply_sortents(&mut d, &objs.sortents, &rx.brs, &paper_block_for, &first_layout);
    // IMAGEFRAME is the RASTERVARIABLES object's group 70, not a HEADER variable: the mode the
    // parser selected there, from the file's own spelling, else the default (1). A `$IMAGEFRAME`
    // tag another writer put in HEADER must not decide what the drawing does.
    let image_frame = frame::image_frame(bytes, &tags);
    objs.apply(&mut d, &rx);
    crate::dxf_ext::drop_rounded_dim_colors(&mut d, &rx.set_dim_colors);
    d.header.vars.remove("IMAGEFRAME");
    if let Some(mode) = image_frame {
        d.header.set_i64("IMAGEFRAME", mode);
    }
    rx.check()?;
    crate::dxf_image::resolve(&secs, &mut d, &rx.image_defs);
    crate::dxf_mline::resolve(&secs, &mut d);
    // Before the scale contexts: these widths are at the default scale.
    mtext_dxf::narrow_linked_columns(&secs, &mut d);
    // Annotation scale contexts, after CADCraft's own record (they are newer when AutoCAD edited
    // the file since).
    crate::dxf_anno::resolve(&secs, &mut d);
    // Keep handles unique against the header's seed.
    let seed = d.header.str("HANDSEED", "");
    if let Some(h) = own_seed.or_else(|| Handle::parse_hex(&seed)) {
        d.bump_handseed(Handle(h.0.saturating_sub(1)));
    }
    if d.layer("0").is_none() {
        d.layers.insert(0, Layer::default());
    }
    rx.check()?;
    crate::dxf_raw::read(&secs, &mut d, &rx.records_of.take().unwrap_or_default());
    if let Some(text) = older_styles {
        let f = std::sync::Arc::make_mut(&mut d.foreign);
        if text.trim() == crate::dxf_ext::OLDER_STYLES_LISTED {
            let styles = f.objects.iter().filter(|o| cadcraft_doc::foreign::old_visual_style(o)).map(|o| o.handle);
            let source = |h: Handle| cadcraft_doc::foreign::StyleSource { version: None, older: listed_styles.contains(&h) };
            f.style_sources = styles.map(|h| (h, source(h))).collect();
        } else {
            f.older_styles = true;
        }
    }
    rx.check()?;
    crate::dxf_clip::read(&mut d);
    #[cfg(test)]
    if CANCEL_AFTER_LAST_CHECK.with(std::cell::Cell::get) {
        control.cancel();
    }
    if rx.linetypes_cut > 0 {
        let (n, max) = (rx.linetypes_cut, craft_dxf::lin_pat::MAX_LINETYPE_ELEMENTS);
        d.read_notes.push(if n == 1 {
            format!("DXF: 1 linetype has more than {max} dash elements; only its first {max} were read.")
        } else {
            format!("DXF: {n} linetypes have more than {max} dash elements; only the first {max} of each were read.")
        });
    }
    if rx.curves.cut > 0 {
        // Echoed on open, returned by OPEN and listed by the CLI, so a coarse boundary is never silent.
        let n = rx.curves.cut;
        let which = if n == 1 { "hatch has" } else { "hatches have" };
        d.read_notes.push(format!(
            "DXF: {n} {which} more boundary curve points than CADCraft reads from one file; past that, elliptic and spline edges were read coarsely."
        ));
    }
    // Defpoints never plots, in the layer table or in a saved layer state (a restore copies it).
    for l in d.layers.iter_mut().chain(d.layer_states.iter_mut().flat_map(|s| s.layers.iter_mut())) {
        l.plot &= !Layer::never_plots(&l.name);
    }
    d.skipped_records = skipped;
    // Every record is placed now, and an object holding a reserved handle keeps it from new
    // objects by itself. Kept, the set would be copied with every undo step of the drawing.
    d.reserved_handles.clear();
    remember_text_fits(&mut d);
    crate::dxf_table_content::read(&mut d);
    Ok(d)
}

/// Viewport ids another program left unknown (ZWCAD writes 69 = -1, read as 0). A layout whose
/// viewports all lack an id gets them numbered in file order, as DWG readers do; when only
/// some lack one and none is 1, the first viewport is the sheet and gets id 1. Either way the
/// sheet keeps id 1, so saving does not add a second sheet viewport ahead of it (#1463). A layout
/// whose generated sheet (PAPERVIEW) the reader just dropped is left alone: none of its viewports
/// is the sheet, and numbering one as 1 would lose the generated sheet on the next save.
fn number_unknown_viewport_ids(d: &mut Drawing, sheet_dropped: &std::collections::HashSet<String>) {
    for l in d.layouts.iter_mut().filter(|l| !sheet_dropped.contains(&l.name)) {
        let mut vps: Vec<Entity> = l.entities.iter().filter(|e| matches!(&e.kind, EntityKind::Viewport(_))).map(|e| (**e).clone()).collect();
        let id = |e: &Entity| if let EntityKind::Viewport(v) = &e.kind { v.id } else { 0 };
        if vps.iter().all(|e| id(e) == 0) {
            for (i, e) in vps.iter_mut().enumerate() {
                if let EntityKind::Viewport(v) = &mut e.kind {
                    v.id = i as u32 + 1;
                }
            }
        } else if vps.iter().all(|e| id(e) != 1) && vps.first().is_some_and(|e| id(e) == 0) {
            if let Some(EntityKind::Viewport(v)) = vps.first_mut().map(|e| &mut e.kind) {
                v.id = 1;
            }
        } else {
            continue;
        }
        for e in vps {
            l.entities.replace(e);
        }
    }
}

/// Capture after all tables and entity fixups, including files whose tables follow entities.
fn remember_text_fits(d: &mut Drawing) {
    let mut fits = std::collections::BTreeMap::new();
    let mut tags = std::collections::BTreeMap::new();
    let mut styles = std::collections::BTreeMap::<String, std::sync::Arc<cadcraft_doc::TextStyle>>::new();
    for e in d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).chain(d.blocks.values().flat_map(|b| b.entities.iter())) {
        let texts: Vec<&Text> = match &e.kind {
            EntityKind::Text(t) => vec![t],
            EntityKind::AttDef(a) => vec![&a.text],
            EntityKind::Insert(i) => i.attribs.iter().map(|a| &a.text).collect(),
            _ => continue,
        };
        // Aligned and fit text for their measured size; other justified text for its baseline
        // start (group 10), which the writer keeps only while the text is as it was read.
        if texts.iter().any(|t| !matches!((t.halign, t.valign), (HAlign::Left, VAlign::Baseline))) {
            // A definition with no default value draws its tag.
            if let EntityKind::AttDef(a) = &e.kind
                && a.text.value.is_empty()
            {
                tags.insert(e.handle, a.tag.clone());
            }
            // One copy of each style, shared by every text that names it.
            let mut style = |name: &str| {
                let copy = styles.entry(name.to_owned()).or_insert_with(|| std::sync::Arc::new(d.text_style(name).cloned().unwrap_or_default()));
                std::sync::Arc::clone(copy)
            };
            fits.insert(e.handle, texts.into_iter().map(|t| (t.clone(), style(&t.style))).collect());
        }
    }
    let foreign = std::sync::Arc::make_mut(&mut d.foreign);
    foreign.text_fits = fits;
    foreign.text_fit_tags = tags;
}

/// An entity from the groups of a DXF record of type `kind` (without its `0` group), as the
/// reader makes it, with plain strings as [`crate::entity_groups`] gives them (not the file's
/// `^ ` escapes). AutoLISP's `entmake` and `entmod` are built on it.
pub fn entity_from_groups(kind: &str, tags: &[Tag]) -> Option<(Common, EntityKind)> {
    // AutoLISP's strings are plain: escape them as the file has them (see `entity_groups`).
    let mut tags = tags.to_vec();
    place_list_common_groups(kind, &mut tags);
    drop_hatch_list_z(kind, &mut tags);
    mtext_dxf::map_text_groups(kind, &mut tags, mtext_dxf::encode_line);
    entity(&kind.to_ascii_uppercase(), &tags)
}

/// A HATCH's boundary, edge and seed points are 2D in a file, and the hatch reader takes each
/// group by its place. An entity list holds a point as one group, and its groups come here with
/// a z (30 to 33) for every point, which put the reader off: the hatch's own `entget` list made
/// no hatch (#4784). Drop them after the loop count (91), where a hatch has no such group of its
/// own; the z of the elevation point is before it and stays.
fn drop_hatch_list_z(kind: &str, tags: &mut Vec<Tag>) {
    if !kind.eq_ignore_ascii_case("HATCH") {
        return;
    }
    let Some(loops) = tags.iter().position(|t| t.code == 91) else { return };
    let mut index = 0;
    tags.retain(|t| {
        index += 1;
        index <= loops || !(30..=33).contains(&t.code)
    });
}

/// LISP can append common properties to an entget list (#3964, #4541). Put them back in
/// AcDbEntity, replacing any earlier value of the same property before the file reader sees it.
/// Of a code given more than once there, the last counts.
fn place_list_common_groups(kind: &str, tags: &mut Vec<Tag>) {
    let mut groups = common::outside_app(tags).take_while(|(_, t)| t.code != 101);
    if !groups.any(|(_, t)| t.code == 100 && t.str_ref() == Some("AcDbEntity")) {
        return;
    }
    let Some((subclass, _)) = groups.find(|(_, t)| t.code == 100 && t.str_ref() != Some("AcDbEntity")) else { return };
    // The 48 the MTEXT reader takes as the column width, found as the reader finds it: it stays
    // where it is, whatever else stands in the list after it.
    let column_width = if kind.eq_ignore_ascii_case("MTEXT") { mtext_dxf::column_width_index(tags) } else { None };
    let late: Vec<usize> =
        groups.filter(|(i, t)| matches!(t.code, 6 | 8 | 48 | 60 | 62 | 370 | 420 | 440) && Some(*i) != column_width).map(|(i, _)| i).collect();
    if late.is_empty() {
        return;
    }
    // The reader takes the first of a code: of a code given more than once, only the last stays.
    let mut seen = std::collections::HashSet::new();
    let mut keep = vec![false; tags.len()];
    for &i in late.iter().rev() {
        keep[i] = seen.insert(tags[i].code);
    }
    let mut is_late = vec![false; tags.len()];
    for &i in &late {
        is_late[i] = true;
    }
    // Colour has an indexed (62) and a true (420) form; either replaces the other.
    if seen.contains(&62) || seen.contains(&420) {
        seen.extend([62, 420]);
    }
    // The earlier values the late ones replace.
    let replaced: Vec<bool> = {
        let mut r = vec![false; tags.len()];
        for (i, t) in common::outside_app(tags) {
            r[i] = i < subclass && Some(i) != column_width && seen.contains(&t.code);
        }
        r
    };
    let mut head = Vec::with_capacity(subclass);
    let mut moved = Vec::with_capacity(seen.len());
    let mut rest = Vec::with_capacity(tags.len() - subclass);
    for (i, t) in std::mem::take(tags).into_iter().enumerate() {
        if replaced[i] {
            continue;
        }
        if is_late[i] {
            if keep[i] {
                moved.push(t);
            }
        } else if i < subclass {
            head.push(t);
        } else {
            rest.push(t);
        }
    }
    *tags = head;
    tags.extend(moved);
    tags.extend(rest);
}

#[cfg(test)]
mod cancel_tests {
    use super::{CANCEL_AFTER_LAST_CHECK, CANCEL_AT_RECORD, CANCEL_IN_PARSE, ReadControl, ReadStage, read_with_origin};
    use crate::IoError;

    /// A DXF with `n` lines in ENTITIES and one block holding `n` lines.
    fn lines(n: usize) -> String {
        let line = |i: usize| format!("0\nLINE\n8\n0\n10\n{i}\n20\n0\n30\n0\n11\n{i}\n21\n1\n31\n0\n");
        let body: String = (0..n).map(line).collect();
        format!(
            "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n70\n0\n10\n0\n20\n0\n30\n0\n{body}0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{body}0\nENDSEC\n0\nEOF\n"
        )
    }

    /// Read `bytes` as `name` with the read cancelled at record `at` (`None`: not cancelled).
    fn read_cancelled_at(bytes: &[u8], name: &str, at: Option<usize>, control: &ReadControl) -> crate::Result<cadcraft_doc::Drawing> {
        CANCEL_AT_RECORD.with(|c| c.set(at));
        let r = crate::read_controlled(bytes, name, control);
        CANCEL_AT_RECORD.with(|c| c.set(None));
        r
    }

    #[test]
    fn an_uncancelled_controlled_read_is_the_same_read_and_ends_finishing() {
        let dxf = lines(600);
        let control = ReadControl::new();
        let d = read_cancelled_at(dxf.as_bytes(), "plan.dxf", None, &control).unwrap();
        let plain = crate::read(dxf.as_bytes(), "plan.dxf").unwrap();
        assert_eq!(d.model.len(), 600);
        assert_eq!(d.model.len(), plain.model.len());
        assert_eq!(d.block("B").map(|b| b.entities.len()), Some(600));
        assert_eq!(control.progress(), (ReadStage::Finishing, None));
    }

    #[test]
    fn a_read_cancelled_before_it_starts_reads_nothing() {
        let control = ReadControl::new();
        control.cancel();
        assert!(matches!(read_cancelled_at(lines(10).as_bytes(), "plan.dxf", None, &control), Err(IoError::Cancelled)));
        assert_eq!(control.progress(), (ReadStage::Starting, None));
    }

    /// A cancel that comes while the text is split into groups is reported as a cancel, even when
    /// the text then turns out not to be a drawing.
    #[test]
    fn a_cancel_while_splitting_the_text_is_a_cancel_not_a_format_error() {
        let not_a_drawing = b"0\nEOF\n";
        let r = read_with_origin(not_a_drawing, false, &ReadControl::new());
        assert!(matches!(r, Err(IoError::Format(_))), "not cancelled, it is no drawing: {:?}", r.err());
        let control = ReadControl::new();
        control.cancel();
        let r = read_with_origin(not_a_drawing, false, &control);
        assert!(matches!(r, Err(IoError::Cancelled)), "{:?}", r.err());
        assert_eq!(control.progress().0, ReadStage::ParsingDxf);
    }

    /// A cancel that comes while the text is split into groups is a cancel even when the split
    /// then fails.
    #[test]
    fn a_cancel_during_a_failing_split_is_a_cancel() {
        let not_groups = b"abc\nx\n";
        let r = read_with_origin(not_groups, false, &ReadControl::new());
        assert!(matches!(r, Err(IoError::Format(_))), "not cancelled, the split fails: {:?}", r.err());
        let control = ReadControl::new();
        CANCEL_IN_PARSE.with(|c| c.set(true));
        let r = read_with_origin(not_groups, false, &control);
        CANCEL_IN_PARSE.with(|c| c.set(false));
        assert!(matches!(r, Err(IoError::Cancelled)), "{:?}", r.err());
        assert_eq!(control.progress().0, ReadStage::ParsingDxf);
    }

    /// A cancel that comes after the reader's last check (during its final pass) is a cancel, for
    /// a DWG as for a DXF: the read is checked once more after the reader returns.
    #[test]
    fn a_cancel_after_the_readers_last_check_is_a_cancel_for_a_dwg_too() {
        crate::dwg_worker::allow_in_process();
        let dxf = lines(10);
        let dwg = crate::write(&crate::read(dxf.as_bytes(), "plan.dxf").unwrap(), "plan.dwg").unwrap();
        for (bytes, name) in [(dxf.as_bytes(), "plan.dxf"), (dwg.as_slice(), "plan.dwg")] {
            assert!(crate::read_controlled(bytes, name, &ReadControl::new()).is_ok(), "{name}: uncancelled, it reads");
            CANCEL_AFTER_LAST_CHECK.with(|c| c.set(true));
            let r = crate::read_controlled(bytes, name, &ReadControl::new());
            CANCEL_AFTER_LAST_CHECK.with(|c| c.set(false));
            assert!(matches!(r, Err(IoError::Cancelled)), "{name}: {:?}", r.err());
        }
    }

    /// A DWG whose conversion fails stops at the conversion stage: that is where the card says
    /// the read was.
    #[test]
    fn a_dwg_read_names_its_conversion_stage() {
        crate::dwg_worker::allow_in_process();
        let mut bad = b"AC1032".to_vec();
        bad.resize(4096, 0);
        let control = ReadControl::new();
        let r = read_cancelled_at(&bad, "bad.dwg", None, &control);
        assert!(r.is_err() && !matches!(r, Err(IoError::Cancelled)), "{:?}", r.err());
        assert_eq!(control.progress(), (ReadStage::ConvertingDwg, None));
    }

    /// Cancelled partway through the records, the read stops there: it reports the records read
    /// before the cancel and never reaches the passes that put the drawing together.
    #[test]
    fn a_read_cancelled_partway_stops_among_the_records() {
        let dxf = lines(1000);
        for (at, why) in [(300, "in the block's records"), (1300, "in the entities after the block")] {
            let control = ReadControl::new();
            let r = read_cancelled_at(dxf.as_bytes(), "plan.dxf", Some(at), &control);
            assert!(matches!(r, Err(IoError::Cancelled)), "{why}: {:?}", r.err());
            let (stage, fraction) = control.progress();
            assert_eq!(stage, ReadStage::ReadingRecords, "{why}");
            let fraction = fraction.unwrap();
            assert!(fraction > 0.0 && fraction < 0.8, "{why}: stopped at {fraction}");
        }
    }

    /// The sections of a DXF with `n` layers in TABLES, `n` lines in ENTITIES and `n` dictionaries
    /// in OBJECTS, in that order, each with its SECTION and ENDSEC.
    fn tables_lines_objects_sections(n: usize) -> [String; 3] {
        let layers: String = (0..n).map(|i| format!("0\nLAYER\n2\nL{i}\n70\n0\n62\n7\n6\nCONTINUOUS\n")).collect();
        let lines: String = (0..n).map(|i| format!("0\nLINE\n8\n0\n10\n{i}\n20\n0\n30\n0\n11\n{i}\n21\n1\n31\n0\n")).collect();
        let objects: String = (0..n).map(|i| format!("0\nDICTIONARY\n5\n{:X}\n", 0x1000 + i)).collect();
        [
            format!("0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n70\n{n}\n{layers}0\nENDTAB\n0\nENDSEC\n"),
            format!("0\nSECTION\n2\nENTITIES\n{lines}0\nENDSEC\n"),
            format!("0\nSECTION\n2\nOBJECTS\n{objects}0\nENDSEC\n"),
        ]
    }

    /// Those sections, in `order` (indices into [`tables_lines_objects_sections`]).
    fn tables_lines_objects(n: usize, order: [usize; 3]) -> String {
        let parts = tables_lines_objects_sections(n);
        format!("{}0\nEOF\n", order.iter().map(|i| parts[*i].as_str()).collect::<String>())
    }

    /// The table and object records count and are checked as the block and entity records are:
    /// a cancel among them stops the read there, and the fraction shown moves through them. The
    /// sections can come in any order in a damaged file, and each counts as read when it is done.
    #[test]
    fn a_read_cancelled_among_table_or_object_records_stops_there() {
        let n = 1000;
        let normal = tables_lines_objects(n, [0, 1, 2]);
        let d = read_cancelled_at(normal.as_bytes(), "plan.dxf", None, &ReadControl::new()).unwrap();
        assert!(d.layers.len() > n && d.model.len() == n, "uncancelled, it reads every layer and line");
        // Records `n` each: the layers (TABLES), then the lines, then the dictionaries; `at` counts
        // from the first record of the first section read.
        let cases = [
            ([0, 1, 2], n / 2, (0.0, 1.0 / 3.0), "among the layers"),
            ([0, 1, 2], 2 * n + n / 2, (2.0 / 3.0, 1.0), "among the objects, read last"),
            // OBJECTS before ENTITIES: the dictionaries read so far count as done in the lines.
            ([0, 2, 1], 2 * n + n / 2, (2.0 / 3.0, 1.0), "among the lines, after the objects"),
        ];
        for (order, at, (lo, hi), why) in cases {
            let dxf = tables_lines_objects(n, order);
            let control = ReadControl::new();
            let r = read_cancelled_at(dxf.as_bytes(), "plan.dxf", Some(at), &control);
            assert!(matches!(r, Err(IoError::Cancelled)), "{why}: {:?}", r.err());
            let (stage, fraction) = control.progress();
            assert_eq!(stage, ReadStage::ReadingRecords, "{why}");
            let f = fraction.unwrap();
            assert!(f > lo && f < hi, "{why}: stopped at {f}");
        }
    }

    /// A cancel keeps its own error through the paths that otherwise replace a reader's error: a
    /// DXF under another extension (otherwise "unsupported file type").
    #[test]
    fn a_cancel_is_not_reported_as_another_error() {
        let dxf = lines(1000);
        let r = read_cancelled_at(dxf.as_bytes(), "plan.bin", Some(300), &ReadControl::new());
        assert!(matches!(r, Err(IoError::Cancelled)), "{:?}", r.err());
        assert!(read_cancelled_at(dxf.as_bytes(), "plan.bin", None, &ReadControl::new()).is_ok(), "uncancelled, it still opens");
    }

    /// A DWG: the conversion runs to its end, then the DXF it produced is read with the same
    /// checks, and a cancel there is a cancel, not "(in the DXF converted from this DWG)".
    #[test]
    fn a_dwg_cancelled_while_its_records_are_read_is_cancelled() {
        crate::dwg_worker::allow_in_process();
        let d = crate::read(lines(1000).as_bytes(), "plan.dxf").unwrap();
        let dwg = crate::write(&d, "plan.dwg").unwrap();
        let control = ReadControl::new();
        let r = read_cancelled_at(&dwg, "plan.dwg", Some(300), &control);
        assert!(matches!(r, Err(IoError::Cancelled)), "{:?}", r.err());
        assert_eq!(control.progress().0, ReadStage::ReadingRecords, "past the conversion, among the records");
        let control = ReadControl::new();
        let read = read_cancelled_at(&dwg, "plan.dwg", None, &control).unwrap();
        assert_eq!(read.model.len(), 1000);
        assert_eq!(control.progress(), (ReadStage::Finishing, None));
    }

    /// A file of empty blocks: no records between BLOCK and ENDBLK, so only the checks among the
    /// blocks themselves can see a cancel there.
    #[test]
    fn a_read_cancelled_among_empty_blocks_stops_there() {
        let blocks: String = (0..2000).map(|i| format!("0\nBLOCK\n2\nB{i}\n70\n0\n10\n0\n20\n0\n30\n0\n0\nENDBLK\n")).collect();
        let dxf =
            format!("0\nSECTION\n2\nBLOCKS\n{blocks}0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nPOINT\n8\n0\n10\n0\n20\n0\n30\n0\n0\nENDSEC\n0\nEOF\n");
        // BLOCK and ENDBLK count as records: 4000 of them, then the point. The progress shown is
        // the last check's before the one that saw the cancel (256 records earlier).
        for (at, low, high) in [(1000, 0.15, 0.3), (4000, 0.9, 1.0)] {
            let control = ReadControl::new();
            let r = read_cancelled_at(dxf.as_bytes(), "plan.dxf", Some(at), &control);
            assert!(matches!(r, Err(IoError::Cancelled)), "at {at}: {:?}", r.err());
            let (stage, fraction) = control.progress();
            assert_eq!(stage, ReadStage::ReadingRecords);
            let fraction = fraction.unwrap();
            assert!(fraction > low && fraction <= high, "at {at}: stopped at {fraction}");
        }
        let all = read_cancelled_at(dxf.as_bytes(), "plan.dxf", None, &ReadControl::new()).unwrap();
        assert_eq!((all.block("B1999").is_some(), all.model.len()), (true, 1));
    }

    /// The last entity's VERTEX or ATTRIB records are read in one run: a cancel there stops the
    /// run, not only the record after it.
    #[test]
    fn a_read_cancelled_in_a_long_run_of_vertices_or_attributes_stops_there() {
        let vertices: String = (0..2000).map(|i| format!("0\nVERTEX\n8\n0\n10\n{i}\n20\n0\n30\n0\n")).collect();
        let attribs: String = (0..2000).map(|i| format!("0\nATTRIB\n8\n0\n10\n0\n20\n0\n30\n0\n40\n1\n1\nv\n2\nT{i}\n70\n0\n")).collect();
        let block = "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n70\n0\n10\n0\n20\n0\n30\n0\n0\nENDBLK\n0\nENDSEC\n";
        for (last, why) in [
            (format!("0\nPOLYLINE\n8\n0\n66\n1\n70\n0\n{vertices}0\nSEQEND\n"), "vertices"),
            (format!("0\nINSERT\n8\n0\n2\nB\n66\n1\n10\n0\n20\n0\n30\n0\n{attribs}0\nSEQEND\n"), "attributes"),
        ] {
            let dxf = format!("{block}0\nSECTION\n2\nENTITIES\n{last}0\nENDSEC\n0\nEOF\n");
            let control = ReadControl::new();
            let r = read_cancelled_at(dxf.as_bytes(), "plan.dxf", Some(1000), &control);
            assert!(matches!(r, Err(IoError::Cancelled)), "{why}: {:?}", r.err());
            let fraction = control.progress().1.unwrap();
            assert!(fraction > 0.3 && fraction < 0.7, "{why}: stopped at {fraction}");
            let all = read_cancelled_at(dxf.as_bytes(), "plan.dxf", None, &ReadControl::new()).unwrap();
            assert_eq!(all.model.len(), 1, "{why}: uncancelled, the one entity");
        }
    }

    /// A cancel that comes while a DWG is converted is a cancel even when the conversion then
    /// fails.
    #[test]
    fn a_cancel_during_a_failing_dwg_conversion_is_a_cancel() {
        crate::dwg_worker::allow_in_process();
        let mut bad = b"AC1032".to_vec();
        bad.resize(4096, 0);
        let control = ReadControl::new();
        crate::CANCEL_IN_DECODE.with(|c| c.set(true));
        let r = crate::read_controlled(&bad, "bad.dwg", &control);
        crate::CANCEL_IN_DECODE.with(|c| c.set(false));
        assert!(matches!(r, Err(IoError::Cancelled)), "{:?}", r.err());
        assert_eq!(control.progress(), (ReadStage::ConvertingDwg, None));
    }
}

#[cfg(test)]
mod table_budget_tests {
    use super::*;
    /// Build synthetic table tags with a requested row and column count for allocation-budget checks.
    fn table_tags(rows: i64, cols: i64) -> Vec<Tag> {
        vec![Tag::s(100, "AcDbTable"), Tag::i(91, rows), Tag::i(92, cols), Tag::i(171, 1), Tag::s(1, "cell")]
    }
    /// A table that cannot fit allocates no cell grid, while a smaller table spends only its cell count.
    #[test]
    fn exhausted_budget_rejects_before_materializing_cells() {
        let mut left = 3;
        let table = acad_table(&table_tags(2, 2), &mut left);
        assert!(table.cells.is_empty() && table.row_heights.is_empty() && table.col_widths.is_empty());
        assert_eq!(left, 3);
        let table = acad_table(&table_tags(1, 2), &mut left);
        assert_eq!(table.cells[0].len(), 2);
        assert_eq!(left, 1);
    }
    /// Tables in blocks and repeated entity sections consume one document-wide cell allowance.
    #[test]
    fn blocks_and_entity_sections_share_one_budget() {
        let table = "0\nACAD_TABLE\n100\nAcDbTable\n91\n1\n92\n2\n171\n1\n1\ncell\n";
        let dxf = format!(
            "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nTEST\n10\n0\n20\n0\n{table}0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{table}0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{table}0\nENDSEC\n0\nEOF\n"
        );
        let d = read_budgeted(dxf.as_bytes(), 2, hatch::MAX_READ_CURVE_POINTS, None, false, &ReadControl::default()).unwrap();
        let block = d.block("TEST").unwrap();
        let count = |e: &Entity| match &e.kind {
            EntityKind::Table(t) => t.cells.iter().map(Vec::len).sum::<usize>(),
            _ => 0,
        };
        assert_eq!(block.entities.iter().map(|e| count(e)).sum::<usize>(), 2);
        assert_eq!(d.model.iter().map(|e| count(e)).sum::<usize>(), 0);
    }
}

#[cfg(test)]
mod hatch_budget_tests {
    use super::*;

    /// The groups of the first HATCH record of a DXF text.
    fn hatch_record(text: &str) -> Vec<(i32, String)> {
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        lines
            .chunks(2)
            .filter_map(|p| Some((p.first()?.parse::<i32>().ok()?, p.get(1)?.to_string())))
            .skip_while(|(c, v)| !(*c == 0 && v == "HATCH"))
            .skip(1)
            .take_while(|(c, _)| *c != 0)
            .collect()
    }

    /// A hatch read coarsely because the curve allowance was spent still saves its spline edge as
    /// the file gave it, until the boundary is edited: then the coarse form is what is written.
    #[test]
    fn a_coarsely_read_hatch_saves_its_spline_edge_until_edited() {
        let source = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
            0\nHATCH\n5\n100\n100\nAcDbEntity\n8\n0\n100\nAcDbHatch\n2\nSOLID\n70\n1\n91\n1\n92\n1\n93\n2\n\
            72\n4\n94\n3\n73\n0\n74\n0\n95\n8\n96\n4\n40\n0\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n40\n1\n\
            10\n0\n20\n0\n10\n2\n20\n6\n10\n8\n20\n6\n10\n10\n20\n0\n72\n1\n10\n10\n20\n0\n11\n0\n21\n0\n97\n0\n\
            75\n0\n76\n1\n98\n0\n0\nENDSEC\n0\nEOF\n";
        let mut d = read_budgeted(source.as_bytes(), 4_000_000, 0, None, false, &ReadControl::default()).unwrap();
        // The control polygon and the line, not the sampled curve.
        assert!(hatch_points(&d) <= 5, "read coarsely");

        let opts = crate::SaveOptions { version: Some(crate::Version::R2018), binary: false };
        let save = |d: &Drawing| hatch_record(&String::from_utf8(crate::write_with(d, "x.dxf", &opts).unwrap()).unwrap());
        let edges = |groups: &[(i32, String)]| groups.iter().filter(|(c, _)| *c == 40).count();
        let kept = save(&d);
        assert!(kept.iter().any(|(c, v)| *c == 72 && v == "4"), "the spline edge");
        assert_eq!(edges(&kept), 8, "its knots");

        let handle = d.model.iter().next().unwrap().handle;
        d.modify_entity(handle, |e| {
            if let EntityKind::Hatch(h) = &mut e.kind {
                h.loops[0].vertices[0].p.y -= 1.0;
            }
        })
        .unwrap();
        let edited = save(&d);
        assert_eq!(edges(&edited), 0, "no spline edge");
        assert!(edited.iter().any(|(c, v)| *c == 93 && v != "2"), "written as the polyline it was read into");
    }

    /// A HATCH of `edges` strongly curved degree-3 spline edges: a dozen groups each, sampled
    /// into thousands of points.
    fn spline_hatch(edges: usize) -> String {
        spline_hatch_flagged(edges, 0)
    }

    /// [`spline_hatch`] with the loop's type flags (group 92) given.
    fn spline_hatch_flagged(edges: usize, flags: i32) -> String {
        let mut s = format!("0\nHATCH\n2\nSOLID\n70\n1\n91\n1\n92\n{flags}\n93\n{edges}\n");
        for _ in 0..edges {
            s.push_str("72\n4\n94\n3\n73\n0\n74\n0\n95\n8\n96\n4\n");
            for k in [0, 0, 0, 0, 1, 1, 1, 1] {
                s.push_str(&format!("40\n{k}\n"));
            }
            for (x, y) in [(0.0, 0.0), (1e6, 1e6), (2e6, -1e6), (3e6, 0.0)] {
                s.push_str(&format!("10\n{x}\n20\n{y}\n"));
            }
        }
        s
    }

    fn hatch_points(d: &Drawing) -> usize {
        let points = |e: &Entity| match &e.kind {
            EntityKind::Hatch(h) => h.loops.iter().map(|l| l.vertices.len()).sum::<usize>(),
            _ => 0,
        };
        d.model.iter().map(|e| points(e)).sum()
    }

    /// Two hatches share the file's curve-point budget (#1922): past it their spline edges are
    /// read as their control points, and opening the file says so.
    #[test]
    fn hatch_curves_stop_at_the_read_budget_and_say_so() {
        let dxf = format!("0\nSECTION\n2\nENTITIES\n{}{}0\nENDSEC\n0\nEOF\n", spline_hatch(10), spline_hatch(10));
        let full = read_budgeted(dxf.as_bytes(), 4_000_000, hatch::MAX_READ_CURVE_POINTS, None, false, &ReadControl::default()).unwrap();
        assert!(full.read_notes.is_empty(), "{:?}", full.read_notes);
        assert!(hatch_points(&full) > 20_000, "{}", hatch_points(&full));
        let d = read_budgeted(dxf.as_bytes(), 4_000_000, 1000, None, false, &ReadControl::default()).unwrap();
        // The budget is checked before each edge: the last one sampled may pass it by its own
        // points (at most about 4,000); every edge after it is its four control points.
        assert!(hatch_points(&d) <= 1000 + 4001 + 20 * 4, "{}", hatch_points(&d));
        assert_eq!(d.model.len(), 2);
        assert!(matches!(d.read_notes.as_slice(), [note] if note.contains("2 hatches")), "{:?}", d.read_notes);
    }

    /// A loop flagged as not closed is dropped on read, so its spline edges spend none of the
    /// file's curve-point budget and cause no coarse-read note: the closed hatch after it is
    /// still sampled in full.
    #[test]
    fn a_not_closed_loop_spends_none_of_the_read_budget() {
        let dxf = format!("0\nSECTION\n2\nENTITIES\n{}{}0\nENDSEC\n0\nEOF\n", spline_hatch_flagged(10, 32), spline_hatch(1));
        let d = read_budgeted(dxf.as_bytes(), 4_000_000, 1000, None, false, &ReadControl::default()).unwrap();
        assert_eq!(d.model.len(), 2);
        // One edge sampled in full is far more than its four control points.
        assert!(hatch_points(&d) > 4, "{}", hatch_points(&d));
        assert!(d.read_notes.is_empty(), "{:?}", d.read_notes);
    }

    /// A loop flagged as not closed (92 = 33) of a curve from (0,0) to (10,0) with a control point
    /// of next to no weight a million units away, and a line that starts half a unit from its end:
    /// the first, coarse check lets it pass, the curve sampled in full shows the gap.
    fn far_control_hatch() -> String {
        "0\nHATCH\n2\nSOLID\n70\n1\n91\n1\n92\n33\n93\n2\n\
         72\n4\n94\n2\n73\n1\n74\n0\n95\n6\n96\n3\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n\
         10\n0\n20\n0\n42\n1\n10\n0\n20\n1000000\n42\n0.000001\n10\n10\n20\n0\n42\n1\n\
         72\n1\n10\n10\n20\n0.5\n11\n0\n21\n0\n"
            .to_string()
    }

    /// The curve points a loop left out after the second check took are given back, so the hatch
    /// after it is still sampled in full and nothing says a read was coarse.
    #[test]
    fn a_not_closed_loop_the_second_check_leaves_out_gives_back_its_points() {
        let dxf = format!("0\nSECTION\n2\nENTITIES\n{}{}0\nENDSEC\n0\nEOF\n", far_control_hatch(), spline_hatch(1));
        let d = read_budgeted(dxf.as_bytes(), 4_000_000, 1, None, false, &ReadControl::default()).unwrap();
        assert_eq!(d.model.len(), 2);
        assert!(hatch_points(&d) > 4, "{}", hatch_points(&d));
        assert!(d.read_notes.is_empty(), "{:?}", d.read_notes);
    }

    /// With no allowance left the curve can't be sampled to see the gap: the loop stays out, as
    /// it does when the check shows the gap, and the coarse check is no coarse read of the file.
    #[test]
    fn a_not_closed_loop_is_left_out_when_its_curves_cannot_be_sampled() {
        let dxf = format!("0\nSECTION\n2\nENTITIES\n{}0\nENDSEC\n0\nEOF\n", far_control_hatch());
        let d = read_budgeted(dxf.as_bytes(), 4_000_000, 0, None, false, &ReadControl::default()).unwrap();
        assert_eq!(d.model.len(), 1);
        assert_eq!(hatch_points(&d), 0);
        assert!(d.read_notes.is_empty(), "{:?}", d.read_notes);
    }
}

#[cfg(test)]
mod entity_list_tests {
    use super::*;
    /// Vertices, attributes and SEQEND fold into the record before them, so they reserve no slots.
    #[test]
    fn follower_records_reserve_no_entity_slots() -> Result<()> {
        let rec = |kind: &str, tags: Vec<Tag>| (kind.to_string(), tags);
        let mut recs = vec![rec("POLYLINE", vec![Tag::s(8, "0"), Tag::i(66, 1)])];
        for x in 0..200 {
            recs.push(rec("VERTEX", vec![Tag::s(8, "0"), Tag::f(10, f64::from(x)), Tag::f(20, 0.0)]));
        }
        recs.push(rec("SEQEND", vec![Tag::s(8, "0")]));
        recs.push(rec("LINE", vec![Tag::s(8, "0"), Tag::f(11, 1.0)]));
        let recs: Vec<(String, &[Tag])> = recs.iter().map(|(kind, tags)| (kind.clone(), tags.as_slice())).collect();
        let mut d = Drawing::new_imperial();
        let (mut rx, mut skipped, mut cells) = (Rx::default(), 0, 100);
        let (mut seen, reserved) = (HashSet::new(), HashSet::new());
        let mut hp = HandlePolicy { seen: &mut seen, reserved: &reserved, source_wins: true };
        let out = parse_entities(&recs, &mut d, &mut rx, &mut skipped, &mut cells, &mut hp)?;
        assert_eq!(out.len(), 2, "the polyline and the line");
        assert!(out.capacity() < 10, "capacity {}", out.capacity());
        Ok(())
    }

    /// The reservation stops at its cap, and one that can't be had is an error, not an abort.
    #[test]
    fn entity_list_reservation_is_capped_and_fallible() -> Result<()> {
        use document::entity_list;
        assert_eq!(entity_list(100, 8)?.capacity(), 8);
        assert_eq!(entity_list(5, 8)?.capacity(), 5);
        assert_eq!(entity_list(0, 8)?.capacity(), 0);
        assert!(matches!(entity_list(usize::MAX / 2, usize::MAX), Err(IoError::Format(m)) if m.contains("out of memory")));
        Ok(())
    }

    /// Past the reservation cap a list grows as entities come, but no further than its records
    /// can fill: a last doubling would leave up to half of it spare, memory a drawing near the
    /// limit doesn't have.
    #[test]
    fn a_long_entity_list_ends_within_its_record_count() -> Result<()> {
        let n = document::MAX_RESERVED_ENTITIES + 100;
        let line = vec![Tag::s(8, "0"), Tag::f(11, 1.0)];
        let recs: Vec<(String, &[Tag])> = (0..n).map(|_| ("LINE".to_string(), line.as_slice())).collect();
        let mut d = Drawing::new_imperial();
        let (mut rx, mut skipped, mut cells) = (Rx::default(), 0, 100);
        let (mut seen, reserved) = (HashSet::new(), HashSet::new());
        let mut hp = HandlePolicy { seen: &mut seen, reserved: &reserved, source_wins: true };
        let out = parse_entities(&recs, &mut d, &mut rx, &mut skipped, &mut cells, &mut hp)?;
        assert_eq!(out.len(), n);
        assert!(out.capacity() <= recs.len(), "room for {} entities from {} records", out.capacity(), recs.len());
        Ok(())
    }

    /// A full list doubles below its record count, stops at the count, and doubles again past it
    /// (a mesh's faces); room for many at once is room for all of them. A reservation that can't
    /// be had, or one past the test ceiling, is an error rather than an abort.
    #[test]
    fn entity_room_doubles_up_to_the_record_count() -> Result<()> {
        use document::{entity_list, entity_room};
        let (common, kind) = entity("LINE", &[Tag::s(8, "0")]).expect("a line");
        let full = |n: usize| -> Result<Vec<(Option<String>, bool, Entity)>> {
            let mut v = entity_list(n, n)?;
            v.extend((1..=n as u64).map(|h| (None, false, Entity { handle: Handle(h), common: common.clone(), kind: kind.clone() })));
            Ok(v)
        };
        let room = |n: usize, records: usize, more: usize| -> Result<usize> {
            let mut v = full(n)?;
            entity_room(&mut v, records, more, None)?;
            Ok(v.capacity())
        };
        assert!(room(4, 100, 1)? >= 8, "below the count a full list doubles");
        assert_eq!(room(64, 100, 1)?, 100, "and stops at the count");
        assert!(room(100, 100, 1)? >= 200, "past the count it doubles again");
        assert!(room(4, 100, 300)? >= 304, "room for a mesh's faces comes at once");
        let mut v = full(4)?;
        entity_room(&mut v, 100, 4, None)?;
        let (cap, free) = (v.capacity(), v.capacity() - v.len());
        entity_room(&mut v, 100, free, None)?;
        assert_eq!(v.capacity(), cap, "room already there asks for nothing more");
        let mut v = full(1)?;
        assert!(matches!(entity_room(&mut v, usize::MAX, usize::MAX / 2, None), Err(IoError::Format(m)) if m.contains("out of memory")));
        let mut v = full(4)?;
        assert!(matches!(entity_room(&mut v, 100, 1, Some(7)), Err(IoError::Format(m)) if m.contains("out of memory")));
        entity_room(&mut v, 100, 1, Some(8))?;
        Ok(())
    }

    /// A polygon mesh's faces join the list together, so room for all of them is asked for at
    /// once: faces past a refused reservation are an error, not grown into by a push.
    #[test]
    fn a_mesh_asks_room_for_all_its_faces() -> Result<()> {
        let rec = |kind: &str, tags: Vec<Tag>| (kind.to_string(), tags);
        let mut recs = vec![rec("POLYLINE", vec![Tag::s(8, "0"), Tag::i(66, 1), Tag::i(70, 16), Tag::i(71, 3), Tag::i(72, 3)])];
        for i in 0..9 {
            recs.push(rec(
                "VERTEX",
                vec![Tag::s(8, "0"), Tag::i(70, 64), Tag::f(10, f64::from(i % 3)), Tag::f(20, f64::from(i / 3)), Tag::f(30, 0.0)],
            ));
        }
        recs.push(rec("SEQEND", vec![Tag::s(8, "0")]));
        let recs: Vec<(String, &[Tag])> = recs.iter().map(|(kind, tags)| (kind.clone(), tags.as_slice())).collect();
        let parse = |refused_past| {
            let mut d = Drawing::new_imperial();
            let (mut rx, mut skipped, mut cells) = (Rx { entities_refused_past: refused_past, ..Rx::default() }, 0, 100);
            let (mut seen, reserved) = (HashSet::new(), HashSet::new());
            let mut hp = HandlePolicy { seen: &mut seen, reserved: &reserved, source_wins: true };
            parse_entities(&recs, &mut d, &mut rx, &mut skipped, &mut cells, &mut hp)
        };
        assert_eq!(parse(None)?.len(), 4, "a 3 by 3 mesh has 4 faces");
        assert_eq!(parse(Some(4))?.len(), 4);
        assert!(matches!(parse(Some(3)), Err(IoError::Format(m)) if m.contains("out of memory")));
        Ok(())
    }

    /// Each list checks the drawing has room for it before it moves in: ENTITIES, and model
    /// space, paper space and other blocks alike. A refused check stops the read with an error.
    #[test]
    fn each_list_checks_its_room_before_it_moves_into_the_drawing() {
        let lines = "0\nLINE\n8\n0\n11\n1\n".repeat(3);
        let block = |name: &str| format!("0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\n{name}\n10\n0\n20\n0\n{lines}0\nENDBLK\n0\nENDSEC\n0\nEOF\n");
        let files = [format!("0\nSECTION\n2\nENTITIES\n{lines}0\nENDSEC\n0\nEOF\n"), block("*Model_Space"), block("*Paper_Space"), block("B")];
        for dxf in &files {
            let open =
                |refused_past| read_budgeted(dxf.as_bytes(), 4_000_000, hatch::MAX_READ_CURVE_POINTS, refused_past, false, &ReadControl::default());
            let d = open(Some(3)).unwrap();
            let in_layouts: usize = d.layouts.iter().map(|l| l.entities.len()).sum();
            assert_eq!(d.model.len() + in_layouts + d.block("B").map_or(0, |b| b.entities.len()), 3, "{dxf}");
            assert!(matches!(open(Some(2)), Err(IoError::Format(m)) if m.contains("out of memory")), "{dxf}");
        }
    }
}

#[cfg(test)]
mod dwg_spline_tests {
    use super::*;

    /// A DXF converted from DWG holding one uniform-spacing SPLINE with these fit points, and the
    /// converter's control points and knots for them.
    fn dwg_spline(fit: &[Vec2], converted: &cadcraft_geom::Spline, closed: bool) -> cadcraft_geom::Spline {
        let mut s = format!(
            "0\nSECTION\n2\nENTITIES\n0\nSPLINE\n8\n0\n70\n{}\n71\n3\n72\n{}\n73\n{}\n74\n{}\n",
            8 | 128 | u8::from(closed),
            converted.knots.len(),
            converted.control.len(),
            fit.len()
        );
        for k in &converted.knots {
            s.push_str(&format!("40\n{k}\n"));
        }
        for c in &converted.control {
            s.push_str(&format!("10\n{}\n20\n{}\n30\n0\n", c.x, c.y));
        }
        for p in fit {
            s.push_str(&format!("11\n{}\n21\n{}\n31\n0\n", p.x, p.y));
        }
        s.push_str("0\nENDSEC\n0\nEOF\n");
        let d = read_with_origin(s.as_bytes(), true, &ReadControl::default()).unwrap();
        let Some(EntityKind::Spline(sp)) = d.model.iter().next().map(|e| &e.kind) else { panic!("no spline") };
        sp.clone()
    }

    #[expect(clippy::cast_precision_loss, reason = "The fit point count is bounded by MAX_INTERP_POINTS + 1, so it is exact as f64.")]
    fn zigzag(n: usize) -> (Vec<Vec2>, cadcraft_geom::Spline) {
        let fit: Vec<Vec2> = (0..n).map(|i| Vec2::new(i as f64, (i % 3) as f64)).collect();
        let converted = cadcraft_geom::Spline::from_control(fit.iter().map(|p| *p + Vec2::new(0.0, 1.0)).collect(), 3);
        (fit, converted)
    }

    /// A DWG fit spline with uniform spacing and more fit points than the fitter interpolates keeps
    /// the converter's curve, which passes through them, rather than one that makes them its
    /// control points, and keeps the spacing for later refits.
    #[test]
    fn a_dwg_spline_with_more_fit_points_than_are_interpolated_keeps_the_converted_curve() {
        let (fit, converted) = zigzag(cadcraft_geom::MAX_INTERP_POINTS + 1);
        for closed in [false, true] {
            let sp = dwg_spline(&fit, &converted, closed);
            assert_eq!(sp.control, converted.control, "closed={closed}");
            assert_eq!(sp.knots, converted.knots, "closed={closed}");
            assert_eq!(sp.fit_opts.knots, cadcraft_geom::KnotParam::Uniform, "closed={closed}");
        }
    }

    /// An open fit of exactly as many points as the fitter interpolates is still rebuilt with the
    /// spacing the file gives, not kept as the converter's curve.
    #[test]
    fn an_open_dwg_spline_at_the_fit_point_limit_is_rebuilt_with_its_spacing() {
        let (fit, converted) = zigzag(cadcraft_geom::MAX_INTERP_POINTS);
        let sp = dwg_spline(&fit, &converted, false);
        assert_ne!(sp.control, converted.control, "rebuilt, not the converter's curve");
        assert_eq!(sp.fit_opts.knots, cadcraft_geom::KnotParam::Uniform);
    }
}
