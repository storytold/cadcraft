//! What a DXF file holds that CADCraft does not model, kept as raw groups so that saving writes
//! it back (#528): entities and objects of other types, other applications' xdata, extension
//! dictionaries, persistent reactors, colour book colours and other unmodelled entity properties.
//!
//! Reading ([`read`]) keeps the data with the file's handles in [`Drawing::foreign`], plus the
//! role of every handle it refers to that CADCraft writes itself (a table record, a block, the
//! named object dictionary…). Writing ([`finish`]) runs over the finished tag list: it places the
//! entities of types CADCraft doesn't model among the written ones (the entity writer leaves them
//! out), puts the data back on the records that still exist and points each reference at what now
//! has the role it named. Kept objects get new handles above the written ones (so they never
//! collide with the handles the writer hands out). A reference to something that is gone is
//! dropped (from reactor lists and dictionaries) or written as the null handle `0`; objects whose
//! owner is gone go with it.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use cadcraft_doc::foreign::{
    Foreign, ForeignExtra, ForeignKey, ForeignObject, VertexId, XDICT_ROLE, class_group, class_index, class_number, proxy_has_string_stream,
};
use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, RawTag, Unknown};
use craft_dxf::{SectionRef, Tag, Version};

use crate::dxf_read::mtext_dxf;
use crate::dxf_write::{GENERIC_APPLICATION, class_application};

/// Named object dictionary entries CADCraft writes itself from its model (plus every key that
/// starts with `CADCRAFT`): they are read into the model, not kept raw. A change that starts
/// modelling another entry adds it here. (An entry the writer writes is also never written
/// twice: the kept one is left out.)
const MODELLED_KEYS: &[&str] = &[
    "ACAD_GROUP",
    "ACAD_LAYOUT",
    "ACAD_MLEADERSTYLE",
    "ACAD_MLINESTYLE",
    "ACAD_PLOTSTYLENAME",
    "ACAD_SCALELIST",
    "ACAD_TABLESTYLE",
    "ACAD_IMAGE_DICT",
    "ACAD_IMAGE_VARS",
];

/// Extension dictionary entries not kept raw: dimension associativity and the LAYER table's layer
/// states (CADCraft reads and rewrites them), draw order and annotation scale contexts (written
/// from their own models by the changes that model them; stale copies would contradict the
/// drawing).
const MODELLED_XDICT_KEYS: &[&str] = &["ACAD_DIMASSOC", "ACAD_LAYERSTATES", "ACAD_SORTENTS", "ACDBCONTEXTDATAMANAGER"];

/// The annotation scale contexts of a block reference are kept, though: CADCraft doesn't model a
/// reference's scale at each annotation scale, and without them AutoCAD scales an annotative
/// reference once more by the current annotation scale. They are refreshed from the reference
/// when written ([`block_contexts`]).
const CONTEXTS_KEY: &str = "ACDBCONTEXTDATAMANAGER";

/// The handles of the drawing's block references.
fn insert_handles(d: &Drawing) -> HashSet<String> {
    all_entities(d).filter(|e| matches!(e.kind, EntityKind::Insert(_))).map(|e| e.handle.hex()).collect()
}

/// Whether the object `tags` belongs to a block reference (`inserts`) or one of its attributes
/// (an ATTRIB in `ids`): their extension dictionaries keep annotation scale contexts.
fn of_insert(tags: &[Tag], inserts: &HashSet<String>, ids: &HashMap<String, ForeignKey>) -> bool {
    head(tags).owner.is_some_and(|o| inserts.contains(&o) || ids.get(&o).is_some_and(|k| k.0 == "ATTRIB"))
}

/// Whether extension dictionary entry `key` is left to CADCraft's model, in the extension
/// dictionary of a block reference (`of_insert`) or of something else.
fn modelled_xdict_key(key: &str, of_insert: bool) -> bool {
    let k = up(key);
    MODELLED_XDICT_KEYS.contains(&k.as_str()) && !(of_insert && k == CONTEXTS_KEY)
}

/// Applications whose xdata CADCraft reads and writes itself
/// ([`cadcraft_doc::RESERVED_XDATA_APPS`]). `ACAD` holds dimension overrides (DSTYLE) on
/// dimensions and dimension styles; elsewhere it is kept. On a leader only its DSTYLE list is
/// CADCraft's own (the leader's overrides, see [`acad_rest`]), on an MTEXT its columns; the rest of
/// the run is kept.
const OWN_APPS: &[&str] = cadcraft_doc::RESERVED_XDATA_APPS;

/// The `ACAD` run (`chunk`, from its `1001` group on) of a `kind` record without what is read into
/// the model and written from it: a LEADER's DSTYLE lists (its overrides), an MTEXT's columns, a
/// BLOCK_RECORD's DesignCenter list (its insertion units).
/// Empty when nothing else is in the run: then there is nothing to keep.
fn acad_rest(kind: &str, chunk: &[Tag]) -> Vec<Tag> {
    let mut rest = chunk.to_vec();
    remove_modelled(kind, &mut rest);
    if rest.len() < chunk.len() && rest.len() <= 1 { Vec::new() } else { rest }
}

/// Remove what CADCraft writes from its model from the `ACAD` xdata of a `kind` record.
fn remove_modelled(kind: &str, x: &mut Vec<Tag>) {
    match kind {
        "LEADER" => crate::dxf_ext::remove_xdata_lists(x, crate::dxf_ext::DSTYLE_LIST),
        "MTEXT" => mtext_dxf::remove_columns(x),
        "BLOCK_RECORD" => crate::dxf_ext::remove_xdata_lists(x, "DesignCenter Data"),
        _ => {}
    }
}

/// Most objects kept from one file.
const MAX_OBJECTS: usize = 1_000_000;
/// The most text the key paths of the extension dictionaries' entries take in all.
const MAX_PATH_BYTES: usize = 64 << 20;
/// Most vertices of one polyline whose identifiers are kept.
const MAX_VERTEX_IDS: usize = 1_000_000;
/// Most xdata groups kept per record (AutoCAD allows 16 KB of xdata per object).
const MAX_XDATA_GROUPS: usize = cadcraft_doc::MAX_XDATA_GROUPS;
/// Longest ownership chain followed.
const MAX_DEPTH: usize = 64;

/// Record types that structure a file: never written as an entity of another type.
const STRUCTURAL: &[&str] = &["", "SECTION", "ENDSEC", "EOF", "TABLE", "ENDTAB", "BLOCK", "ENDBLK", "SEQEND", "VERTEX", "ATTRIB", "CLASS"];

fn up(s: &str) -> String {
    s.trim().to_ascii_uppercase()
}

/// A handle as text, normalised (`002a` → `2A`); other text upper-cased.
fn norm(s: &str) -> String {
    Handle::parse_hex(s).map_or_else(|| up(s), Handle::hex)
}

fn raw(t: &Tag) -> RawTag {
    RawTag { code: t.code, value: t.str() }
}

/// A kept group with the value type its code has (so binary output encodes it right); text that
/// doesn't parse as that type stays text.
pub(crate) fn tag(r: &RawTag) -> Tag {
    use craft_dxf::{Kind, Value, kind_of};
    let v = r.value.trim();
    let value = match kind_of(r.code) {
        Kind::Real => v.parse::<f64>().ok().filter(|x| x.is_finite()).map(Value::Real),
        Kind::Int16 | Kind::Int32 | Kind::Int64 => v.parse::<i64>().ok().map(Value::Int),
        Kind::Bool => v.parse::<i64>().ok().map(|x| Value::Bool(x != 0)),
        Kind::Hex => Some(Value::Hex(v.to_string())),
        Kind::Str => None,
    };
    Tag::new(r.code, value.unwrap_or_else(|| Value::Str(r.value.clone())))
}

/// A handle value we believe: hexadecimal and not null. DXF handles are up to 16 hex digits and
/// AutoCAD writes some above 2^48 (e.g. 0xDAD1…), so the whole 64-bit range is believed.
fn handle(s: &str) -> Option<Handle> {
    Handle::parse_hex(s).filter(|h| h.0 != 0)
}

/// Group codes whose values are handles of other objects ([`cadcraft_doc::foreign::is_handle_group`]).
pub(crate) fn is_pointer(code: i32) -> bool {
    cadcraft_doc::foreign::is_handle_group(code)
}

/// The records of every section called `name`, in file order: a record that ends a section is not
/// followed by the next section's first (a mark of no record is between them).
fn all_sections<'a>(secs: &[SectionRef<'a>], name: &str) -> Recs<'a> {
    let mut out: Recs<'a> = Vec::new();
    for s in secs.iter().filter(|s| s.name == name) {
        if !out.is_empty() {
            out.push(("SECTION", 0, &[]));
        }
        out.extend(split(s.tags));
    }
    out
}

/// The records of a run of tags: (type, index of the record's `0` group, groups after it).
fn split(tags: &[Tag]) -> Recs<'_> {
    let mut out = Vec::new();
    let mut open: Option<(&str, usize)> = None;
    for (i, t) in tags.iter().enumerate() {
        if t.code == 0 {
            if let Some((k, s)) = open.take() {
                out.push((k, s, tags.get(s + 1..i).unwrap_or(&[])));
            }
            open = Some((t.str_ref().unwrap_or_default(), i));
        }
    }
    if let Some((k, s)) = open {
        out.push((k, s, tags.get(s + 1..).unwrap_or(&[])));
    }
    out
}

type ReadRec<'a> = (&'a str, usize, &'a [Tag]);
type Recs<'a> = Vec<ReadRec<'a>>;

/// A record's handle, owner, reactors and extension dictionary (groups before its xdata). The
/// group names are matched in any case, as [`unknown_entity`] does when it leaves them out.
#[derive(Default)]
struct Head {
    handle: Option<String>,
    owner: Option<String>,
    reactors: Vec<String>,
    xdict: Option<String>,
    has_reactors: bool,
}

fn head(tags: &[Tag]) -> Head {
    let mut h = Head::default();
    let mut group: Option<String> = None;
    for t in tags.iter().take_while(|t| t.code < 1000) {
        match (t.code, group.as_deref()) {
            (102, _) => {
                group = t.str_ref().and_then(|v| v.trim().strip_prefix('{')).map(up);
                h.has_reactors |= group.as_deref() == Some("ACAD_REACTORS");
            }
            (_, Some("ACAD_REACTORS")) => h.reactors.extend(t.str_ref().map(norm)),
            (_, Some("ACAD_XDICTIONARY")) if h.xdict.is_none() => {
                h.xdict = t.str_ref().map(norm);
            }
            (_, Some(_)) => {}
            (5 | 105, None) if h.handle.is_none() => h.handle = t.str_ref().map(norm),
            (330, None) if h.owner.is_none() => h.owner = t.str_ref().map(norm),
            _ => {}
        }
    }
    h
}

