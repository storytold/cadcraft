//! Drawing → DXF (AC1015 / R2000 structure, readable by every DXF consumer since 2000). Later
//! versions keep that structure and differ in `$ACADVER`, from 2004 in CLASS instance counts and
//! the newer DIMSTYLE groups, and from 2007 in UTF-8 text (the caller picks the text encoding) and
//! MULTILEADER entities (older files get LEADER + MTEXT).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cadcraft_color::Color;
use cadcraft_doc::foreign::{Foreign, ForeignObject, old_visual_style};
use cadcraft_doc::{
    AssocSnap, Attrib, Block, Common, DimAssoc, DimKind, DimStyle, Dimension, Drawing, Entity, EntityKind, EntityStore, Gradient, Group, HAlign,
    HVal, Handle, Hatch, Layout, Leader, Line, Lineweight, LwPolyline, MLeader, MLeaderStyle, MText, PageSetup, Point, RawTag, Solid, Space, Table,
    TableStyle, Text, Transparency, Ucs, VAlign, VportConfig, VportTile,
};
use cadcraft_geom::{Bounds2, Vec2, Vec3};
use craft_dxf::{Tag, Version};

use crate::dxf_ext::{self, DimVal, K};

mod assoc;
mod block_names;
mod blocks;
mod common;
#[cfg(test)]
pub(crate) use common::{attdef_definition_visits, reset_attdef_definition_visits};
mod ctx;
mod entity;
mod header;
mod layout;
mod objects;
mod proxy;
pub use proxy::proxies_lost;
mod sections;

#[cfg(test)]
pub(crate) use assoc::polyline_vertex_ref;
pub(crate) use blocks::is_generated_arrow;
#[cfg(test)]
pub(crate) use blocks::table_block_entities;
use ctx::Ctx;
use entity::entity;
pub(crate) use header::code_page;
pub(crate) use sections::{GENERIC_APPLICATION, class_application, page_setups_foreign};

struct W<'a> {
    // DXF tag emission is infallible. The DWG bridge checks this result before encoding;
    // recording the first error here validates only records that are actually emitted.
    dwg_text: Option<&'a mut crate::Result<()>>,
    t: Vec<Tag>,
    next: u64,
    /// Handles the drawing's objects already hold: structural records skip them, so writing a
    /// file whose own handles sit near the top of the range never repeats a handle (#913).
    used: HashSet<u64>,
    /// Upper-case plot style name → its `ACDBPLACEHOLDER` handle (group 390 of layers and objects).
    pstyles: HashMap<String, String>,
    /// Upper-case layer name → its LAYER table record handle (group 331/341 of viewports).
    layers: HashMap<String, String>,
    /// Upper-case UCS name → its UCS table record handle (groups 345 and 346 of viewports).
    ucss: HashMap<String, String>,
    /// Active VPORT group-345 tags (their index in `t`) waiting for the handle of the named UCS
    /// (upper case) they refer to, filled in after the UCS table is written.
    vport_ucs: Vec<(usize, String)>,
    /// Persistent reactors of source geometry: the associative hatches and DIMASSOC objects
    /// that follow it (groups `{ACAD_REACTORS 330 …}`).
    reactors: HashMap<Handle, Vec<String>>,
    /// Extension dictionaries of annotative objects (their annotation scale contexts, see
    /// [`crate::dxf_anno`]), by object; a dimension's DIMASSOC dictionary is written by its own.
    xdicts: HashMap<Handle, String>,
}

/// Where the writer's own records (tables, objects, dictionaries) start numbering: above every
/// object handle and the drawing's seed, with headroom for handles the drawing allocates next.
fn structural_start(d: &Drawing) -> u64 {
    let highest = entity_handles(d).max().unwrap_or(0);
    d.handseed.max(0x100).max(highest.saturating_add(1)).saturating_add(0x1000)
}

/// The handles the records and objects of the file read have: no new record takes one, so that
/// saving can give each back to its own ([`Foreign::keep_handles`]).
///
/// [`Foreign::keep_handles`]: cadcraft_doc::foreign::Foreign::keep_handles
pub(crate) fn file_handles(d: &Drawing) -> impl Iterator<Item = u64> + '_ {
    let f = &d.foreign;
    let named = f.handles.keys().chain(f.targets.keys()).copied();
    named.chain(f.objects.iter().map(|o| o.handle)).filter(|_| f.keep_handles).map(|h| h.0)
}

/// Every handle an object holds, plus the drawing's next one.
pub(crate) fn entity_handles(d: &Drawing) -> impl Iterator<Item = u64> + '_ {
    let model = d.model.iter().map(|e| e.handle.0);
    let layouts = d.layouts.iter().flat_map(|l| l.entities.iter()).map(|e| e.handle.0);
    let blocks = d.blocks.values().flat_map(|b| b.entities.iter()).map(|e| e.handle.0);
    model.chain(layouts).chain(blocks).chain(std::iter::once(d.handseed))
}

