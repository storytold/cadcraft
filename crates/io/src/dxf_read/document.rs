use std::collections::HashSet;

use super::common::T;
use super::entities::{entity_extras, entity_plot_style, entity_with_table_budget, insert_attribs, polyline_entity, reference_left_tilted};
use super::objects::{MAX_OBJECTS, Objects, page_setup};
use super::{
    Block, BlockDef, Color, Common, Drawing, Entity, EntityKind, Handle, HashMap, Layout, LayoutDef, Lineweight, Rx, Tag, Vec2, record_slices,
};
use crate::{IoError, Result};

/// Allocate an entity handle that is unique within the DXF, including against handles assigned
/// to earlier malformed or generated entities.
fn fresh_entity_handle(d: &mut Drawing, seen: &mut HashSet<Handle>, reserved: &HashSet<Handle>) -> Handle {
    // The seed saturates at `u64::MAX`: once a file uses that handle, `new_handle` keeps
    // returning it and a plain retry loop would never terminate. Stop as soon as it stops
    // advancing.
    let mut previous = None;
    loop {
        let h = d.new_handle();
        if !reserved.contains(&h) && seen.insert(h) {
            return h;
        }
        if previous == Some(h) {
            break;
        }
        previous = Some(h);
    }
    // Every value the seed can still reach is taken, so scan from the bottom: the occupied set
    // is finite, which guarantees a free handle within its size plus one candidates.
    let limit = seen.len().saturating_add(reserved.len()).saturating_add(1);
    let mut candidate = 1u64;
    for _ in 0..limit {
        let h = Handle(candidate);
        if !reserved.contains(&h) && seen.insert(h) {
            return h;
        }
        candidate = candidate.saturating_add(1);
    }
    // Unreachable in practice (pigeonhole over the finite occupied set); never lose the entity.
    d.new_handle()
}

/// How an ENTITIES list assigns handles: the handles already seen anywhere in the file, the
/// ones the block records reserved, and whether a record's own handle beats the reservation.
pub(super) struct HandlePolicy<'a> {
    pub seen: &'a mut HashSet<Handle>,
    pub reserved: &'a HashSet<Handle>,
    pub source_wins: bool,
}

/// Most entities an entity list reserves room for before its records are read. The record count
/// is bounded by the tag limit, but a file of tiny records could still ask for gigabytes (an
/// entry takes several hundred bytes) before any record is admitted. Drawings of up to this many
/// entities are sized in one step; larger ones grow as entities are admitted ([`entity_room`]).
/// At the cap the reservation is about 46 MiB (728 bytes an entry on 64-bit targets).
pub(super) const MAX_RESERVED_ENTITIES: usize = 1 << 16;

/// The error for memory the allocator refused: the read stops with it, where an ordinary push
/// would abort the process.
pub(super) fn out_of_memory(n: usize, what: &str) -> IoError {
    IoError::Format(format!("DXF: out of memory reserving {n} {what}"))
}

/// An empty entity list with room for `records` entities, or `cap` if that is fewer. A refused
/// reservation is an error rather than an abort.
pub(super) fn entity_list(records: usize, cap: usize) -> Result<Vec<(Option<String>, bool, Entity)>> {
    let mut out = Vec::new();
    let n = records.min(cap);
    out.try_reserve_exact(n).map_err(|_| out_of_memory(n, "entities"))?;
    Ok(out)
}

/// Make room for `n` more entities in `out`, a list read from `records` records (followers not
/// counted). A full list doubles, as a push would, but no further than its records can fill, so
/// it ends at about its final length rather than with a last doubling's spare half; only the
/// faces of a polygon mesh take it past that count, and from there it doubles as usual. A
/// reservation the allocator refuses, or one past `refused_past` (set only by tests), is an
/// error rather than an abort.
pub(super) fn entity_room(out: &mut Vec<(Option<String>, bool, Entity)>, records: usize, n: usize, refused_past: Option<usize>) -> Result<()> {
    let needed = out.len().saturating_add(n);
    if needed <= out.capacity() {
        return Ok(());
    }
    let fill = if records > out.len() { records } else { usize::MAX };
    let target = out.capacity().saturating_mul(2).min(fill).max(needed);
    if refused_past.is_some_and(|most| target > most) {
        return Err(out_of_memory(target, "entities"));
    }
    out.try_reserve_exact(target - out.len()).map_err(|_| out_of_memory(target, "entities"))
}

/// Add the list a section gives to those read before it (a damaged file may repeat a section,
/// #865). The first list is taken as it is, not copied; a later one is added in a fallible
/// reservation.
pub(super) fn append<T>(all: &mut Vec<T>, more: Vec<T>, what: &str) -> Result<()> {
    if all.is_empty() {
        *all = more;
        return Ok(());
    }
    all.try_reserve(more.len()).map_err(|_| out_of_memory(all.len().saturating_add(more.len()), what))?;
    all.extend(more);
    Ok(())
}

