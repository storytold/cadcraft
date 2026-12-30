//! Fields in MTEXT, stored the way AutoCAD stores them (#551).
//!
//! CADCraft keeps a field as its code inside the text (`%<\AcVar Date \f "yyyy">%`, see
//! [`cadcraft_doc::entity::fields`]). A DXF file stores it as objects:
//!
//! * the MTEXT's contents (group 1) hold the text as shown, each field as its value;
//! * the MTEXT's extension dictionary has an `ACAD_FIELD` entry: a dictionary with the key `TEXT`
//!   naming a `_text` FIELD object;
//! * the `_text` field's code (group 2) is the text with each field as `%<\_FldIdx n>%`, and
//!   its children (groups 360) are one FIELD per field code, in that order; a field nested in a
//!   field (an operand of a formula) is a child of that field in the same way;
//! * the named object dictionary has `ACAD_FIELDLIST` naming a FIELDLIST object with the handle
//!   of every FIELD object.
//!
//! Reading ([`absorb`]) rebuilds the code text from the objects, for the fields CADCraft knows
//! (`AcVar` and `AcExpr`); the objects themselves stay in [`Drawing::foreign`] and are written back
//! as they were while the text is unchanged (they hold more than CADCraft models, such as the
//! time of a date). Writing ([`plan`]) makes the objects of a text that has no (or changed)
//! objects, puts the kept ones of every kind in the groups of the version written ([`regroup`]), and
//! [`fix_list`] keeps the FIELDLIST in step with the FIELD objects written.
//! Fields of other kinds (an object's property, a sheet set field) stay as code in the text.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use cadcraft_doc::fields::{self, split_value, with_value};
use cadcraft_doc::foreign::{Foreign, ForeignObject};
use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, RawTag};
use craft_dxf::{Tag, Version};

/// Upper bound on FIELD objects of one text.
const MAX_NODES: usize = 1_000;
/// Upper bound on nesting of fields in fields.
const MAX_DEPTH: usize = 8;
/// Longest text template written to a FIELD's group 2 (DXF strings end near 2 KB).
const MAX_TEMPLATE: usize = 1_900;
/// The data keys of a field object that CADCraft reads past: a variable's name and the checksum
/// of the text.
const KNOWN_KEYS: &[&str] = &["Variable", "ACFD_FIELDTEXT_CHECKSUM"];

fn rt(code: i32, value: impl Into<String>) -> RawTag {
    RawTag { code, value: value.into() }
}

fn every_entity(d: &Drawing) -> impl Iterator<Item = &Entity> {
    std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .chain(d.blocks.values().map(|b| &b.entities))
        .flat_map(|s| s.iter().map(|e| e.as_ref()))
}

fn index_of(inner: &str) -> Option<usize> {
    inner.trim().strip_prefix("\\_FldIdx")?.trim().parse().ok()
}

// ----------------------------------------------------------------------------------------------
// Reading
// ----------------------------------------------------------------------------------------------

/// A field object's parts.
struct Parsed<'a> {
    evaluator: &'a str,
    code: &'a str,
    children: Vec<Handle>,
    /// The cached value, when the field has one (an empty value is a value).
    value: Option<&'a str>,
}

fn parse_object(o: &ForeignObject) -> Option<Parsed<'_>> {
    if !o.kind.eq_ignore_ascii_case("FIELD") || !o.tags.iter().any(|t| t.code == 100 && t.value.trim() == "AcDbField") {
        return None;
    }
    let evaluator = o.tags.iter().find(|t| t.code == 1)?.value.as_str();
    let code_at = o.tags.iter().position(|t| t.code == 2)?;
    let code = o.tags.get(code_at)?.value.as_str();
    // The child count (90), then that many child handles (360). Before AutoCAD 2007 the format
    // (group 4) follows the object list, or in some files the code.
    let count_at = code_at + 1 + usize::from(o.tags.get(code_at + 1).is_some_and(|t| t.code == 4));
    let count = usize::try_from(o.tags.get(count_at).filter(|t| t.code == 90)?.value.trim().parse::<i64>().ok()?).ok()?;
    let children: Vec<Handle> =
        o.tags.get(count_at + 1..)?.iter().take_while(|t| t.code == 360).filter_map(|t| Handle::parse_hex(t.value.trim())).collect();
    if children.len() != count || count > MAX_NODES {
        return None;
    }
    // Data keys (group 6) beyond the ones read are data CADCraft cannot write back.
    if o.tags.iter().filter(|t| t.code == 6).any(|t| !KNOWN_KEYS.contains(&t.value.trim())) {
        return None;
    }
    // Before AutoCAD 2007 a value has no flags. When the bridge writes it as a newer DWG, it
    // retains the value type (90) but emits zero for the previously absent flags (93).
    let has_value = o.tags.iter().position(|t| t.code == 7).and_then(|i| o.tags.get(i + 1..)).is_some_and(|after| match after {
        [kind, ..] if kind.code == 90 => kind.value.trim() != "0",
        [flags, kind, ..] if flags.code == 93 && flags.value.trim() == "0" && kind.code == 90 => {
            kind.value.trim().parse::<u32>().is_ok_and(|kind| kind != 0)
        }
        _ => after.iter().find(|t| t.code == 93).is_some_and(|t| t.value.trim() == "4"),
    });
    let value = o.tags.iter().rev().find(|t| t.code == 301).map(|t| t.value.as_str()).filter(|_| has_value);
    Some(Parsed { evaluator, code, children, value })
}