impl W<'_> {
    fn s(&mut self, c: i32, v: impl Into<String>) {
        self.t.push(Tag::s(c, v));
    }
    fn f(&mut self, c: i32, v: f64) {
        self.t.push(Tag::f(c, v));
    }
    fn i(&mut self, c: i32, v: i64) {
        self.t.push(Tag::i(c, v));
    }
    fn p(&mut self, c: i32, p: Vec3) {
        self.f(c, p.x);
        self.f(c + 10, p.y);
        self.f(c + 20, p.z);
    }
    fn p2(&mut self, c: i32, p: Vec2) {
        self.f(c, p.x);
        self.f(c + 10, p.y);
    }
    fn h(&mut self) -> String {
        format!("{:X}", self.next_handle())
    }
    /// A new handle for a record the drawing doesn't hold (as [`W::h`]).
    ///
    /// Skips every handle in use, so a file object carrying a handle above the seed (the
    /// reserved band) is not handed out again, and wraps into that band if the writer runs off
    /// the top of the range. Each handle skipped is one in use, so the walk is bounded by their
    /// count.
    fn next_handle(&mut self) -> u64 {
        for _ in 0..self.used.len().saturating_add(1) {
            let h = self.next;
            self.next = h.checked_add(1).unwrap_or(cadcraft_doc::HANDLE_LIMIT);
            if self.used.insert(h) {
                return h;
            }
        }
        self.next
    }
    /// A `102 {NAME` … `102 }` group of handles.
    fn group(&mut self, name: &str, code: i32, handles: &[&str]) {
        self.s(102, format!("{{{name}"));
        for h in handles {
            self.s(code, *h);
        }
        self.s(102, "}");
    }
    /// A dimension variable as a group (DIMSTYLE records) or as an xdata value (DSTYLE).
    fn dimval(&mut self, code: i32, v: DimVal, xdata: bool) {
        match v {
            DimVal::Real(x) => self.f(if xdata { 1040 } else { code }, x),
            DimVal::Angle(deg) if xdata => self.f(1040, deg.to_radians()),
            DimVal::Angle(deg) => self.f(code, deg),
            DimVal::Int(i) => self.i(if xdata { 1070 } else { code }, i),
            DimVal::Str(t) => {
                if xdata || !t.is_empty() {
                    self.s(if xdata { 1000 } else { code }, t);
                }
            }
            DimVal::Handle(h) => {
                if xdata {
                    self.s(1005, h);
                } else if h != "0" {
                    self.s(code, h);
                }
            }
        }
    }
    fn xdata(&mut self, tags: Vec<Tag>) {
        self.t.extend(tags);
    }
}

/// Write a drawing as ASCII DXF.
/// The drawing as R2000 ASCII DXF.
pub fn write(d: &Drawing) -> String {
    craft_dxf::write_ascii(&tags(d, Version::R2000))
}

/// The drawing's DXF tags, declaring `version` in `$ACADVER`.
pub fn tags(d: &Drawing, version: Version) -> Vec<Tag> {
    tags_kept(d, version).0
}

/// [`tags`], with the foreign objects the file keeps, by their handles in the drawing.
fn tags_kept(d: &Drawing, version: Version) -> (Vec<Tag>, std::collections::HashSet<cadcraft_doc::Handle>) {
    file_tags(d, version, version < Version::R2013)
}

/// Whether the kept object `o` is a visual style in the older layout from a file before 2013. A DXF
/// of 2013 or later doesn't take one over, as it would mix that layout with its own (#4785). It
/// keeps those that were read from a 2013 or later file, or from one that doesn't say its version:
/// another program can write that layout there, as the DXF Reference has it. The file is the one the
/// style itself is from, which for one that came in with a block is the block's (#4966). An autosave
/// says when that can't be told from its own version ([`recovery_tags`]).
pub(crate) fn from_older_file(f: &Foreign, o: &ForeignObject) -> bool {
    old_visual_style(o) && {
        let source = f.style_source(o.handle);
        source.older || source.version.as_deref().and_then(Version::for_acadver).is_some_and(|from| from < Version::R2013)
    }
}

/// The tags of a file to recover the drawing from, when they have to differ from a save's: it holds
/// the visual styles that a save of `version` leaves out, and says where they came from, so that a
/// save of the recovered drawing leaves them out as before (#4870).
pub(crate) fn recovery_tags(d: &Drawing, version: Version) -> Option<Vec<Tag>> {
    let old: Vec<&ForeignObject> = d.foreign.objects.iter().filter(|o| old_visual_style(o)).collect();
    let older: Vec<Handle> = old.iter().filter(|o| from_older_file(&d.foreign, o)).map(|o| o.handle).collect();
    let modern = version >= Version::R2013;
    if older.len() == old.len() {
        // Read back from an earlier version, they all are from one again.
        if !modern || older.is_empty() {
            return None;
        }
        let mut d = d.clone();
        Arc::make_mut(&mut d.foreign).older_styles = true;
        return Some(file_tags(&d, version, true).0);
    }
    // Read back from a 2013 or later version, none of them is from an earlier one again. A file of
    // an earlier version has to say so, also for the drawing's own styles after a SAVEAS to one.
    if modern && older.is_empty() {
        return None;
    }
    let mut d = d.clone();
    // `new_handle` would give out kept objects' handles, and move the seed the file records.
    let mut free = crate::dxf_clip::Free::new(&d);
    let (root, record) = (free.take(), free.take());
    let group = |code, value: String| RawTag { code, value };
    let mut tags = vec![group(5, record.hex()), group(330, root.hex()), group(100, "AcDbXrecord".into()), group(280, "1".into())];
    tags.push(group(1, crate::dxf_ext::OLDER_STYLES_LISTED.into()));
    // Pointers, because the file gives the styles new handles.
    tags.extend(older.iter().map(|h| group(340, h.hex())));
    let f = Arc::make_mut(&mut d.foreign);
    f.older_styles = false;
    f.targets.insert(root, ("NOD".to_string(), String::new()));
    f.dictionary.push((crate::dxf_ext::OLDER_STYLES_KEY.to_string(), record));
    f.objects.push(ForeignObject { handle: record, kind: "XRECORD".to_string(), tags });
    Some(file_tags(&d, version, true).0)
}