/// [`head`]'s handle, read as a handle ([`handle`]), without the rest of the head: the loops of
/// reading that take only the handle run over every record of the file, and building each head
/// (its texts, reactors and extension dictionary) was most of their time.
fn record_handle(tags: &[Tag]) -> Option<Handle> {
    let mut in_group = false;
    for t in tags.iter().take_while(|t| t.code < 1000) {
        match t.code {
            102 => in_group = t.str_ref().and_then(|v| v.trim().strip_prefix('{')).is_some(),
            5 | 105 if !in_group => {
                if let Some(v) = t.str_ref() {
                    return handle(v);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether a record has any `102` group (reactors, an extension dictionary or an application's
/// own group). Without one [`head`] finds no reactors and no extension dictionary, so the scan
/// and its handle text are spared: most entities of a large drawing have none (#1076).
fn has_groups(tags: &[Tag]) -> bool {
    tags.iter().take_while(|t| t.code < 1000).any(|t| t.code == 102)
}

fn val(tags: &[Tag], code: i32) -> Option<String> {
    tags.iter().take_while(|t| t.code < 1000).find(|t| t.code == code).map(Tag::str)
}

/// A dictionary's entries: (key, upper-case handle).
fn entries(tags: &[Tag]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut key: Option<String> = None;
    for t in tags.iter().take_while(|t| t.code < 1000) {
        match t.code {
            3 => key = Some(t.str()),
            350 | 360 => {
                if let Some(k) = key.take() {
                    out.push((k, norm(&t.str())));
                }
            }
            _ => {}
        }
    }
    out
}

fn is_dictionary(kind: &str) -> bool {
    kind == "DICTIONARY" || kind == "ACDBDICTIONARYWDFLT"
}

fn modelled_key(key: &str) -> bool {
    let k = up(key);
    k.starts_with("CADCRAFT") || MODELLED_KEYS.contains(&k.as_str())
}

/// The block records, BLOCKs and ENDBLKs: each one's type, its block's name as written and its handle.
fn block_handles<'r, 'a: 'r>(tables: &'r Recs<'a>, blocks: &'r Recs<'a>) -> impl Iterator<Item = (&'a str, String, String)> + 'r {
    let mut block = String::new();
    tables.iter().chain(blocks).filter_map(move |&(kind, _, t)| {
        let name = match kind {
            "BLOCK_RECORD" => val(t, 2)?,
            "BLOCK" => {
                block = val(t, 2).unwrap_or_default();
                block.clone()
            }
            "ENDBLK" => block.clone(),
            _ => return None,
        };
        Some((kind, name, head(t).handle?))
    })
}

/// Under a key that blocks whose names differ only in case share: the block that each file handle in
/// [`Foreign::targets`] was a record of.
fn target_spellings(f: &Foreign, d: &Drawing, twins: &HashSet<String>, tables: &Recs, blocks: &Recs) -> BTreeMap<Handle, String> {
    if twins.is_empty() {
        return BTreeMap::new();
    }
    block_handles(tables, blocks)
        .filter(|(_, name, _)| twins.contains(&up(name)) && d.blocks.contains_key(name))
        .filter_map(|(_, name, h)| Some((handle(&h).filter(|h| f.targets.contains_key(h))?, name)))
        .collect()
}

/// The (kind, name) of the blocks that get no kept data under the key they share: it came with
/// another of them ([`Foreign::record_spellings`]).
fn other_spellings<'d>(f: &Foreign, d: &'d Drawing) -> HashSet<(&'static str, &'d str)> {
    let mut others = HashSet::new();
    if f.record_spellings.is_empty() {
        return others;
    }
    for name in d.blocks.keys() {
        for kind in ["BLOCK_RECORD", "BLOCK"] {
            let came_with = f.record_spellings.get(&(kind.to_string(), up(name)));
            if came_with.is_some_and(|other| other != name && d.blocks.contains_key(other)) {
                others.insert((kind, name.as_str()));
            }
        }
    }
    others
}

/// Point what refers to a shared key at the block it named: the role at the block with the data (the
/// dictionary's owner among them), and each file handle whose block is known. Returns the latter,
/// by file handle.
fn point_at_spellings(f: &Foreign, tables: &Recs, blocks: &Recs, roles: &mut HashMap<ForeignKey, String>) -> HashMap<Handle, String> {
    let mut spelled = HashMap::new();
    if f.record_spellings.is_empty() && f.target_spellings.is_empty() {
        return spelled;
    }
    let mut named: HashMap<(&str, String), String> = HashMap::new();
    for (kind, name, h) in block_handles(tables, blocks) {
        named.entry((kind, name)).or_insert(h);
    }
    for (key, name) in &f.record_spellings {
        if let Some(h) = named.get(&(key.0.as_str(), name.clone())) {
            roles.insert(key.clone(), h.clone());
        }
    }
    for (h, name) in &f.target_spellings {
        if let Some((kind, upper)) = f.targets.get(h)
            && *upper == up(name)
            && let Some(written) = named.get(&(kind.as_str(), name.clone()))
        {
            spelled.insert(*h, written.clone());
        }
    }
    spelled
}

/// The roles of a file's handles (see [`ForeignKey`]): table records and tables by type and
/// name, blocks by name, the named object dictionary, its entries, and their entries.
fn identities(tables: &Recs, blocks: &Recs, entities: &Recs, objects: &Recs) -> HashMap<String, ForeignKey> {
    let mut out: HashMap<String, ForeignKey> = HashMap::new();
    fn put(out: &mut HashMap<String, ForeignKey>, h: Option<String>, k: ForeignKey) {
        if let Some(h) = h {
            out.entry(h).or_insert(k);
        }
    }
    // Attributes (written with new handles each time) by their reference and tag.
    for (t, key) in attrib_keys(blocks.iter().chain(entities).map(|(k, _, t)| (*k, *t, *t))) {
        put(&mut out, head(t).handle, ("ATTRIB".into(), key));
    }
    for (kind, _, t) in tables {
        let name = up(&val(t, 2).unwrap_or_default());
        if *kind == "TABLE" || !name.is_empty() {
            put(&mut out, head(t).handle, (if *kind == "TABLE" { "TABLE".into() } else { kind.to_string() }, name));
        }
    }
    let mut block = String::new();
    for (kind, _, t) in blocks {
        match *kind {
            "BLOCK" => {
                block = up(&val(t, 2).unwrap_or_default());
                put(&mut out, head(t).handle, ("BLOCK".into(), block.clone()));
            }
            "ENDBLK" => put(&mut out, head(t).handle, ("ENDBLK".into(), block.clone())),
            _ => {}
        }
    }
    // Annotation scales by name (written again from the model, maybe under other keys): what
    // annotation scale contexts refer to.
    for (kind, _, t) in objects.iter().filter(|(k, _, _)| k.eq_ignore_ascii_case("SCALE")) {
        if let Some(name) = val(t, 300).filter(|n| !n.trim().is_empty()) {
            put(&mut out, head(t).handle, (kind.to_ascii_uppercase(), up(&name)));
        }
    }
    let Some((_, _, root)) = objects.first().filter(|(k, _, _)| is_dictionary(k)) else { return out };
    put(&mut out, head(root).handle, ("NOD".into(), String::new()));
    let by_handle: HashMap<String, (&str, &[Tag])> = objects.iter().filter_map(|(k, _, t)| Some((head(t).handle?, (*k, *t)))).rev().collect();
    for (key, h) in entries(root) {
        put(&mut out, Some(h.clone()), ("NOD".into(), up(&key)));
        if let Some((k, t)) = by_handle.get(&h)
            && is_dictionary(k)
        {
            for (name, eh) in entries(t) {
                let kind = format!("NOD/{}", up(&key));
                // An image definition is named with its file: the name alone may stand for
                // another file.
                let image = by_handle.get(&eh).filter(|(k, _)| kind == cadcraft_doc::foreign::IMAGE_ROLE && *k == "IMAGEDEF");
                match image {
                    // The first role of a handle wins, so an IMAGEDEF already named is not read
                    // or copied again: a dictionary may list one definition under any number of
                    // keys (CWE-400).
                    Some(_) if out.contains_key(&eh) => {}
                    Some((_, body)) => put(&mut out, Some(eh), cadcraft_doc::foreign::image_role(&name, &val(body, 1).unwrap_or_default())),
                    None => put(&mut out, Some(eh), (kind, up(&name))),
                }
            }
        }
    }
    out
}

/// Other applications' xdata of a record of type `kind`: whole applications, each with valid
/// groups (codes 1000 and up, balanced `1002` braces), up to [`MAX_XDATA_GROUPS`].
fn foreign_xdata(kind: &str, tags: &[Tag]) -> Vec<RawTag> {
    let Some(start) = tags.iter().position(|t| t.code == 1001) else { return Vec::new() };
    let rest = tags.get(start..).unwrap_or(&[]);
    let mut out = Vec::new();
    // Whether the model has this MTEXT's columns: read once, however many `ACAD` runs there are.
    let mut columns = None;
    let mut i = 0;
    while let Some(first) = rest.get(i) {
        let len = rest.get(i + 1..).map_or(0, |r| r.iter().position(|t| t.code == 1001).unwrap_or(r.len()));
        let chunk = rest.get(i..i + 1 + len).unwrap_or(&[]);
        i += 1 + len;
        let app = first.str_ref().map(up).unwrap_or_default();
        let own = OWN_APPS.contains(&app.as_str()) || (app == "ACAD" && matches!(kind, "DIMENSION" | "DIMSTYLE"));
        // A leader's DSTYLE list is modelled (its overrides), and an MTEXT's columns unless they
        // are MTEXTs of their own, and a block record's insertion units unless it is model or
        // paper space's (the writer writes none for those); the rest of the `ACAD` run is kept.
        let modelled = app == "ACAD"
            && match kind {
                "LEADER" => true,
                "BLOCK_RECORD" => !space_record(tags),
                "MTEXT" => *columns.get_or_insert_with(|| mtext_dxf::read_columns(tags).is_some()),
                _ => false,
            };
        let split = modelled.then(|| acad_rest(kind, chunk));
        let chunk = split.as_deref().unwrap_or(chunk);
        if app.is_empty() || own || chunk.is_empty() || out.len() + chunk.len() > MAX_XDATA_GROUPS {
            continue;
        }
        let mut depth = 0i32;
        let mut ok = true;
        for t in chunk.iter().skip(1) {
            match (t.code, t.str_ref().map(str::trim)) {
                (c, _) if c < 1000 => ok = false,
                (1002, Some("{")) => depth += 1,
                (1002, Some("}")) => {
                    depth -= 1;
                    ok &= depth >= 0;
                }
                _ => {}
            }
        }
        if ok && depth == 0 {
            out.extend(chunk.iter().map(raw));
        }
    }
    out
}

/// Whether a BLOCK_RECORD's tags are model or paper space's (`*Model_Space`, `*Paper_Space…`).
fn space_record(tags: &[Tag]) -> bool {
    let name = tags.iter().take_while(|t| t.code != 1001).find(|t| t.code == 2).and_then(Tag::str_ref).map(|n| up(n.trim()));
    name.is_some_and(|n| n.starts_with("*MODEL_SPACE") || n.starts_with("*PAPER_SPACE"))
}

/// What [`entity_extras`] keeps of one entity record: its xdata, which belongs to the entity
/// itself (it follows the entity's copies), and the rest of its extra, boxed and only when there
/// is any (most records have none, and every one is held until they are all read).
struct EntityExtra {
    handle: Handle,
    xdata: Vec<RawTag>,
    rest: Option<Box<ForeignExtra>>,
}

/// The extras ([`extra`]) of the entity records `records` whose handle is an entity of the
/// drawing (`ents`), in the order of the records, leaving out those with none. Each takes a copy
/// of its record's other applications' xdata, and a drawing exported from Revit tags nearly every
/// one of its hundreds of thousands of objects: on native builds the records are read on all
/// cores, and the result is the same as one after the other.
fn entity_extras(records: &[&ReadRec<'_>], ents: &HashMap<Handle, bool>, kept: &HashSet<String>) -> Vec<EntityExtra> {
    let one = |(kind, _, t): &&ReadRec<'_>| {
        let handle = record_handle(t)?;
        let &unknown = ents.get(&handle)?;
        let mut x = extra(kind, t, true, unknown, kept);
        let xdata = std::mem::take(&mut x.xdata);
        let rest = (!x.is_empty()).then(|| Box::new(x));
        (!xdata.is_empty() || rest.is_some()).then_some(EntityExtra { handle, xdata, rest })
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        records.par_iter().with_min_len(PARALLEL_RECORDS).filter_map(one).collect()
    }
    #[cfg(target_arch = "wasm32")]
    {
        records.iter().filter_map(one).collect()
    }
}

/// Records [`entity_extras`] reads on one thread at least: fewer cost more to hand out than to read.
/// Tests use it on every target, to size a run that is read on several threads where there are.
#[cfg(any(test, not(target_arch = "wasm32")))]
const PARALLEL_RECORDS: usize = 512;

/// The groups of an entity's AcDbEntity subclass (after `100 AcDbEntity`, up to the next `100`).
fn entity_groups(tags: &[Tag]) -> &[Tag] {
    let Some(start) = tags.iter().position(|t| t.code == 100 && t.str_ref().is_some_and(|s| s.trim() == "AcDbEntity")) else { return &[] };
    let rest = tags.get(start + 1..).unwrap_or(&[]);
    let end = rest.iter().position(|t| t.code == 100 || t.code >= 1000).unwrap_or(rest.len());
    rest.get(..end).unwrap_or(&[])
}

/// What an entity record (`entity`) or a table record carries beyond the model; reactors and
/// the extension dictionary only when kept (`kept`).
fn extra(kind: &str, tags: &[Tag], entity: bool, unknown: bool, kept: &HashSet<String>) -> ForeignExtra {
    let h = if has_groups(tags) { head(tags) } else { Head::default() };
    let mut x = ForeignExtra {
        xdict: h.xdict.filter(|x| kept.contains(x)).and_then(|x| handle(&x)),
        reactors: h.reactors.iter().filter(|r| kept.contains(*r)).filter_map(|r| handle(r)).collect(),
        xdata: foreign_xdata(kind, tags),
        ..ForeignExtra::default()
    };
    // An unknown entity's own groups are written as they are; of table records, layers have a
    // colour book colour and a material.
    if !unknown && (entity || kind == "LAYER") {
        let props =
            if entity { entity_groups(tags) } else { tags.get(..tags.iter().position(|t| t.code >= 1000).unwrap_or(tags.len())).unwrap_or(&[]) };
        let book = props.iter().find(|t| t.code == 430).map(Tag::str);
        let rgb = props.iter().find(|t| t.code == 420).map(Tag::str);
        if let (Some(book), Some(rgb)) = (book, rgb)
            && !book.trim().is_empty()
        {
            x.color_book = Some((rgb, book));
        }
        x.props = props.iter().filter(|t| matches!(t.code, 347 | 284)).map(raw).collect();
    }
    if entity && !unknown && kind == "LWPOLYLINE" {
        x.vertex_ids = vertex_ids(tags);
    }
    x
}

/// A LWPOLYLINE record's vertices with their identifiers (group 91 after a vertex's point): one
/// per vertex, identifier 0 for a vertex without one; empty when no vertex has one
/// ([`ForeignExtra::vertex_ids`]). The points are as the reader gives them: mirrored in x when
/// the normal points down. Groups inside an application's `102 {` … `102 }` are not the
/// polyline's.
fn vertex_ids(tags: &[Tag]) -> Vec<VertexId> {
    let mut in_app = false;
    let own_tags: Vec<&Tag> = tags
        .iter()
        .take_while(|t| t.code < 1000)
        .filter(|t| {
            if t.code == 102 {
                in_app = t.str().trim_start().starts_with('{');
                return false;
            }
            !in_app
        })
        .collect();
    let own = || own_tags.iter().copied();
    let down = own().any(|t| t.code == 230 && t.f64() < 0.0);
    if !own().any(|t| t.code == 91 && t.i64() != 0) {
        return Vec::new();
    }
    let mut ids: Vec<VertexId> = Vec::new();
    for t in own() {
        match t.code {
            // A polyline past the cap keeps none: identifiers for some of its vertices would be wrong.
            10 if ids.len() >= MAX_VERTEX_IDS => return Vec::new(),
            10 => ids.push(VertexId { id: 0, x: if down { -t.f64() } else { t.f64() }, y: 0.0 }),
            20 => {
                if let Some(last) = ids.last_mut() {
                    last.y = t.f64();
                }
            }
            91 => {
                if let Some(last) = ids.last_mut() {
                    last.id = i32::try_from(t.i64()).unwrap_or(0);
                }
            }
            _ => {}
        }
    }
    ids
}

/// Every entity of the drawing (model space, layouts, blocks).
pub(crate) fn all_entities(d: &Drawing) -> impl Iterator<Item = &Entity> {
    std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .chain(d.blocks.values().map(|b| &b.entities))
        .flat_map(|s| s.iter().map(|e| e.as_ref()))
}

/// Give each entity the xdata read for it (`xdata` by entity handle).
fn put_xdata(d: &mut Drawing, mut xdata: HashMap<Handle, Vec<RawTag>>) {
    if xdata.is_empty() {
        return;
    }
    // One pass per store: nearly every entity of a file from some applications has their xdata.
    let mut give = |store: &mut cadcraft_doc::EntityStore| {
        store.modify_each(|e| xdata.remove(&e.handle), |e, xd| e.common.xdata = xd);
    };
    give(&mut d.model);
    for l in &mut d.layouts {
        give(&mut l.entities);
    }
    for b in d.blocks.values_mut() {
        give(&mut Arc::make_mut(b).entities);
    }
}

/// Keep the extras of tables, table records and blocks. Returns the names, upper-cased, that several
/// blocks have in different cases: they share their keys.
fn keep_record_extras(
    f: &mut Foreign,
    d: &Drawing,
    (tables, blocks): (&Recs, &Recs),
    ids: &HashMap<String, ForeignKey>,
    kept: &HashSet<String>,
) -> HashSet<String> {
    let layout_records: HashSet<String> = d.layouts.iter().filter_map(|l| l.block_name.as_deref()).map(up).collect();
    let mut seen = HashSet::new();
    let twins: HashSet<String> = d.blocks.keys().map(|n| up(n)).filter(|n| !seen.insert(n.clone())).collect();
    // For such a key, the block that came with data for it; `None` once a second one did.
    let mut came_with: BTreeMap<ForeignKey, Option<String>> = BTreeMap::new();
    for (kind, _, t) in tables.iter().chain(blocks.iter().filter(|(k, _, _)| *k == "BLOCK")) {
        let Some(key) = head(t).handle.and_then(|h| ids.get(&h).cloned()) else { continue };
        let mut x = extra(kind, t, *kind == "BLOCK", false, kept);
        // A layout's record under a name of its own keeps its units list too: the writer writes no
        // units for it. Read as no particular kind of record, nothing in its `ACAD` run is modelled.
        if *kind == "BLOCK_RECORD" && val(t, 2).is_some_and(|n| layout_records.contains(&up(&n))) {
            x.xdata = foreign_xdata("", t);
        }
        if !x.is_empty() {
            if matches!(key.0.as_str(), "BLOCK_RECORD" | "BLOCK") && twins.contains(&key.1) {
                let name = val(t, 2).filter(|n| d.blocks.contains_key(n));
                came_with.entry(key.clone()).and_modify(|n| *n = None).or_insert(name);
            }
            f.records.entry(key).or_insert(x);
        }
    }
    f.record_spellings = came_with.into_iter().filter_map(|(key, name)| Some((key, name?))).collect();
    twins
}

/// Keep what `secs` holds that the reader did not model in `d.foreign`.
pub(crate) fn read(secs: &[SectionRef<'_>], d: &mut Drawing, records_of: &HashMap<Handle, usize>) {
    let get = |name: &str| secs.iter().find(|s| s.name == name).map(|s| split(s.tags)).unwrap_or_default();
    let (classes, tables, blocks, entities, objects) = (get("CLASSES"), get("TABLES"), get("BLOCKS"), get("ENTITIES"), get("OBJECTS"));
    // The drawing's entities by handle: whether each is of a type CADCraft doesn't model.
    let ents = entity_types(d);
    let ids = identities(&tables, &blocks, &entities, &objects);
    // Extension dictionaries of entities and records: owner → dictionary.
    let xdict_of = extension_dictionaries(&tables, &blocks, &entities);
    // Objects by handle: the first of each, and none that has an entity's handle.
    let mut by_handle: HashMap<String, usize> = HashMap::new();
    for (i, (_, _, t)) in objects.iter().enumerate() {
        if let Some(h) = head(t).handle.filter(|h| handle(h).is_some_and(|hh| !ents.contains_key(&hh))) {
            by_handle.entry(h).or_insert(i);
        }
    }
    let root = objects.first().filter(|(k, _, _)| is_dictionary(k)).and_then(|(_, _, t)| head(t).handle);
    let root_entries = objects.first().filter(|(k, _, _)| is_dictionary(k)).map(|(_, _, t)| entries(t)).unwrap_or_default();
    let root_keys = root_key_index(&root_entries);
    let root_key = |h: &str| root_keys.get(h).map(|k| (*k).to_string());
    // An extension dictionary of an entity or record (not of another object).
    let is_xdict = |k: usize| {
        let Some((_, _, t)) = objects.get(k) else { return false };
        let hd = head(t);
        let (Some(h), Some(o)) = (hd.handle, hd.owner) else { return false };
        !by_handle.contains_key(&o) && xdict_of.get(&o) == Some(&h) && (handle(&o).is_some_and(|oh| ents.contains_key(&oh)) || ids.contains_key(&o))
    };
    // Block references and their attributes (their extension dictionaries keep annotation scale
    // contexts).
    let inserts = insert_handles(d);
    let memo = retained_objects(&objects, &ents, &ids, &by_handle, (root.as_deref(), &root_entries), &xdict_of, &inserts);
    let mut f = Foreign::default();
    let mut kept: HashSet<String> = HashSet::new();
    for (i, (kind, _, t)) in objects.iter().enumerate() {
        if memo.get(&i) != Some(&true) || f.objects.len() >= MAX_OBJECTS {
            continue;
        }
        let Some(h) = head(t).handle.and_then(|h| handle(&h)) else { continue };
        let mut tags: Vec<RawTag> = t.iter().map(raw).collect();
        if is_xdict(i) {
            strip_entries(&mut tags, of_insert(t, &inserts, &ids));
        }
        if head(t).owner == root
            && let Some(key) = root_key(&h.hex())
        {
            f.dictionary.push((key, h));
        }
        kept.insert(h.hex());
        f.objects.push(ForeignObject { handle: h, kind: kind.to_string(), tags });
    }
    // Extras of entities, then of tables, table records and blocks.
    let mut xdata_of: HashMap<Handle, Vec<RawTag>> = HashMap::new();
    let records: Vec<&ReadRec<'_>> = blocks.iter().chain(&entities).filter(|(kind, _, _)| !matches!(*kind, "BLOCK" | "ENDBLK")).collect();
    for EntityExtra { handle: hh, xdata: xd, rest } in entity_extras(&records, &ents, &kept) {
        // Xdata belongs to the entity itself (it follows the entity's copies).
        if !xd.is_empty() {
            xdata_of.entry(hh).or_insert(xd);
        }
        if let Some(x) = rest {
            f.entities.entry(hh).or_insert(*x);
        }
    }
    put_xdata(d, xdata_of);
    keep_attrib_dictionaries(&mut f, (&blocks, &entities), &kept);
    let twins = keep_record_extras(&mut f, d, (&tables, &blocks), &ids, &kept);
    keep_placements(&mut f, d);
    // Every ENTITIES and BLOCKS section, as the entity reader takes them.
    let sections: Vec<Recs> = secs.iter().filter(|s| matches!(s.name, "ENTITIES" | "BLOCKS")).map(|s| split(s.tags)).collect();
    keep_groups(&mut f, d, records_of, sections.iter().flatten(), secs);
    // The classes of kept objects and of entities of types CADCraft doesn't model, and of texts
    // along an arc: add-on programs name their own application there.
    let mut types: HashSet<String> = f.objects.iter().map(|o| up(&o.kind)).collect();
    types.extend(all_entities(d).filter_map(|e| match &e.kind {
        EntityKind::Unknown(u) => Some(up(&u.dxf_type)),
        EntityKind::ArcText(_) => Some(crate::dxf_arc_text::KIND.to_string()),
        _ => None,
    }));
    // A proxy's class is the one its group 91 numbers in the file's CLASSES: keep it too, and the
    // file's class order, by which saving renumbers the proxy.
    let class_order: Vec<String> =
        classes.iter().filter(|(k, _, _)| *k == "CLASS").take(MAX_OBJECTS).map(|(_, _, t)| up(&val(t, 1).unwrap_or_default())).collect();
    let mut proxies = false;
    let proxy_tags = f.objects.iter().filter(|o| is_proxy(&o.kind)).map(|o| &o.tags);
    let proxy_tags = proxy_tags.chain(all_entities(d).filter_map(|e| match &e.kind {
        EntityKind::Unknown(u) if is_proxy(&u.dxf_type) => Some(&u.tags),
        _ => None,
    }));
    for tags in proxy_tags {
        proxies = true;
        if let Some(name) = class_index(class_number(tags.iter().map(|r| (r.code, r.value.as_str())))).and_then(|i| class_order.get(i)) {
            types.insert(name.clone());
        }
    }
    if proxies {
        f.complete_class_table = classes.iter().filter(|(k, _, _)| *k == "CLASS").count() <= MAX_OBJECTS;
        f.class_order = class_order;
    }
    for (kind, _, t) in &classes {
        if *kind == "CLASS" && (f.complete_class_table || val(t, 1).is_some_and(|n| types.contains(&up(&n)))) && f.classes.len() < MAX_OBJECTS {
            f.classes.push(t.iter().map(raw).collect());
        }
    }
    // The roles of the handles kept data refers to.
    let mut refs: Vec<String> = Vec::new();
    let mut note = |tags: &[RawTag]| refs.extend(tags.iter().filter(|r| is_pointer(r.code)).map(|r| norm(&r.value)));
    for o in &f.objects {
        note(&o.tags);
    }
    for x in f.entities.values().chain(f.records.values()) {
        note(&x.xdata);
        note(&x.props);
    }
    for e in all_entities(d) {
        note(&e.common.xdata);
        if let EntityKind::Viewport(v) = &e.kind {
            note(&v.extra);
        }
    }
    for e in all_entities(d) {
        if let EntityKind::Unknown(u) = &e.kind {
            note(&u.tags);
        }
    }
    // A multileader's kept groups name the style, text style, linetype and block it used.
    for k in f.kept.values() {
        for (_, tags) in &k.parts {
            note(tags);
        }
    }
    for r in &refs {
        if let (Some(h), Some(k), false) = (handle(r), ids.get(r), kept.contains(r)) {
            f.targets.insert(h, k.clone());
        }
    }
    f.target_spellings = target_spellings(&f, d, &twins, &tables, &blocks);
    // The data store (ACDSDATA): the ACIS geometry of solids, regions and bodies from 2013 on.
    if let Some(ds) = secs.iter().find(|s| s.name.eq_ignore_ascii_case("ACDSDATA")) {
        f.data_store = ds.tags.iter().take(MAX_DATA_STORE_GROUPS).map(raw).collect();
    }
    if !f.is_empty() {
        f.version = file_version(secs);
    }
    // Added after the version: registered applications alone are no kept objects whose groups
    // the DWG writer must read as the file's version, and nearly every file has some (ACAD).
    let appids = tables.iter().filter(|(k, _, _)| *k == "APPID").filter_map(|(_, _, t)| val(t, 2)).map(|n| n.trim().to_string());
    f.appids = appids.take(MAX_OBJECTS).collect();
    f.handles = file_roles(secs, (&tables, &objects), ids, &ents);
    f.keep_handles = true;
    if !f.is_empty() || !f.handles.is_empty() || !f.kept.is_empty() {
        d.foreign = Arc::new(f);
    }
}

/// The file's handles of the objects CADCraft writes itself (AutoLISP's `handent`; saving gives
/// them back), in file order, so that the same ones are kept over the limit. `ids` are the roles
/// [`identities`] gave the records of the first BLOCKS and ENTITIES sections; every such section
/// counts, as the entity reader takes them (a damaged file can split its entities over several).
fn file_roles(
    secs: &[SectionRef<'_>],
    (tables, objects): (&Recs, &Recs),
    ids: HashMap<String, ForeignKey>,
    ents: &HashMap<Handle, bool>,
) -> BTreeMap<Handle, ForeignKey> {
    let (blocks, entities) = (all_sections(secs, "BLOCKS"), all_sections(secs, "ENTITIES"));
    let several = |name: &str| secs.iter().filter(|s| s.name == name).count() > 1;
    let mut ids = if several("BLOCKS") || several("ENTITIES") { identities(tables, &blocks, &entities, objects) } else { ids };
    // The roles of the records that [`identities`] gives none first, which reads them. Then each
    // identity goes to the first record that has its handle, and the records that repeat that
    // handle copy nothing: a long name is not copied once per record.
    let others = other_records(tables, &blocks, &entities, objects, &ids, MAX_PATH_BYTES);
    let numbered = tables.iter().chain(&blocks).chain(&entities).chain(objects).filter_map(|(_, _, t)| {
        let h = head(t).handle?;
        let role = ids.remove(&h)?;
        Some((h, role))
    });
    let mut seen = HashSet::new();
    numbered
        .chain(others)
        .filter_map(|(h, k)| Some((handle(&h)?, k)))
        .filter(|(h, _)| !ents.contains_key(h) && seen.insert(*h))
        .take(MAX_OBJECTS)
        .collect()
}

/// The `$ACADVER` the file's own HEADER section declares, if it does. Not the drawing's: a new
/// drawing starts as AC1032, and a file without the variable would leave that default there.
fn file_version(secs: &[SectionRef<'_>]) -> Option<String> {
    let header = secs.iter().find(|s| s.name.eq_ignore_ascii_case("HEADER"))?;
    let at = header.tags.iter().position(|t| t.code == 9 && t.str().trim().eq_ignore_ascii_case("$ACADVER"))?;
    let value = header.tags.get(at + 1).filter(|t| t.code != 9)?.str();
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn entity_types(drawing: &Drawing) -> HashMap<Handle, bool> {
    let mut types = HashMap::new();
    for entity in all_entities(drawing) {
        types.entry(entity.handle).or_insert(matches!(entity.kind, EntityKind::Unknown(_)));
    }
    types
}

fn extension_dictionaries(
    tables: &[(&str, usize, &[Tag])],
    blocks: &[(&str, usize, &[Tag])],
    entities: &[(&str, usize, &[Tag])],
) -> HashMap<String, String> {
    let mut dictionaries = HashMap::new();
    for (kind, _, tags) in tables.iter().chain(blocks).chain(entities) {
        if *kind == "ENDBLK" || !has_groups(tags) {
            continue;
        }
        let header = head(tags);
        if let (Some(owner), Some(dictionary)) = (header.handle, header.xdict) {
            dictionaries.entry(owner).or_insert(dictionary);
        }
    }
    dictionaries
}

/// Attributes' extension dictionaries (their annotation scale contexts) and other applications'
/// xdata, by attribute: an attribute is not an entity of the drawing, so its xdata stays here.
fn keep_attrib_dictionaries(f: &mut Foreign, (blocks, entities): (&Recs, &Recs), kept: &HashSet<String>) {
    for (t, key) in attrib_keys(blocks.iter().chain(entities).map(|(k, _, t)| (*k, *t, *t))) {
        let xdict = head(t).xdict.filter(|x| kept.contains(x)).and_then(|x| handle(&x));
        let xdata = foreign_xdata("ATTRIB", t);
        if xdict.is_some() || !xdata.is_empty() {
            f.records.entry(("ATTRIB".into(), key)).or_insert(ForeignExtra { xdict, xdata, ..ForeignExtra::default() });
        }
    }
}

/// Keep the groups the model does not hold of each HATCH, MTEXT and MULTILEADER, from the record
/// the reader made the entity from (`records_of`, see the reader's `Rx`). An entity the reader
/// noted no record for keeps none.
fn keep_groups<'a>(
    f: &mut Foreign,
    d: &Drawing,
    records_of: &HashMap<Handle, usize>,
    records: impl Iterator<Item = &'a ReadRec<'a>>,
    secs: &[SectionRef<'_>],
) {
    let at: HashMap<usize, (&str, &[Tag])> = records
        .filter(|(kind, _, _)| matches!(*kind, "MTEXT" | "HATCH" | "MULTILEADER"))
        .map(|(kind, _, t)| (t.as_ptr().addr(), (*kind, *t)))
        .collect();
    let mut versioned = false;
    for e in all_entities(d) {
        let Some((kind, tags)) = records_of.get(&e.handle).and_then(|record| at.get(record)) else { continue };
        // The model holds an annotative object at paper size, the record at a scale's size: the
        // written values stand.
        if cadcraft_doc::is_annotative(e) && matches!(e.kind, EntityKind::MText(_) | EntityKind::MLeader(_)) {
            continue;
        }
        let kept = match (&e.kind, *kind) {
            (EntityKind::MText(t), "MTEXT") => crate::dxf_kept::mtext_groups(tags, t, d.text_styles.by_name(&t.style)),
            (EntityKind::Hatch(h), "HATCH") => crate::dxf_kept::hatch_groups(tags, h),
            (EntityKind::MLeader(m), "MULTILEADER") => crate::dxf_kept::mleader_groups(tags, d, m),
            _ => None,
        };
        if let Some(k) = kept {
            versioned = true;
            f.kept.entry(e.handle).or_insert(k);
        }
    }
    if versioned {
        f.kept_version = file_version(secs);
    }
}

/// Block references whose extension dictionaries are kept (their annotation scale contexts), as
/// read: where the reference and its attributes were.
fn keep_placements(f: &mut Foreign, d: &Drawing) {
    for e in all_entities(d) {
        if let EntityKind::Insert(ins) = &e.kind
            && f.entities.get(&e.handle).is_some_and(|x| x.xdict.is_some())
        {
            let attribs = ins
                .attribs
                .iter()
                .map(|a| cadcraft_doc::foreign::KeptAttrib {
                    tag: a.tag.clone(),
                    insert: a.text.insert,
                    align: a.text.align_pt.unwrap_or(a.text.insert),
                    rotation: a.text.rotation,
                })
                .collect();
            f.placements
                .insert(e.handle, cadcraft_doc::foreign::KeptPlacement { insert: ins.insert, rotation: ins.rotation, scale: ins.scale, attribs });
        }
    }
}

/// The root dictionary's key for each entry handle (the first key when several name one handle),
/// built once: a lookup per object scanning the entries made a large dictionary quadratic.
fn root_key_index(root_entries: &[(String, String)]) -> HashMap<&str, &str> {
    let mut index = HashMap::with_capacity(root_entries.len());
    for (key, handle) in root_entries {
        index.entry(handle.as_str()).or_insert(key.as_str());
    }
    index
}

/// Determine which objects belong to unmodelled dictionary entries or owners.
fn retained_objects(
    objects: &[(&str, usize, &[Tag])],
    entities: &HashMap<Handle, bool>,
    records: &HashMap<String, ForeignKey>,
    by_handle: &HashMap<String, usize>,
    (root, root_entries): (Option<&str>, &[(String, String)]),
    xdict_of: &HashMap<String, String>,
    inserts: &HashSet<String>,
) -> HashMap<usize, bool> {
    let root_keys = root_key_index(root_entries);
    let root_key = |handle: &str| root_keys.get(handle).copied();
    let is_xdict = |index: usize| {
        let Some((_, _, tags)) = objects.get(index) else { return false };
        let header = head(tags);
        let (Some(handle), Some(owner)) = (header.handle, header.owner) else { return false };
        !by_handle.contains_key(&owner)
            && xdict_of.get(&owner) == Some(&handle)
            && (self::handle(&owner).is_some_and(|owner| entities.contains_key(&owner)) || records.contains_key(&owner))
    };
    let modelled_entry = |tags: &[Tag], handle: &str| {
        entries(tags).iter().any(|(key, entry_handle)| entry_handle == handle && modelled_xdict_key(key, of_insert(tags, inserts, records)))
    };
    // is_xdict reads the whole record; a dictionary that owns many objects (ACAD_GROUP with
    // hundreds of thousands of groups) would be read once per child (#862).
    let mut xdict_memo: HashMap<usize, bool> = HashMap::new();
    let mut is_xdict = |index: usize| *xdict_memo.entry(index).or_insert_with(|| is_xdict(index));
    let hard = hard_owners(objects.iter().filter_map(|(_, _, t)| Some((head(t).handle?, held(t)))));
    // One pass with `kept` the objects an earlier pass kept: a null-owner object goes with the
    // first of its hard owners that is kept.
    let mut pass = |kept: &HashMap<usize, bool>| {
        // Previously live objects already have a proved path to a retained owner. Seed that
        // proof before traversal, so mutual hard owners cannot hide it from their children.
        let mut retained: HashMap<usize, bool> = kept.iter().filter(|(_, live)| **live).map(|(&i, &live)| (i, live)).collect();
        let kept = |h: &str| by_handle.get(h).and_then(|i| kept.get(i)) == Some(&true);
        for index in 0..objects.len() {
            let mut path = Vec::new();
            let mut current = index;
            let keep = loop {
                if let Some(&known) = retained.get(&current) {
                    break known;
                }
                if path.contains(&current) || path.len() >= MAX_DEPTH {
                    break false;
                }
                path.push(current);
                let Some((_, _, tags)) = objects.get(current) else { break false };
                let header = head(tags);
                let Some(handle) = header.handle else { break false };
                let Some(owner) = owner_of(header.owner, &handle, &hard, kept) else { break false };
                if by_handle.get(&handle) != Some(&current) {
                    break false;
                }
                if root == Some(owner.as_str()) {
                    break root_key(&handle).is_some_and(|key| !modelled_key(key));
                }
                if let Some(&parent) = by_handle.get(&owner) {
                    if is_xdict(parent) && objects.get(parent).is_some_and(|object| modelled_entry(object.2, &handle)) {
                        break false;
                    }
                    current = parent;
                    continue;
                }
                if is_xdict(current) {
                    break entries(tags).iter().any(|(key, _)| !modelled_xdict_key(key, of_insert(tags, inserts, records)));
                }
                break self::handle(&owner).and_then(|owner| entities.get(&owner)) == Some(&true);
            };
            for visited in path {
                retained.insert(visited, keep);
            }
        }
        retained
    };
    settle(&hard, |kept| pass(kept))
}

/// Run `pass` until what it keeps settles. The first pass sees nothing kept, so a null-owner
/// object goes with its first hard owner; while one of its other hard owners is kept and that
/// one is not, the next pass moves it there. A file where no object has two hard owners takes
/// one pass; otherwise it stops when a pass changes nothing, after at most [`MAX_DEPTH`] more.
fn settle<K: Eq + std::hash::Hash>(
    hard: &HashMap<String, Vec<String>>,
    mut pass: impl FnMut(&HashMap<K, bool>) -> HashMap<K, bool>,
) -> HashMap<K, bool> {
    let mut kept = pass(&HashMap::new());
    if hard.values().all(|owners| owners.len() < 2) {
        return kept;
    }
    for _ in 0..MAX_DEPTH {
        let next = pass(&kept);
        if next == kept {
            break;
        }
        kept = next;
    }
    kept
}

/// The handles an object names by a hard owner reference (group 360).
fn held(tags: &[Tag]) -> impl Iterator<Item = String> + '_ {
    tags.iter().take_while(|g| g.code < 1000).filter(|g| g.code == 360).map(|g| g.str())
}

/// The objects that own each object by a hard owner reference (group 360), in file order:
/// `child handle → owner handles`.
fn hard_owners<S: AsRef<str>>(objects: impl Iterator<Item = (String, impl Iterator<Item = S>)>) -> HashMap<String, Vec<String>> {
    // Membership is hashed, while the vector keeps file order. A long list of distinct
    // holders for one child must not scan all earlier holders once per reference.
    let mut out: HashMap<String, (Vec<String>, HashSet<String>)> = HashMap::new();
    for (h, children) in objects {
        for c in children {
            let (owners, seen) = out.entry(norm(c.as_ref())).or_default();
            if seen.insert(h.clone()) {
                owners.push(h.clone());
            }
        }
    }
    out.into_iter().map(|(child, (owners, _))| (child, owners)).collect()
}

/// An object's owner: its group 330, or for one whose owner is null (another application's
/// proxy that another proxy holds) the object that hard-owns it ([`hard_owners`]): the first
/// one that is `kept`, or else the first one.
fn owner_of(owner: Option<String>, handle: &str, hard: &HashMap<String, Vec<String>>, kept: impl Fn(&str) -> bool) -> Option<String> {
    owner.filter(|o| o != "0").or_else(|| {
        let owners = hard.get(handle)?;
        owners.iter().find(|o| kept(o)).or_else(|| owners.first()).cloned()
    })
}

/// Entity types CADCraft doesn't model that the DWG writer has a form for in every version, spelled
/// as it reads them (it doesn't know a type in other letter case).
const DWG_FORMS: &[&str] = &[
    "3DSOLID",
    "REGION",
    "BODY",
    "MESH",
    "OLEFRAME",
    "OLE2FRAME",
    "ARCALIGNEDTEXT",
    "RTEXT",
    "SHAPE",
    "MPOLYGON",
    "ARC_DIMENSION",
    "LARGE_RADIAL_DIMENSION",
    "PDFUNDERLAY",
    "DWFUNDERLAY",
    "DGNUNDERLAY",
    "CAMERA",
    "SECTIONOBJECT",
    "SECTIONLINE",
    "DRAWINGVIEW",
    "ACDBVIEWREPBLOCKREFERENCE",
    "POSITIONMARKER",
    "GEOPOSITIONMARKER",
    "COORDINATION_MODEL",
    "NAVISWORKSMODEL",
    "ACDBPOINTCLOUD",
    "POINTCLOUD",
    "ACDBPOINTCLOUDEX",
    "POINTCLOUDEX",
];

/// Further ones it reads in the ENTITIES section only: not on a layout other than the first
/// written, nor in a block.
const DWG_SPACE_FORMS: &[&str] =
    &["SURFACE", "PLANESURFACE", "EXTRUDEDSURFACE", "LOFTEDSURFACE", "REVOLVEDSURFACE", "SWEPTSURFACE", "NURBSURFACE", "LIGHT"];

/// Whether the DWG writer is known to keep an entity of a type CADCraft doesn't model, written in
/// the BLOCKS section (`in_blocks`) or in ENTITIES: one it has a form for ([`DWG_FORMS`],
/// [`DWG_SPACE_FORMS`]) and, from 2013 (`modern`), a proxy. It leaves the others out of the file
/// but not out of the groups that name them.
fn dwg_writes(kind: &str, in_blocks: bool, modern: bool) -> bool {
    DWG_FORMS.contains(&kind) || (!in_blocks && DWG_SPACE_FORMS.contains(&kind)) || (modern && kind.eq_ignore_ascii_case("ACAD_PROXY_ENTITY"))
}

/// Proxy records (DXF Reference, ACAD_PROXY_OBJECT and ACAD_PROXY_ENTITY): another application's
/// objects and entities, whose class is named by number in group 91.
fn is_proxy(kind: &str) -> bool {
    matches!(up(kind).as_str(), "ACAD_PROXY_OBJECT" | "ACAD_PROXY_ENTITY")
}

/// Set a proxy's class number (see [`class_group`]).
fn set_class_number(tags: &mut [Tag], n: i64) {
    if let Some(t) = class_group(tags.iter().map(|t| (t.code, t.str()))).and_then(|i| tags.get_mut(i)) {
        *t = Tag::i(91, n);
    }
}

/// Most groups of a data store section kept (a damaged file's can be endless).
const MAX_DATA_STORE_GROUPS: usize = 1 << 26;

/// Write the drawing's kept data store section (ACDSDATA) before the end of `tags`, without the
/// records of entities that are no longer written. Only for files of AutoCAD 2013 and later
/// (`modern`), whose solids, regions and bodies keep their geometry there; the DWG bridge reads it
/// too. Nothing is written when no record's entity remains.
pub(crate) fn data_store(tags: &mut Vec<Tag>, d: &Drawing, modern: bool) {
    let ds = &d.foreign.data_store;
    if !modern || ds.is_empty() {
        return;
    }
    let written: HashSet<String> = tags.iter().filter(|t| t.code == 5).map(|t| norm(&t.str())).collect();
    // The section's own groups before its first record, then its schemas and records.
    let mut out: Vec<Tag> = vec![Tag::s(0, "SECTION"), Tag::s(2, "ACDSDATA")];
    let first = ds.iter().position(|t| t.code == 0).unwrap_or(ds.len());
    out.extend(ds.iter().take(first).map(tag));
    let mut records = 0usize;
    for rec in cadcraft_doc::foreign::data_store_records(ds) {
        let is_record = rec.first().is_some_and(|t| t.value.trim().eq_ignore_ascii_case("ACDSRECORD"));
        let owner = cadcraft_doc::foreign::data_store_owner(rec).map(|t| norm(&t.value));
        if !is_record || owner.as_ref().is_some_and(|h| written.contains(h)) {
            records += usize::from(is_record);
            out.extend(rec.iter().map(tag));
        }
    }
    if records == 0 {
        return;
    }
    out.push(Tag::s(0, "ENDSEC"));
    let at = tags.iter().rposition(|t| t.code == 0 && t.str() == "EOF").unwrap_or(tags.len());
    tags.splice(at..at, out);
}

/// Most constraint nodes, and connections per node, looked at in one constraint group.
const MAX_CONSTRAINT_NODES: usize = 100_000;

/// Put the status of every node of the kept 2D constraint groups (`ACDBASSOC2DCONSTRAINTGROUP`)
/// where a reader of the version the text is read as expects it: AutoCAD 2013 and later
/// (`modern`) write it after the node's connections, earlier versions right after its id. The
/// groups are kept as read, so a 2013+ drawing written in an older version's form had them in the
/// wrong order, and its reader took every node's status from somewhere else: AutoCAD refused the
/// DWG the bridge made from it ("Error Decrypting Data"). A group whose nodes can't all be found
/// is left as it is.
pub(crate) fn constraint_node_order(tags: &mut [Tag], modern: bool) {
    let mut i = 0;
    while i < tags.len() {
        let end = tags.iter().skip(i + 1).position(|t| t.code == 0).map_or(tags.len(), |k| i + 1 + k);
        if tags.get(i).is_some_and(|t| t.code == 0 && t.str().trim().eq_ignore_ascii_case("ACDBASSOC2DCONSTRAINTGROUP"))
            && let Some(rec) = tags.get_mut(i + 1..end)
        {
            constraint_group_order(rec, modern);
        }
        i = end;
    }
}

/// [`constraint_node_order`] for one group's groups after its type.
fn constraint_group_order(rec: &mut [Tag], modern: bool) {
    let Some(start) = rec.iter().position(|t| t.code == 100 && t.str().trim().eq_ignore_ascii_case("AcDbAssoc2dConstraintGroup")) else {
        return;
    };
    let end = rec.iter().skip(start + 1).position(|t| t.code == 100 || t.code >= 1000).map_or(rec.len(), |k| start + 1 + k);
    let Some(sec) = rec.get_mut(start + 1..end) else { return };
    let Some(nodes) = constraint_nodes(sec) else { return };
    for (at, len, old) in nodes {
        // Old order: id, status, count, connections; modern: id, count, connections, status.
        if let Some(head) = sec.get_mut(at + 1..at + len) {
            match (old, modern) {
                (true, true) => head.rotate_left(1),
                (false, false) => head.rotate_right(1),
                _ => {}
            }
        }
    }
}

/// Where each non-root node of a constraint group section starts: (index of its id, length of its
/// id, status and connections, whether its status comes right after the id). `None` unless every
/// node the group lists is found.
fn constraint_nodes(sec: &[Tag]) -> Option<Vec<(usize, usize, bool)>> {
    let int = |p: usize, code: i32| sec.get(p).filter(|t| t.code == code).and_then(|t| t.str().trim().parse::<i64>().ok());
    let count = |p: usize| int(p, 90).and_then(|n| usize::try_from(n).ok()).filter(|n| *n <= MAX_CONSTRAINT_NODES);
    // Version, flag and work plane, then the dependency and the actions.
    let mut p = sec.iter().position(|t| t.code == 360)? + 1;
    p += count(p)? + 1;
    // The next node id, then the root node: id, connections, status (290).
    int(p, 90)?;
    int(p + 1, 90)?;
    p += count(p + 2)? + 3;
    int(p, 290)?;
    p += 1;
    // The registry: class name and id of each node.
    let n = count(p)?;
    p += 1;
    let mut ids = Vec::with_capacity(n);
    for _ in 0..n {
        sec.get(p).filter(|t| t.code == 1)?;
        ids.push(int(p + 1, 90)?);
        p += 2;
    }
    let known: HashSet<i64> = ids.iter().copied().collect();
    // Groups looked at while searching for headers, capped so a hostile group can't take long.
    let budget = std::cell::Cell::new(MAX_CONSTRAINT_NODES.saturating_mul(100));
    // A node header at `q`: its length and whether it is in the old order. Connections are ids of
    // nodes (or of the root, 0), which keeps a node's data from passing for the next header.
    let header = |q: usize, id: i64| -> Option<(usize, bool)> {
        int(q, 90).filter(|v| *v == id)?;
        let old = sec.get(q + 1)?.code == 70;
        let c = q + 1 + usize::from(old);
        let n = count(c).filter(|n| *n <= known.len())?;
        budget.set(budget.get().checked_sub(n + 1)?);
        for k in 0..n {
            int(c + 1 + k, 90).filter(|v| *v == 0 || known.contains(v))?;
        }
        if !old {
            int(c + 1 + n, 70)?;
        }
        Some((n + 3, old))
    };
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let at = (p..sec.len()).find(|q| header(*q, id).is_some())?;
        let (len, old) = header(at, id)?;
        out.push((at, len, old));
        p = at + len;
    }
    Some(out)
}

/// The identities across saves (an attribute's handle is new each time) of the ATTRIB records
/// among `recs` (type, groups, payload), in order: the reference's handle, the tag and the
/// attribute's place among the reference's attributes with that tag (a block can have two
/// attributes with one tag; reading and writing keep their order). An attribute belongs to the
/// INSERT it follows, as the reader assigns it, whatever its own owner group says; only an
/// attribute that follows no INSERT falls back to that group.
fn attrib_keys<'a, T>(recs: impl Iterator<Item = (&'a str, &'a [Tag], T)>) -> Vec<(T, String)> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut insert: Option<String> = None;
    let mut out = Vec::new();
    for (kind, t, payload) in recs {
        match kind {
            "INSERT" => insert = head(t).handle,
            "ATTRIB" => {
                let owner = insert.clone().or_else(|| head(t).owner).unwrap_or_default();
                let base = format!("{owner}/{}", up(&val(t, 2).unwrap_or_default()));
                let n = seen.entry(base.clone()).or_insert(0);
                out.push((payload, format!("{base}/{n}")));
                *n += 1;
            }
            _ => insert = None,
        }
    }
    out
}

/// An attribute's identity ([`attrib_keys`]) split: its reference, tag and place among the
/// reference's attributes with that tag.
fn split_attrib_key(key: &str) -> Option<(Handle, &str, usize)> {
    let (ins, rest) = key.split_once('/')?;
    let (tag, nth) = rest.rsplit_once('/')?;
    Some((Handle::parse_hex(ins)?, tag, nth.parse().ok()?))
}

/// The kept annotation scale contexts of block references, brought up to date with each
/// reference (see [`CONTEXTS_KEY`]). A context holds the reference's insertion point, rotation
/// (degrees) and scale at one annotation scale; the default context (group 290 = 1) was the
/// reference itself when the file was read, so each context moves, turns and scales by what the
/// reference did since. Only the contexts of references that changed are returned (by handle).
fn block_contexts(f: &Foreign, d: &Drawing, owners: &HashMap<String, String>) -> HashMap<String, ForeignObject> {
    let num = |o: &ForeignObject, code: i32| {
        o.tags.iter().find(|t| t.code == code).and_then(|t| t.value.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
    };
    // The entity a kept object belongs to: the owner past the kept dictionaries.
    let owner_entity = |h: &str| {
        let mut cur = h.to_string();
        for _ in 0..MAX_DEPTH {
            match owners.get(&cur) {
                Some(o) if owners.contains_key(o) => cur = o.clone(),
                Some(o) => return Handle::parse_hex(o),
                None => return None,
            }
        }
        None
    };
    // The contexts of each reference, together (they share their dictionary).
    let mut by_parent: BTreeMap<String, Vec<&ForeignObject>> = BTreeMap::new();
    for o in f.objects.iter().filter(|o| o.kind.eq_ignore_ascii_case("ACDB_BLKREFOBJECTCONTEXTDATA_CLASS")) {
        if let Some(p) = owners.get(&o.handle.hex()) {
            by_parent.entry(p.clone()).or_default().push(o);
        }
    }
    let mut out = HashMap::new();
    for list in by_parent.values() {
        let Some(first) = list.first() else { continue };
        let Some(h) = owner_entity(&first.handle.hex()) else { continue };
        let Some(EntityKind::Insert(ins)) = d.entity(h).map(|e| &e.kind) else { continue };
        // The reference as read: kept when it was read, else (data made before that was kept)
        // its default context.
        let (at0, z0, rot0, scale0) = match f.placements.get(&h) {
            Some(p) => (p.insert.xy(), p.insert.z, p.rotation, [p.scale.x, p.scale.y, p.scale.z]),
            None => {
                let def = list.iter().find(|o| is_default(o)).unwrap_or(first);
                let (Some(x0), Some(y0)) = (num(def, 10), num(def, 20)) else { continue };
                let s = |code: i32, now: f64| num(def, code).unwrap_or(now);
                let rot = num(def, 50).unwrap_or(0.0).to_radians();
                (
                    cadcraft_doc::geom::Vec2::new(x0, y0),
                    num(def, 30).unwrap_or(0.0),
                    rot,
                    [s(41, ins.scale.x), s(42, ins.scale.y), s(43, ins.scale.z)],
                )
            }
        };
        let turn = ins.rotation - rot0;
        let ratio = |then: f64, now: f64| if then.abs() > 1e-12 { now / then } else { 1.0 };
        let ratios = [(41, ratio(scale0[0], ins.scale.x)), (42, ratio(scale0[1], ins.scale.y)), (43, ratio(scale0[2], ins.scale.z))];
        // A move in elevation alone is a change too.
        let unchanged = (ins.insert.xy() - at0).len() < 1e-9
            && (ins.insert.z - z0).abs() < 1e-9
            && turn.abs() < 1e-12
            && ratios.iter().all(|(_, r)| (r - 1.0).abs() < 1e-12);
        if unchanged || !ratios.iter().all(|(_, r)| r.is_finite()) || !turn.is_finite() {
            continue;
        }
        for c in list {
            let mut o = (*c).clone();
            // Its offset from where the reference was moves as the reference did: back into the
            // reference's frame then, scaled (a mirror flips it), turned to its frame now.
            let at = match (num(c, 10), num(c, 20)) {
                (Some(x), Some(y)) => {
                    let off = (cadcraft_doc::geom::Vec2::new(x, y) - at0).rotate(-rot0);
                    ins.insert.xy() + cadcraft_doc::geom::Vec2::new(off.x * ratios[0].1, off.y * ratios[1].1).rotate(ins.rotation)
                }
                _ => ins.insert.xy(),
            };
            // Its height above or below the reference as read is kept, scaled with it.
            let z = num(c, 30).map_or(ins.insert.z, |cz| ins.insert.z + (cz - z0) * ratios[2].1);
            for t in &mut o.tags {
                let v = match t.code {
                    10 => Some(at.x),
                    20 => Some(at.y),
                    30 => Some(z),
                    50 => num(c, 50).map(|r| r + turn.to_degrees()),
                    41..=43 => ratios.iter().find(|(k, _)| *k == t.code).and_then(|(k, r)| num(c, *k).map(|s| s * r)),
                    _ => None,
                };
                if let Some(v) = v.filter(|v| v.is_finite()) {
                    t.value = v.to_string();
                }
            }
            out.insert(o.handle.hex(), o);
        }
    }
    out
}

/// The kept annotation scale contexts of block references' attributes, brought up to date. A
/// context holds the attribute's insertion and alignment points (10, 11) and rotation (50) at one
/// annotation scale. It keeps its own place in the block at that scale (as read, through the
/// reference's context for the same scale), moved by what the attribute did in the block since
/// (seen in its default context, 290 = 1), and is placed by the reference's context as it is now
/// (`block`: the reference contexts [`block_contexts`] refreshed). Only changed contexts are
/// returned (by handle).
fn attribute_contexts(
    f: &Foreign,
    d: &Drawing,
    owners: &HashMap<String, String>,
    block: &HashMap<String, ForeignObject>,
) -> HashMap<String, ForeignObject> {
    use cadcraft_doc::geom::{Mat3, Vec2};
    let num = |o: &ForeignObject, code: i32| {
        o.tags.iter().find(|t| t.code == code).and_then(|t| t.value.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
    };
    let text = |o: &ForeignObject, code: i32| o.tags.iter().find(|t| t.code == code).map(|t| norm(&t.value));
    // The last kept object up the owner chain (an extension dictionary) and its owner.
    let top = |h: &str| {
        let mut cur = h.to_string();
        for _ in 0..MAX_DEPTH {
            match owners.get(&cur) {
                Some(o) if owners.contains_key(o) => cur = o.clone(),
                Some(o) => return Some((cur, o.clone())),
                None => return None,
            }
        }
        None
    };
    let attribs = attribute_xdicts(f);
    // A reference's context at each scale, as read and as written: (insertion, degrees, scale).
    type Place = (Vec2, f64, (f64, f64));
    let place =
        |o: &ForeignObject| -> Option<Place> { Some((Vec2::new(num(o, 10)?, num(o, 20)?), num(o, 50).unwrap_or(0.0), (num(o, 41)?, num(o, 42)?))) };
    let mut read: HashMap<(Handle, String), Place> = HashMap::new();
    let mut now: HashMap<(Handle, String), Place> = HashMap::new();
    for o in f.objects.iter().filter(|o| o.kind.eq_ignore_ascii_case("ACDB_BLKREFOBJECTCONTEXTDATA_CLASS")) {
        let (Some((_, r)), Some(s)) = (top(&o.handle.hex()), text(o, 340)) else { continue };
        let Some(r) = Handle::parse_hex(&r) else { continue };
        if let Some(p) = place(o) {
            read.insert((r, s.clone()), p);
        }
        if let Some(p) = place(block.get(&o.handle.hex()).unwrap_or(o)) {
            now.insert((r, s), p);
        }
    }
    // The block-to-drawing transform of a reference placed at `p` (its block's base `base`).
    let matrix = |ins: &cadcraft_doc::Insert, base: Vec2, p: Place| {
        let mut i = ins.clone();
        i.insert = p.0.to3(ins.insert.z);
        i.rotation = p.1.to_radians();
        i.scale = cadcraft_doc::geom::Vec3::new(p.2.0, p.2.1, ins.scale.z);
        i.transform(base)
    };
    // Each attribute's contexts, together.
    let mut by_attrib: BTreeMap<String, Vec<&ForeignObject>> = BTreeMap::new();
    for o in f.objects.iter().filter(|o| up(&o.kind).contains("ATTRIBUTEOBJECTCONTEXTDATA")) {
        if let Some((xd, _)) = top(&o.handle.hex()) {
            by_attrib.entry(xd).or_default().push(o);
        }
    }
    let mut out = HashMap::new();
    for (xd, list) in &by_attrib {
        let Some((r, tag, nth)) = attribs.get(xd) else { continue };
        let Some(EntityKind::Insert(ins)) = d.entity(*r).map(|e| &e.kind) else { continue };
        let Some(a) = ins.attribs.iter().filter(|a| up(&a.tag) == *tag).nth(*nth) else { continue };
        let base = d.block(&ins.block).map(|b| b.base.xy()).unwrap_or_default();
        let Some(to_block_now) = ins.transform(base).inverse() else { continue };
        let Some(def) = list.iter().find(|o| is_default(o)).or(list.first()) else { continue };
        let at = |o: &ForeignObject, x: i32| Some(Vec2::new(num(o, x)?, num(o, x + 10)?));
        // What the attribute did in the block since: its default context then, the attribute now.
        let Some(def_place) = text(def, 340).and_then(|s| read.get(&(*r, s))).copied() else { continue };
        let Some(to_block_then) = matrix(ins, base, def_place).inverse() else { continue };
        let now_ins = to_block_now.apply(a.text.insert.xy());
        let now_align = to_block_now.apply(a.text.align_pt.unwrap_or(a.text.insert).xy());
        // The attribute as read (the same tag and place among its tag), in its reference as read,
        // when that was kept: its points in the block and its rotation from the reference's
        // (degrees). Else its default context in the reference's.
        let kept = f.placements.get(r).and_then(|p| {
            let k = p.attribs.iter().filter(|k| up(&k.tag) == *tag).nth(*nth)?;
            let then = matrix(ins, base, (p.insert.xy(), p.rotation.to_degrees(), (p.scale.x, p.scale.y))).inverse()?;
            Some((then.apply(k.insert.xy()), then.apply(k.align.xy()), k.rotation.to_degrees() - p.rotation.to_degrees()))
        });
        let then =
            kept.or_else(|| Some((to_block_then.apply(at(def, 10)?), to_block_then.apply(at(def, 11)?), num(def, 50).unwrap_or(0.0) - def_place.1)));
        let Some((then_ins, then_align, then_turn)) = then else { continue };
        let turn = (a.text.rotation.to_degrees() - ins.rotation.to_degrees()) - then_turn;
        for c in list {
            let Some(s) = text(c, 340) else { continue };
            let (Some(was), Some(is)) = (read.get(&(*r, s.clone())).copied(), now.get(&(*r, s)).copied()) else { continue };
            let (Some(from), to): (Option<Mat3>, Mat3) = (matrix(ins, base, was).inverse(), matrix(ins, base, is)) else { continue };
            let moved = |x: i32, delta: Vec2| at(c, x).map(|p| to.apply(from.apply(p) + delta));
            let (new_ins, new_align) = (moved(10, now_ins - then_ins), moved(11, now_align - then_align));
            let rot = num(c, 50).map(|v| v + (is.1 - was.1) + turn);
            let mut o = (*c).clone();
            let mut changed = false;
            for t in &mut o.tags {
                let v = match t.code {
                    10 => new_ins.map(|p| p.x),
                    20 => new_ins.map(|p| p.y),
                    11 => new_align.map(|p| p.x),
                    21 => new_align.map(|p| p.y),
                    50 => rot,
                    _ => None,
                };
                if let Some(v) = v.filter(|v| v.is_finite())
                    && t.value.trim().parse::<f64>().map_or(true, |old| (old - v).abs() > 1e-9)
                {
                    t.value = v.to_string();
                    changed = true;
                }
            }
            if changed {
                out.insert(o.handle.hex(), o);
            }
        }
    }
    out
}

/// Whether a kept context is its object's default one: its first 290 group (of
/// AcDbObjectContextData) is 1. An attribute context has a later 290 group of its own.
fn is_default(o: &ForeignObject) -> bool {
    o.tags.iter().find(|t| t.code == 290).is_some_and(|t| t.value.trim() == "1")
}

fn is_blkref_context(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("ACDB_BLKREFOBJECTCONTEXTDATA_CLASS")
}

fn is_attribute_context(kind: &str) -> bool {
    up(kind).contains("ATTRIBUTEOBJECTCONTEXTDATA")
}

/// Attributes' kept extension dictionaries: (reference, tag, place among the reference's
/// attributes with that tag), by dictionary handle.
fn attribute_xdicts(f: &Foreign) -> HashMap<String, (Handle, String, usize)> {
    f.records
        .iter()
        .filter(|(k, _)| k.0 == "ATTRIB")
        .filter_map(|(k, x)| {
            let (ins, tag, nth) = split_attrib_key(&k.1)?;
            Some((x.xdict?.hex(), (ins, tag.to_string(), nth)))
        })
        .collect()
}

/// The kept contexts of block references and their attributes, in line with the drawing's
/// scales ([`reconcile`]).
#[derive(Default)]
struct Reconciled {
    /// Contexts not written: their scale is gone from the drawing's scale list, or their
    /// reference is annotative in CADCraft's model and no longer supports it.
    dropped: HashSet<String>,
    /// New contexts for the scales such a reference supports without a context, with stand-in
    /// handles above every handle in use (`above`); their dictionaries list them.
    added: Vec<ForeignObject>,
    /// The SCALE objects the added contexts name (group 340): stand-in handle → the scale's role.
    scales: HashMap<String, ForeignKey>,
}

/// Bring the kept contexts of block references and their attributes (`contexts`: those already
/// refreshed, by handle) in line with the scales: a context whose SCALE is not written (deleted
/// from the drawing's list) goes. A reference CADCraft's model keeps annotative (it supports
/// scales, [`cadcraft_doc::Common::anno_scales`]) has a context for exactly the scales it
/// supports: one per new scale is made from its default context, scaled by the ratio of the two
/// scales about the reference's insertion point (as AutoCAD adds a scale). One context of each
/// reference stays the default (290 = 1). Changed dictionaries and contexts go into `contexts`.
/// New objects take stand-in handles above `above` and the kept objects' and targets' handles
/// (AutoCAD writes handles above 2^48, so no range is free by itself).
fn reconcile(
    f: &Foreign,
    d: &Drawing,
    owners: &HashMap<String, String>,
    roles: &HashMap<ForeignKey, String>,
    contexts: &mut HashMap<String, ForeignObject>,
    above: u64,
) -> Reconciled {
    use cadcraft_doc::geom::Vec2;
    let mut out = Reconciled::default();
    let num = |o: &ForeignObject, code: i32| {
        o.tags.iter().find(|t| t.code == code).and_then(|t| t.value.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
    };
    // The written scale a context names (upper case), if its SCALE is written.
    let scale_of = |o: &ForeignObject| -> Option<String> {
        let v = o.tags.iter().find(|t| t.code == 340)?;
        let k = f.targets.get(&handle(&norm(&v.value))?)?;
        (k.0 == "SCALE" && roles.contains_key(k)).then(|| k.1.clone())
    };
    let set_default = |o: &mut ForeignObject, on: bool| {
        if let Some(t) = o.tags.iter_mut().find(|t| t.code == 290) {
            t.value = if on { "1" } else { "0" }.into();
        }
    };
    // The last kept object up the owner chain (an extension dictionary) and its owner.
    let top = |h: &str| {
        let mut cur = h.to_string();
        for _ in 0..MAX_DEPTH {
            match owners.get(&cur) {
                Some(o) if owners.contains_key(o) => cur = o.clone(),
                Some(o) => return Some((cur, o.clone())),
                None => return None,
            }
        }
        None
    };
    let attribs = attribute_xdicts(f);
    // The contexts (as refreshed) by their dictionary, with the reference they belong to and
    // whether they are an attribute's.
    let mut groups: BTreeMap<String, (Handle, bool, Vec<ForeignObject>)> = BTreeMap::new();
    for o in f.objects.iter().filter(|o| is_blkref_context(&o.kind) || is_attribute_context(&o.kind)) {
        let h = o.handle.hex();
        let (Some(parent), Some((xd, owner))) = (owners.get(&h), top(&h)) else { continue };
        let attribute = is_attribute_context(&o.kind);
        let reference = if attribute { attribs.get(&xd).map(|a| a.0) } else { Handle::parse_hex(&owner) };
        let Some(reference) = reference else { continue };
        groups.entry(parent.clone()).or_insert((reference, attribute, Vec::new())).2.push(contexts.get(&h).unwrap_or(o).clone());
    }
    let mut next = f.objects.iter().map(|o| o.handle.0).chain(f.targets.keys().map(|h| h.0)).fold(above, u64::max);
    let mut fresh = || {
        next = next.saturating_add(1);
        format!("{next:X}")
    };
    // Each reference's template for new contexts: (scale, insertion point) of its default
    // context, else of its first, among those whose scale is still written.
    let mut ref_default: HashMap<Handle, (String, Vec2)> = HashMap::new();
    for (r, attribute, list) in groups.values() {
        let written: Vec<&ForeignObject> = list.iter().filter(|o| scale_of(o).is_some()).collect();
        if let (false, Some(def)) = (attribute, written.iter().find(|o| is_default(o)).or(written.first()))
            && let (Some(s), Some(x), Some(y)) = (scale_of(def), num(def, 10), num(def, 20))
        {
            ref_default.insert(*r, (s, Vec2::new(x, y)));
        }
    }
    let current = up(&d.current_anno_scale().name);
    for (dict, (r, attribute, list)) in &groups {
        let e = d.entity(*r).filter(|e| matches!(e.kind, EntityKind::Insert(_)) && cadcraft_doc::is_annotative(e));
        // The scales the reference supports, when CADCraft's model says (each written once).
        let mut wanted: Vec<String> = Vec::new();
        for s in e.map(|e| e.common.anno_scales.as_slice()).unwrap_or_default() {
            let n = up(&s.name);
            if s.is_valid() && roles.contains_key(&("SCALE".to_string(), n.clone())) && !wanted.contains(&n) {
                wanted.push(n);
            }
        }
        let mut have: Vec<(String, ForeignObject)> = Vec::new();
        for c in list {
            match scale_of(c) {
                Some(s) if e.is_none() || (wanted.contains(&s) && !have.iter().any(|(x, _)| *x == s)) => have.push((s, c.clone())),
                _ => {
                    out.dropped.insert(c.handle.hex());
                }
            }
        }
        // New contexts, from the context at the reference's default scale.
        let mut added: Vec<(String, ForeignObject)> = Vec::new();
        if let Some(e) = e
            && let Some((def_scale, at)) = ref_default.get(r)
            && let Some(template) = list.iter().find(|c| scale_of(c).as_ref() == Some(def_scale))
        {
            let factor = |name: &str| {
                d.scales
                    .iter()
                    .chain(&e.common.anno_scales)
                    .find(|s| up(&s.name) == name)
                    .map(cadcraft_doc::AnnoScale::factor)
                    .filter(|f| f.is_finite() && *f > 0.0)
            };
            for s in wanted.iter().filter(|s| !have.iter().any(|(x, _)| x == *s)) {
                let (Some(to), Some(from)) = (factor(s), factor(def_scale)) else { continue };
                let k = to / from;
                let (h, scale) = (fresh(), fresh());
                let mut o = template.clone();
                o.handle = Handle::parse_hex(&h).unwrap_or(o.handle);
                for t in &mut o.tags {
                    let v = t.value.trim().parse::<f64>().ok().filter(|v| v.is_finite());
                    let new = match (t.code, v) {
                        (5, _) => Some(h.clone()),
                        (340, _) => Some(scale.clone()),
                        (41..=43, Some(v)) if !attribute => Some((v * k).to_string()),
                        // An attribute's points scale about the reference's insertion point.
                        (10 | 11, Some(v)) if *attribute => Some((at.x + (v - at.x) * k).to_string()),
                        (20 | 21, Some(v)) if *attribute => Some((at.y + (v - at.y) * k).to_string()),
                        _ => None,
                    };
                    if let Some(new) = new {
                        t.value = new;
                    }
                }
                set_default(&mut o, false);
                out.scales.insert(scale, ("SCALE".into(), s.clone()));
                added.push((s.clone(), o));
            }
        }
        // One default: the one kept, else the current scale's, else the first.
        if !have.iter().chain(&added).any(|(_, o)| is_default(o)) {
            let pick = have.iter().chain(&added).position(|(s, _)| *s == current).unwrap_or(0);
            if let Some((_, o)) = have.get_mut(pick) {
                set_default(o, true);
                contexts.insert(o.handle.hex(), o.clone());
            } else if let Some((_, o)) = added.get_mut(pick.saturating_sub(have.len())) {
                set_default(o, true);
            }
        }
        if added.is_empty() {
            continue;
        }
        // The dictionary lists the new contexts (as `*A<n>`, after its own).
        let Some(mut dobj) = contexts.get(dict).or_else(|| f.objects.iter().find(|o| o.handle.hex() == *dict)).cloned() else { continue };
        let mut n = dobj
            .tags
            .iter()
            .filter(|t| t.code == 3)
            .filter_map(|t| t.value.trim().strip_prefix("*A").and_then(|n| n.parse::<u64>().ok()))
            .max()
            .unwrap_or(0);
        let at = dobj.tags.iter().position(|t| t.code >= 1000).unwrap_or(dobj.tags.len());
        let mut entries = Vec::new();
        for (_, o) in &added {
            n = n.saturating_add(1);
            entries.push(RawTag { code: 3, value: format!("*A{n}") });
            entries.push(RawTag { code: 350, value: o.handle.hex() });
        }
        dobj.tags.splice(at..at, entries);
        contexts.insert(dict.clone(), dobj);
        out.added.extend(added.into_iter().map(|(_, o)| o));
    }
    out
}

/// AutoCAD's current annotation scale, kept with its variable dictionary (the named object
/// dictionary's `AcDbVariableDictionary`, a DICTIONARYVAR `CANNOSCALE` with the scale's name in
/// group 1), brought up to date with the drawing's: AutoCAD opens the drawing at that scale. It
/// names the scale the contexts are written at ([`Drawing::current_anno_scale`]), 1:1 when the
/// drawing's names none of its scales. `None` when the file had none.
fn current_scale(f: &Foreign, d: &Drawing) -> Option<(String, ForeignObject)> {
    drawing_variable(f, "CANNOSCALE", d.current_anno_scale().name, false)
}

/// The current table style, kept beside `CANNOSCALE`, brought up to date the same way: a DWG has
/// it nowhere else. A record that another variable of the dictionary names too is left as it is,
/// so the style never takes the value of another setting.
pub(crate) fn current_table_style(f: &Foreign, d: &Drawing) -> Option<(String, ForeignObject)> {
    drawing_variable(f, "CTABLESTYLE", d.header.str("CTABLESTYLE", "Standard"), true)
}

/// The variable `name` of the kept variable dictionary with the value `to`, by its handle; with
/// `alone`, only when no other entry of the dictionary names the same record.
fn drawing_variable(f: &Foreign, name: &str, to: String, alone: bool) -> Option<(String, ForeignObject)> {
    let vars = f.dictionary.iter().find(|(k, _)| k.trim().eq_ignore_ascii_case("AcDbVariableDictionary"))?.1;
    let object = |h: &str| f.objects.iter().find(|o| o.handle.hex() == norm(h));
    let dict = object(&vars.hex())?;
    let at = dict.tags.iter().position(|t| t.code == 3 && t.value.trim().eq_ignore_ascii_case(name))?;
    let var = dict.tags.get(at + 1).filter(|t| matches!(t.code, 350 | 360))?;
    if alone && dict.tags.iter().filter(|t| matches!(t.code, 350 | 360) && norm(&t.value) == norm(&var.value)).count() > 1 {
        return None;
    }
    let mut o = object(&var.value)?.clone();
    o.tags.iter_mut().find(|t| t.code == 1)?.value = to;
    Some((o.handle.hex(), o))
}

/// The kept annotation scale context objects (each `AcDbContextDataManager` an extension
/// dictionary lists, and everything owned below it), by handle: what a DWG save leaves out. The
/// dictionaries that list them drop the entry when the manager isn't written.
fn kept_context_objects(f: &Foreign, own: &HashMap<String, Option<String>>) -> HashSet<String> {
    let mut managers: HashSet<String> = HashSet::new();
    for o in f.objects.iter().filter(|o| is_dictionary(&o.kind)) {
        for w in o.tags.windows(2) {
            if let [k, v] = w
                && k.code == 3
                && up(&k.value) == CONTEXTS_KEY
                && matches!(v.code, 350 | 360)
            {
                managers.insert(norm(&v.value));
            }
        }
    }
    let under = |h: &str| {
        let mut cur = h.to_string();
        for _ in 0..MAX_DEPTH {
            if managers.contains(&cur) {
                return true;
            }
            match own.get(&cur).cloned().flatten() {
                Some(o) => cur = o,
                None => return false,
            }
        }
        false
    };
    f.objects.iter().map(|o| o.handle.hex()).filter(|h| under(h)).collect()
}

/// Drop an extension dictionary's modelled entries (key and handle) from its groups (`of_insert`:
/// it is a block reference's).
fn strip_entries(tags: &mut Vec<RawTag>, of_insert: bool) {
    let mut out = Vec::with_capacity(tags.len());
    let mut i = 0;
    while let Some(t) = tags.get(i) {
        if t.code == 3 && modelled_xdict_key(&t.value, of_insert) && tags.get(i + 1).is_some_and(|n| matches!(n.code, 350 | 360)) {
            i += 2;
            continue;
        }
        out.push(t.clone());
        i += 1;
    }
    *tags = out;
}

/// An entity of a type CADCraft doesn't model, as read, with its handle, owner, space and layer
/// from the drawing. Its reactors, extension dictionary and xdata are added by [`finish`] (they
/// are kept with the drawing's other foreign data); its references are remapped there too. An
/// application's own `102 {NAME` groups are kept as read, like those of unknown objects; the
/// handles inside them are remapped by [`finish`] with the entity's other references. A kept group
/// still open at the end of the entity is closed there.
pub(crate) fn unknown_entity(u: &Unknown, e: &Entity, owner: &str, paper: bool) -> Vec<Tag> {
    let kind = up(&u.dxf_type);
    if STRUCTURAL.contains(&kind.as_str()) || u.dxf_type.trim() != u.dxf_type {
        return Vec::new();
    }
    let mut out = vec![Tag::s(0, u.dxf_type.clone()), Tag::s(5, e.handle.hex()), Tag::s(330, owner)];
    let fixed = out.len();
    // Inside a `102 {NAME` group: whether it is dropped (reactors and extension dictionary are
    // written by `finish`) or kept as it is (an application's own group).
    let mut in_group: Option<bool> = None;
    let mut owner_seen = false;
    let mut layer = false;
    let mut paper_done = !paper;
    for r in u.tags.iter().take_while(|r| r.code < 1000) {
        if r.code == 102 {
            let v = r.value.trim();
            let skip = match in_group {
                Some(skip) => skip,
                // A stray `102 }` outside any group is dropped.
                None => v.strip_prefix('{').is_none_or(|n| matches!(up(n).as_str(), "ACAD_REACTORS" | "ACAD_XDICTIONARY")),
            };
            if v.starts_with('{') && in_group.is_none() {
                in_group = Some(skip);
            } else if !v.starts_with('{') {
                // `}`, a closer that names its group (`ATTRRECORD}`), or any other 102 value that
                // doesn't open a group: where every scan of the written tags (`drop_groups`,
                // `outside_groups`, `head`) ends a group too, so they agree on what is inside it.
                in_group = None;
            }
            if !skip {
                out.push(tag(r));
            }
            continue;
        }
        if let Some(skip) = in_group {
            if !skip {
                out.push(tag(r));
            }
            continue;
        }
        match r.code {
            5 | 67 => continue,
            // After a subclass marker, 330 can be proxy data even without a source owner.
            100 => owner_seen = true,
            330 if !owner_seen => {
                owner_seen = true;
                continue;
            }
            8 => {
                layer = true;
                out.push(Tag::s(8, e.common.layer.clone()));
                continue;
            }
            _ => {}
        }
        out.push(tag(r));
        if r.code == 100 && r.value.trim() == "AcDbEntity" && !paper_done {
            out.push(Tag::i(67, 1));
            paper_done = true;
        }
    }
    if in_group == Some(false) {
        out.push(Tag::s(102, "}"));
    }
    let mut lead = Vec::new();
    if !paper_done {
        lead.push(Tag::i(67, 1));
    }
    if !layer {
        lead.push(Tag::s(8, e.common.layer.clone()));
    }
    out.splice(fixed..fixed, lead);
    out
}

/// Leave out the `102 {NAME` groups of an entity written by [`unknown_entity`].
fn drop_groups(tags: &mut Vec<Tag>) {
    let mut open = false;
    tags.retain(|t| {
        if t.code == 102 {
            open = t.str().trim().starts_with('{');
            return false;
        }
        !open
    });
}

/// A written record: section, type, the index of its `0` group and the end of its groups.
struct Rec {
    sec: String,
    kind: String,
    start: usize,
    end: usize,
}

/// The written attributes' identities ([`attrib_keys`]), by record start.
fn written_attribs(recs: &[Rec], tags: &[Tag]) -> HashMap<usize, String> {
    let body = |r: &Rec| tags.get(r.start + 1..r.end).unwrap_or(&[]);
    let recs = recs.iter().filter(|r| matches!(r.sec.as_str(), "ENTITIES" | "BLOCKS"));
    attrib_keys(recs.map(|r| (r.kind.as_str(), body(r), r.start))).into_iter().collect()
}

/// The kept annotation scale contexts of block references and their attributes, up to date with
/// the references and in line with the drawing's scales ([`reconcile`]); the new objects' owners
/// join `owners`.
fn refreshed_contexts(
    f: &Foreign,
    d: &Drawing,
    owners: &mut HashMap<String, String>,
    roles: &HashMap<ForeignKey, String>,
    tags: &[Tag],
) -> (HashMap<String, ForeignObject>, Reconciled) {
    let mut contexts = block_contexts(f, d, owners);
    let attribute = attribute_contexts(f, d, owners, &contexts);
    contexts.extend(attribute);
    contexts.extend(current_table_style(f, d));
    // Last: in a file that has one record for both, the scale is the one kept up to date before.
    contexts.extend(current_scale(f, d));
    let rec = reconcile(f, d, owners, roles, &mut contexts, seed(tags).max(max_handle(tags)));
    for o in &rec.added {
        if let Some(parent) = o.tags.iter().find(|t| t.code == 330) {
            owners.insert(o.handle.hex(), norm(&parent.value));
        }
    }
    (contexts, rec)
}

/// The kept annotation scale contexts as [`finish`] writes them: brought up to date
/// ([`refreshed_contexts`]), or for the DWG bridge, which doesn't carry them into a DWG yet
/// (storytold/craft-libs#2005), all of them dropped, as before they were kept. The current table
/// style comes along either way.
fn contexts_for(
    f: &Foreign,
    d: &Drawing,
    (owners, own): (&mut HashMap<String, String>, &HashMap<String, Option<String>>),
    roles: &HashMap<ForeignKey, String>,
    tags: &[Tag],
    bridge: bool,
) -> (HashMap<String, ForeignObject>, Reconciled) {
    if bridge {
        return (current_table_style(f, d).into_iter().collect(), Reconciled { dropped: kept_context_objects(f, own), ..Reconciled::default() });
    }
    refreshed_contexts(f, d, owners, roles, tags)
}

fn written_records(tags: &[Tag]) -> Vec<Rec> {
    let mut out: Vec<Rec> = Vec::new();
    let mut sec = String::new();
    for (kind, start, body) in split(tags) {
        if kind == "SECTION" {
            sec = body.iter().find(|t| t.code == 2).map(Tag::str).unwrap_or_default();
        }
        out.push(Rec { sec: sec.clone(), kind: kind.to_string(), start, end: start + 1 + body.len() });
        if out.last().is_some_and(|r| r.kind == "ENDSEC") {
            sec.clear();
        }
    }
    out
}

/// A non-graphic record as written: its type, its groups after the type (its handle in group 5)
/// and its role when it has one.
pub type ObjectRecord = (String, Vec<Tag>, Option<ForeignKey>);

/// The drawing's non-graphic records as a DXF file of it holds them: the tables and their
/// records, the BLOCK records and the objects, in file order, each with its role (a table record,
/// a block, the named object dictionary or one of its entries) when it has one. Their handles are
/// the written file's: the same for the same drawing. AutoLISP's dictionary and table functions
/// (`namedobjdict`, `dictsearch`, `tblobjname`, `entget` of a non-graphic object) read it.
pub fn object_records(d: &Drawing) -> Vec<ObjectRecord> {
    let tags = crate::dxf_write::record_tags(d);
    let recs = written_records(&tags);
    let body = |r: &Rec| tags.get(r.start + 1..r.end).unwrap_or(&[]);
    let by_sec = |name: &str| -> Recs {
        recs.iter().filter(|r| r.sec == name && r.kind != "SECTION" && r.kind != "ENDSEC").map(|r| (r.kind.as_str(), r.start, body(r))).collect()
    };
    let (tables, blocks, objects) = (by_sec("TABLES"), by_sec("BLOCKS"), by_sec("OBJECTS"));
    // Only non-graphic records are listed: no attribute identities are needed.
    let ids = identities(&tables, &blocks, &Vec::new(), &objects);
    let tables = tables.iter().filter(|(k, _, _)| *k != "ENDTAB");
    let blocks = blocks.iter().filter(|(k, _, _)| *k == "BLOCK");
    tables
        .chain(blocks)
        .chain(objects.iter())
        .map(|(kind, _, t)| (kind.to_string(), t.to_vec(), head(t).handle.and_then(|h| ids.get(&h).cloned())))
        .collect()
}

/// The `dependentOnObject` handle (first group 330 inside the `AcDbAssocDependency` subclass) of
/// a kept associative dependency, when it is non-null.
fn assoc_dependency_target(o: &ForeignObject) -> Option<String> {
    let mut in_dep = false;
    for r in &o.tags {
        if r.code == 100 {
            if in_dep {
                break;
            }
            in_dep = r.value.trim().eq_ignore_ascii_case("AcDbAssocDependency");
        } else if in_dep && r.code == 330 {
            let v = norm(&r.value);
            return (!v.is_empty() && v != "0").then_some(v);
        }
    }
    None
}

/// The groups of an `AcDbAssocAction` subclass before its dependency count: `100 AcDbAssocAction`,
/// `90` version, `90` status, `330` network, `360` body, `90` index and `90` highest dependency index.
const ASSOC_ACTION_HEADER: [i32; 7] = [100, 90, 90, 330, 360, 90, 90];

/// If `tags[at]` is the dependency count (group 90) of an `AcDbAssocAction` subclass, returns the count.
/// The count is followed by one group per dependency: 360 for an owned dependency, 330 for one the
/// action does not own. acadrust writes this layout (`write_assoc_action` in acadrust 0.6.6's
/// `io/dxf/writer/section_writer/associative.rs`) and reads it back (`read_action` in
/// `io/dxf/reader/section_reader/associative.rs`). A DWG reaches this code through that writer, so a
/// kept action from a DWG has this form too.
///
/// The match is positional on purpose. When the class version is above 1, the list is followed by
/// `90 0`, `90 n` and n group-360 owned parameters. A loose match on a group 90 before handles also
/// takes that second list.
fn assoc_action_dep_count(tags: &[RawTag], at: usize) -> Option<usize> {
    if at < ASSOC_ACTION_HEADER.len() || tags.get(at)?.code != 90 {
        return None;
    }
    let start = at - ASSOC_ACTION_HEADER.len();
    if !tags[start].value.trim().eq_ignore_ascii_case("AcDbAssocAction") {
        return None;
    }
    if !ASSOC_ACTION_HEADER.iter().enumerate().all(|(k, &c)| tags[start + k].code == c) {
        return None;
    }
    let count = usize::try_from(tags[at].value.trim().parse::<i64>().ok()?).ok()?;
    let deps = tags.get(at + 1..at + 1 + count)?;
    deps.iter().all(|t| matches!(t.code, 330 | 360)).then_some(count)
}

/// The index of a kept object's `100 AcDbAssocAction` marker. An associative network derives from
/// an action, so it has one too.
fn assoc_action_marker(tags: &[RawTag]) -> Option<usize> {
    tags.iter().position(|t| t.code == 100 && t.value.trim().eq_ignore_ascii_case("AcDbAssocAction"))
}

/// The dependency list of a kept action that [`assoc_action_dep_count`] recognizes: the index of
/// its count group and the count.
fn assoc_action_list(tags: &[RawTag]) -> Option<(usize, usize)> {
    let at = assoc_action_marker(tags)? + ASSOC_ACTION_HEADER.len();
    Some((at, assoc_action_dep_count(tags, at)?))
}

/// Whether a kept object is an action whose dependency list has a form we do not know. Its list
/// cannot be rewritten, so the dependencies it owns are not pruned.
fn is_unknown_assoc_action(tags: &[RawTag]) -> bool {
    assoc_action_marker(tags).is_some() && assoc_action_list(tags).is_none()
}

/// How a kept object depends on another in the dependency prune of [`finish`].
#[derive(Clone, Copy)]
enum Link {
    /// The other is its `dependentOnObject`.
    Target,
    /// The other is its owner (group 330).
    Owner,
    /// Its owner is null and the other holds it by group 360.
    Holder,
    /// The other is an action of unknown form that names it.
    Named,
}

/// Mark dropped in `alive_memo` the kept dependencies whose `dependentOnObject` is not written, and
/// the kept objects whose owner, as [`owner_of`] finds it, is dropped, until nothing more goes.
/// `objs`: the kept objects by handle; `own`: their group 330 owners; `hard`: their hard owners;
/// `roles` and `entities`: the written roles and entities a target may name.
fn prune_dependencies(
    f: &Foreign,
    objs: &HashMap<String, &ForeignObject>,
    own: &HashMap<String, Option<String>>,
    hard: &HashMap<String, Vec<String>>,
    roles: &HashMap<ForeignKey, String>,
    entities: &HashSet<String>,
    alive_memo: &mut HashMap<String, bool>,
) {
    // A dependency stays while a written action of unknown form names it by group 330 or 360, or is
    // its owner. That action's list and count stay as read, and only the dangling target becomes
    // null. Each kept action is classified once, here.
    let unknown_actions: HashSet<String> = f.objects.iter().filter(|o| is_unknown_assoc_action(&o.tags)).map(|o| o.handle.hex()).collect();
    // What an object's fate depends on, by the object it names: when that one is dropped, the object
    // is looked at again. Built once, so the prune takes time linear in the objects and their links
    // whatever order a chain of them has in the file.
    let mut watchers: HashMap<String, Vec<(String, Link)>> = HashMap::new();
    // For each dependency: how many written actions of unknown form name it.
    let mut named_by: HashMap<String, usize> = HashMap::new();
    // For each object with a null owner and hard owners: how many of them are written.
    let mut holders: HashMap<String, usize> = HashMap::new();
    // Each dependency's target, read once.
    let mut targets: HashMap<String, String> = HashMap::new();
    let live = |m: &HashMap<String, bool>, h: &str| m.get(h) == Some(&true);
    for o in f.objects.iter().filter(|o| live(alive_memo, &o.handle.hex())) {
        let h = o.handle.hex();
        if unknown_actions.contains(&h) {
            let named: HashSet<String> =
                o.tags.iter().take_while(|t| t.code < 1000).filter(|t| matches!(t.code, 330 | 360)).map(|t| norm(&t.value)).collect();
            for n in named {
                *named_by.entry(n.clone()).or_default() += 1;
                watchers.entry(h.clone()).or_default().push((n, Link::Named));
            }
        }
        if let Some(t) = assoc_dependency_target(o) {
            if objs.contains_key(&t) {
                watchers.entry(t.clone()).or_default().push((h.clone(), Link::Target));
            }
            targets.insert(h.clone(), t);
        }
        match own.get(&h).cloned().flatten().filter(|o| o != "0") {
            Some(owner) => watchers.entry(owner).or_default().push((h.clone(), Link::Owner)),
            None => {
                let owners = hard.get(&h).map(Vec::as_slice).unwrap_or_default();
                if !owners.is_empty() {
                    holders.insert(h.clone(), owners.iter().filter(|x| live(alive_memo, x)).count());
                }
                for x in owners {
                    watchers.entry(x.clone()).or_default().push((h.clone(), Link::Holder));
                }
            }
        }
    }
    // Every written object is looked at once, and again when its target or owner is dropped or when
    // the last of its hard owners or naming actions is: at most four times, whatever the file holds.
    let mut queue: VecDeque<String> = f.objects.iter().map(|o| o.handle.hex()).filter(|h| live(alive_memo, h)).collect();
    while let Some(h) = queue.pop_front() {
        if !live(alive_memo, &h) {
            continue;
        }
        // The owner is found as for the first liveness pass ([`owner_of`]). A null-owner child goes
        // with its hard owner, and a child with another live hard owner stays.
        let owner_dropped = match own.get(&h).cloned().flatten().filter(|o| o != "0") {
            Some(owner) => objs.contains_key(&owner) && !live(alive_memo, &owner),
            None => holders.get(&h) == Some(&0),
        };
        let kept_by_unknown = named_by.get(&h).is_some_and(|&n| n > 0)
            || own.get(&h).and_then(Option::as_deref).is_some_and(|owner| unknown_actions.contains(owner) && live(alive_memo, owner));
        let dead_target = !kept_by_unknown
            && targets.get(&h).is_some_and(|t| {
                if objs.contains_key(t) {
                    !live(alive_memo, t)
                } else if let Some(role) = handle(t).and_then(|th| f.targets.get(&th)) {
                    !roles.contains_key(role)
                } else {
                    !entities.contains(t)
                }
            });
        if !(owner_dropped || dead_target) {
            continue;
        }
        alive_memo.insert(h.clone(), false);
        for (w, link) in watchers.get(&h).map(Vec::as_slice).unwrap_or_default() {
            // A count matters only once it reaches zero.
            let count = match link {
                Link::Named => named_by.get_mut(w),
                Link::Holder => holders.get_mut(w),
                Link::Target | Link::Owner => None,
            };
            if let Some(n) = count {
                *n = n.saturating_sub(1);
                if *n > 0 {
                    continue;
                }
            }
            queue.push_back(w.clone());
        }
    }
}

/// Remaps the kept data's handles onto a written file.
struct Map<'a> {
    f: &'a Foreign,
    /// Named object dictionary entries selected for this output.
    dictionary: &'a [(String, Handle)],
    /// Kept objects that are written: file handle → new handle.
    alive: HashMap<String, String>,
    /// Kept objects, written or not (file handles).
    raw: HashSet<String>,
    /// Role → handle in the written file.
    roles: HashMap<ForeignKey, String>,
    /// File handle → handle in the written file, where the role is shared by blocks whose names
    /// differ only in case ([`Foreign::target_spellings`]).
    spelled: HashMap<Handle, String>,
    /// Kept dictionary → its written owner, where that is not the one it was read with ([`adopters`]).
    adopted: HashMap<Handle, String>,
    /// Entities in the written file.
    entities: HashSet<String>,
    /// Handles written records got back from the file: what named one in the file still does.
    given_back: HashSet<Handle>,
    /// Stand-in handles of the scales new contexts name ([`Reconciled::scales`]).
    scales: &'a HashMap<String, ForeignKey>,
    /// Handles records of the written file hold, kept objects' new handles included.
    taken: HashSet<String>,
    /// The first handle a new object can get, in this drawing or the file reopened: the drawing's
    /// own seed, which the file carries and reopening starts from (#495), not the written header's,
    /// which is above the records numbered here. Never in the band reserved from
    /// [`cadcraft_doc::HANDLE_LIMIT`] up, whose seeds reading does not restore.
    seed: u64,
    /// [`FinishOpts::columns_from_xdata`].
    columns_from_xdata: bool,
}

impl Map<'_> {
    /// The written handle for a kept reference, `Some("0")` for the null handle, `None` when what
    /// it named is gone.
    fn get(&self, old: &str) -> Option<String> {
        let v = norm(old);
        if v.is_empty() || v == "0" {
            return Some("0".into());
        }
        if self.raw.contains(&v) {
            return self.alive.get(&v).cloned();
        }
        if let Some(role) = self.scales.get(&v) {
            return self.roles.get(role).cloned();
        }
        let h = handle(&v)?;
        if let Some(written) = self.spelled.get(&h) {
            return Some(written.clone());
        }
        if let Some(role) = self.f.targets.get(&h) {
            return self.roles.get(role).cloned();
        }
        (self.entities.contains(&v) || self.given_back.contains(&h)).then_some(v)
    }

    /// A kept group with its handle remapped (a dangling one becomes null). An xdata handle (1005)
    /// to no object of the file is left to the application that wrote it, not cleared: it stays as read
    /// unless it was a kept object's (renumbered here) or a table record's or block's that is not
    /// written (a purged layer's; an attribute, an annotation scale or a dictionary entry that is gone
    /// stays as read), a written record holds it now, or it is not below the seed, where a new object
    /// could take it, now or once the file is reopened.
    ///
    /// An arbitrary handle (320–329) is one the DXF reference says is taken as is, so one to no object
    /// of the file stays as read, even above the seed, unless it named a kept object or a record that
    /// is gone since, or a written record holds it now: a reader would take it for a reference to that
    /// record, and a later save would renumber it. One that named a deleted entity stays as read.
    fn group(&self, r: &RawTag) -> Tag {
        if !is_pointer(r.code) {
            return tag(r);
        }
        let mapped = self.get(&r.value).unwrap_or_else(|| {
            let v = norm(&r.value);
            let named = self.raw.contains(&v) || handle(&v).is_some_and(|h| self.f.targets.contains_key(&h));
            if matches!(r.code, 320..=329) && !named && !self.taken.contains(&v) {
                return r.value.clone();
            }
            // Only a table record or a block can be dropped by PURGE or WBLOCK. An attribute, an
            // annotation scale or an entry of the named object dictionary is an object: a link to one
            // that is gone stays as read.
            let gone_record = handle(&v)
                .and_then(|h| self.f.targets.get(&h))
                .is_some_and(|k| !matches!(k.0.as_str(), "ATTRIB" | "SCALE") && !k.0.starts_with("NOD"));
            let free = handle(&v).is_some_and(|h| h.0 < self.seed) && !self.raw.contains(&v) && !gone_record && !self.taken.contains(&v);
            if r.code == 1005 && free { v } else { "0".into() }
        });
        Tag::s(r.code, mapped)
    }

    /// A `102 {NAME` group of the handles that still exist (nothing if none does). `adopted`: the
    /// file's handle of a former owner, and the written one of the record that owns the object now.
    fn handle_group(&self, out: &mut Vec<Tag>, name: &str, code: i32, handles: &[String], adopted: Option<(&str, &str)>) {
        let written = |h: &String| match adopted {
            Some((former, owner)) if norm(h) == norm(former) => Some(owner.to_string()),
            _ => self.get(h),
        };
        let live: Vec<String> = handles.iter().filter_map(written).filter(|h| h != "0").collect();
        if live.is_empty() {
            return;
        }
        out.push(Tag::s(102, format!("{{{name}")));
        out.extend(live.into_iter().map(|h| Tag::s(code, h)));
        out.push(Tag::s(102, "}"));
    }

    /// A kept object's groups, remapped.
    fn object(&self, o: &ForeignObject, out: &mut Vec<Tag>) {
        out.push(Tag::s(0, o.kind.clone()));
        let dict = is_dictionary(&o.kind);
        let list = assoc_action_list(&o.tags);
        let adopter = self.adopted.get(&o.handle).and_then(|owner| Some((owner_at(&o.tags)?, owner)));
        let mut i = 0;
        while let Some(r) = o.tags.get(i) {
            i += 1;
            if r.code == 102 && r.value.trim().starts_with('{') {
                // A `{NAME` group is a handle list (`{ACAD_REACTORS 330 … }`) only when every
                // group inside it is a reference under one code. Application data groups also use 102
                // brackets with mixed values and their own closing form — the AcDs thumbnail schema's
                // `{ATTRRECORD 341 h 2 name 280 1 291 1 ATTRRECORD}` — and collapsing those into
                // a handle list rewrote the handle under the LAST code read (291, a bool) and
                // dropped the rest, which strict DXF readers reject. References under different
                // codes are a record too (a layer's linetype in one viewport: `335` viewport,
                // `343` linetype). Those are written as read, references remapped, by the plain
                // path below: a dangling one becomes null, so the others keep their places.
                let end = (i..o.tags.len()).find(|&k| o.tags[k].code == 102).unwrap_or(o.tags.len());
                let inner = &o.tags[i..end];
                if inner.first().is_some_and(|f| !is_pointer(f.code) || inner.iter().any(|n| n.code != f.code)) {
                    out.push(tag(r));
                    continue;
                }
                let name = r.value.trim().trim_start_matches('{').to_string();
                let mut hs = Vec::new();
                let mut code = 330;
                while let Some(n) = o.tags.get(i) {
                    if n.code == 102 {
                        if n.value.trim() == "}" {
                            i += 1;
                        }
                        break;
                    }
                    code = n.code;
                    hs.push(n.value.clone());
                    i += 1;
                }
                // The owner a dictionary is given to reacts to it; another program's group keeps the block it named.
                let reactors = adopter.filter(|_| name == "ACAD_REACTORS");
                self.handle_group(out, &name, code, &hs, reactors.map(|(at, owner)| (o.tags[at].value.as_str(), owner.as_str())));
                continue;
            }
            if dict && r.code == 3 && o.tags.get(i).is_some_and(|n| matches!(n.code, 350 | 360)) {
                let target = o.tags.get(i).map(|n| (n.code, self.get(&n.value)));
                i += 1;
                if let Some((code, Some(h))) = target.filter(|(_, h)| h.as_deref().is_some_and(|h| h != "0")) {
                    out.push(tag(r));
                    out.push(Tag::s(code, h));
                }
                continue;
            }
            if let Some((_, count)) = list.filter(|&(at, _)| at == i - 1) {
                // An entry keeps its own group code. A null entry stays null, because [`Map::get`]
                // gives "0" only for a null handle. An entry whose object is gone is left out, and
                // the count follows.
                let live: Vec<Tag> = o.tags[i..i + count].iter().filter_map(|n| self.get(&n.value).map(|h| Tag::s(n.code, h))).collect();
                out.push(Tag::i(90, i64::try_from(live.len()).unwrap_or(i64::MAX)));
                out.extend(live);
                i += count;
                continue;
            }
            if r.code == 5 {
                out.push(Tag::s(5, self.get(&r.value).unwrap_or_else(|| "0".into())));
                continue;
            }
            out.push(match adopter {
                Some((at, owner)) if at == i - 1 => Tag::s(330, owner.clone()),
                _ => self.group(r),
            });
        }
    }
}

/// Where a kept object names its owner: its first group 330 outside a `102 {NAME` group.
fn owner_at(tags: &[RawTag]) -> Option<usize> {
    let mut in_group = false;
    tags.iter().position(|t| {
        if t.code == 102 {
            in_group = t.value.trim().starts_with('{');
        }
        t.code == 330 && !in_group
    })
}

/// A kept dictionary goes on every block record of the key it is kept under, and where blocks shared
/// that key, RENAME may have moved its owner's handle on to a block without it. As such dictionary →
/// the first written record that carries it, which owns it then.
fn adopters(map: &Map, own: &HashMap<String, Option<String>>, carriers: HashMap<String, Vec<String>>) -> HashMap<Handle, String> {
    carriers
        .into_iter()
        .filter_map(|(dictionary, on)| {
            let owner = own.get(&dictionary)?.as_deref()?;
            let shared = handle(owner).is_some_and(|h| map.f.target_spellings.contains_key(&h));
            if !shared || map.get(owner).is_some_and(|written| on.contains(&written)) {
                return None;
            }
            Some((handle(&dictionary)?, on.into_iter().next()?))
        })
        .collect()
}

/// The extras of a written record, if the drawing keeps any for it.
/// The foreign-record key for a written BLOCK name: a renamed user block's
/// extras live under its source name; a record keeping a renamed block's
/// original name (a layout's) gets none of them.
fn source_block_key(
    written: &str,
    renamed_out: &HashMap<String, String>,
    renamed_src: &HashSet<String>,
    layout_src: &HashMap<String, String>,
) -> Option<String> {
    let w = up(written);
    // A layout record whose written name was allocated differently from its
    // stored source name keeps its own source key (even when the written name
    // was a renamed user block's source name).
    if let Some(s) = layout_src.get(&w) {
        return Some(s.clone());
    }
    if let Some(s) = renamed_out.get(&w) {
        return Some(s.clone());
    }
    if renamed_src.contains(&w) {
        return None;
    }
    Some(w)
}

/// Written→source block-name resolution for renamed blocks, as [`finish`]
/// computes it: `out` maps an emitted name to its source name, `src` holds
/// the source names a layout record may have kept, and `layout` maps a
/// layout's written block name to its stored source name when the writer
/// allocated it a different name.
#[derive(Clone, Copy)]
struct RenamedSource<'a> {
    out: &'a HashMap<String, String>,
    src: &'a HashSet<String>,
    layout: &'a HashMap<String, String>,
    /// (kind, name) of the blocks that get no kept data: it came with another spelling of the name
    /// ([`Foreign::record_spellings`]).
    others: &'a HashSet<(&'a str, &'a str)>,
}

impl RenamedSource<'_> {
    /// Whether the written `kind` record with `body` is such a block's.
    fn is_other(&self, kind: &str, body: &[Tag]) -> bool {
        !self.others.is_empty() && val(body, 2).is_some_and(|name| self.others.contains(&(kind, name.as_str())))
    }
}

fn extra_for<'a>(
    f: &'a Foreign,
    xd: &XdataOf,
    attribs: &HashMap<usize, String>,
    rec: &Rec,
    body: &[Tag],
    block: &str,
    renamed: RenamedSource,
) -> Option<Cow<'a, ForeignExtra>> {
    match (rec.sec.as_str(), rec.kind.as_str()) {
        ("BLOCKS", "BLOCK") if renamed.is_other("BLOCK", body) => None,
        ("TABLES", "BLOCK_RECORD") if renamed.is_other("BLOCK_RECORD", body) => None,
        ("BLOCKS", "BLOCK") => f.records.get(&("BLOCK".to_string(), block.to_string())).map(Cow::Borrowed),
        ("BLOCKS", "ENDBLK") => None,
        // An attribute by its reference and tag (its handle is new).
        ("ENTITIES" | "BLOCKS", "ATTRIB") => f.records.get(&("ATTRIB".to_string(), attribs.get(&rec.start)?.clone())).map(Cow::Borrowed),
        ("ENTITIES" | "BLOCKS", _) => entity_extra(f, xd, record_handle(body)?),
        ("TABLES", kind) => {
            let name = up(&val(body, 2).unwrap_or_default());
            // A BLOCK_RECORD's extras are keyed by the source block name, like
            // the BLOCK record's: resolve through the rename plan (user blocks,
            // dimension pictures and allocated layout names).
            let key = if kind == "BLOCK_RECORD" { source_block_key(&name, renamed.out, renamed.src, renamed.layout)? } else { name };
            f.records.get(&(kind.to_string(), key)).map(Cow::Borrowed)
        }
        _ => None,
    }
}

/// What an entity carries itself (so its copies carry it too), by handle: its xdata
/// ([`cadcraft_doc::Common::xdata`]) and a viewport's unmodelled groups
/// ([`cadcraft_doc::Viewport::extra`]).
type XdataOf<'a> = HashMap<Handle, Own<'a>>;

#[derive(Clone, Copy)]
struct Own<'a> {
    xdata: &'a [RawTag],
    tail: &'a [RawTag],
}