/// The code (between `%<` and `>%`, with the cached values) of a FIELD object and the objects
/// below it; for the `_text` field the text.
fn rebuild(objs: &HashMap<Handle, &ForeignObject>, h: Handle, depth: usize, seen: &mut HashSet<Handle>) -> Option<String> {
    if depth > MAX_DEPTH || !seen.insert(h) {
        return None;
    }
    let p = parse_object(objs.get(&h)?)?;
    let text = p.evaluator == "_text";
    if !text && !matches!(p.evaluator, "AcVar" | "AcExpr") {
        return None;
    }
    let template = crate::dxf_read::mtext_dxf::decode_contents(p.code);
    let mut out = String::with_capacity(template.len());
    let mut last = 0;
    let mut used = 0;
    for sp in fields::find(&template) {
        let inner = template.get(sp.range.start + 2..sp.range.end.checked_sub(2)?)?;
        let Some(n) = index_of(inner) else { continue };
        let child = rebuild(objs, *p.children.get(n)?, depth + 1, seen)?;
        out.push_str(template.get(last..sp.range.start)?);
        out.push_str("%<");
        out.push_str(&child);
        out.push_str(">%");
        last = sp.range.end;
        used += 1;
    }
    if used != p.children.len() {
        return None;
    }
    out.push_str(template.get(last..)?);
    Some(match p.value {
        Some(v) if !text => with_value(&out, &crate::dxf_read::mtext_dxf::decode_contents(v)),
        _ => out,
    })
}

/// The entries (key, object) of a dictionary object.
fn dictionary_entries(o: &ForeignObject) -> Vec<(String, Handle)> {
    let mut key: Option<&str> = None;
    let mut out = Vec::new();
    for t in o.tags.iter().take_while(|t| t.code < 1000) {
        match t.code {
            3 => key = Some(t.value.as_str()),
            350 | 360 => {
                if let (Some(k), Some(h)) = (key.take(), Handle::parse_hex(t.value.trim())) {
                    out.push((k.to_string(), h));
                }
            }
            _ => {}
        }
    }
    out
}

/// The `_text` field of an MTEXT's extension dictionary: (`ACAD_FIELD` dictionary, field).
fn text_field(objs: &HashMap<Handle, &ForeignObject>, xdict: Handle) -> Option<(Handle, Handle)> {
    let named = |o: &ForeignObject, key: &str| dictionary_entries(o).into_iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, h)| h);
    let acad_field = named(objs.get(&xdict)?, "ACAD_FIELD")?;
    let text = named(objs.get(&acad_field)?, "TEXT")?;
    Some((acad_field, text))
}