/// The tags AutoLISP reads the drawing's non-graphic records from: a 2018 file's, with the visual
/// styles such a file leaves out, which the drawing still has.
pub(crate) fn record_tags(d: &Drawing) -> Vec<Tag> {
    file_tags(d, Version::R2018, true).0
}

/// The drawing a DXF file is written from, when the current table style needs a record of its own.
/// AutoCAD keeps that style in the variable dictionary (a DICTIONARYVAR `CTABLESTYLE`), not in
/// HEADER (#3972). `None` when the kept dictionary's record takes it, or none is needed.
fn with_table_style_variable(d: &Drawing) -> Option<Drawing> {
    const DICTIONARY: &str = "AcDbVariableDictionary";
    const VARIABLE: &str = "CTABLESTYLE";
    let current = d.header.str(VARIABLE, "Standard");
    let name = &d.table_styles.iter().find(|s| s.name.eq_ignore_ascii_case(current.trim()))?.name;
    if crate::dxf_raw::current_table_style(&d.foreign, d).is_some() {
        return None;
    }
    let is_key = |key: &str| key.trim().eq_ignore_ascii_case(DICTIONARY);
    let kept = d.foreign.dictionary.iter().find(|(k, _)| is_key(k)).and_then(|(_, h)| d.foreign.objects.iter().position(|o| o.handle == *h));
    let entry = |o: &ForeignObject| o.tags.iter().position(|t| t.code == 3 && t.value.trim().eq_ignore_ascii_case(VARIABLE));
    // A reader takes "Standard" where no record names a table style.
    let named =
        kept.and_then(|i| d.foreign.objects.get(i)).and_then(|o| o.tags.get(entry(o)? + 1).filter(|t| matches!(t.code, 350 | 360))).and_then(|t| {
            let listed = Handle::parse_hex(t.value.trim())?;
            let record = d.foreign.objects.iter().find(|o| o.handle == listed)?;
            record.tags.iter().find(|t| t.code == 1)
        });
    let names_a_style = named.is_some_and(|v| d.table_styles.iter().any(|s| s.name.eq_ignore_ascii_case(v.value.trim())));
    if name.eq_ignore_ascii_case("Standard") && !names_a_style {
        return None;
    }
    let mut out = d.clone();
    let mut free = crate::dxf_clip::Free::new(d);
    let record = free.take();
    let group = |code, value: String| RawTag { code, value };
    let f = Arc::make_mut(&mut out.foreign);
    let listed = [group(3, VARIABLE.into()), group(350, record.hex())];
    let dictionary = if let Some(i) = kept {
        let o = f.objects.get_mut(i)?;
        match entry(o) {
            Some(at) if o.tags.get(at + 1).is_some_and(|t| matches!(t.code, 350 | 360)) => {
                o.tags.get_mut(at + 1)?.value = record.hex();
            }
            // A key with no handle after it: the reader stops at the first such key.
            Some(at) => o.tags.insert(at + 1, group(350, record.hex())),
            None => {
                let at = o.tags.iter().position(|t| t.code >= 1000).unwrap_or(o.tags.len());
                o.tags.splice(at..at, listed);
            }
        }
        o.handle
    } else {
        let (root, dictionary) = (free.take(), free.take());
        let mut tags = vec![group(5, dictionary.hex()), group(330, root.hex()), group(100, "AcDbDictionary".into()), group(281, "1".into())];
        tags.extend(listed);
        f.targets.insert(root, ("NOD".to_string(), String::new()));
        f.dictionary.retain(|(k, _)| !is_key(k));
        f.dictionary.push((DICTIONARY.to_string(), dictionary));
        f.objects.push(ForeignObject { handle: dictionary, kind: "DICTIONARY".to_string(), tags });
        dictionary
    };
    let tags = vec![
        group(5, record.hex()),
        group(330, dictionary.hex()),
        group(100, "DictionaryVariables".into()),
        group(280, "0".into()),
        group(1, name.clone()),
    ];
    f.objects.push(ForeignObject { handle: record, kind: "DICTIONARYVAR".to_string(), tags });
    if !f.classes.iter().any(|c| c.iter().any(|t| t.code == 1 && t.value.trim().eq_ignore_ascii_case("DICTIONARYVAR"))) {
        f.classes.push(vec![
            group(1, "DICTIONARYVAR".into()),
            group(2, "AcDbDictionaryVar".into()),
            group(3, sections::GENERIC_APPLICATION.into()),
            group(90, "0".into()),
            group(280, "0".into()),
            group(281, "0".into()),
        ]);
    }
    Some(out)
}