/// The [`Own`] data of every entity that carries any.
fn own_data(d: &Drawing) -> XdataOf<'_> {
    all_entities(d)
        .filter_map(|e| {
            let tail: &[RawTag] = match &e.kind {
                EntityKind::Viewport(v) => &v.extra,
                _ => &[],
            };
            (!e.common.xdata.is_empty() || !tail.is_empty()).then_some((e.handle, Own { xdata: &e.common.xdata, tail }))
        })
        .collect()
}

/// The extras of entity `h`: what the drawing keeps for it, with what the entity carries itself.
fn entity_extra<'a>(f: &'a Foreign, xd: &XdataOf, h: Handle) -> Option<Cow<'a, ForeignExtra>> {
    let kept = f.entities.get(&h);
    match xd.get(&h) {
        None => kept.map(Cow::Borrowed),
        Some(own) => {
            let mut x = kept.cloned().unwrap_or_default();
            if !own.xdata.is_empty() {
                x.xdata = own.xdata.to_vec();
            }
            x.tail = own.tail.to_vec();
            Some(Cow::Owned(x))
        }
    }
}

/// Every Unknown entity's handle (upper case).
pub(crate) fn unknown_handles(d: &Drawing) -> HashSet<String> {
    all_entities(d).filter(|e| matches!(e.kind, EntityKind::Unknown(_))).map(|e| e.handle.hex()).collect()
}