/// Give each MTEXT whose field objects CADCraft knows the code text they make.
pub(crate) fn absorb(d: &mut Drawing) {
    let f = &d.foreign;
    if f.entities.is_empty() {
        return;
    }
    let objs: HashMap<Handle, &ForeignObject> = f.objects.iter().map(|o| (o.handle, o)).collect();
    let mut found: Vec<(Handle, String)> = Vec::new();
    for e in every_entity(d) {
        let EntityKind::MText(t) = &e.kind else { continue };
        let Some(xdict) = f.entities.get(&e.handle).and_then(|x| x.xdict) else { continue };
        let Some((_, text)) = text_field(&objs, xdict) else { continue };
        let Some(code) = rebuild(&objs, text, 0, &mut HashSet::new()) else { continue };
        // The objects must describe the text the MTEXT shows, and the code must be one a save can
        // write as objects again: any other would go out as code in the text.
        if fields::display_mtext(&code) == t.contents && tree(&code).is_some() {
            found.push((e.handle, code));
        }
    }
    if found.is_empty() {
        return;
    }
    let by: BTreeMap<Handle, String> = found.into_iter().collect();
    let give = |store: &mut cadcraft_doc::EntityStore| {
        for (h, code) in &by {
            store.modify(*h, |e| {
                if let EntityKind::MText(t) = &mut e.kind {
                    t.contents = code.clone();
                }
            });
        }
    };
    give(&mut d.model);
    for l in &mut d.layouts {
        give(&mut l.entities);
    }
    for b in d.blocks.values_mut() {
        give(&mut Arc::make_mut(b).entities);
    }
    Arc::make_mut(&mut d.foreign).fields.extend(by);
}

// ----------------------------------------------------------------------------------------------
// Writing
// ----------------------------------------------------------------------------------------------

/// One field of a text, with the fields nested in its code.
struct Node {
    evaluator: &'static str,
    /// The code with each nested field as `%<\_FldIdx n>%` and without its cached value.
    code: String,
    variable: Option<String>,
    format: Option<String>,
    value: Option<String>,
    children: Vec<Node>,
}

/// The text with each field as `%<\_FldIdx n>%`, and the fields. `None` for a text without
/// fields or with a field CADCraft does not write as objects.
fn tree(contents: &str) -> Option<(String, Vec<Node>)> {
    if !fields::has_fields(contents) {
        return None;
    }
    let mut budget = MAX_NODES;
    let (template, nodes) = split(contents, 0, &mut budget)?;
    (fits(&template) && nodes.iter().all(Node::fits)).then_some((template, nodes))
}

/// Whether a string fits a DXF group: non-ASCII characters are written as `\U+XXXX`.
fn fits(s: &str) -> bool {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 7 }).sum::<usize>() <= MAX_TEMPLATE
}

impl Node {
    fn fits(&self) -> bool {
        fits(&self.code)
            && self.variable.as_deref().is_none_or(fits)
            && self.format.as_deref().is_none_or(fits)
            && self.value.as_deref().is_none_or(fits)
            && self.children.iter().all(Node::fits)
    }
}

/// `text` with its outermost fields replaced by indexes, and those fields as nodes.
fn split(text: &str, depth: usize, budget: &mut usize) -> Option<(String, Vec<Node>)> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut nodes = Vec::new();
    let mut last = 0;
    for sp in fields::find(text) {
        *budget = budget.checked_sub(1)?;
        out.push_str(text.get(last..sp.range.start)?);
        out.push_str(&format!("%<\\_FldIdx {}>%", nodes.len()));
        nodes.push(node(text.get(sp.range.start + 2..sp.range.end.checked_sub(2)?)?, depth, budget)?);
        last = sp.range.end;
    }
    out.push_str(text.get(last..)?);
    Some((out, nodes))
}

fn node(inner: &str, depth: usize, budget: &mut usize) -> Option<Node> {
    let (code, value) = split_value(inner);
    let word: String = code.trim_start().strip_prefix('\\')?.chars().take_while(char::is_ascii_alphanumeric).collect();
    let evaluator = match word.as_str() {
        "AcVar" => "AcVar",
        "AcExpr" => "AcExpr",
        _ => return None,
    };
    let (code, children) = split(&code, depth + 1, budget)?;
    let variable = (evaluator == "AcVar")
        .then(|| code.trim_start().strip_prefix("\\AcVar").unwrap_or("").trim_start().split([' ', '\\']).next().unwrap_or("").to_string())
        .filter(|v| !v.is_empty());
    if evaluator == "AcVar" && variable.is_none() {
        return None;
    }
    let format = fields::parse(&code).format;
    Some(Node { evaluator, code, variable, format, value, children })
}

/// Hands out handles for the objects made.
struct Alloc(u64);

impl Alloc {
    fn next(&mut self) -> Handle {
        self.0 = self.0.saturating_add(1);
        Handle(self.0)
    }
}