fn file_tags(d: &Drawing, version: Version, old_visual_styles: bool) -> (Vec<Tag>, std::collections::HashSet<cadcraft_doc::Handle>) {
    let styled = with_table_style_variable(d);
    let d = styled.as_ref().unwrap_or(d);
    let (mut tags, kept, _) = sections::tags_kept_for(d, version, version, version < Version::R2004, false, old_visual_styles, None);
    // Kept proxies in this version's layout (#3229). Not for the DWG bridge, whose writer reads
    // them in the layout of the DWG they came from.
    proxy::proxy_layout(&mut tags, version);
    capitalize_lookup_marker(&mut tags);
    (tags, kept)
}

/// AutoCAD's object-record subclass marker for a lookup parameter is `AcDbBlockLookUpParameter`,
/// with a capital U, and it discards a DXF that writes any other spelling. The DWG bridge's reader
/// (acadrust) matches the marker exactly and knows only the lower-case form, so a drawing read from
/// a DWG carries that here; ordinary DXF output is where it must be spelled AutoCAD's way.
/// Text inside an application's `102 {NAME` … `102 }` group is its own and is left as it is.
fn capitalize_lookup_marker(tags: &mut [Tag]) {
    let mut in_group = false;
    for t in tags.iter_mut() {
        match t.code {
            0 => in_group = false,
            102 => in_group = t.str().trim().starts_with('{'),
            100 if !in_group && t.str().trim().eq_ignore_ascii_case("AcDbBlockLookupParameter") => {
                *t = Tag::s(100, "AcDbBlockLookUpParameter");
            }
            _ => {}
        }
    }
}

/// One record written after an entity's own, at `index`: an INSERT's ATTRIB, then its SEQEND
/// (items of a POLYLINE's sequence are not records `entnext` reaches yet). The record's type name
/// and groups without its `0` group; its handle (5) and owner (330) are left out: it has no
/// handle of its own in the drawing (the writer makes one per file), and its owner is the entity.
/// `None` past the last record, and for an entity written as a single record. AutoLISP's
/// `entnext` and `entget` read one record at a time through it, never writing the entity's other
/// records.
pub fn entity_sub_record(d: &Drawing, e: &Entity, index: usize) -> Option<(String, Vec<Tag>)> {
    let cadcraft_doc::EntityKind::Insert(i) = &e.kind else { return None };
    if i.attribs.is_empty() {
        return None;
    }
    let mut w = W {
        dwg_text: None,
        t: Vec::new(),
        next: d.handseed.max(0x100).saturating_add(0x1000),
        used: HashSet::new(),
        pstyles: HashMap::new(),
        layers: HashMap::new(),
        ucss: HashMap::new(),
        vport_ucs: Vec::new(),
        reactors: HashMap::new(),
        xdicts: HashMap::new(),
    };
    let cx = Ctx { target: Version::R2018, legacy_columns: true, ..Ctx::default() };
    match i.attribs.get(index) {
        Some(a) => {
            let base = d.block(&i.block).and_then(|b| common::attdef_base(b, &a.tag));
            // AutoLISP sees the whole value as group 1, which `entmod` sets (#4174).
            let mut plain;
            let a = if a.multiline.as_ref().is_some_and(|m| m.single_line.is_some()) {
                plain = a.clone();
                plain.multiline.iter_mut().for_each(|m| m.single_line = None);
                &plain
            } else {
                a
            };
            entity::attrib_record(&mut w, d, e, index, a, base, &cx);
        }
        None if index == i.attribs.len() => entity::seqend_record(&mut w, e),
        None => return None,
    }
    let mut tags = w.t.into_iter();
    let kind = tags.next().filter(|t| t.code == 0).map(|t| t.value.as_str())?;
    let mut tags: Vec<Tag> = tags.filter(|t| t.code != 5 && t.code != 330).collect();
    // Strings as AutoLISP sees them (`10^2`, not the file's `10^ 2`), as in `entity_groups`.
    crate::dxf_read::mtext_dxf::map_text_groups(&kind, &mut tags, crate::dxf_read::mtext_dxf::decode_line);
    Some((kind, tags))
}
/// The most dash elements a linetype keeps in a DWG. The DWG writer (acadrust) stores the count in
/// one byte, so a longer pattern would come back with its count modulo 256 (none at all for 256),
/// and a DWG save keeps the first 255 instead ([`dwg_notes`] says so).
pub const DWG_MAX_LINETYPE_ELEMENTS: usize = 255;