/// Check, before entities read into a list move into the drawing, that the drawing has room for
/// `n` of them as it keeps them: each in a shared allocation of its own, with a slot in its
/// space's draw order and an entry in that space's handle index. Those allocations are small and
/// can't report failure, and the list holds its copy until the last one is made, so their memory
/// is asked for here in one fallible reservation and given back at once for them to use. It is a
/// check, not a guarantee (the sizes below are estimates), but a drawing whose entities clearly
/// don't fit stops with an error rather than aborting part way through. Past `refused_past` (set
/// only by tests) the room is refused too.
fn room_to_place(n: usize, refused_past: Option<usize>) -> Result<()> {
    if refused_past.is_some_and(|most| n > most) {
        return Err(out_of_memory(n, "entities in the drawing"));
    }
    // The shared allocation (its two counts and the entity) and about what an allocator adds to
    // each allocation, the draw-order slot, and an index entry with the spare room a hash table
    // keeps.
    const PER_ENTITY: usize = size_of::<Entity>() + 4 * size_of::<usize>() + size_of::<std::sync::Arc<Entity>>() + 2 * size_of::<(Handle, u32)>();
    let mut probe: Vec<u8> = Vec::new();
    probe.try_reserve_exact(n.saturating_mul(PER_ENTITY)).map_err(|_| out_of_memory(n, "entities in the drawing"))
}

pub(super) fn parse_entities(
    recs: &[(String, &[Tag])],
    d: &mut Drawing,
    rx: &mut Rx,
    skipped: &mut usize,
    table_cells_left: &mut usize,
    hp: &mut HandlePolicy<'_>,
) -> Result<Vec<(Option<String>, bool, Entity)>> {
    // Every record but a polyline's vertices, a reference's attributes and their SEQEND becomes
    // at most one entity (`recs` is already in memory, bounded by the tag limit), so the list is
    // sized once rather than moved at every doubling, up to MAX_RESERVED_ENTITIES; past that, and
    // for mesh faces past the count, it grows fallibly as entities are admitted (`entity_room`).
    let records = recs.iter().filter(|(kind, _)| !matches!(kind.as_str(), "VERTEX" | "ATTRIB" | "SEQEND")).count();
    let mut out = entity_list(records, MAX_RESERVED_ENTITIES)?;
    let mut i = 0;
    let mut next_check = 0;
    while let Some((kind, tags)) = recs.get(i) {
        // A record can take the ones after it (a polyline's vertices), so `i` can jump.
        if i >= next_check {
            rx.check_record(i)?;
            next_check = i + Rx::RECORDS_PER_CHECK;
        }
        let t = T(tags);
        let owner = crate::dxf_ext::owner(tags);
        let paper = t.i(67) == Some(1);
        let handle = tags.iter().find(|t| t.code == 5).and_then(Tag::str_ref).and_then(Handle::parse_hex);
        if kind == "VIEWPORT" && crate::dxf_ext::is_paper_view(tags) {
            rx.paper_views_dropped.push((rx.block_owner.clone(), owner.clone(), paper, rx.block.clone()));
        }
        let mut kindent = entity_with_table_budget(kind, tags, table_cells_left, &mut rx.curves, rx.from_dwg);
        if let Some((c, _)) = kindent.as_mut()
            && let Some(n) = entity_plot_style(tags, rx)
        {
            c.plot_style = n;
        }
        // More entities from this record (the faces of a polygon mesh).
        let mut extra: Vec<EntityKind> = Vec::new();
        i += 1;
        match kind.as_str() {
            "POLYLINE" => {
                let Some((c, k, more)) = polyline_entity(recs, &mut i, &t, &|j| rx.check_record(j).is_ok()) else {
                    *skipped = skipped.saturating_add(1);
                    continue;
                };
                extra = more;
                kindent = Some((c, k));
            }
            "INSERT" if t.i(66) == Some(1) => {
                let left_tilted = kindent.as_ref().is_some_and(|(c, _)| reference_left_tilted(c.extrusion));
                let attribs = insert_attribs(recs, &mut i, left_tilted, &|j| rx.check_record(j).is_ok());
                if let Some((_, EntityKind::Insert(ins))) = kindent.as_mut() {
                    ins.attribs = attribs;
                }
            }
            // A VERTEX or ATTRIB with no POLYLINE or INSERT before it; a stray SEQEND holds nothing.
            "VERTEX" | "ATTRIB" => {
                *skipped = skipped.saturating_add(1);
                continue;
            }
            "SEQEND" => continue,
            _ => {}
        }
        if let Some((c, mut k)) = kindent {
            // Room for the entity and a mesh's faces, in the list and among the handles seen,
            // before either grows: a drawing too large for memory is an error, not an abort.
            let n = 1 + extra.len();
            entity_room(&mut out, records, n, rx.entities_refused_past)?;
            hp.seen.try_reserve(n).map_err(|_| out_of_memory(hp.seen.len().saturating_add(n), "entity handles"))?;
            let h = match handle {
                // A file's handles keep their identity, however high they are (#913, #939).
                Some(h) => {
                    d.bump_handseed(h);
                    // A file's own handle wins when it is the first copy on a source list that
                    // keeps them (ENTITIES); block copies yield to the reserved top-level ones.
                    let kept = if hp.source_wins { hp.seen.insert(h) } else { !hp.reserved.contains(&h) && hp.seen.insert(h) };
                    if kept { h } else { fresh_entity_handle(d, hp.seen, hp.reserved) }
                }
                None => fresh_entity_handle(d, hp.seen, hp.reserved),
            };
            entity_extras(kind, tags, h, &mut k, rx);
            // The faces go straight into the room reserved for them, after the entity, with fresh
            // handles in face order.
            let faces = (!extra.is_empty()).then(|| (owner.clone(), c.clone()));
            out.push((owner, paper, Entity { handle: h, common: c, kind: k }));
            if let Some((owner, c)) = faces {
                for f in extra {
                    let handle = fresh_entity_handle(d, hp.seen, hp.reserved);
                    out.push((owner.clone(), paper, Entity { handle, common: c.clone(), kind: f }));
                }
            }
        } else if kind == "HATCH" {
            // Without boundary data. The other records `entity` returns nothing for are read
            // elsewhere (the writer's paper viewport, the loops of a region).
            *skipped = skipped.saturating_add(1);
        }
    }
    rx.records_done = rx.records_done.saturating_add(recs.len());
    Ok(out)
}