/// A DICTIONARY object with one entry; `reactor` adds the persistent reactor AutoCAD writes on
/// the dictionaries below an extension dictionary.
fn dictionary(h: Handle, owner: Handle, reactor: bool, key: &str, entry: Handle) -> ForeignObject {
    let mut tags = vec![rt(5, h.hex())];
    if reactor {
        tags.extend([rt(102, "{ACAD_REACTORS"), rt(330, owner.hex()), rt(102, "}")]);
    }
    tags.extend([rt(330, owner.hex()), rt(100, "AcDbDictionary"), rt(280, "1"), rt(281, "1"), rt(3, key), rt(360, entry.hex())]);
    ForeignObject { handle: h, kind: "DICTIONARY".into(), tags }
}

/// The FIELD object of a field, then the objects of its nested fields. `legacy`: in the groups of
/// a version before AutoCAD 2007 (see [`legacy`]).
fn field_objects(n: &Node, h: Handle, owner: Handle, legacy: bool, ids: &mut Alloc, out: &mut Vec<ForeignObject>) {
    let handles: Vec<Handle> = n.children.iter().map(|_| ids.next()).collect();
    let mut t = vec![
        rt(5, h.hex()),
        rt(330, owner.hex()),
        rt(100, "AcDbField"),
        rt(1, n.evaluator),
        rt(2, crate::dxf_read::mtext_dxf::encode_contents(&n.code)),
    ];
    t.push(rt(90, handles.len().to_string()));
    t.extend(handles.iter().map(|c| rt(360, c.hex())));
    let date = n.variable.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("Date"));
    t.push(rt(97, "0"));
    if legacy {
        t.push(rt(4, n.format.clone().unwrap_or_default()));
    }
    t.extend([rt(91, if date { "32" } else { "63" }), rt(92, "0"), rt(94, "59"), rt(95, "2"), rt(96, "0"), rt(300, "")]);
    match &n.variable {
        // The variable's name is the field's one data entry.
        Some(v) if legacy => t.extend([rt(93, "1"), rt(6, "Variable"), rt(90, "4"), rt(1, v.as_str())]),
        Some(v) => t.extend([
            rt(93, "1"),
            rt(6, "Variable"),
            rt(93, "2"),
            rt(90, "4"),
            rt(1, v.as_str()),
            rt(94, "0"),
            rt(300, ""),
            rt(302, ""),
            rt(304, "ACVALUE_END"),
        ]),
        None => t.push(rt(93, "0")),
    }
    t.push(rt(7, "ACFD_FIELD_VALUE"));
    value_record(&mut t, n, legacy);
    out.push(ForeignObject { handle: h, kind: "FIELD".into(), tags: t });
    for (c, ch) in n.children.iter().zip(handles) {
        field_objects(c, ch, h, legacy, ids, out);
    }
}

/// The cached value of a field (type 4 text, 2 real), its format and its text. Before AutoCAD
/// 2007 (`legacy`) a value has no flags (93) and no unit, format and text groups (94 to 304); a
/// field without a value has type 0 with its number (91), which the reader looks for.
fn value_record(t: &mut Vec<RawTag>, n: &Node, legacy: bool) {
    let encode = crate::dxf_read::mtext_dxf::encode_contents;
    let shown = n.value.as_deref().map(encode).unwrap_or_default();
    let (flags, body) = match n.value.as_deref() {
        None => ("3", if legacy { vec![rt(90, "0"), rt(91, "0")] } else { vec![rt(90, "0")] }),
        Some(v) => match (n.evaluator, v.trim().parse::<f64>().ok().filter(|x| x.is_finite())) {
            ("AcExpr", Some(x)) => ("4", vec![rt(90, "2"), rt(140, craft_dxf::format_real(x))]),
            _ => ("4", vec![rt(90, "4"), rt(1, encode(v))]),
        },
    };
    if !legacy {
        t.push(rt(93, flags));
    }
    t.extend(body);
    if !legacy {
        t.extend([rt(94, "0"), rt(300, n.format.clone().unwrap_or_default()), rt(302, shown.as_str()), rt(304, "ACVALUE_END")]);
    }
    let length = n.value.as_deref().map_or(0, |v| v.chars().count());
    t.extend([rt(301, shown), rt(98, length.to_string())]);
}