/// Plain RENDERSETTINGS stores its base class version one higher in 2013+ files.
/// Mental ray and rapid RT settings store their base version verbatim in every file version.
/// Use the source of the retained objects, since SAVEAS can change the drawing's header.
pub(crate) fn render_settings_versions(tags: &mut [Tag], source: Option<Version>, declared: Version) {
    let Some(source) = source else { return };
    let delta = i64::from(declared >= Version::R2013) - i64::from(source >= Version::R2013);
    if delta == 0 {
        return;
    }
    let (mut plain, mut in_base) = (false, false);
    for t in tags.iter_mut() {
        match t.code {
            0 => {
                plain = t.str().trim().eq_ignore_ascii_case("RENDERSETTINGS");
                in_base = false;
            }
            100 if plain => in_base = t.str().trim().eq_ignore_ascii_case("AcDbRenderSettings"),
            90 if in_base => {
                *t = Tag::i(90, t.i64().saturating_add(delta));
                in_base = false;
            }
            _ => {}
        }
    }
}

/// How the writer renamed blocks for this write: user blocks colliding with a
/// layout name, and dimension pictures allocated a fresh `*D` name. Raw-entity
/// planning and foreign-extra lookups follow both maps to the written names.
#[derive(Clone, Copy)]
pub(crate) struct BlockRenames<'a> {
    pub user: &'a HashMap<String, String>,
    pub dim: &'a HashMap<String, String>,
    /// Layout written block name → stored source block name, for layouts the
    /// writer emitted under a different name (active `*Paper_Space` ownership,
    /// collision renumbering), also when another layout is written under that
    /// source name (two layouts exchanging their names).
    pub layout: &'a HashMap<String, String>,
    /// Every layout's written block name → the block name its file had, if it came from one.
    pub paper: &'a HashMap<String, Option<String>>,
}