/// The R2000 DXF the DWG bridge converts to a `dwg` version DWG: its entity types are the DWG
/// version's (MULTILEADER from 2007), and its linetypes have at most
/// [`DWG_MAX_LINETYPE_ELEMENTS`] elements, and no two of its blocks have names that differ only
/// in case ([`block_names`]). Before 2007 the texts of extended data fit it too.
pub(crate) fn dwg_bridge(d: &Drawing, dwg: Version) -> crate::Result<(String, craft_dwg::Unwritten)> {
    let renamed = block_names::apart(d);
    let d = renamed.as_ref().unwrap_or(d);
    let mut text_result = Ok(());
    let (mut tags, _, _) = sections::tags_kept_for(d, Version::R2000, dwg, false, true, true, Some(&mut text_result));
    text_result?;
    if dwg < Version::R2007 {
        cut_long_xdata(&mut tags, &code_page(d, Version::R2000));
    }
    bridge_markers(&mut tags);
    crate::dxf_table::table_json_to_bridge(&mut tags, dwg);
    if dwg >= Version::R2013 {
        action_param_markers(&mut tags);
    }
    if dwg < Version::R2004 {
        drop_colour_book_names(&mut tags);
    }
    crate::dxf_raw::seed_past_arbitrary_handles(&mut tags);
    Ok((craft_dxf::write_ascii(&tags), craft_dwg::Unwritten::new()))
}

/// Most bytes a DWG before 2007 holds in one text of extended data: its length is one byte, and a
/// longer text would make the application's whole record unreadable.
const DWG_MAX_XDATA_TEXT: usize = 255;

/// Cut the extended data texts of `tags` that take more than [`DWG_MAX_XDATA_TEXT`] bytes in
/// `code_page` (seven for a character it lacks), between characters. For each, what it belongs to:
/// the object, by its name or handle, and the application. The tables' JSON is left alone, as
/// [`crate::dxf_table::table_json_to_bridge`] splits it to fit.
fn cut_long_xdata(tags: &mut [Tag], code_page: &str) -> Vec<String> {
    let code_page = crate::dxf_table::dwg_code_page(code_page);
    let len = |text: &str| craft_dxf::write_ascii_in_page(&[Tag::s(1000, text)], code_page).len();
    let empty = len("");
    let mut cut = Vec::new();
    let mut is_json = crate::dxf_table::is_table_json();
    let (mut kind, mut name, mut handle, mut app) = (String::new(), None, None, None);
    for tag in tags {
        let json = is_json(tag);
        match tag.code {
            0 => (kind, name, handle, app) = (tag.str().trim().to_string(), None, None, None),
            // Only group 1000 strings under a 1001 application are extended data, even in an XRECORD.
            1001 => app = Some(tag.str().to_string()),
            code if code < 1000 => {
                app = None;
                match code {
                    2 if name.is_none() => name = Some(tag.str().to_string()),
                    5 | 105 if handle.is_none() => handle = Some(tag.str().to_string()),
                    _ => {}
                }
            }
            _ => {}
        }
        let Some(app) = app.as_deref().filter(|_| tag.code == 1000 && !json) else { continue };
        let craft_dxf::Value::Str(text) = &mut tag.value else { continue };
        // A character takes at most two escapes of seven bytes, so most texts need no measuring.
        if text.len() * 14 <= DWG_MAX_XDATA_TEXT || len(text) - empty <= DWG_MAX_XDATA_TEXT {
            continue;
        }
        let mut used = 0;
        let end = text.char_indices().find_map(|(at, c)| {
            used += len(c.encode_utf8(&mut [0; 4])) - empty;
            (used > DWG_MAX_XDATA_TEXT).then_some(at)
        });
        let Some(end) = end else { continue };
        text.truncate(end);
        // Only a table record's group 2 is its own name.
        let named = name.as_deref().filter(|n| !n.is_empty() && NAMED_RECORDS.contains(&kind.as_str()));
        let object = named.map_or_else(|| format!("{kind} {}", handle.as_deref().unwrap_or_default()), |n| format!("{kind} \"{n}\""));
        cut.push(if app.eq_ignore_ascii_case(dxf_ext::LAYER_DESCRIPTION_APP) && kind == "LAYER" {
            format!("the description of {object}")
        } else {
            format!("a text of {app} on {object}")
        });
    }
    cut
}

/// The symbol table records, whose group 2 is their name.
const NAMED_RECORDS: [&str; 8] = ["LAYER", "LTYPE", "STYLE", "DIMSTYLE", "VIEW", "UCS", "APPID", "BLOCK_RECORD"];

/// Most cut texts a note names; the rest are counted.
const NAMED_CUTS: usize = 5;

/// Version-specific DWG compatibility omissions, counted from the actual saved view.
/// Hosts use this before saving and when reporting saves through their byte-only I/O hooks.
pub fn dwg_compat_lost(d: &Drawing, version: Version) -> craft_dwg::Unwritten {
    let mut lost = craft_dwg::Unwritten::new();
    if version == Version::R2007 && d.foreign.objects.iter().any(legacy_visual_style) {
        let (_, kept, _) = sections::tags_kept_for(d, Version::R2000, version, false, true, true, None);
        let omitted = legacy_visualstyles_kept(d, &kept);
        if omitted != 0 {
            lost.insert("VISUALSTYLE".into(), omitted);
        }
    }
    lost
}