/// The objects below an MTEXT's extension dictionary `xdict`: the `ACAD_FIELD` dictionary (key
/// `TEXT`), the `_text` field and the fields below it. The `ACAD_FIELD` dictionary comes first.
fn text_objects(template: &str, nodes: &[Node], xdict: Handle, legacy: bool, ids: &mut Alloc) -> Vec<ForeignObject> {
    let (acad_field, text) = (ids.next(), ids.next());
    let mut out = vec![dictionary(acad_field, xdict, true, "TEXT", text)];
    let handles: Vec<Handle> = nodes.iter().map(|_| ids.next()).collect();
    let mut t = vec![
        rt(5, text.hex()),
        rt(102, "{ACAD_REACTORS"),
        rt(330, acad_field.hex()),
        rt(102, "}"),
        rt(330, acad_field.hex()),
        rt(100, "AcDbField"),
        rt(1, "_text"),
        rt(2, crate::dxf_read::mtext_dxf::encode_contents(template)),
        rt(90, handles.len().to_string()),
    ];
    t.extend(handles.iter().map(|c| rt(360, c.hex())));
    t.push(rt(97, "0"));
    if legacy {
        t.push(rt(4, ""));
    }
    // No data entries (AutoCAD also writes the checksum of the text, which is not reproduced).
    t.extend([rt(91, "63"), rt(92, "0"), rt(94, "13"), rt(95, "2"), rt(96, "0"), rt(300, ""), rt(93, "0")]);
    t.push(rt(7, "ACFD_FIELD_VALUE"));
    if legacy {
        t.extend([rt(90, "0"), rt(91, "0")]);
    } else {
        t.extend([rt(93, "3"), rt(90, "0"), rt(94, "0"), rt(300, ""), rt(302, ""), rt(304, "ACVALUE_END")]);
    }
    t.extend([rt(301, ""), rt(98, "0")]);
    out.push(ForeignObject { handle: text, kind: "FIELD".into(), tags: t });
    for (n, h) in nodes.iter().zip(handles) {
        field_objects(n, h, text, legacy, ids, &mut out);
    }
    out
}

/// What saving needs for the fields of a drawing.
#[derive(Default)]
pub(crate) struct Plan {
    /// MTEXTs written with their text as shown (their field objects are written).
    pub(crate) fields: HashSet<Handle>,
    /// The drawing's foreign data with the field objects made or dropped, when they changed.
    pub(crate) foreign: Option<Foreign>,
}

/// The objects under `handle`'s extension dictionary entry `ACAD_FIELD`, taken out of `f`: the
/// entry goes from the extension dictionary, which goes too when it is empty and `keep_empty`
/// is not set.
fn drop_objects(f: &mut Foreign, handle: Handle, keep_empty: bool) {
    let Some(xdict) = f.entities.get(&handle).and_then(|x| x.xdict) else { return };
    let Some(root) = f.objects.iter().find(|o| o.handle == xdict) else { return };
    let Some(top) = dictionary_entries(root).into_iter().find(|(k, _)| k.eq_ignore_ascii_case("ACAD_FIELD")).map(|(_, h)| h) else { return };
    // Everything below the ACAD_FIELD dictionary (dictionaries and fields).
    let mut gone: HashSet<Handle> = HashSet::new();
    let mut todo = vec![top];
    while let Some(h) = todo.pop() {
        if !gone.insert(h) || gone.len() > 4 * MAX_NODES {
            continue;
        }
        // Only the entries of a dictionary and the children of a field belong to the tree.
        if let Some(o) = f.objects.iter().find(|o| o.handle == h) {
            match o.kind.as_str() {
                "DICTIONARY" => todo.extend(dictionary_entries(o).into_iter().map(|(_, h)| h)),
                "FIELD" => todo.extend(parse_object(o).map(|p| p.children).unwrap_or_default()),
                _ => {}
            }
        }
    }
    f.objects.retain(|o| !gone.contains(&o.handle) || !matches!(o.kind.as_str(), "DICTIONARY" | "FIELD"));
    if let Some(o) = f.objects.iter_mut().find(|o| o.handle == xdict) {
        // The entry's two groups: key (3) and object (360).
        let at = o.tags.iter().position(|t| t.code == 3 && t.value.eq_ignore_ascii_case("ACAD_FIELD"));
        if let Some(i) = at {
            o.tags.drain(i..(i + 2).min(o.tags.len()));
        }
        if !keep_empty && !o.tags.iter().any(|t| t.code == 3) {
            f.objects.retain(|o| o.handle != xdict);
            if let Some(x) = f.entities.get_mut(&handle) {
                x.xdict = None;
                if x.is_empty() {
                    f.entities.remove(&handle);
                }
            }
        }
    }
}

/// The version a drawing without a kept version is read as when it has FIELD objects (AutoCAD
/// 2010): read as R2000, acadrust drops a FIELD's flags, cached value and format.
pub(crate) const OBJECT_VERSION: &str = "AC1024";