/// `finish`'s switches and rename maps, bundled to keep its signature small.
pub(crate) struct FinishOpts<'a> {
    pub modern: bool,
    pub target_modern: bool,
    pub strings: bool,
    /// Whether the text may hold visual styles in the older layout that came from a file before 2013
    /// ([`crate::dxf_write::from_older_file`]).
    pub old_visual_styles: bool,
    pub bridge: bool,
    /// Whether an MTEXT gets columns from a column definition in its `ACAD` xdata: the DWG writer
    /// does that for the 2018 format, also when the other columns are MTEXTs of their own.
    pub columns_from_xdata: bool,
    pub renames: BlockRenames<'a>,
}

fn variable_dictionary_key(key: &str) -> bool {
    key.trim().eq_ignore_ascii_case("AcDbVariableDictionary")
}

/// A variable dictionary that lists only `CTABLESTYLE`, and the variable it names.
struct LoneTableStyle {
    dictionary: Handle,
    variable: Option<Handle>,
}

impl LoneTableStyle {
    fn contains(&self, h: Handle) -> bool {
        h == self.dictionary || Some(h) == self.variable
    }

    fn references(&self, tags: &[RawTag]) -> bool {
        tags.iter().any(|t| is_pointer(t.code) && handle(&t.value).is_some_and(|h| self.contains(h)))
    }