/// A BLOCK marker's name, resolved: an unnamed block (blank marker, blank BLOCK_RECORD)
/// takes the generated name indexed for its owner record, so the xref-path pass and the
/// block pass agree on the name the block is kept under.
fn resolved_block_name(
    t: &T,
    brs: &HashMap<String, String>,
    generated_seq: &mut HashMap<String, usize>,
    reserved: &std::collections::HashSet<String>,
) -> String {
    let name = t.s(2).unwrap_or_default();
    if !name.is_empty() {
        return name;
    }
    let owner = block_owner(t);
    if let Some(n) = brs.get(&owner).cloned().filter(|n| !n.is_empty()) {
        return n;
    }
    // Indexed by the owner handle, with a per-suffix counter fallback: a file with
    // no block handles (no 330, no BLOCK_RECORD) would otherwise give every blank
    // block the name `$TD_AUDIT_GENERATED_()` and all but the last would be lost.
    // A generated candidate that an explicit BLOCK marker in the file already
    // carries is skipped the same way, so the two never share a name.
    let seq = generated_seq.entry(owner.clone()).or_insert(0);
    loop {
        let suffix = if *seq == 0 { owner.clone() } else { format!("{owner}#{}", *seq) };
        *seq += 1;
        let candidate = format!("$TD_AUDIT_GENERATED_({suffix})");
        if !reserved.contains(&candidate.to_ascii_uppercase()) {
            return candidate;
        }
    }
}

/// A BLOCK marker's owner handle (its BLOCK_RECORD), normalized for lookup: the first
/// 330 outside reactor groups.
fn block_owner(t: &T) -> String {
    crate::dxf_ext::owner(t.0).unwrap_or_default().trim().to_ascii_uppercase()
}

/// Read the BLOCKS section: the xref paths of external blocks, then each block's entities.
pub(super) fn read_blocks(
    tags: &[Tag],
    d: &mut Drawing,
    rx: &mut Rx,
    table_cells_left: &mut usize,
    skipped: &mut std::collections::BTreeMap<String, usize>,
    seen_handles: &mut HashSet<Handle>,
    reserved_handles: &HashSet<Handle>,
) -> Result<Vec<BlockDef>> {
    let recs = record_slices(tags);
    // Both passes resolve blank names with the same per-suffix counters and the
    // same reserved set (every explicit BLOCK name in the file, gathered into
    // `rx` before the tables pass), so they agree: the xref pass resolves every
    // BLOCK marker, not only xref ones.
    let mut generated_seq: HashMap<String, usize> = HashMap::new();
    for (k, tg) in &recs {
        let t = T(tg);
        if k == "BLOCK" {
            let name = resolved_block_name(&t, &rx.brs, &mut generated_seq, &rx.explicit_block_names);
            if t.i(70).unwrap_or(0) & 4 != 0 {
                rx.xref_paths.insert(name.to_ascii_uppercase(), t.s(1).unwrap_or_default());
            }
        }
    }
    generated_seq.clear();
    let mut blocks = Vec::new();
    let mut n = 0;
    let mut i = 0;
    // Blocks with no records in them never reach the checks in `parse_entities`: the blocks are
    // checked here too, as often as records are (#3830).
    let mut next_check = 0;
    while let Some((k, tg)) = recs.get(i) {
        if i >= next_check {
            rx.check_record(0)?;
            next_check = i + Rx::RECORDS_PER_CHECK;
        }
        // The BLOCK and ENDBLK records count as read, as the records between them do.
        rx.records_done = rx.records_done.saturating_add(1);
        if k == "BLOCK" {
            let t = T(tg);
            let name = resolved_block_name(&t, &rx.brs, &mut generated_seq, &rx.explicit_block_names);
            let base = t.p(10);
            let description = t.s(4).unwrap_or_default();
            // Block flags: 4 xref, 8 overlay.
            let xref = t.i(70).unwrap_or(0) & 12;
            let mut j = i + 1;
            while recs.get(j).is_some_and(|(k, _)| k != "ENDBLK") {
                j += 1;
            }
            let body = recs.get(i + 1..j).unwrap_or(&[]);
            rx.block = Some(name.to_ascii_uppercase());
            rx.block_owner = Some(block_owner(&t));
            // The BLOCK record's own tags count too, and the ENDBLK record's: the writer emits a
            // fixed header and footer without them.
            let foreign = |tg: &[Tag]| tg.iter().any(|x| x.code == 1001 || (x.code == 102 && x.str().starts_with("{ACAD_XDICTIONARY")));
            if foreign(tg) || recs.get(j).is_some_and(|(_, tg)| foreign(tg)) || body.iter().any(|(_, tg)| foreign(tg)) {
                rx.block_extras.insert(name.to_ascii_uppercase());
            }
            let skipped_before = n;
            let ents = parse_entities(
                body,
                d,
                rx,
                &mut n,
                table_cells_left,
                &mut HandlePolicy { seen: seen_handles, reserved: reserved_handles, source_wins: false },
            )?;
            // A record the reader skipped leaves the block short of what the file holds.
            if n != skipped_before {
                rx.partial_blocks.insert(name.to_ascii_uppercase());
            }
            rx.block = None;
            rx.block_owner = None;
            blocks.try_reserve(1).map_err(|_| out_of_memory(blocks.len().saturating_add(1), "block definitions"))?;
            blocks.push((name, base, description, ents, xref, block_owner(&t)));
            rx.records_done = rx.records_done.saturating_add(usize::from(j < recs.len()));
            i = j + 1;
        } else {
            // A record outside any BLOCK ... ENDBLK pair.
            if k != "ENDBLK" {
                n = n.saturating_add(1);
            }
            i += 1;
        }
    }
    count_skipped(skipped, "BLOCKS", n);
    Ok(blocks)
}