/// The version the DWG bridge reads a drawing as for a `dwg` save, if not the bridge's R2000: the
/// kept version (the objects CADCraft keeps are still in its groups, and acadrust reads some of
/// them by version), or [`OBJECT_VERSION`] for a drawing without one (or with one acadrust does
/// not know) that gets FIELD objects. [`plan`] writes the FIELD objects in this version's groups.
pub(crate) fn bridge_version(d: &Drawing, dwg: Version) -> Option<&str> {
    let fields = dwg >= Version::R2004 && writes_fields(d);
    match d.foreign.version.as_deref() {
        Some(v) if !fields || Version::for_acadver(v).is_some() => Some(v),
        _ => fields.then_some(OBJECT_VERSION),
    }
}

/// Whether FIELD objects read as `version` are in the groups before AutoCAD 2007: the format in
/// group 4, values without flags, unit, format and text.
fn legacy(version: Version) -> bool {
    version < Version::R2007
}

/// A value in a FIELD object: a data entry's or the field's own. Only the groups around the data
/// depend on the version, the data has the same groups in all.
struct ValueGroups {
    /// The data type (90) and the data.
    kind: String,
    data: Vec<RawTag>,
    /// The format (300, from AutoCAD 2007 on).
    format: Option<String>,
}

/// The value at `tags[*i]`, in the groups of either version; `i` goes past it.
fn read_value(tags: &[RawTag], i: &mut usize) -> Option<ValueGroups> {
    if tags.get(*i)?.code == 93 {
        *i += 1;
    }
    let kind = tags.get(*i).filter(|t| t.code == 90)?.value.trim().to_string();
    *i += 1;
    let mut v = ValueGroups { kind, data: Vec::new(), format: None };
    // The data ends at the unit, or before AutoCAD 2007 at the next key or the field's text.
    while let Some(t) = tags.get(*i).filter(|t| !matches!(t.code, 6 | 7 | 94 | 300..=304)) {
        v.data.push(t.clone());
        *i += 1;
    }
    while let Some(t) = tags.get(*i).filter(|t| matches!(t.code, 94 | 300 | 302..=304)) {
        *i += 1;
        match t.code {
            300 => v.format = Some(t.value.clone()),
            304 => break,
            _ => {}
        }
    }
    Some(v)
}

/// A value in the groups of a version before AutoCAD 2007 (`legacy`) or after; `flags` and `shown`
/// (the value as text) are for the latter.
fn write_value(out: &mut Vec<RawTag>, v: ValueGroups, legacy: bool, flags: &str, shown: &str) {
    let none = v.kind == "0" || v.data.is_empty();
    match (legacy, none) {
        (true, true) => out.extend([rt(90, "0"), rt(91, "0")]),
        (false, true) => out.extend([rt(93, "3"), rt(90, "0")]),
        (_, false) => {
            if !legacy {
                out.push(rt(93, flags));
            }
            out.push(rt(90, v.kind));
            out.extend(v.data);
        }
    }
    if !legacy {
        out.extend([rt(94, "0"), rt(300, v.format.unwrap_or_default()), rt(302, shown), rt(304, "ACVALUE_END")]);
    }
}

/// The groups of a kept FIELD object as a version before AutoCAD 2007 (`legacy`) has them, or as
/// one from then on: the format moves between group 4 and the field's value, the rest of the field
/// stays, whatever its kind. `None`: not the groups of a FIELD.
fn regroup(tags: &[RawTag], legacy: bool) -> Option<Vec<RawTag>> {
    let start = tags.iter().position(|t| t.code == 100 && t.value.trim() == "AcDbField")?;
    let state = start + tags.get(start..)?.iter().position(|t| t.code == 91)?;
    let count = state + tags.get(state..)?.iter().position(|t| t.code == 93)?;
    let head = tags.get(..state)?;
    let mut i = count + 1;
    let mut entries = Vec::new();
    while let Some(key) = tags.get(i).filter(|t| t.code == 6) {
        i += 1;
        entries.push((key.clone(), read_value(tags, &mut i)?));
    }
    let key = tags.get(i).filter(|t| t.code == 7)?.clone();
    i += 1;
    let mut own = read_value(tags, &mut i)?;
    let tail = tags.get(i..)?;
    let format = head.iter().find(|t| t.code == 4).map(|t| t.value.clone()).or_else(|| own.format.take()).unwrap_or_default();

    let mut out: Vec<RawTag> = head.iter().filter(|t| t.code != 4).cloned().collect();
    if legacy {
        out.push(rt(4, format.as_str()));
    }
    out.extend_from_slice(tags.get(state..=count)?);
    for (key, v) in entries {
        out.push(key);
        write_value(&mut out, v, legacy, "2", "");
    }
    out.push(key);
    own.format = Some(format);
    let shown = tail.first().filter(|t| t.code == 301).map_or("", |t| t.value.as_str());
    write_value(&mut out, own, legacy, "4", shown);
    out.extend_from_slice(tail);
    Some(out)
}