    fn referenced_by_extra(&self, x: &ForeignExtra) -> bool {
        x.xdict.is_some_and(|h| self.contains(h))
            || x.reactors.iter().any(|&h| self.contains(h))
            || self.references(&x.xdata)
            || self.references(&x.props)
            || self.references(&x.tail)
    }
}

/// The lone table-style variable dictionary if neither it nor its variable carries xdata and no
/// other kept object or dictionary entry needs either record.
fn unreferenced_lone_table_style(f: &Foreign) -> Option<LoneTableStyle> {
    let (_, dictionary) = f.dictionary.iter().find(|(k, _)| variable_dictionary_key(k))?;
    let object = f.objects.iter().find(|o| o.handle == *dictionary)?;
    let mut keys = object.tags.iter().enumerate().filter(|(_, t)| t.code == 3);
    let (at, key) = keys.next()?;
    if !key.value.trim().eq_ignore_ascii_case("CTABLESTYLE") || keys.next().is_some() {
        return None;
    }
    let variable = object.tags.get(at + 1).filter(|t| matches!(t.code, 350 | 360)).and_then(|t| handle(&t.value));
    let style = LoneTableStyle { dictionary: *dictionary, variable };
    if f.objects.iter().any(|o| if style.contains(o.handle) { o.tags.iter().any(|t| t.code == 1001) } else { style.references(&o.tags) })
        || f.dictionary.iter().any(|(k, h)| !variable_dictionary_key(k) && style.contains(*h))
    {
        return None;
    }
    Some(style)
}

/// Put the drawing's foreign data back into a written file's tags (see the module comment).
/// `strings`: whether the file has a form for a proxy's separate string stream (a DXF of 2007 or
/// later, or the DWG bridge); without one such a proxy is left out (#3229). Returns the foreign
/// objects written, by their handles in the drawing (the file gives them new ones).
pub(crate) fn finish(tags: &mut Vec<Tag>, d: &Drawing, reactors: &HashMap<Handle, Vec<String>>, opts: FinishOpts) -> HashSet<Handle> {
    let FinishOpts { modern, target_modern, strings, old_visual_styles, bridge, columns_from_xdata, renames } = opts;
    let layout_src = renames.layout;
    // The named page setups go into the dictionary the file had, when they changed.
    let patched = crate::dxf_write::page_setups_foreign(d);
    let f = patched.as_ref().unwrap_or(d.foreign.as_ref());
    let unknown = unknown_handles(d);
    let xd = own_data(d);
    // First, as everything below matches by handle: written records get the file's handles back.
    let (reactors, given_back) = give_back_handles(tags, d, f, &renames, &unknown, reactors);
    if f.is_empty() && unknown.is_empty() && xd.is_empty() {
        return HashSet::new();
    }
    // Written (output) name → source name for renamed user blocks, and the
    // renamed source names themselves: foreign BLOCK extras are keyed by
    // source name, so a renamed block looks its extras up there, while a
    // layout record whose written name took a renamed block's source name
    // resolves through its own layout source-name map instead.
    let (renamed_out, renamed_src): (HashMap<String, String>, HashSet<String>) = {
        let mut inv: HashMap<String, String> = HashMap::new();
        let mut srcs: HashSet<String> = HashSet::new();
        for b in d.blocks.values() {
            // Dimension pictures rename through the allocator's own map (they
            // are excluded from the user-block renames): their extras follow too.
            if let Some(out) = renames.user.get(&up(&b.name)).or_else(|| renames.dim.get(&up(&b.name))) {
                inv.insert(up(out), up(&b.name));
                srcs.insert(up(&b.name));
            }
        }
        // The names layouts held in their file and are written under others: no other record has
        // their extras.
        srcs.extend(layout_src.values().cloned());
        (inv, srcs)
    };
    let others = other_spellings(f, d);
    let renamed = RenamedSource { out: &renamed_out, src: &renamed_src, layout: layout_src, others: &others };
    let recs = written_records(tags);
    let body = |r: &Rec| tags.get(r.start + 1..r.end).unwrap_or(&[]);
    let by_sec = |name: &str| -> Recs {
        recs.iter().filter(|r| r.sec == name && r.kind != "SECTION" && r.kind != "ENDSEC").map(|r| (r.kind.as_str(), r.start, body(r))).collect()
    };
    let (tables, blocks, entities, objects) = (by_sec("TABLES"), by_sec("BLOCKS"), by_sec("ENTITIES"), by_sec("OBJECTS"));
    let mut roles: HashMap<ForeignKey, String> = HashMap::new();
    for (h, k) in identities(&tables, &blocks, &entities, &objects) {
        roles.entry(k).or_insert(h);
    }
    // The roles by written name, before the source names are added: an unmodelled entity's owner
    // is found by the name its space is written under, which a source role (a renamed block's
    // original name) may also be, for another record (a layout that kept it).
    let written_roles = roles.clone();
    add_source_roles(&mut roles, &written_roles, d, &renames, layout_src);
    let spelled = point_at_spellings(f, &tables, &blocks, &mut roles);
    // Group 5 of the header is `$HANDSEED`, the next free handle, not a record's.
    let mut written: HashSet<String> = recs.iter().filter(|r| r.sec != "HEADER").filter_map(|r| head(body(r)).handle).collect();
    // The written CLASSES as numbered (500 for the first): the writer's own, then the kept ones it
    // doesn't write (appended below, in this order). A kept proxy's group 91 is renumbered to its
    // class's place here; a proxy whose class isn't written is dropped (#1812).
    let class_names: HashSet<String> = recs.iter().filter(|r| r.kind == "CLASS").filter_map(|r| val(body(r), 1)).map(|n| up(&n)).collect();
    let appended = f.classes.iter().filter_map(|c| c.iter().find(|t| t.code == 1)).map(|n| up(&n.value)).filter(|n| !class_names.contains(n));
    let mut numbers: HashMap<String, i64> = HashMap::new();
    for (i, n) in recs.iter().filter(|r| r.kind == "CLASS").filter_map(|r| val(body(r), 1)).map(|n| up(&n)).chain(appended).enumerate() {
        numbers.entry(n).or_insert(500_i64.saturating_add(i64::try_from(i).unwrap_or(i64::MAX)));
    }
    let renumber = |old| proxy_class_number(f, &numbers, old);
    // A proxy is dropped when its class isn't written, or when its strings have no place here.
    let no_room = |t: &[(i32, &str)]| !strings && proxy_has_string_stream(t.iter().copied());
    // Entities of types CADCraft doesn't model, placed among the written ones.
    let mut planned = plan_unknown(d, &recs, tags, &written_roles, modern, target_modern, renames);
    // The DWG bridge's reader skips a group it doesn't know up to a plain `102 }`, so after a named
    // closer it would lose the records that follow. It doesn't keep these groups anyway.
    if bridge {
        planned.values_mut().flatten().for_each(|(_, t)| drop_groups(t));
    }
    for list in planned.values_mut() {
        list.retain_mut(|(_, t)| {
            if !t.first().is_some_and(|z| is_proxy(&z.str())) {
                return true;
            }
            let groups: Vec<(i32, String)> = t.iter().map(|x| (x.code, x.str())).collect();
            let groups: Vec<(i32, &str)> = groups.iter().map(|(c, v)| (*c, v.as_str())).collect();
            if no_room(&groups) {
                return false;
            }
            let Some(n) = renumber(class_number(groups.iter().copied())) else { return false };
            set_class_number(t, n);
            true
        });
    }
    let mut in_blocks: HashSet<String> = HashSet::new();
    for (sec, t) in planned.values().flatten() {
        let Some(h) = head(t.get(1..).unwrap_or(&[])).handle else { continue };
        if sec == "BLOCKS" {
            in_blocks.insert(h.clone());
        }
        written.insert(h);
    }
    // Members of a GROUP this file doesn't hold: raw records just dropped, and those the DWG
    // writer leaves out without taking them off the list.
    let kept_raw = |e: &Entity| match &e.kind {
        EntityKind::Unknown(u) => {
            let h = e.handle.hex();
            written.contains(&h) && (!bridge || dwg_writes(&u.dxf_type, in_blocks.contains(&h), target_modern))
        }
        _ => true,
    };
    let left_out: HashSet<String> =
        if d.groups.is_empty() { HashSet::new() } else { all_entities(d).filter(|e| !kept_raw(e)).map(|e| e.handle.hex()).collect() };
    let groups: HashSet<String> =
        if left_out.is_empty() { HashSet::new() } else { recs.iter().filter(|r| r.kind == "GROUP").filter_map(|r| head(body(r)).handle).collect() };
    let root = objects.first().filter(|(k, _, _)| is_dictionary(k)).map(|(_, s, _)| *s);
    let root_keys: HashSet<String> =
        objects.iter().find(|(_, s, _)| Some(*s) == root).map(|(_, _, t)| entries(t).into_iter().map(|(k, _)| up(&k)).collect()).unwrap_or_default();
    // The DWG writer adds its full variable dictionary if there is no populated one. Leave out
    // a dictionary that lists only CTABLESTYLE if neither record carries xdata or is needed by
    // another record. Check extras, including 1005 xdata handles, before remapping references.
    let attribs = written_attribs(&recs, tags);
    let mut omit = bridge.then(|| unreferenced_lone_table_style(f)).flatten();
    let (mut attached, merged, carriers) = kept_dictionaries(f, &xd, &attribs, &recs, tags, renamed, &mut omit);
    for (_, t) in planned.values().flatten() {
        let x = head(t.get(1..).unwrap_or(&[])).handle.and_then(|h| handle(&h)).and_then(|h| entity_extra(f, &xd, h));
        omit = omit.filter(|style| {
            // The type, handle and owner of each planned entity are assigned by the writer.
            !x.as_deref().is_some_and(|x| style.referenced_by_extra(x))
                && !t.iter().skip(3).any(|tag| is_pointer(tag.code) && handle(&tag.str()).is_some_and(|h| style.contains(h)))
        });
        attached.extend(x.and_then(|x| x.xdict).map(Handle::hex));
    }
    let dictionary = omit.map_or(Cow::Borrowed(f.dictionary.as_slice()), |_| {
        Cow::Owned(f.dictionary.iter().filter(|(k, _)| !variable_dictionary_key(k)).cloned().collect())
    });
    let dict_entries: HashMap<String, &str> = dictionary.iter().map(|(k, h)| (h.hex(), k.as_str())).collect();
    let nod = f.targets.iter().filter(|(_, k)| k.0 == "NOD" && k.1.is_empty()).map(|(h, _)| h.hex()).collect::<HashSet<_>>();
    let hard = hard_owners(
        f.objects.iter().map(|o| (o.handle.hex(), o.tags.iter().take_while(|t| t.code < 1000).filter(|t| t.code == 360).map(|t| t.value.trim()))),
    );
    // Each kept object's own owner (group 330), read one record at a time.
    let mut own: HashMap<String, Option<String>> = f
        .objects
        .iter()
        .map(|o| {
            let t: Vec<Tag> = o.tags.iter().take_while(|t| t.code < 1000).map(tag).collect();
            (o.handle.hex(), head(&t).owner)
        })
        .collect();
    // Annotation scale contexts brought up to date follow owner chains by group 330, and give the
    // records they add an owner.
    let mut owners: HashMap<String, String> = own.iter().filter_map(|(h, o)| Some((h.clone(), o.clone()?))).collect();
    let (contexts, rec) = contexts_for(f, d, (&mut owners, &own), &roles, tags, bridge);
    for o in &rec.added {
        own.insert(o.handle.hex(), owners.get(&o.handle.hex()).cloned());
    }
    let all: Vec<&ForeignObject> = f.objects.iter().chain(&rec.added).collect();
    // Which kept objects are written: those whose owner chain ends at a written owner.
    let objs: HashMap<String, &ForeignObject> = all.iter().map(|o| (o.handle.hex(), *o)).collect();
    let mut alive_memo = settle(&hard, |kept: &HashMap<String, bool>| {
        // Keep established live paths available to descendants during this pass as well.
        let mut alive_memo: HashMap<String, bool> = kept.iter().filter(|(_, live)| **live).map(|(h, &live)| (h.clone(), live)).collect();
        let kept = |h: &str| kept.get(h) == Some(&true);
        let dropped = |o: &ForeignObject| {
            let groups: Vec<(i32, &str)> = o.tags.iter().map(|r| (r.code, r.value.as_str())).collect();
            no_room(&groups) || renumber(class_number(groups.iter().copied())).is_none()
        };
        let refused = |o: &ForeignObject| !old_visual_styles && crate::dxf_write::from_older_file(f, o);
        for o in f.objects.iter().filter(|o| (is_proxy(&o.kind) && dropped(o)) || refused(o)) {
            alive_memo.insert(o.handle.hex(), false);
        }
        for o in &all {
            let mut path: Vec<String> = Vec::new();
            let mut cur = o.handle.hex();
            let verdict = loop {
                if let Some(&v) = alive_memo.get(&cur) {
                    break v;
                }
                if path.contains(&cur) || path.len() >= MAX_DEPTH {
                    break false;
                }
                path.push(cur.clone());
                let Some(owner) = owner_of(own.get(&cur).cloned().flatten(), &cur, &hard, kept) else { break false };
                if objs.contains_key(&owner) {
                    cur = owner;
                    continue;
                }
                if nod.contains(&owner) {
                    break dict_entries.get(&cur).is_some_and(|k| !root_keys.contains(&up(k))) && root.is_some();
                }
                if attached.contains(&cur) || merged.contains_key(&cur) {
                    break true;
                }
                break unknown.contains(&owner) && written.contains(&owner);
            };
            for p in path {
                alive_memo.insert(p, verdict);
            }
        }
        alive_memo
    });
    alive_memo.extend(rec.dropped.iter().map(|h| (h.clone(), false)));
    // Drop kept AcDbAssocDependency objects whose dependentOnObject is no longer written. Also drop
    // the kept objects whose owner, as [`owner_of`] finds it, is a dropped dependency. Leaving an
    // active dependency with its group 330 remapped to "0" breaks the associative reactor invariant.
    let entities: HashSet<String> = all_entities(d).map(|e| e.handle.hex()).filter(|h| written.contains(h)).collect();
    prune_dependencies(f, &objs, &own, &hard, &roles, &entities, &mut alive_memo);
    // New handles for the written kept objects, from the seed up and above every written handle; the
    // seed moves past them all below.
    let mut fresh = Fresh::new(tags);
    // The entities of unmodeled types join the records only below, so their handles are not in
    // `tags` yet: no kept object may take one of them.
    let placed = planned.values().flatten().filter_map(|(_, t)| head(t.get(1..).unwrap_or(&[])).handle);
    fresh.used.extend(placed.filter_map(|h| Handle::parse_hex(&h)).map(|h| h.0));
    let mut alive: HashMap<String, String> = HashMap::new();
    let live: Vec<_> = all.iter().filter(|o| alive_memo.get(&o.handle.hex()) == Some(&true)).collect();
    number_kept(&live, f.keep_handles, crate::dxf_write::file_handles(d), &mut fresh, &mut alive);
    // A merged dictionary is not written: what pointed at it points at the written one.
    for (kept, own) in &merged {
        if let Some(h) = alive.get_mut(kept) {
            h.clone_from(own);
        }
    }
    let merged_into: HashMap<String, &ForeignObject> = merged.iter().filter_map(|(kept, own)| Some((own.clone(), *objs.get(kept)?))).collect();
    let taken = written.iter().chain(alive.values()).cloned().collect();
    let mut map = Map {
        f,
        dictionary: &dictionary,
        alive,
        raw: objs.keys().cloned().collect(),
        roles,
        spelled,
        adopted: HashMap::new(),
        entities,
        given_back,
        scales: &rec.scales,
        taken,
        seed: seed(tags).min(d.handseed).min(cadcraft_doc::HANDLE_LIMIT),
        columns_from_xdata,
    };
    map.adopted = adopters(&map, &own, carriers);
    let mut out: Vec<Tag> = Vec::with_capacity(tags.len() + f.objects.iter().map(|o| o.tags.len() + 1).sum::<usize>());
    let mut block = String::new();
    for r in &recs {
        let mut b = body(r);
        let members: Vec<Tag>;
        if r.kind == "GROUP" && !left_out.is_empty() {
            members = b.iter().filter(|t| !(t.code == 340 && left_out.contains(&norm(&t.str())))).cloned().collect();
            b = &members;
        }
        if r.kind == "BLOCK" {
            block = up(&val(b, 2).unwrap_or_default());
        }
        if source_class_record(f, r, &recs, tags, &class_names, bridge, &mut out) {
            continue;
        }
        if r.kind == "ENDSEC" && r.sec == "OBJECTS" {
            for o in all.iter().filter(|o| map.alive.contains_key(&o.handle.hex()) && !merged.contains_key(&o.handle.hex())) {
                let o = contexts.get(&o.handle.hex()).unwrap_or(*o);
                let number = is_proxy(&o.kind).then(|| renumber(class_number(o.tags.iter().map(|r| (r.code, r.value.as_str()))))).flatten();
                match number {
                    Some(n) => {
                        let mut tags: Vec<Tag> = o.tags.iter().map(tag).collect();
                        set_class_number(&mut tags, n);
                        let o = ForeignObject { tags: tags.iter().map(raw).collect(), ..o.clone() };
                        map.object(&o, &mut out);
                    }
                    None => map.object(o, &mut out),
                }
            }
        }
        for (sec, t) in planned.get(&r.start).into_iter().flatten() {
            let (Some(zero), Some(ub)) = (t.first(), t.get(1..)) else { continue };
            let ur = Rec { sec: sec.clone(), kind: zero.str(), start: 0, end: 0 };
            let x = head(ub).handle.and_then(|h| handle(&h)).and_then(|h| entity_extra(f, &xd, h));
            // Reactors the writer planned for this source (a DIMASSOC, an associative hatch, a group
            // that lists it).
            let mut extra = head(ub).handle.and_then(|h| handle(&h)).and_then(|h| reactors.get(&h)).cloned().unwrap_or_default();
            if head(ub).handle.is_some_and(|h| left_out.contains(&h)) {
                extra.retain(|r| !groups.contains(&norm(r)));
            }
            out.push(zero.clone());
            record(&map, &ur, ub, x.as_deref(), Some(&extra), false, &mut out);
        }
        out.extend(tags.get(r.start).cloned());
        // The rename resolution applies only to BLOCK records (whose extras are
        // keyed by block name): entity records inside a renamed-away layout
        // block keep their own handle-keyed extras.
        let x = if r.kind == "BLOCK" {
            source_block_key(&block, renamed.out, renamed.src, renamed.layout).and_then(|k| extra_for(f, &xd, &attribs, r, b, &k, renamed))
        } else {
            extra_for(f, &xd, &attribs, r, b, &block, renamed)
        };
        let joined = joined_into(&merged_into, b);
        if x.is_none() && Some(r.start) != root && joined.is_none() {
            out.extend(b.iter().map(|tag| {
                if r.kind == "LAYOUT" && tag.code == 333 { Tag::s(333, map.get(&tag.str()).unwrap_or_else(|| "0".into())) } else { tag.clone() }
            }));
            continue;
        }
        record(&map, r, b, x.as_deref(), None, Some(r.start) == root, &mut out);
        if let Some(kept) = joined {
            join_entries(&map, b, kept, &mut out);
        }
    }
    add_appids_with_handles(&mut out, d, f, &renames);
    let top = max_handle(&out).saturating_add(1);
    if let Some(t) = seed_index(&out).and_then(|i| out.get_mut(i))
        && Handle::parse_hex(&t.str()).is_none_or(|h| h.0 < top)
    {
        *t = Tag::s(5, format!("{top:X}"));
    }
    *tags = out;
    map.alive.keys().filter_map(|h| handle(h)).collect()
}