/// Read the OBJECTS section into `objs`, and each LAYOUT into `layout_objs`, stopping if the read
/// is cancelled.
pub(super) fn read_objects<'a>(tags: &'a [Tag], objs: &mut Objects<'a>, layout_objs: &mut Vec<LayoutDef>, rx: &mut Rx) -> Result<()> {
    let recs = record_slices(tags);
    let count = recs.len();
    for (i, (k, tg)) in recs.into_iter().enumerate() {
        if i % Rx::RECORDS_PER_CHECK == 0 {
            rx.check_record(i)?;
        }
        objs.add(&k, tg);
        if k == "LAYOUT" {
            // Fields after the AcDbLayout marker (AcDbPlotSettings also has a code 1).
            let marker = tg.iter().position(|x| x.code == 100 && x.str() == "AcDbLayout");
            let start = marker.unwrap_or(0);
            let tail = tg.get(start..).unwrap_or(&[]);
            let t = T(tail);
            // LAYOUT has two 330s: owner dict and the block record; take the last.
            let br = tg.iter().rfind(|x| x.code == 330).map(Tag::str).unwrap_or_default();
            let plot = T(tg.get(..start).unwrap_or(&[]));
            layout_objs.push((
                t.s(1).unwrap_or_default(),
                t.i(71).unwrap_or(0) as u32,
                br.to_ascii_uppercase(),
                page_setup(&plot, tg),
                limits(&t),
                // Its own flags only after the marker: without it, the first 70 is the plot flags.
                marker.and_then(|_| t.i(70)),
            ));
        }
    }
    rx.records_done = rx.records_done.saturating_add(count);
    Ok(())
}

/// A LAYOUT's limits (groups 10/20 and 11/21 after the AcDbLayout marker), when both corners
/// are there and usable, so a save writes back the file's own (#2109). The 0,0 to 12,9 a
/// layout without its own limits writes reads back as none.
fn limits(t: &T) -> Option<(Vec2, Vec2)> {
    let corner = |x: i32, y: i32| Some(Vec2::new(t.f(x)?, t.f(y)?)).filter(|p| p.is_finite() && p.x.abs() < 1e12 && p.y.abs() < 1e12);
    corner(10, 20).zip(corner(11, 21)).filter(|l| *l != (Vec2::ZERO, Vec2::new(12.0, 9.0)))
}

/// Add the drawing's layouts, and return the layout each paper-space block belongs to, and the
/// layout that takes paper-space entities without an owner.
pub(super) fn setup_layouts(d: &mut Drawing, layout_objs: &mut [LayoutDef], rx: &Rx) -> (HashMap<String, String>, String) {
    let mut paper_block_for: HashMap<String, String> = HashMap::new();
    let mut generated_seq: HashMap<String, usize> = HashMap::new();
    layout_objs.sort_by_key(|l| l.1);
    for (name, order, br, page, limits, flags) in layout_objs.iter() {
        if name.eq_ignore_ascii_case("Model") {
            // Older CADCraft versions wrote the legacy default page (ANSI A, extents, fit, not
            // centred) into every saved drawing: it is no saved Model page setup, so read it back
            // as the drawing's default page (keeping a remembered plot style table). An explicit
            // Apply to Model that only unticked Center on an inch drawing has the same shape but
            // carries its paper units (inches, from PSUNITS), so it is kept.
            let legacy = page.paper_mm != Some(false) && cadcraft_render::paper::is_legacy_default_model_page(page);
            d.model_page = Some(if legacy {
                let mut default = cadcraft_render::paper::default_model_page(d);
                default.plot_style_table.clone_from(&page.plot_style_table);
                default
            } else {
                page.clone()
            });
            d.model_layout_flags = *flags;
            continue;
        }
        let mut layout = Layout { page: page.clone(), limits: *limits, flags: *flags, ..Layout::new(name, *order) };
        if let Some(bname) = rx.brs.get(br) {
            // A LAYOUT whose 330 points at the *Model_Space record is malformed:
            // model space is not a layout's block, so the layout takes no block
            // name and model entities stay in model space. A blank record name is
            // held under its generated name, indexed by this record's handle (with
            // a per-handle counter when the handle itself is blank), so two blank
            // layouts never share an empty key.
            if !bname.eq_ignore_ascii_case("*Model_Space") {
                let bname = if bname.is_empty() {
                    let key = br.trim().to_ascii_uppercase();
                    let seq = generated_seq.entry(key.clone()).or_insert(0);
                    loop {
                        let suffix = if *seq == 0 { key.clone() } else { format!("{key}#{}", *seq) };
                        *seq += 1;
                        let cand = format!("$TD_AUDIT_GENERATED_({suffix})");
                        if !rx.explicit_block_names.contains(&cand.to_ascii_uppercase()) {
                            break cand;
                        }
                    }
                } else {
                    bname.clone()
                };
                layout.block_name = Some(bname.clone());
                paper_block_for.insert(bname.to_ascii_uppercase(), name.clone());
            }
        }
        d.layouts.push(layout);
    }
    if d.layouts.is_empty() {
        d.layouts.push(Layout::new("Layout1", 1));
        paper_block_for.insert("*PAPER_SPACE".into(), "Layout1".into());
    }
    // The layout in `*Paper_Space` is the active one, kept when it isn't the first tab (the first
    // is active by default); paper-space entities without an owner go there.
    let active = paper_block_for.get("*PAPER_SPACE").cloned();
    let first_tab = d.layouts.iter().min_by_key(|l| l.tab_order).map(|l| l.name.clone());
    d.active_layout = active.clone().filter(|a| Some(a) != first_tab.as_ref());
    let first_layout = active.or_else(|| d.layouts.first().map(|l| l.name.clone())).unwrap_or_else(|| "Layout1".into());
    (paper_block_for, first_layout)
}