/// What a DXF of `version` leaves out because of visual styles in the older layout (#4785), counted
/// by DXF type: those styles and what they own. Found by comparing what the writer keeps with and
/// without them, so a style whose owner is gone, which is in no version's file, is not counted.
pub fn dxf_compat_lost(d: &Drawing, version: Version) -> craft_dwg::Unwritten {
    let mut lost = craft_dwg::Unwritten::new();
    if version >= Version::R2013 && d.foreign.objects.iter().any(|o| from_older_file(&d.foreign, o)) {
        let (_, with) = file_tags(d, version, true);
        let (_, without) = file_tags(d, version, false);
        for object in d.foreign.objects.iter().filter(|object| with.contains(&object.handle) && !without.contains(&object.handle)) {
            let count = lost.entry(object.kind.trim().to_ascii_uppercase()).or_default();
            *count = count.saturating_add(1);
        }
    }
    lost
}

fn legacy_visualstyles_kept(d: &Drawing, kept: &std::collections::HashSet<cadcraft_doc::Handle>) -> usize {
    d.foreign.objects.iter().filter(|object| kept.contains(&object.handle) && legacy_visual_style(object)).count()
}

/// The fixed-property VISUALSTYLE layout in the 2007/2010 DXF Reference has no 176/177
/// property pairs. The bridge cannot faithfully save this layout as a 2007 DWG.
fn legacy_visual_style(object: &cadcraft_doc::foreign::ForeignObject) -> bool {
    if !object.kind.trim().eq_ignore_ascii_case("VISUALSTYLE") {
        return false;
    }
    let mut properties = object.tags.iter().skip_while(|tag| tag.code != 100 || tag.value.trim() != "AcDbVisualStyle");
    properties.next();
    let mut fixed = false;
    for tag in properties.take_while(|tag| tag.code != 100 && tag.code < 1000) {
        if matches!(tag.code, 176 | 177) {
            return false;
        }
        // The bridge's fixed-layout field list, so this count agrees with
        // what the encoder omits at R2007.
        fixed |= matches!(tag.code, 40..=44 | 62..=67 | 70..=79 | 90..=93 | 170 | 171 | 173..=175 | 290 | 291 | 421);
    }
    fixed
}

/// What a DWG of `version` keeps of `d` otherwise than `d` has it, as notes for the user: one on the
/// blocks it saves under another name ([`block_names`]), one counting the linetypes with more dash
/// elements than a DWG counts, which it saves with their first [`DWG_MAX_LINETYPE_ELEMENTS`],
/// before 2007 one naming the extended data texts cut to what the file can hold, and one naming the
/// tables whose formulas and styles it leaves out. Empty when the DWG keeps them all whole.
pub fn dwg_notes(d: &Drawing, version: Version) -> Vec<String> {
    block_names::note(d).into_iter().chain(cut_data_notes(d, version)).chain(colour_book_note(d, version)).collect()
}