/// The written records in `tags`, and `reactors` with them, get the file's handles back
/// ([`restore_handles`]), but none that an unmodelled entity (`unknown`) has. Returns the reactors
/// and the handles given back.
fn give_back_handles<'a>(
    tags: &mut [Tag],
    d: &Drawing,
    f: &Foreign,
    renames: &BlockRenames<'_>,
    unknown: &HashSet<String>,
    reactors: &'a HashMap<Handle, Vec<String>>,
) -> (Cow<'a, HashMap<Handle, Vec<String>>>, HashSet<Handle>) {
    let mut reactors = Cow::Borrowed(reactors);
    if !f.keep_handles {
        return (reactors, HashSet::new());
    }
    // The entities of unmodelled types are placed later with the handles they have.
    let taken: HashSet<u64> = unknown.iter().filter_map(|h| Handle::parse_hex(h)).map(|h| h.0).collect();
    let map = restore_handles(tags, d, &f.handles, renames, &taken);
    if !map.is_empty() {
        for v in reactors.to_mut().values_mut().flatten() {
            if let Some(old) = Handle::parse_hex(v).and_then(|h| map.get(&h.0)) {
                *v = format!("{old:X}");
            }
        }
    }
    (reactors, map.into_values().map(Handle).collect())
}

/// Add the APPID records, and give those the file's handles back too, with the extension
/// dictionaries an entity owns (a clip's). A record's dictionary goes by that record's name, which
/// another record may have by now, so it is not matched here.
fn add_appids_with_handles(out: &mut Vec<Tag>, d: &Drawing, f: &Foreign, renames: &BlockRenames<'_>) {
    add_appids(out, &f.appids, crate::dxf_write::file_handles(d));
    if f.keep_handles {
        let of_an_entity = |path: &str| !path.split('/').next().is_some_and(|owner| owner.contains(':'));
        let late = f.handles.iter().filter(|(_, k)| k.0 == "APPID" || (k.0 == XDICT_ROLE && of_an_entity(&k.1)));
        restore_handles(out, d, &late.map(|(h, k)| (*h, k.clone())).collect(), renames, &HashSet::new());
    }
}

/// Give each kept object of `live` its written handle in `alive`: its own, unless a written record
/// has it or it is in the reserved band (`$HANDSEED` could not be above it), else a new one. All
/// that are kept are taken before the first new one is given, and no new one is a handle of the file
/// read (`file`).
fn number_kept(live: &[&&ForeignObject], keep: bool, file: impl Iterator<Item = u64>, fresh: &mut Fresh, alive: &mut HashMap<String, String>) {
    let may_keep = |h: u64| keep && h != 0 && h < cadcraft_doc::HANDLE_LIMIT;
    let keeps: Vec<bool> = live.iter().map(|o| may_keep(o.handle.0) && fresh.used.insert(o.handle.0)).collect();
    fresh.used.extend(file);
    for (o, keep) in live.iter().zip(keeps) {
        alive.insert(o.handle.hex(), if keep { o.handle.hex() } else { format!("{:X}", fresh.take()) });
    }
}

/// The records a file numbers that [`identities`] gives no role: sequence ends by their entity,
/// vertices by their polyline, its number of vertices and their place, shape-file text styles (they have no name) by their file, image reactors by their image, and
/// extension dictionaries with what they list by their owner and key path (`ids`: the roles of
/// the owners). The key paths, the owners' names that start them included, take `path_bytes` at
/// most.
fn other_records(
    tables: &Recs,
    blocks: &Recs,
    entities: &Recs,
    objects: &Recs,
    ids: &HashMap<String, ForeignKey>,
    path_bytes: usize,
) -> Vec<(String, ForeignKey)> {
    let mut out = Vec::new();
    for (kind, _, t) in blocks.iter().chain(entities).filter(|(k, _, _)| *k == "SEQEND") {
        let hd = head(t);
        if let (Some(h), Some(owner)) = (hd.handle, hd.owner) {
            out.push((h, (kind.to_string(), owner)));
        }
    }
    for (_, _, t) in tables.iter().filter(|(k, _, _)| *k == "STYLE") {
        let file = up(&val(t, 3).unwrap_or_default());
        if let Some(h) = head(t).handle
            && val(t, 2).is_none_or(|n| n.trim().is_empty())
            && !file.is_empty()
        {
            out.push((h, ("SHAPE_STYLE".into(), file)));
        }
    }
    for (kind, _, t) in objects.iter().filter(|(k, _, _)| *k == "IMAGEDEF_REACTOR") {
        let hd = head(t);
        if let (Some(h), Some(image)) = (hd.handle, hd.owner) {
            out.push((h, (kind.to_string(), image)));
        }
    }
    let mut vertices: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (_, _, t) in blocks.iter().chain(entities).filter(|(k, _, _)| *k == "VERTEX") {
        let hd = head(t);
        // The owner's text is copied per vertex: a handle is never longer.
        if let (Some(h), Some(owner)) = (hd.handle, hd.owner)
            && owner.len() <= 16
        {
            vertices.entry(owner).or_default().push(h);
        }
    }
    for (owner, hs) in vertices {
        let count = hs.len();
        out.extend(hs.into_iter().enumerate().map(|(n, h)| (h, ("VERTEX".into(), format!("{owner}/{count}/{n}")))));
    }
    let by_handle: HashMap<String, (&str, &[Tag])> = objects.iter().filter_map(|(k, _, t)| Some((head(t).handle?, (*k, *t)))).rev().collect();
    let mut walk: Vec<(String, String, usize)> = Vec::new();
    let mut budget = path_bytes;
    for (_, _, t) in tables.iter().chain(blocks).chain(entities).filter(|(k, _, t)| *k != "ENDBLK" && has_groups(t)) {
        let hd = head(t);
        if let (Some(h), Some(dictionary)) = (hd.handle, hd.xdict) {
            // Counted before the name is copied: any number of records can share a long one.
            let role = ids.get(&h);
            let length = role.map_or(h.len(), |(kind, name)| kind.len() + name.len() + 1);
            let Some(left) = budget.checked_sub(length) else { break };
            budget = left;
            let owner = role.map_or(h, |(kind, name)| format!("{kind}:{name}"));
            walk.push((dictionary, owner, 0));
        }
    }
    // Each object once, whatever a hostile file lists.
    let mut seen = HashSet::new();
    while let Some((h, path, depth)) = walk.pop() {
        if !seen.insert(h.clone()) {
            continue;
        }
        if let Some((kind, t)) = by_handle.get(&h)
            && is_dictionary(kind)
            && depth < MAX_DEPTH
        {
            walk.extend(entries(t).into_iter().map_while(|(key, eh)| {
                budget = budget.checked_sub(path.len() + key.len() + 1)?;
                Some((eh, format!("{path}/{}", up(&key)), depth + 1))
            }));
        }
        out.push((h, (XDICT_ROLE.into(), path)));
    }
    out
}

/// A record's own handle: the index of its first group 5 (105 for a DIMSTYLE) outside `102`
/// groups and before any xdata.
fn own_handle_at(tags: &[Tag]) -> Option<usize> {
    let mut open = false;
    for (i, t) in tags.iter().take_while(|t| t.code < 1000).enumerate() {
        match t.code {
            102 => open = t.str().trim().starts_with('{'),
            5 | 105 if !open => return Some(i),
            _ => {}
        }
    }
    None
}

/// Give written records that stand for records of the file read the handles those had
/// ([`Foreign::handles`]): each record's own handle and every group that points at it. A role gets
/// its handle back only when one handle of the file and one written record have it, and only while
/// no other record has that handle, so none is written twice. Records are matched by the names the
/// file had (`renames`); a block `d` doesn't hold is one the writer generated, and keeps its new
/// handle. `reserved`: handles of records not in `tags` yet. Returns the changes, new to old.
fn restore_handles(
    tags: &mut [Tag],
    d: &Drawing,
    want: &BTreeMap<Handle, ForeignKey>,
    renames: &BlockRenames<'_>,
    reserved: &HashSet<u64>,
) -> HashMap<u64, u64> {
    let mut map: HashMap<u64, u64> = HashMap::new();
    if want.is_empty() {
        return map;
    }
    let recs = written_records(tags);
    let body = |r: &Rec| tags.get(r.start + 1..r.end).unwrap_or(&[]);
    let by_sec = |name: &str| -> Recs {
        recs.iter().filter(|r| r.sec == name && r.kind != "SECTION" && r.kind != "ENDSEC").map(|r| (r.kind.as_str(), r.start, body(r))).collect()
    };
    let (tables, blocks, entities, objects) = (by_sec("TABLES"), by_sec("BLOCKS"), by_sec("ENTITIES"), by_sec("OBJECTS"));
    let ids = identities(&tables, &blocks, &entities, &objects);
    let others: HashMap<String, ForeignKey> = other_records(&tables, &blocks, &entities, &objects, &ids, MAX_PATH_BYTES).into_iter().collect();
    let source_of: HashMap<String, String> = d
        .blocks
        .values()
        .filter_map(|b| Some((up(renames.user.get(&up(&b.name)).or_else(|| renames.dim.get(&up(&b.name)))?), up(&b.name))))
        .collect();
    // The name the file had for the block written as `name`, when the drawing holds it.
    let file_block = |name: &str| -> Option<String> {
        if name == "*MODEL_SPACE" {
            return Some(name.to_string());
        }
        if let Some(source) = renames.paper.get(name) {
            return source.clone();
        }
        let source = source_of.get(name).map_or(name, String::as_str);
        d.block(source).map(|_| source.to_string())
    };
    // Each role's one written handle (`None`: several).
    let mut written: HashMap<ForeignKey, Option<u64>> = HashMap::new();
    let mut used: HashMap<u64, usize> = HashMap::new();
    for r in recs.iter().filter(|r| r.sec != "HEADER") {
        let b = body(r);
        let Some(text) = own_handle_at(b).and_then(|i| b.get(i)).map(|t| norm(&t.str())) else { continue };
        let Some(h) = handle(&text) else { continue };
        let n = used.entry(h.0).or_default();
        *n += 1;
        // A handle written twice goes back to no record, whatever its roles: nothing is copied for it.
        if *n > 1 {
            continue;
        }
        let Some(mut key) = ids.get(&text).or_else(|| others.get(&text)).cloned() else { continue };
        if matches!(key.0.as_str(), "BLOCK_RECORD" | "BLOCK" | "ENDBLK") {
            let Some(name) = file_block(&key.1) else { continue };
            key.1 = name;
        }
        written.entry(key).and_modify(|v| *v = None).or_insert(Some(h.0));
    }
    let mut once: HashMap<&ForeignKey, Option<u64>> = HashMap::new();
    for (h, k) in want.iter().filter(|(_, k)| !k.0.is_empty()) {
        once.entry(k).and_modify(|v| *v = None).or_insert(Some(h.0));
    }
    let mut moved: Vec<(u64, u64)> =
        once.into_iter().filter_map(|(k, old)| Some(((*written.get(k)?)?, old?))).filter(|(new, old)| new != old).collect();
    moved.sort_unstable();
    for (new, old) in moved {
        // One in the reserved band is not given back: `$HANDSEED` could not be above it.
        if old < cadcraft_doc::HANDLE_LIMIT && used.get(&new) == Some(&1) && !used.contains_key(&old) && !reserved.contains(&old) {
            map.insert(new, old);
        }
    }
    if map.is_empty() {
        return map;
    }
    // A record's own handle, and pointers anywhere. Another group 5 (a sort handle of a
    // SORTENTSTABLE, the header's next free handle) is a value of its own.
    let own: HashSet<usize> = recs.iter().filter(|r| r.sec != "HEADER").filter_map(|r| own_handle_at(body(r)).map(|i| r.start + 1 + i)).collect();
    let back = |v: &str| Handle::parse_hex(v).and_then(|h| map.get(&h.0)).map(|old| format!("{old:X}"));
    for (i, t) in tags.iter_mut().enumerate() {
        if (own.contains(&i) || is_pointer(t.code))
            && let Some(old) = back(&t.str())
        {
            *t = Tag::s(t.code, old);
        }
    }
    // The next free handle stays above them (not into the reserved band).
    let top = map.values().filter(|h| **h < cadcraft_doc::HANDLE_LIMIT).max().map_or(0, |h| h.saturating_add(1));
    if seed(tags) < top
        && let Some(t) = seed_index(tags).and_then(|i| tags.get_mut(i))
    {
        *t = Tag::s(5, format!("{top:X}"));
    }
    map
}

/// Renamed layout records and user blocks keep their source roles: a retained
/// pointer to a source record resolves to the written record.
fn add_source_roles(
    roles: &mut HashMap<ForeignKey, String>,
    written: &HashMap<ForeignKey, String>,
    d: &Drawing,
    renames: &BlockRenames<'_>,
    layout_src: &HashMap<String, String>,
) {
    // Every source role takes the handle of the record written under its name, as `written` (the
    // roles by written name) has it: two layouts that exchange their names (the active layout
    // takes `*Paper_Space`) each get the other's, and neither overwrites what the other reads.
    for (name, source) in layout_src {
        for kind in ["BLOCK", "BLOCK_RECORD", "ENDBLK"] {
            if let Some(h) = written.get(&(kind.to_string(), up(name))).cloned() {
                roles.insert((kind.to_string(), source.clone()), h);
            }
        }
    }
    for b in d.blocks.values() {
        if let Some(out) = renames.user.get(&up(&b.name)).or_else(|| renames.dim.get(&up(&b.name))) {
            for kind in ["BLOCK", "BLOCK_RECORD", "ENDBLK"] {
                if let Some(h) = written.get(&(kind.to_string(), up(out))).cloned() {
                    roles.insert((kind.to_string(), up(&b.name)), h);
                }
            }
        }
    }
}

/// Kept extension dictionaries of written records: those that go on a record without its own,
/// and those whose entries join the one the writer gave a table (the LAYER table's, holding the
/// layer states) as kept dictionary → the written one; and for each that goes on block records, the
/// written handles of those. Clears `omit` if the extras of any written record refer to the
/// variable dictionary or its lone entry.
fn kept_dictionaries(
    f: &Foreign,
    xd: &XdataOf,
    attribs: &HashMap<usize, String>,
    recs: &[Rec],
    tags: &[Tag],
    renamed: RenamedSource<'_>,
    omit: &mut Option<LoneTableStyle>,
) -> (HashSet<String>, HashMap<String, String>, HashMap<String, Vec<String>>) {
    let body = |r: &Rec| tags.get(r.start + 1..r.end).unwrap_or(&[]);
    let mut block = String::new();
    let mut attached: HashSet<String> = HashSet::new();
    let mut merged: HashMap<String, String> = HashMap::new();
    let mut carriers: HashMap<String, Vec<String>> = HashMap::new();
    for r in recs {
        if r.kind == "BLOCK" {
            block = up(&val(body(r), 2).unwrap_or_default());
        }
        let kept = if r.kind == "BLOCK" {
            source_block_key(&block, renamed.out, renamed.src, renamed.layout).and_then(|k| extra_for(f, xd, attribs, r, body(r), &k, renamed))
        } else {
            extra_for(f, xd, attribs, r, body(r), &block, renamed)
        };
        let Some(extra) = kept else { continue };
        if omit.as_ref().is_some_and(|style| style.referenced_by_extra(&extra)) {
            *omit = None;
        }
        let Some(kept) = extra.xdict else { continue };
        let header = head(body(r));
        match header.xdict {
            None => {
                if matches!(r.kind.as_str(), "BLOCK_RECORD" | "BLOCK") {
                    carriers.entry(kept.hex()).or_default().extend(header.handle);
                }
                attached.insert(kept.hex());
            }
            Some(own) if r.sec == "TABLES" => {
                merged.insert(kept.hex(), own);
            }
            Some(_) => {}
        }
    }
    (attached, merged, carriers)
}

/// Complete source tables keep positional identities even when names repeat.
fn proxy_class_number(f: &Foreign, numbers: &HashMap<String, i64>, old: Option<i64>) -> Option<i64> {
    if f.complete_class_table {
        class_index(old).filter(|&i| i < f.classes.len()).and(old)
    } else {
        class_index(old).and_then(|i| f.class_order.get(i)).and_then(|n| numbers.get(n).copied())
    }
}

/// Puts a source CLASS record into `out` as read, except that a class naming the generic
/// application gets the one a new record of its type names (#4449, #4450).
fn push_source_class(class: &[RawTag], bridge: bool, out: &mut Vec<Tag>) {
    let name = class.iter().find(|t| t.code == 1).map(|t| up(&t.value)).unwrap_or_default();
    let application = class_application(&name, bridge);
    out.push(Tag::s(0, "CLASS"));
    out.extend(class.iter().map(|t| match application {
        Some(application) if t.code == 3 && t.value.trim().eq_ignore_ascii_case(GENERIC_APPLICATION) => Tag::s(3, application),
        _ => tag(t),
    }));
}

/// Source classes precede decoder-owned classes so proxy positions stay stable.
fn source_class_record(
    f: &Foreign,
    record: &Rec,
    recs: &[Rec],
    tags: &[Tag],
    class_names: &HashSet<String>,
    bridge: bool,
    out: &mut Vec<Tag>,
) -> bool {
    if record.sec != "CLASSES" {
        return false;
    }
    if !f.complete_class_table {
        if record.kind == "ENDSEC" {
            for class in f.classes.iter().filter(|c| c.iter().find(|t| t.code == 1).is_some_and(|n| !class_names.contains(&up(&n.value)))) {
                push_source_class(class, bridge, out);
            }
        }
        return false;
    }
    if record.kind == "CLASS" {
        return true;
    }
    if record.kind != "ENDSEC" {
        return false;
    }
    for class in &f.classes {
        push_source_class(class, bridge, out);
    }
    let source_names: HashSet<_> = f.classes.iter().filter_map(|c| c.iter().find(|t| t.code == 1)).map(|t| up(&t.value)).collect();
    for class in recs.iter().filter(|r| r.sec == "CLASSES" && r.kind == "CLASS") {
        let body = tags.get(class.start + 1..class.end).unwrap_or_default();
        if val(body, 1).is_some_and(|n| !source_names.contains(&up(&n))) {
            out.push(Tag::s(0, "CLASS"));
            out.extend_from_slice(body);
        }
    }
    false
}

/// Where the entities of types CADCraft doesn't model go: each before the next written entity of
/// its space or block (else at the end of it), as `(section, record)` lists by the index of the
/// record they precede. Owners come from the written block records.
fn plan_unknown(
    d: &Drawing,
    recs: &[Rec],
    tags: &[Tag],
    roles: &HashMap<ForeignKey, String>,
    modern: bool,
    target_modern: bool,
    renames: BlockRenames,
) -> HashMap<usize, Vec<(String, Vec<Tag>)>> {
    // Without one there is nothing to place, and the search for each block's end is slow (#1077).
    if !all_entities(d).any(|e| matches!(e.kind, EntityKind::Unknown(_))) {
        return HashMap::new();
    }
    let stored = d.foreign.data_store_entities();
    let mut out: HashMap<usize, Vec<(String, Vec<Tag>)>> = HashMap::new();
    let body = |r: &Rec| tags.get(r.start + 1..r.end).unwrap_or(&[]);
    let mut at: HashMap<String, usize> = HashMap::new();
    for r in recs.iter().filter(|r| matches!(r.sec.as_str(), "ENTITIES" | "BLOCKS") && !matches!(r.kind.as_str(), "BLOCK" | "ENDBLK")) {
        if let Some(h) = head(body(r)).handle {
            at.entry(h).or_insert(r.start);
        }
    }
    let ents_end = recs.iter().find(|r| r.sec == "ENTITIES" && r.kind == "ENDSEC").map(|r| r.start);
    let endblk = |name: &str| {
        let i = recs.iter().position(|r| r.sec == "BLOCKS" && r.kind == "BLOCK" && val(body(r), 2).is_some_and(|n| up(&n) == up(name)))?;
        recs.iter().skip(i).find(|r| r.kind == "ENDBLK").map(|r| r.start)
    };
    let br = |name: &str| roles.get(&("BLOCK_RECORD".to_string(), up(name))).cloned();
    let first_at = |s: &cadcraft_doc::EntityStore| s.iter().find_map(|e| at.get(&e.handle.hex()).copied());
    // The LAYER and LTYPE tables as written: proxy graphics name layers and linetypes by their
    // index in them (#3094), linetypes without ByBlock and ByLayer.
    let table = |kind: &str| -> Vec<String> { recs.iter().filter(|r| r.sec == "TABLES" && r.kind == kind).filter_map(|r| val(body(r), 2)).collect() };
    let written_layers = table("LAYER");
    let mut written_linetypes = table("LTYPE");
    written_linetypes.retain(|n| !n.eq_ignore_ascii_case("ByBlock") && !n.eq_ignore_ascii_case("ByLayer"));
    let read_order = cadcraft_doc::TableOrder { layers: &d.proxy_layers, linetypes: &d.proxy_linetypes };
    let written_order = cadcraft_doc::TableOrder { layers: &written_layers, linetypes: &written_linetypes };
    let layouts = d.paper_space_layouts();
    // (entities, owner, paper space, end of the space, section)
    let mut stores: Vec<(&cadcraft_doc::EntityStore, Option<String>, bool, Option<usize>, &str)> = Vec::new();
    let model_end = layouts.first().and_then(|l| first_at(&l.entities)).or(ents_end);
    stores.push((&d.model, br("*Model_Space"), false, model_end, "ENTITIES"));
    // The final allocated names, as the writer's block plan emitted them: a layout read
    // under a numbered name (`*PAPER_SPACE229`) keeps it, and raw entities follow it there.
    let names = cadcraft_doc::Layout::block_record_names(&layouts);
    for (i, l) in layouts.iter().enumerate() {
        if i == 0 {
            stores.push((&l.entities, br("*Paper_Space"), true, ents_end, "ENTITIES"));
        } else {
            let name = &names[i];
            stores.push((&l.entities, br(name), true, endblk(name), "BLOCKS"));
        }
    }
    for b in d.blocks.values() {
        // A block renamed for a layout collision is written under its new name:
        // its raw entities follow it there, not into the layout's block. User
        // blocks rename through `block_renames`; dimension pictures (skipped
        // there) through the allocator's own map.
        let out_name = renames.user.get(&up(&b.name)).or_else(|| renames.dim.get(&up(&b.name))).map(|s| s.as_str()).unwrap_or(&b.name);
        stores.push((&b.entities, br(out_name), false, endblk(out_name), "BLOCKS"));
    }
    for (store, owner, paper, end, sec) in stores {
        let (Some(owner), Some(end)) = (owner, end) else { continue };
        let mut pending: Vec<(String, Vec<Tag>)> = Vec::new();
        for e in store.iter() {
            match &e.kind {
                EntityKind::Unknown(u) => {
                    if (modern && cadcraft_doc::foreign::sat_text_acis(u, e.handle, &stored))
                        || (!target_modern && cadcraft_doc::foreign::acis_left_out(u, e.handle, &stored, false))
                    {
                        continue;
                    }
                    let mut remapped = u.with_proxy_tables(read_order, written_order).map(|tags| Unknown { tags, ..u.clone() });
                    // A view or dimension names its block: under the name the block is written with.
                    if let Some(to) = u.drawn_block().and_then(|b| renames.user.get(&up(b)).or_else(|| renames.dim.get(&up(b)))) {
                        remapped.get_or_insert_with(|| u.clone()).set_drawn_block(to);
                    }
                    let t = unknown_entity(remapped.as_ref().unwrap_or(u), e, &owner, paper);
                    if !t.is_empty() {
                        pending.push((sec.to_string(), t));
                    }
                }
                _ => {
                    if let Some(&p) = at.get(&e.handle.hex())
                        && !pending.is_empty()
                    {
                        out.entry(p).or_default().append(&mut pending);
                    }
                }
            }
        }
        if !pending.is_empty() {
            out.entry(end).or_default().append(&mut pending);
        }
    }
    out
}