/// The drawing's layer names (lower-cased), so adding the layer an entity names is a set lookup
/// rather than a scan of the layer table per entity: many distinct names made that quadratic
/// (CWE-407).
struct LayerSet(std::collections::HashSet<String>);

impl LayerSet {
    fn new(d: &Drawing) -> Self {
        Self(d.layers.iter().map(|l| l.name.to_ascii_lowercase()).collect())
    }
    /// [`Drawing::ensure_layer`] through the set.
    fn ensure(&mut self, layers: &mut Vec<cadcraft_doc::Layer>, name: &str) {
        if self.0.insert(name.to_ascii_lowercase()) {
            layers.push(cadcraft_doc::Layer::new(name));
        }
    }
    /// The layer `e` names, and those its block reference's attributes name for themselves.
    fn ensure_entity(&mut self, layers: &mut Vec<cadcraft_doc::Layer>, e: &cadcraft_doc::Entity) {
        self.ensure(layers, &e.common.layer);
        if let cadcraft_doc::EntityKind::Insert(ins) = &e.kind {
            for l in ins.attribs.iter().filter_map(|a| a.props.layer.as_deref()) {
                self.ensure(layers, l);
            }
        }
    }
}

/// The position of the first layout of each name, so finding the layout of each of many objects
/// is a map lookup rather than a scan of the layouts: a file of N layouts and N objects in the
/// last of them read in N² name comparisons (#1924). The reader keeps the layouts' names and order
/// while it fills them.
pub(super) fn layout_positions(d: &Drawing) -> std::collections::BTreeMap<String, usize> {
    let mut at = std::collections::BTreeMap::new();
    for (i, l) in d.layouts.iter().enumerate() {
        at.entry(l.name.clone()).or_insert(i);
    }
    at
}