/// The notes of [`dwg_notes`] on the linetypes, extended data texts and tables a DWG of `version` cuts.
fn cut_data_notes(d: &Drawing, version: Version) -> Vec<String> {
    // Of the drawing the file is written from, as in [`dwg_bridge`].
    let renamed = block_names::apart(d);
    let d = renamed.as_ref().unwrap_or(d);
    let max = DWG_MAX_LINETYPE_ELEMENTS;
    let short_texts = version < Version::R2007;
    let long_linetypes = d.linetypes.iter().any(|l| l.pattern.len() > max);
    let large_tables = crate::dxf_raw::all_entities(d).any(|e| matches!(&e.kind, EntityKind::Table(t) if crate::dxf_table::may_exceed_dwg(t)));
    if !short_texts && !long_linetypes && !large_tables {
        return Vec::new();
    }
    // The writer decides which linetypes the file holds (an xref's own only when a layer uses
    // them), what extended data and which tables, so it does the counting.
    let (mut tags, _, cut) = sections::tags_kept_for(d, Version::R2000, version, false, true, true, None);
    // In the order of [`dwg_bridge`].
    let texts = if short_texts { cut_long_xdata(&mut tags, &code_page(d, Version::R2000)) } else { Vec::new() };
    crate::dxf_table::table_json_to_bridge(&mut tags, version);
    let mut notes = match cut {
        0 => Vec::new(),
        1 => vec![format!("DWG: 1 linetype has more than {max} dash elements; only its first {max} were saved.")],
        n => vec![format!("DWG: {n} linetypes have more than {max} dash elements; only the first {max} of each were saved.")],
    };
    if !texts.is_empty() {
        // The names come from the file; a control character in one would reach the terminal.
        let named = texts.iter().take(NAMED_CUTS).map(String::as_str).collect::<Vec<_>>().join("; ").replace(char::is_control, "");
        let more = match texts.len().saturating_sub(NAMED_CUTS) {
            0 => String::new(),
            n => format!("; and {n} more"),
        };
        notes.push(format!(
            "DWG: shortened in the file, as a DWG before 2007 holds at most {DWG_MAX_XDATA_TEXT} bytes of each: {named}{more}. Save the drawing as 2007 or later to keep them whole."
        ));
    }
    let tables = if large_tables { crate::dxf_table::tables_exceeding_dwg(&tags, version, &code_page(d, Version::R2000)) } else { Vec::new() };
    if !tables.is_empty() {
        let named = tables.iter().take(NAMED_TABLES).map(String::as_str).collect::<Vec<_>>().join(", ");
        let more = match tables.len().saturating_sub(NAMED_TABLES) {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        notes.push(format!(
            "DWG: the formulas, the row and cell styles and the other CADCraft settings of these tables were not saved, as they take more than the {} bytes a DWG holds for one object (tables by handle): {named}{more}. Save the drawing as DXF to keep them.",
            crate::dxf_table::DWG_MAX_XDATA
        ));
    }
    notes
}

/// Most tables a note names; the rest are counted.
const NAMED_TABLES: usize = 5;

/// The note of [`dwg_notes`] on the colour book names a DWG before 2004 leaves out, counted in the
/// tags the file is written from.
fn colour_book_note(d: &Drawing, version: Version) -> Option<String> {
    if version >= Version::R2004 {
        return None;
    }
    // Only a drawing read from a file has such a name: kept beside its object or layer, or among
    // the groups of an entity kept as read. Without one there is nothing to count.
    let kept = |x: &cadcraft_doc::foreign::ForeignExtra| x.color_book.is_some();
    let as_read = |e: &Entity| matches!(&e.kind, EntityKind::Unknown(u) if u.tags.iter().any(|t| t.code == 430));
    if !d.foreign.entities.values().any(kept) && !d.foreign.records.values().any(kept) && !crate::dxf_raw::all_entities(d).any(as_read) {
        return None;
    }
    // The writer decides which objects and layers the file holds, so it does the counting.
    let (mut tags, _, _) = sections::tags_kept_for(d, Version::R2000, version, false, true, true, None);
    let (objects, layers) = drop_colour_book_names(&mut tags);
    let count = |n: usize, one: &str| (n > 0).then(|| format!("{n} {one}{}", if n == 1 { "" } else { "s" }));
    let whose = [count(objects, "object"), count(layers, "layer")].into_iter().flatten().collect::<Vec<_>>().join(" and ");
    (!whose.is_empty()).then(|| {
        format!("DWG: the colour book names of {whose} were not saved, as a DWG 2000 has no place for them. Save as DWG 2004 or later to keep them.")
    })
}

/// Take the colour book names (group 430) of entities and layers out of `tags`, for a DWG before
/// 2004, which has no place for one: the writer refuses an entity that has one. The writer takes a
/// 430 anywhere in an entity's record for its colour book name, after the entity's own marker too,
/// where an entity kept as read can have it: each one goes. How many entities and how many layers
/// had one.
fn drop_colour_book_names(tags: &mut Vec<Tag>) -> (usize, usize) {
    let (mut objects, mut layers) = (0, 0);
    let (mut entities, mut section_next) = (false, false);
    // In a layer record; whether this record is counted.
    let (mut layer, mut counted) = (false, false);
    tags.retain(|tag| {
        match tag.code {
            0 => {
                let kind = tag.str();
                section_next = kind.trim() == "SECTION";
                layer = kind.trim() == "LAYER";
                counted = false;
            }
            2 if section_next => {
                entities = matches!(tag.str().trim(), "ENTITIES" | "BLOCKS");
                section_next = false;
            }
            430 if entities || layer => {
                let count = if layer { &mut layers } else { &mut objects };
                *count += usize::from(!counted);
                counted = true;
                return false;
            }
            _ => {}
        }
        true
    });
    (objects, layers)
}

/// Proxy type names and lookup-parameter subclass names must match the bridge reader's spelling.
/// Ordinary DXF output retains source spellings.
fn bridge_markers(tags: &mut [Tag]) {
    for tag in tags.iter_mut().filter(|tag| tag.code == 0) {
        for name in ["ACAD_PROXY_ENTITY", "ACAD_PROXY_OBJECT"] {
            if tag.str_ref().unwrap_or_default().trim().eq_ignore_ascii_case(name) {
                *tag = Tag::s(0, name);
                break;
            }
        }
    }
    // Not inside an application's `102 {NAME` group, whose text is its own.
    let mut in_group = false;
    for t in tags.iter_mut() {
        match t.code {
            0 => in_group = false,
            102 => in_group = t.str_ref().unwrap_or_default().trim().starts_with('{'),
            100 if !in_group && t.str_ref().unwrap_or_default().trim().eq_ignore_ascii_case("AcDbBlockLookupParameter") => {
                *t = Tag::s(100, "AcDbBlockLookupParameter");
            }
            _ => {}
        }
    }
}

/// The parameters of an associative array start with a marker (90) that is 1 in a DWG since 2013 and
/// 0 before. The DWG library writes the 0 of an older file into a newer one, so it gets a 1 here
/// (#4786); only for the layout of an older file, the marker and then the name (1). A library with
/// storytold/acadrust#43 does this itself, and this can go.
fn action_param_markers(tags: &mut [Tag]) {
    // Not inside an application's `102 {NAME` group, whose text is its own.
    let mut in_group = false;
    let mut in_xrecord = false;
    for i in 0..tags.len() {
        let Some([t, marker, next]) = tags.get_mut(i..).and_then(|rest| rest.first_chunk_mut::<3>()) else { return };
        match t.code {
            0 => {
                in_group = false;
                in_xrecord = t.str_ref().unwrap_or_default().trim().eq_ignore_ascii_case("XRECORD");
            }
            102 => in_group = t.str_ref().unwrap_or_default().trim().starts_with('{'),
            100 if !in_xrecord
                && !in_group
                && t.str_ref().unwrap_or_default().trim() == "AcDbAssocActionParam"
                && marker.code == 90
                && marker.i64() == 0
                && next.code == 1 =>
            {
                *marker = Tag::i(90, 1);
            }
            _ => {}
        }
    }
}

/// One entity's DXF groups, as the writer stores them, without its `0` group: its type name
/// and the groups of its record (an entity written as several records, a POLYLINE and its
/// VERTEXes, gives its first). Handles of objects outside the entity (owner, styles) are left
/// out. AutoLISP's `entget` is built on it.
pub fn entity_groups(d: &Drawing, e: &Entity) -> (String, Vec<Tag>) {
    // A handle the writer makes here goes only on the entity's later records (VERTEX, ATTRIB,
    // SEQEND), which are dropped below, so no walk over the drawing's handles is needed: AutoLISP
    // calls this once per entity, and that walk would make a loop over a drawing quadratic.
    let mut w = W {
        dwg_text: None,
        t: Vec::new(),
        next: d.handseed.max(0x100).saturating_add(0x1000),
        used: HashSet::new(),
        pstyles: HashMap::new(),
        layers: HashMap::new(),
        ucss: HashMap::new(),
        vport_ucs: Vec::new(),
        reactors: HashMap::new(),
        xdicts: HashMap::new(),
    };
    let cx = Ctx { target: Version::R2018, legacy_columns: true, edge_fit_counts: true, ..Ctx::default() };
    let paper = d.space_of(e.handle).is_some_and(|s| !matches!(s, cadcraft_doc::Space::Model));
    // AutoLISP sees an attribute's whole value as group 1, which `entmod` sets (#4174).
    let mut plain;
    let e = if crate::dxf_read::has_single_lines(&e.kind) {
        plain = e.clone();
        crate::dxf_read::drop_single_lines(&mut plain.kind);
        &plain
    } else {
        e
    };
    entity(&mut w, d, e, "0", paper, &cx);
    let mut tags = w.t.into_iter();
    let kind = tags.next().filter(|t| t.code == 0).map(|t| t.value.as_str()).unwrap_or_default();
    let mut tags: Vec<Tag> = tags.take_while(|t| t.code != 0).filter(|t| t.code != 330).collect();
    // Strings as AutoLISP sees them: `10^2`, not the file's `10^ 2`.
    crate::dxf_read::mtext_dxf::map_text_groups(&kind, &mut tags, crate::dxf_read::mtext_dxf::decode_line);
    (kind, tags)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dxf_object_records_spell_the_lookup_marker_autocads_way() {
        let mut tags = vec![Tag::s(0, "BLOCKLOOKUPPARAMETER"), Tag::s(100, "AcDbBlockLookupParameter"), Tag::s(94, "0")];
        capitalize_lookup_marker(&mut tags);
        assert_eq!(tags[1].str().trim(), "AcDbBlockLookUpParameter", "the object-record marker AutoCAD requires");
        // The action's marker is a different class and stays as it is, and a marker already
        // spelled AutoCAD's way is left alone.
        let mut action = vec![Tag::s(100, "AcDbBlockLookupAction")];
        capitalize_lookup_marker(&mut action);
        assert_eq!(action[0].str().trim(), "AcDbBlockLookupAction");
        capitalize_lookup_marker(&mut tags);
        assert_eq!(tags[1].str().trim(), "AcDbBlockLookUpParameter");
    }

    #[test]
    fn an_applications_102_group_keeps_its_text_when_the_lookup_marker_is_spelled() {
        let group = || {
            vec![
                Tag::s(0, "ACME_WIDGET"),
                Tag::s(102, "{ACME"),
                Tag::s(100, "acdbblocklookupparameter"),
                Tag::s(102, "}"),
                Tag::s(100, "acdbblocklookupparameter"),
            ]
        };
        let mut tags = group();
        capitalize_lookup_marker(&mut tags);
        assert_eq!(tags[2].str(), "acdbblocklookupparameter");
        assert_eq!(tags[4].str(), "AcDbBlockLookUpParameter");
        let mut tags = group();
        bridge_markers(&mut tags);
        assert_eq!(tags[2].str(), "acdbblocklookupparameter");
        assert_eq!(tags[4].str(), "AcDbBlockLookupParameter");
    }
}