/// Whether saving the drawing (as 2004 or later) writes FIELD objects for its texts.
pub(crate) fn writes_fields(d: &Drawing) -> bool {
    every_entity(d).any(|e| matches!(&e.kind, EntityKind::MText(t) if tree(&t.contents).is_some()))
}

/// The file's field objects for the drawing's MTEXTs, in the groups of `version` (the version
/// the file is read as). `target`: the version the file ends up in. FIELD objects exist from
/// AutoCAD 2004 on: in an older file only a text that was read with field objects gets them (and
/// so goes out as shown, as it was read), and any other keeps its field codes.
pub(crate) fn plan(d: &Drawing, version: Version, target: Version) -> Plan {
    let mut plan = Plan::default();
    // The objects read are in the groups of the version they were read from.
    let other_groups = d.foreign.version.as_deref().and_then(Version::for_acadver).is_some_and(|kept| legacy(kept) != legacy(version))
        && d.foreign.objects.iter().any(|o| o.kind == "FIELD");
    let mut make: Vec<(Handle, String, Vec<Node>)> = Vec::new();
    let mut drop: Vec<Handle> = Vec::new();
    for e in every_entity(d) {
        let EntityKind::MText(t) = &e.kind else { continue };
        let old = d.foreign.fields.get(&e.handle);
        if old.is_none() && target < Version::R2004 {
            continue;
        }
        match tree(&t.contents) {
            Some((template, nodes)) => {
                plan.fields.insert(e.handle);
                // The objects read with this very text are written back.
                if old != Some(&t.contents) {
                    make.push((e.handle, template, nodes));
                }
            }
            None if old.is_some() => drop.push(e.handle),
            None => {}
        }
    }
    if make.is_empty() && drop.is_empty() && !other_groups {
        return plan;
    }
    let mut f = (*d.foreign).clone();
    if other_groups {
        for o in f.objects.iter_mut().filter(|o| o.kind == "FIELD") {
            if let Some(tags) = regroup(&o.tags, legacy(version)) {
                o.tags = tags;
            }
        }
    }
    for h in &drop {
        f.fields.remove(h);
        drop_objects(&mut f, *h, false);
    }
    // Handles in the file's own space for the objects made (the writer renumbers them).
    let top = f
        .objects
        .iter()
        .map(|o| o.handle.0)
        .chain(f.entities.keys().map(|h| h.0))
        .chain(f.targets.keys().map(|h| h.0))
        .chain(every_entity(d).map(|e| e.handle.0))
        .chain(std::iter::once(d.handseed))
        .max()
        .unwrap_or(0);
    let mut ids = Alloc(top);
    for (h, template, nodes) in make {
        drop_objects(&mut f, h, true);
        let xdict = match f.entities.get(&h).and_then(|x| x.xdict) {
            Some(x) if f.objects.iter().any(|o| o.handle == x) => x,
            _ => {
                let x = ids.next();
                f.objects.push(ForeignObject {
                    handle: x,
                    kind: "DICTIONARY".into(),
                    tags: vec![rt(5, x.hex()), rt(330, h.hex()), rt(100, "AcDbDictionary"), rt(280, "1"), rt(281, "1")],
                });
                f.entities.entry(h).or_default().xdict = Some(x);
                x
            }
        };
        let objects = text_objects(&template, &nodes, xdict, legacy(version), &mut ids);
        if let (Some(top), Some(o)) = (objects.first(), f.objects.iter_mut().find(|o| o.handle == xdict)) {
            o.tags.extend([rt(3, "ACAD_FIELD"), rt(360, top.handle.hex())]);
        }
        f.objects.extend(objects);
    }
    ensure_list(&mut f, &mut ids);
    plan.foreign = Some(f);
    plan
}