/// Place the BLOCKS entities: model and paper space blocks go to their space, the rest become
/// block definitions.
pub(super) fn place_blocks(
    d: &mut Drawing,
    blocks: Vec<BlockDef>,
    rx: &mut Rx,
    paper_block_for: &HashMap<String, String>,
    first_layout: &str,
) -> Result<()> {
    let mut layers = LayerSet::new(d);
    let layout_at = layout_positions(d);
    for (name, base, description, ents, xref, owner) in blocks {
        let up = name.to_ascii_uppercase();
        if up == "*MODEL_SPACE" {
            room_to_place(ents.len(), rx.entities_refused_past)?;
            for (_, _, e) in ents {
                layers.ensure_entity(&mut d.layers, &e);
                d.model.push(e);
            }
            continue;
        }
        // A layout's own block record routes to that layout whatever its name
        // (a blank record's generated name included, and a marker spelled
        // differently from its record): select it by owner handle first, then
        // by name. Ordinary unnamed blocks keep their generated names in the
        // block table under their marker name.
        let owner_layout = rx.brs.get(&owner).and_then(|n| paper_block_for.get(&n.to_ascii_uppercase())).cloned();
        if up.starts_with("*PAPER_SPACE") || paper_block_for.contains_key(&up) || owner_layout.is_some() {
            let lname = owner_layout.as_deref().or_else(|| paper_block_for.get(&up).map(String::as_str)).unwrap_or(first_layout);
            if let Some(l) = layout_at.get(lname).and_then(|&i| d.layouts.get_mut(i)) {
                room_to_place(ents.len(), rx.entities_refused_past)?;
                for (_, _, e) in ents {
                    layers.ensure_entity(&mut d.layers, &e);
                    l.entities.push(e);
                }
            }
            continue;
        }
        // Generated geometry we rebuild on save: table blocks, and standard arrowhead blocks
        // nothing inserts whose content is the one CADCraft writes. An arrowhead block with other
        // content (AutoCAD's `_Dot`, a user's redefinition) is kept, so dimensions keep it.
        let generated_arrow = || {
            let own: Vec<&Entity> = ents.iter().map(|(_, _, e)| e).collect();
            crate::dxf_ext::is_standard_arrow(&name) && !rx.inserted.contains(&up) && crate::dxf_write::is_generated_arrow(&name, &own)
        };
        if rx.table_blocks.contains(&up) || generated_arrow() {
            if rx.table_keep_blocks.contains_key(&up)
                && rx.table_block_claims.get(&up) == Some(&1)
                && !rx.block_extras.contains(&up)
                && !rx.partial_blocks.contains(&up)
                && base == cadcraft_geom::Vec3::ZERO
            {
                rx.table_block_ents.insert(up, ents.into_iter().map(|(_, _, e)| e).collect());
            }
            continue;
        }
        let mut b = Block::new(&name);
        b.base = base;
        b.description = description;
        if let Some(p) = rx.block_props.get(&up) {
            (b.units, b.explodable, b.scale_uniformly, b.annotative) = (p.units, p.explodable, p.scale_uniformly, p.annotative);
        }
        if xref & 4 != 0 {
            b.xref_path = Some(String::new());
            b.xref_overlay = xref & 8 != 0;
        } else {
            room_to_place(ents.len(), rx.entities_refused_past)?;
            for (_, _, e) in ents {
                layers.ensure_entity(&mut d.layers, &e);
                b.entities.push(e);
            }
        }
        // Array parameters, with the block names the items use (other programs may rename
        // anonymous blocks); dropped when the items no longer match them.
        b.array = rx.block_arrays.get(&up).cloned().and_then(|mut a| a.sync_names(b.entities.iter().map(|e| e.as_ref())).then_some(a));
        if let Some(path) = rx.xref_paths.remove(&up) {
            b.xref_path = Some(path);
        }
        d.blocks.insert(name, std::sync::Arc::new(b));
    }
    Ok(())
}

/// Point blank-name INSERTs at the drawing's one unnamed block, when there is
/// exactly one: a blank group 2 identifies no target among several generated
/// names, so with more than one (or none) the reference stays blank rather
/// than guessing. Named INSERTs are untouched.
pub(super) fn remap_blank_inserts(
    blocks: &mut [BlockDef],
    entities: &mut [(Option<String>, bool, Entity)],
    paper_block_for: &HashMap<String, String>,
    brs: &HashMap<String, String>,
    explicit: &std::collections::HashSet<String>,
) {
    // Candidates are the generated-name blocks `place_blocks` keeps in the block
    // table: a layout's own unnamed block routes into its layout instead, so it
    // must not count toward (or win) the one-target rule. A block the file named
    // explicitly (even with a generated-style name) is not a candidate either.
    let mut generated: Vec<String> = blocks
        .iter()
        .filter(|(name, _, _, _, _, owner)| {
            name.starts_with("$TD_AUDIT_GENERATED_(")
                && !explicit.contains(&name.to_ascii_uppercase())
                && !paper_block_for.contains_key(&name.to_ascii_uppercase())
                && !brs.get(owner).is_some_and(|n| paper_block_for.contains_key(&n.to_ascii_uppercase()))
        })
        .map(|(n, ..)| n.clone())
        .collect();
    generated.sort();
    generated.dedup();
    let [target] = generated.as_slice() else { return };
    let target = target.clone();
    let target_up = target.to_ascii_uppercase();
    // Reference graph among block definitions (upper-case names), with blank
    // references counted as edges to the target: remapping a blank INSERT
    // inside a block the target can already reach would close a cycle
    // (the block rendering itself, forever), so those stay blank.
    let mut edges: HashMap<String, Vec<String>> = HashMap::new();
    for (name, _, _, ents, _, _) in blocks.iter() {
        let from = name.to_ascii_uppercase();
        for (_, _, e) in ents {
            if let EntityKind::Insert(i) = &e.kind {
                let to = if i.block.is_empty() { target_up.clone() } else { i.block.to_ascii_uppercase() };
                edges.entry(from.clone()).or_default().push(to);
            }
        }
    }
    // Everything the target can reach (itself included), computed once:
    // a blank INSERT in any of those blocks would close a cycle if remapped.
    let mut reachable: HashSet<String> = HashSet::new();
    {
        let mut stack = vec![target_up.clone()];
        while let Some(n) = stack.pop() {
            if reachable.insert(n.clone()) {
                stack.extend(edges.get(&n).into_iter().flatten().cloned());
            }
        }
    }
    let fix = |ents: &mut [(Option<String>, bool, Entity)], container: Option<&str>| {
        for (_, _, e) in ents {
            if let EntityKind::Insert(i) = &mut e.kind
                && i.block.is_empty()
                && !container.is_some_and(|c| reachable.contains(c))
            {
                i.block = target.clone();
            }
        }
    };
    fix(entities, None);
    for b in blocks.iter_mut() {
        let container = b.0.to_ascii_uppercase();
        fix(&mut b.3, Some(&container));
    }
}