/// The reactor handles a written record gains: the kept foreign ones (remapped) unless the record
/// is an unknown entity that already carries its own, then `extra` (handles of the written file,
/// such as a DIMASSOC), without repeating any the record already names. They go into the one
/// `{ACAD_REACTORS` group the record has, or a new one, so no reactor is lost to a second group.
fn reactors_to_add(map: &Map, h: &Head, x: Option<&ForeignExtra>, unknown: Option<&[String]>) -> Vec<String> {
    let extra = unknown.unwrap_or_default();
    let mut have: HashSet<String> = h.reactors.iter().cloned().collect();
    let kept = x.filter(|_| !(unknown.is_some() && h.has_reactors)).into_iter().flat_map(|x| x.reactors.iter()).filter_map(|r| map.get(&r.hex()));
    kept.chain(extra.iter().cloned()).filter(|r| r != "0" && have.insert(norm(r))).collect()
}

/// A written record with its kept extras, remapped references (unknown entities) and kept
/// dictionary entries (the named object dictionary).
fn record(map: &Map, r: &Rec, b: &[Tag], x: Option<&ForeignExtra>, unknown: Option<&[String]>, root: bool, out: &mut Vec<Tag>) {
    let h = head(b);
    let adds = reactors_to_add(map, &h, x, unknown);
    let mut in_reactors = false;
    let entity = matches!(r.sec.as_str(), "ENTITIES" | "BLOCKS") && r.kind != "BLOCK";
    let xdata_at = b.iter().position(|t| t.code == 1001).unwrap_or(b.len());
    let own_apps: HashSet<String> = b.iter().filter(|t| t.code == 1001).map(|t| up(&t.str())).collect();
    // Where unmodelled properties go: the end of AcDbEntity, else before the xdata.
    let props_at = if entity {
        b.iter().position(|t| t.code == 100 && t.str().trim() == "AcDbEntity").and_then(|s| {
            let rest = b.get(s + 1..xdata_at)?;
            Some(s + 1 + rest.iter().position(|t| t.code == 100).unwrap_or(rest.len()))
        })
    } else {
        None
    }
    .unwrap_or(xdata_at);
    let rgb = b.iter().take(xdata_at).find(|t| t.code == 420).map(Tag::str);
    let has_book = b.iter().take(xdata_at).any(|t| t.code == 430);
    let handle_at = b.iter().position(|t| matches!(t.code, 5 | 105));
    // A kept extension dictionary follows the reactors group, as the DXF reference orders them.
    let reactors_end = b.iter().position(|t| t.code == 102 && t.str().trim().eq_ignore_ascii_case("{ACAD_REACTORS")).and_then(|s| {
        let rest = b.get(s + 1..)?;
        rest.iter().position(|t| t.code == 102 && t.str().trim() == "}").map(|e| s + 1 + e)
    });
    let xdict_at = if h.has_reactors { reactors_end.or(handle_at) } else { handle_at };
    // Kept `ACAD` groups go at the end of the `ACAD` run written for a leader's overrides, an
    // MTEXT's columns or a block record's insertion units.
    let split = matches!(r.kind.as_str(), "LEADER" | "MTEXT" | "BLOCK_RECORD") && own_apps.contains("ACAD");
    let joined = x.filter(|_| split).map(|x| kept_acad_rest(&r.kind, map, x)).filter(|g| !g.is_empty());
    let join_at = joined.as_ref().map(|_| acad_run_end(b));
    let mut seen_owner = false;
    for (i, t) in b.iter().enumerate() {
        if Some(i) == join_at {
            out.extend(joined.iter().flatten().cloned());
        }
        if i == props_at
            && let Some(x) = x
        {
            if let Some((want, book)) = &x.color_book
                && !has_book
                && rgb.as_deref() == Some(want.as_str())
            {
                out.push(Tag::s(430, book.clone()));
            }
            out.extend(x.props.iter().map(|p| map.group(p)));
        }
        if i == xdata_at
            && let Some(x) = x
        {
            out.extend(x.tail.iter().map(|p| map.group(p)));
            record_xdata(map, r, b, x, &own_apps, out);
        }
        if t.code == 102 {
            match t.str().trim() {
                v if v.eq_ignore_ascii_case("{ACAD_REACTORS") => in_reactors = true,
                "}" if in_reactors => {
                    in_reactors = false;
                    out.extend(adds.iter().map(|a| Tag::s(330, a.clone())));
                }
                _ => {}
            }
        }
        let mut t = t.clone();
        if unknown.is_some() && i < xdata_at && is_pointer(t.code) && t.code != 102 {
            if t.code == 330 && !seen_owner {
                seen_owner = true;
            } else {
                t = Tag::s(t.code, map.get(&t.str()).unwrap_or_else(|| "0".into()));
            }
        }
        out.push(t);
        if Some(i) == handle_at && !h.has_reactors && !adds.is_empty() {
            out.push(Tag::s(102, "{ACAD_REACTORS"));
            out.extend(adds.iter().map(|a| Tag::s(330, a.clone())));
            out.push(Tag::s(102, "}"));
        }
        if Some(i) == xdict_at
            && let Some(x) = x
            && h.xdict.is_none()
            && let Some(xd) = x.xdict
        {
            map.handle_group(out, "ACAD_XDICTIONARY", 360, &[xd.hex()], None);
        }
    }
    if join_at == Some(b.len()) {
        out.extend(joined.into_iter().flatten());
    }
    if let Some(x) = x {
        if props_at == b.len() {
            if let Some((want, book)) = &x.color_book
                && !has_book
                && rgb.as_deref() == Some(want.as_str())
            {
                out.push(Tag::s(430, book.clone()));
            }
            out.extend(x.props.iter().map(|p| map.group(p)));
        }
        if xdata_at == b.len() {
            out.extend(x.tail.iter().map(|p| map.group(p)));
            record_xdata(map, r, b, x, &own_apps, out);
        }
    }
    if root {
        for (key, h) in map.dictionary {
            if let Some(nh) = map.alive.get(&h.hex())
                && !b.iter().any(|t| t.code == 3 && up(&t.str()) == up(key))
            {
                out.push(Tag::s(3, key.clone()));
                out.push(Tag::s(350, nh.clone()));
            }
        }
    }
}

/// The kept dictionary whose entries join written dictionary `b`, if any.
fn joined_into<'a>(merged_into: &HashMap<String, &'a ForeignObject>, b: &[Tag]) -> Option<&'a ForeignObject> {
    if merged_into.is_empty() {
        return None;
    }
    head(b).handle.and_then(|h| merged_into.get(&h).copied())
}

/// The entries of kept dictionary `kept` that written dictionary `b` doesn't have (by key, without
/// regard to case), appended to it with their handles remapped; entries whose object is gone are
/// left out. Then the kept dictionary's xdata of applications `b` doesn't carry, its references
/// remapped (the kept dictionary's own handle, owner and reactors are not copied).
fn join_entries(map: &Map, b: &[Tag], kept: &ForeignObject, out: &mut Vec<Tag>) {
    let has = |key: &str| b.iter().any(|t| t.code == 3 && up(&t.str()) == up(key));
    let mut key: Option<&str> = None;
    for t in kept.tags.iter().take_while(|t| t.code < 1000) {
        match t.code {
            3 => key = Some(t.value.as_str()),
            350 | 360 => {
                if let Some(k) = key.take()
                    && !has(k)
                    && let Some(h) = map.get(&t.value).filter(|h| h != "0")
                {
                    out.push(Tag::s(3, k));
                    out.push(Tag::s(t.code, h));
                }
            }
            _ => {}
        }
    }
    let own: HashSet<String> = b.iter().filter(|t| t.code == 1001).map(|t| up(&t.str())).collect();
    let mut skip = false;
    for r in kept.tags.iter().skip_while(|t| t.code < 1000) {
        if r.code == 1001 {
            skip = own.contains(&up(&r.value));
        }
        if !skip {
            out.push(map.group(r));
        }
    }
}

/// The index after the last group of written record `b`'s `ACAD` xdata run (the end of the
/// record when it has none).
fn acad_run_end(b: &[Tag]) -> usize {
    let Some(start) = b.iter().position(|t| t.code == 1001 && up(&t.str()) == "ACAD") else { return b.len() };
    b.iter().skip(start + 1).position(|t| t.code == 1001).map_or(b.len(), |n| start + 1 + n)
}

/// The groups kept for a leader, an MTEXT or a block record under `ACAD` (without the `1001`
/// groups), handles remapped, for the `ACAD` run the writer made from the leader's overrides, the
/// text's columns or the block's units:
/// an application's data is one run on a record, so [`xdata`] leaves these out there. A DSTYLE list
/// or a column definition among them is left out: the run already holds the model's. (For a leader
/// the reader keeps none, and `entmod`, `entmake` and `properties.set` refuse one; this guards kept
/// data that reached it another way. An MTEXT may have got columns after it was read.)
fn kept_acad_rest(kind: &str, map: &Map, x: &ForeignExtra) -> Vec<Tag> {
    let mut out = Vec::new();
    let mut inside = false;
    for r in &x.xdata {
        if r.code == 1001 {
            inside = up(&r.value) == "ACAD";
        } else if inside {
            out.push(map.group(r));
        }
    }
    remove_modelled(kind, &mut out);
    out
}

/// [`xdata`] of written record `b`. The column definition an MTEXT keeps under `ACAD` is left out
/// when the record has columns of its own (they are the model's) or would get some from it
/// ([`FinishOpts::columns_from_xdata`]), and gets the width the text has now otherwise.
fn record_xdata(map: &Map, r: &Rec, b: &[Tag], x: &ForeignExtra, own: &HashSet<String>, out: &mut Vec<Tag>) {
    let start = out.len();
    xdata(map, x, own, out);
    if r.kind != "MTEXT" {
        return;
    }
    let columns = b.iter().any(|t| matches!(t.code, 75 | 101));
    let width = b.iter().find(|t| t.code == 41).map(Tag::f64);
    for run in out.split_off(start).chunk_by(|_, next| next.code != 1001) {
        let acad = run.first().is_some_and(|t| t.code == 1001 && up(&t.str()) == "ACAD");
        let leave_out = acad && (columns || (map.columns_from_xdata && mtext_dxf::defines_columns(run)));
        let mut run = if leave_out { acad_rest(&r.kind, run) } else { run.to_vec() };
        if let Some(width) = width.filter(|_| acad) {
            mtext_dxf::set_linked_width(&mut run, width);
        }
        out.append(&mut run);
    }
}

/// Kept xdata of applications the record doesn't already carry, handles remapped.
fn xdata(map: &Map, x: &ForeignExtra, own: &HashSet<String>, out: &mut Vec<Tag>) {
    let mut skip = false;
    for r in &x.xdata {
        if r.code == 1001 {
            skip = own.contains(&up(&r.value));
        }
        if !skip {
            out.push(map.group(r));
        }
    }
}

/// APPID records for every application with xdata in the file and every one the file read had
/// (`kept`), added to the APPID table.
fn add_appids(out: &mut Vec<Tag>, kept: &[String], file: impl Iterator<Item = u64>) {
    let mut used: BTreeMap<String, String> = out.iter().filter(|t| t.code == 1001).map(|t| (up(&t.str()), t.str().trim().to_string())).collect();
    for name in kept.iter().filter(|n| !n.is_empty()) {
        used.entry(up(name)).or_insert_with(|| name.clone());
    }
    let recs = written_records(out);
    let Some(table) = recs.iter().position(|r| {
        r.sec == "TABLES" && r.kind == "TABLE" && val(out.get(r.start + 1..r.end).unwrap_or(&[]), 2).is_some_and(|n| up(&n) == "APPID")
    }) else {
        return;
    };
    let Some(t) = recs.get(table) else { return };
    let table_h = head(out.get(t.start + 1..t.end).unwrap_or(&[])).handle.unwrap_or_else(|| "0".into());
    let Some(end) = recs.iter().skip(table).find(|r| r.kind == "ENDTAB") else { return };
    let have: HashSet<String> = recs
        .iter()
        .skip(table + 1)
        .take_while(|r| r.kind == "APPID")
        .filter_map(|r| val(out.get(r.start + 1..r.end).unwrap_or(&[]), 2))
        .map(|n| up(&n))
        .collect();
    let missing: Vec<&String> = used.iter().filter(|(k, _)| !have.contains(*k)).map(|(_, v)| v).collect();
    if missing.is_empty() {
        return;
    }
    // New handles from the seed up, which is then moved past them.
    let mut fresh = Fresh::new(out);
    fresh.used.extend(file);
    // An arbitrary handle saved as read ([`Map::group`]) names no record: these must not take its number.
    fresh.used.extend(out.iter().filter(|t| matches!(t.code, 320..=329)).filter_map(|t| Handle::parse_hex(&t.str())).map(|h| h.0));
    let mut add = Vec::new();
    for app in &missing {
        add.extend([
            Tag::s(0, "APPID"),
            Tag::s(5, format!("{:X}", fresh.take())),
            Tag::s(330, table_h.clone()),
            Tag::s(100, "AcDbSymbolTableRecord"),
            Tag::s(100, "AcDbRegAppTableRecord"),
            Tag::s(2, (*app).clone()),
            Tag::i(70, 0),
        ]);
    }
    let end_at = end.start;
    if let Some(count) = out.get_mut(t.start + 1..t.end).and_then(|b| b.iter_mut().find(|x| x.code == 70)) {
        *count = Tag::i(70, count.i64().saturating_add(i64::try_from(missing.len()).unwrap_or(0)));
    }
    out.splice(end_at..end_at, add);
}

/// The index of the `$HANDSEED` value in the header.
fn seed_index(tags: &[Tag]) -> Option<usize> {
    tags.windows(2).position(|w| matches!(w, [a, b] if a.code == 9 && a.str() == "$HANDSEED" && b.code == 5)).map(|i| i + 1)
}

/// The header's next free handle.
fn seed(tags: &[Tag]) -> u64 {
    seed_index(tags).and_then(|i| tags.get(i)).and_then(|t| Handle::parse_hex(&t.str())).map_or(0, |h| h.0)
}

/// How far above the seed the DWG encoder may number the records it adds, far more than it does.
const ENCODER_ROOM: u64 = 0x1_0000;

/// Moves the header's next free handle past the arbitrary handles (320–329) saved as read just above
/// it: the DWG encoder numbers the records it adds from there, and none of them may take the number of
/// a handle that names no record ([`Map::group`]). Handles further up are out of its reach, and following
/// them could use up the numbers left for new objects.
pub(crate) fn seed_past_arbitrary_handles(tags: &mut [Tag]) {
    let Some(at) = seed_index(tags) else { return };
    let old = seed(tags);
    let mut held: Vec<u64> = tags
        .iter()
        .filter(|t| matches!(t.code, 320..=329))
        .filter_map(|t| Handle::parse_hex(&t.str()))
        .map(|h| h.0)
        .filter(|h| (old..cadcraft_doc::HANDLE_LIMIT).contains(h))
        .collect();
    held.sort_unstable();
    let next = held.into_iter().fold(old, |next, h| if h.saturating_sub(next) < ENCODER_ROOM { h + 1 } else { next });
    if next != old
        && let Some(t) = tags.get_mut(at)
    {
        *t = Tag::s(5, format!("{next:X}"));
    }
}

/// New handles for records added to written tags: from the seed up, above every handle written, and
/// never one a record already holds (the seed itself holds none). A file may hold the top handle (#913): then counting on from
/// it would give every added record that same handle, so past the top of the range the numbering
/// goes on in the reserved band above [`cadcraft_doc::HANDLE_LIMIT`], skipping the handles there.
struct Fresh {
    next: u64,
    used: HashSet<u64>,
}

impl Fresh {
    fn new(tags: &[Tag]) -> Self {
        // The header's next free handle is no record's: it is the floor the numbering starts from,
        // so a kept object may keep a handle that is the seed's, or above it. The seed is moved past
        // every handle once they are all numbered.
        let floor = seed_index(tags);
        let used: HashSet<u64> = tags
            .iter()
            .enumerate()
            .filter(|(i, t)| (t.code == 5 || t.code == 105) && Some(*i) != floor)
            .filter_map(|(_, t)| Handle::parse_hex(&t.str()))
            .map(|h| h.0)
            .collect();
        let above = used.iter().max().map_or(0, |h| h.checked_add(1).unwrap_or(cadcraft_doc::HANDLE_LIMIT));
        Fresh { next: seed(tags).max(above), used }
    }
    /// The next free handle. Each handle skipped is one a record holds, so the walk is bounded
    /// by their count (and handle 0, which means "none").
    fn take(&mut self) -> u64 {
        for _ in 0..self.used.len().saturating_add(2) {
            let h = self.next;
            self.next = h.checked_add(1).unwrap_or(cadcraft_doc::HANDLE_LIMIT);
            if h != 0 && self.used.insert(h) {
                return h;
            }
        }
        self.next
    }
}

/// The largest handle of a record (groups 5 and 105).
fn max_handle(tags: &[Tag]) -> u64 {
    outside_groups(tags).filter(|t| t.code == 5 || t.code == 105).filter_map(|t| Handle::parse_hex(&t.str())).map(|h| h.0).max().unwrap_or(0)
}

/// The tags of written records that are not inside a `102 {NAME` group, where a `5` or `105` is an
/// application's data, not a record's handle.
pub(crate) fn outside_groups(tags: &[Tag]) -> impl Iterator<Item = &Tag> {
    let mut in_group = false;
    tags.iter().filter(move |t| {
        match t.code {
            0 => in_group = false,
            102 => in_group = t.str().trim().starts_with('{'),
            _ => {}
        }
        !in_group
    })
}

#[cfg(test)]
mod record_handle_tests {
    use super::*;

    /// The names that start the key paths count against their budget too: many records under one
    /// long name get only as many paths as fit.
    #[test]
    fn extension_dictionary_paths_keep_to_their_budget() {
        let name = "N".repeat(100);
        let dictionaries: Vec<[Tag; 4]> =
            (0..50).map(|n| [Tag::s(5, "A0"), Tag::s(102, "{ACAD_XDICTIONARY"), Tag::s(360, format!("{:X}", 0x100 + n)), Tag::s(102, "}")]).collect();
        let entities: Recs = dictionaries.iter().map(|t| ("LINE", 0, t.as_slice())).collect();
        let ids = HashMap::from([("A0".to_string(), ("LAYER".to_string(), name.clone()))]);
        let roles = |limit| other_records(&Vec::new(), &Vec::new(), &entities, &Vec::new(), &ids, limit);
        assert_eq!(roles(usize::MAX).len(), dictionaries.len());
        let limit = 3 * name.len() + 50;
        let kept = roles(limit);
        assert!(!kept.is_empty() && kept.iter().map(|(_, (_, path))| path.len()).sum::<usize>() <= limit, "{}", kept.len());
    }

    #[test]
    fn max_handle_leaves_out_group_payload() {
        let tags = [
            Tag::s(5, "30"),
            Tag::s(102, "{ACME"),
            Tag::s(5, "DEADBEEF"),
            Tag::s(102, "ACME}"),
            Tag::s(105, "31"),
            // A group left open ends with its record.
            Tag::s(102, "{ACME"),
            Tag::s(0, "LINE"),
            Tag::s(5, "32"),
        ];
        assert_eq!(max_handle(&tags), 0x32);
    }

    /// `record_handle` reads the handle `head` does: the first `5` or `105` outside `102` groups,
    /// trimmed, in any case, with `0` and text that is no handle read as none.
    #[test]
    fn record_handle_is_heads_handle() {
        let s = |c: i32, v: &str| Tag::s(c, v);
        let records: Vec<Vec<Tag>> = vec![
            vec![s(5, "2A"), s(330, "1F")],
            vec![s(5, " 002a "), s(330, "1F")],
            vec![s(105, "ff")],
            vec![s(5, "0")],
            vec![s(5, "zz"), s(5, "2B")],
            vec![s(102, "{ACAD_REACTORS"), s(5, "99"), s(330, "1"), s(102, "}"), s(5, "3C")],
            vec![s(102, "{ACAD_XDICTIONARY"), s(360, "7"), s(102, "}")],
            vec![s(102, "{APP"), s(5, "77"), s(102, "{NESTED"), s(102, "}"), s(5, "4D")],
            vec![s(8, "0"), Tag::i(62, 1), s(5, "5E")],
            vec![s(1001, "APP"), s(5, "6F")],
            vec![],
        ];
        for r in &records {
            assert_eq!(record_handle(r), head(r).handle.and_then(|h| handle(&h)), "{r:?}");
        }
    }
}

#[cfg(test)]
mod hard_owner_tests {
    use super::hard_owners;

    #[test]
    fn holders_are_unique_in_first_seen_order() {
        let objects =
            [("10".to_string(), ["00a", "A"].into_iter()), ("20".to_string(), ["A", "00A"].into_iter()), ("10".to_string(), ["A", "A"].into_iter())];
        let owners = hard_owners(objects.into_iter());
        assert_eq!(owners.get("A").unwrap(), &["10", "20"]);
        assert_eq!(owners.len(), 1);
    }

    #[test]
    fn many_distinct_holders_keep_file_order() {
        let count = 10_000;
        let owners = hard_owners((0..count).map(|i| (format!("{i:X}"), ["FFFF", "FFFF"].into_iter())));
        let holders = owners.get("FFFF").unwrap();
        assert_eq!(holders.len(), count);
        for (i, holder) in holders.iter().enumerate() {
            assert_eq!(holder, &format!("{i:X}"));
        }
    }
}

#[cfg(test)]
mod entity_extras_tests {
    use super::*;

    /// Enough records to be read on several threads: each extra comes back with its own record's
    /// handle and xdata, in the records' order, and a record of no entity of the drawing gives none.
    #[test]
    fn extras_keep_their_records_and_order() {
        let count = 20 * PARALLEL_RECORDS;
        let tags: Vec<Vec<Tag>> =
            (1..=count).map(|i| vec![Tag::s(5, format!("{i:X}")), Tag::s(8, "0"), Tag::s(1001, "APP"), Tag::s(1000, format!("v{i}"))]).collect();
        let recs: Vec<ReadRec<'_>> = tags.iter().map(|t| ("LINE", 0, t.as_slice())).collect();
        let records: Vec<&ReadRec<'_>> = recs.iter().collect();
        // Every third record is no entity of the drawing.
        let ents: HashMap<Handle, bool> = (1..=count).filter(|i| i % 3 != 0).map(|i| (Handle(i as u64), false)).collect();
        let extras = entity_extras(&records, &ents, &HashSet::new());
        let expected: Vec<usize> = (1..=count).filter(|i| i % 3 != 0).collect();
        assert_eq!(extras.len(), expected.len());
        for (x, i) in extras.iter().zip(expected) {
            assert_eq!(x.handle, Handle(i as u64));
            assert_eq!(x.xdata.last().map(|r| r.value.as_str()), Some(format!("v{i}").as_str()));
        }
    }
}