/// The FIELDLIST object and the classes of FIELD and FIELDLIST, when the foreign data has FIELD
/// objects (and none of them when it has not).
fn ensure_list(f: &mut Foreign, ids: &mut Alloc) {
    let any = f.objects.iter().any(|o| o.kind == "FIELD");
    let list = f.objects.iter().position(|o| o.kind == "FIELDLIST");
    match (any, list) {
        (false, Some(i)) => {
            let h = f.objects.remove(i).handle;
            f.dictionary.retain(|(_, d)| *d != h);
        }
        (true, None) => {
            let nod = f.targets.iter().find(|(_, k)| k.0 == "NOD" && k.1.is_empty()).map(|(h, _)| *h).unwrap_or_else(|| {
                let h = ids.next();
                f.targets.insert(h, ("NOD".into(), String::new()));
                h
            });
            let h = ids.next();
            let tags = vec![
                rt(5, h.hex()),
                rt(102, "{ACAD_REACTORS"),
                rt(330, nod.hex()),
                rt(102, "}"),
                rt(330, nod.hex()),
                rt(100, "AcDbIdSet"),
                rt(90, "0"),
                rt(100, "AcDbFieldList"),
            ];
            f.objects.push(ForeignObject { handle: h, kind: "FIELDLIST".into(), tags });
            f.dictionary.push(("ACAD_FIELDLIST".into(), h));
        }
        _ => {}
    }
    for (name, dxf) in [("FIELD", "AcDbField"), ("FIELDLIST", "AcDbFieldList")] {
        let present = f.classes.iter().any(|c| c.iter().any(|t| t.code == 1 && t.value.eq_ignore_ascii_case(name)));
        if any && !present {
            f.classes.push(vec![rt(1, name), rt(2, dxf), rt(3, "ObjectDBX Classes"), rt(90, "1152"), rt(91, "0"), rt(280, "0"), rt(281, "0")]);
        }
    }
}

/// Make the written FIELDLIST list exactly the FIELD objects written. `planned` says whether this
/// file's fields went through [`plan`]: a FIELDLIST kept from foreign data in a drawing whose
/// fields were not planned stays as it is, while a field-managed file gets no FIELDLIST without
/// FIELD objects.
pub(crate) fn fix_list(tags: &mut Vec<Tag>, planned: bool) {
    let fields: Vec<String> = tags
        .iter()
        .enumerate()
        .filter(|(_, t)| t.code == 0 && t.str() == "FIELD")
        .filter_map(|(i, _)| tags.get(i + 1..)?.iter().take_while(|t| t.code != 0).find(|t| t.code == 5).map(|t| t.str()))
        .collect();
    if fields.is_empty() {
        if planned {
            drop_list(tags);
        }
        return;
    }
    let mut i = 0;
    while i < tags.len() {
        if !tags.get(i).is_some_and(|t| t.code == 0 && t.str() == "FIELDLIST") {
            i += 1;
            continue;
        }
        let end = tags.get(i + 1..).and_then(|r| r.iter().position(|t| t.code == 0)).map_or(tags.len(), |p| i + 1 + p);
        let body = tags.get(i + 1..end).unwrap_or(&[]);
        let set = body.iter().position(|t| t.code == 100 && t.str() == "AcDbIdSet");
        let tail = body.iter().position(|t| t.code == 100 && t.str() == "AcDbFieldList");
        if let (Some(set), Some(tail)) = (set, tail)
            && set < tail
        {
            let mut list = vec![Tag::i(90, i64::try_from(fields.len()).unwrap_or(0))];
            list.extend(fields.iter().map(|h| Tag::s(330, h.clone())));
            let (from, to) = (i + 1 + set + 1, i + 1 + tail);
            let n = list.len();
            tags.splice(from..to, list);
            i = end - (to - from) + n;
        } else {
            i = end;
        }
    }
}

/// No FIELD object is written: no FIELDLIST either, and no entry for it in the named object
/// dictionary.
fn drop_list(tags: &mut Vec<Tag>) {
    let mut i = 0;
    while i < tags.len() {
        match tags.get(i) {
            Some(t) if t.code == 0 && t.str() == "FIELDLIST" => {
                let end = tags.get(i + 1..).and_then(|r| r.iter().position(|t| t.code == 0)).map_or(tags.len(), |p| i + 1 + p);
                tags.drain(i..end);
            }
            Some(t) if t.code == 3 && t.str().eq_ignore_ascii_case("ACAD_FIELDLIST") && tags.get(i + 1).is_some_and(|n| n.code == 350) => {
                tags.drain(i..i + 2);
            }
            _ => i += 1,
        }
    }
}