/// The layout an entity record belongs to: paper space when flagged (67=1) or owned by a
/// `*PAPER_SPACE` block, else `None` for model space.
fn paper_layout(owner: Option<String>, paper: bool, rx: &Rx, paper_block_for: &HashMap<String, String>, first_layout: &str) -> Option<String> {
    let owner_name = owner.and_then(|o| rx.brs.get(&o.trim().to_ascii_uppercase()).cloned()).map(|n| n.to_ascii_uppercase());
    let to_paper = paper || owner_name.as_deref().is_some_and(|n| n.starts_with("*PAPER_SPACE") || paper_block_for.contains_key(n));
    to_paper.then(|| owner_name.and_then(|n| paper_block_for.get(&n).cloned()).unwrap_or_else(|| first_layout.to_string()))
}

/// Place the ENTITIES section: model space, or paper space when flagged (67=1).
pub(super) fn place_entities(
    d: &mut Drawing,
    entities: Vec<(Option<String>, bool, Entity)>,
    rx: &Rx,
    paper_block_for: &HashMap<String, String>,
    first_layout: &str,
) -> Result<()> {
    room_to_place(entities.len(), rx.entities_refused_past)?;
    let mut layers = LayerSet::new(d);
    let layout_at = layout_positions(d);
    for (owner, paper, e) in entities {
        layers.ensure_entity(&mut d.layers, &e);
        match paper_layout(owner, paper, rx, paper_block_for, first_layout) {
            Some(lname) => {
                if let Some(l) = layout_at.get(&lname).and_then(|&i| d.layouts.get_mut(i)) {
                    l.entities.push(e);
                }
            }
            None => d.model.push(e),
        }
    }
    Ok(())
}

/// Layouts whose generated sheet viewport (PAPERVIEW) the reader dropped: their viewports keep
/// their ids, so the next save generates the sheet again instead of promoting one of them.
pub(super) fn dropped_paper_views(rx: &Rx, paper_block_for: &HashMap<String, String>, first_layout: &str) -> std::collections::HashSet<String> {
    rx.paper_views_dropped
        .iter()
        .filter_map(|(block_owner, owner, paper, block)| {
            // The enclosing BLOCK's owner record first, as `place_blocks` routes the
            // block: a marker spelled differently from its layout's record still
            // attributes the sheet to that layout. The viewport's own owner is only
            // a fallback (it may have no 330 at all).
            if let Some(l) = block_owner.as_ref().and_then(|o| rx.brs.get(o)).and_then(|n| paper_block_for.get(&n.to_ascii_uppercase()).cloned()) {
                return Some(l);
            }
            match block {
                // In a paper-space block the sheet is that block's layout, where `place_blocks` puts
                // the block's other entities, whatever its owner group says. A generated-name
                // layout's block is identified by its layout association (by name, or by the
                // owner record when the marker spells it differently).
                Some(b) if b.starts_with("*PAPER_SPACE") || paper_block_for.contains_key(b) => {
                    Some(paper_block_for.get(b).cloned().unwrap_or_else(|| first_layout.to_string()))
                }
                // An ordinary block keeps its viewports (place_blocks does not route
                // it to a layout), whatever the viewport's owner names: no sheet
                // attribution, so the layout's viewport IDs still normalize.
                Some(_) => None,
                None => paper_layout(owner.clone(), *paper, rx, paper_block_for, first_layout),
            }
        })
        .collect()
}

pub(super) fn count_skipped(skipped: &mut std::collections::BTreeMap<String, usize>, section: &str, n: usize) {
    if n > 0 {
        let c = skipped.entry(section.to_string()).or_insert(0);
        *c = c.saturating_add(n);
    }
}

/// Count records outside sections and check the delimiters that `section_slices` leaves out.
/// A cut between complete pairs parses successfully, even in the middle of a section.
pub(super) fn check_sections(tags: &[Tag], skipped: &mut std::collections::BTreeMap<String, usize>, notes: &mut Vec<String>) {
    let mut inside = false;
    let mut missing_endsec = false;
    let mut eof = false;
    let mut n = 0usize;
    for t in tags.iter().filter(|t| t.code == 0) {
        match t.str_ref().map(str::trim_end) {
            Some("SECTION") => {
                missing_endsec |= inside;
                inside = true;
            }
            Some("ENDSEC") => inside = false,
            Some("EOF") => eof = true,
            _ if !inside => n = n.saturating_add(1),
            _ => {}
        }
    }
    count_skipped(skipped, "(no section)", n);
    // A single cut can remove both markers. Report it once, without guessing how much was lost.
    if !eof {
        notes.push("The DXF file had no EOF marker. The drawing may be incomplete.".into());
    } else if inside || missing_endsec {
        notes.push("A DXF section had no ENDSEC marker. The drawing may be incomplete.".into());
    }
}

/// A SORTENTSTABLE (DXF Reference, OBJECTS section): after its AcDbSortentsTable marker, the
/// owning block record (330), then pairs of an entity handle (331) and the sort handle (5) it is
/// drawn by.
pub(super) fn sortents_table(tags: &[Tag]) -> Option<(String, HashMap<Handle, u64>)> {
    let start = tags.iter().position(|t| t.code == 100 && t.str() == "AcDbSortentsTable")?;
    let tail = tags.get(start + 1..)?;
    let owner = tail.iter().find(|t| t.code == 330)?.str().trim().to_ascii_uppercase();
    let mut map = HashMap::new();
    let mut ent: Option<Handle> = None;
    for t in tail {
        match t.code {
            331 => ent = Handle::parse_hex(&t.str()),
            5 => {
                if let (Some(e), Some(k)) = (ent.take(), Handle::parse_hex(&t.str()))
                    && map.len() < MAX_OBJECTS
                {
                    map.insert(e, k.0);
                }
            }
            _ => {}
        }
    }
    (!map.is_empty()).then_some((owner, map))
}

/// Draw each space with a SORTENTSTABLE in sort-handle order: an entity listed in the table by
/// its sort handle, any other by its own handle.
pub(super) fn apply_sortents(
    d: &mut Drawing,
    tables: &[(String, HashMap<Handle, u64>)],
    brs: &HashMap<String, String>,
    paper_for: &HashMap<String, String>,
    first_layout: &str,
) {
    // Each sort rebuilds its whole space, so a space named by many tables is sorted once, by the
    // last of them (which decided its order anyway); repeated tables made import quadratic.
    let target = |owner: &String| {
        let up = brs.get(owner)?.to_ascii_uppercase();
        Some(if up.starts_with("*PAPER_SPACE") || paper_for.contains_key(&up) {
            paper_for.get(&up).cloned().unwrap_or_else(|| first_layout.to_string()) + "\0paper"
        } else {
            up
        })
    };
    let last: HashMap<String, usize> = tables.iter().enumerate().filter_map(|(i, (owner, _))| Some((target(owner)?, i))).collect();
    let layout_at = layout_positions(d);
    for (i, (owner, map)) in tables.iter().enumerate() {
        if target(owner).and_then(|t| last.get(&t)) != Some(&i) {
            continue;
        }
        let Some(name) = brs.get(owner) else { continue };
        let up = name.to_ascii_uppercase();
        // A sort handle of 0 draws last (ezdxf `reorder`, which notes AutoCAD defines it, undocumented).
        let key = |e: &Entity| {
            let k = map.get(&e.handle).copied().unwrap_or(e.handle.0);
            (k == 0, k)
        };
        if up == "*MODEL_SPACE" {
            d.model.sort_by_key(key);
        } else if up.starts_with("*PAPER_SPACE") || paper_for.contains_key(&up) {
            let lname = paper_for.get(&up).map(String::as_str).unwrap_or(first_layout);
            if let Some(l) = layout_at.get(lname).and_then(|&i| d.layouts.get_mut(i)) {
                l.entities.sort_by_key(key);
            }
        } else if let Some(b) = d.blocks.get_mut(name.as_str()) {
            std::sync::Arc::make_mut(b).entities.sort_by_key(key);
        }
    }
}

/// An attribute on its reference's layer follows its definition's layer only where that is the
/// same layer (layer 0 being the reference's own): there it needs no layer of its own, and keeps
/// following the reference if that moves. Where the definition is on another layer, the layer the
/// attribute names stays its own. An attribute without a colour, linetype or lineweight group is
/// ByLayer in each (#4181), so where its definition's is not ByLayer it gets ByLayer of its own
/// rather than following the definition. The blocks and entities are as read, before they are placed.
pub(super) fn drop_followed_attrib_layers(blocks: &mut [BlockDef], entities: &mut [(Option<String>, bool, Entity)]) {
    // The first definition of each tag, by lower-cased block name. Of several BLOCK records of
    // one name the last is the block that is kept ([`place_blocks`]), so it is the one that counts.
    let mut defs: HashMap<String, HashMap<String, Common>> = HashMap::new();
    for (name, _, _, ents, _, _) in blocks.iter() {
        let mut by_tag: HashMap<String, Common> = HashMap::new();
        for (_, _, e) in ents {
            if let EntityKind::AttDef(a) = &e.kind {
                by_tag.entry(a.tag.to_ascii_lowercase()).or_insert_with(|| e.common.clone());
            }
        }
        defs.insert(name.to_ascii_lowercase(), by_tag);
    }
    let drop_in = |e: &mut Entity| {
        let EntityKind::Insert(ins) = &mut e.kind else { return };
        let of_block = defs.get(&ins.block.to_ascii_lowercase());
        for a in &mut ins.attribs {
            let def = of_block.and_then(|m| m.get(&a.tag.to_ascii_lowercase()));
            let def_layer = def.map_or("0", |c| c.layer.as_str());
            let follows = |l: &str| l.eq_ignore_ascii_case(&e.common.layer) && (def_layer == "0" || def_layer.eq_ignore_ascii_case(l));
            if a.props.layer.as_deref().is_some_and(follows) {
                a.props.layer = None;
            }
            let Some(def) = def else { continue };
            if a.props.color.is_none() && def.color != Color::ByLayer {
                a.props.color = Some(Color::ByLayer);
            }
            if a.props.linetype.is_none() && !def.linetype.eq_ignore_ascii_case("ByLayer") {
                a.props.linetype = Some("ByLayer".into());
            }
            if a.props.lineweight.is_none() && def.lineweight != Lineweight::ByLayer {
                a.props.lineweight = Some(Lineweight::ByLayer);
            }
        }
    };
    for (_, _, _, ents, _, _) in blocks.iter_mut() {
        ents.iter_mut().for_each(|(_, _, e)| drop_in(e));
    }
    entities.iter_mut().for_each(|(_, _, e)| drop_in(e));
}
