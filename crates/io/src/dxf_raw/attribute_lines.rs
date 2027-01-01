//! Multiline attributes as a DXF before 2018 holds them (#4173).
//!
//! Only a 2018 file has a multiline attribute as one ATTRIB or ATTDEF with its MTEXT embedded
//! (`101 Embedded Object`). An older one has an ordinary attribute for each line, tagged
//! `<TAG>_001`, `<TAG>_002` and so on. The first line's extension dictionary holds an `ACAD_MLATT`
//! XRECORD with the rest: the attribute's kind, its Lock position, the handles of the other lines
//! (340), its alignment point, its tag, and after the text `Embedded Object` the MTEXT's groups.
//! Groups: DXF Reference, ATTRIB and ATTDEF ("Xrecord"). An `ACAD_XREC_ROUNDTRIP` XRECORD beside
//! it repeats the text height; another program may keep groups of its own there.
//!
//! Both passes work on a whole file's groups, so the reader and the writer know the 2018 form
//! only: [`join`] makes the lines one attribute before a file is read, [`split_into_lines`] makes
//! them again when a file of 2007 to 2013 is written.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use cadcraft_doc::{Drawing, MText, mtext_literal};
use cadcraft_geom::{Mat4, Vec3};
use craft_dxf::mtext::unescape_codes;
use craft_dxf::{Tag, Version};

use super::{Fresh, Recs, entries, head, norm, seed, seed_index, split, up};
use crate::dxf_read::{embedded_mtext, mtext_dxf};

const RECORD: &str = "ACAD_MLATT";
const SHARED: &str = "ACAD_XREC_ROUNDTRIP";
const HEIGHT: &str = "ACAD_MATT_HEIGHT";
const EMBEDDED: &str = "Embedded Object";
const XDICT: &str = "{ACAD_XDICTIONARY";

/// The most lines written for one attribute; the last one takes the text of any after it, and the
/// record holds the text as it is. The record counts the lines in a 16-bit group.
const MAX_LINES: usize = 1000;

/// Stands for the separator of a stacked fraction where two texts are compared.
const STACKED: char = '\u{E000}';

/// What replaces a record, by the index of its `0` group; nothing drops it.
type Changes = HashMap<usize, Vec<Tag>>;

fn is(t: &Tag, code: i32, text: &str) -> bool {
    t.code == code && t.str_ref().is_some_and(|s| s.trim().eq_ignore_ascii_case(text))
}

/// Where a record's extended data starts.
fn xdata_at(body: &[Tag]) -> usize {
    body.iter().position(|t| t.code >= 1000).unwrap_or(body.len())
}

/// Whether another program keeps something with a record: extended data, or a group of its own
/// (`102 {ACME`, or an extension dictionary, which an attribute has for more) before the record's.
fn has_application_data(body: &[Tag]) -> bool {
    has_groups_but(body, &["{ACAD_REACTORS"])
}

/// The same, with the groups `known` left out.
fn has_groups_but(body: &[Tag], known: &[&str]) -> bool {
    let other = |t: &Tag| t.code == 102 && t.str_ref().is_some_and(|s| s.trim().starts_with('{')) && !known.iter().any(|k| is(t, 102, k));
    xdata_at(body) < body.len() || body.iter().take_while(|t| t.code != 100).any(other)
}

/// The groups of an XRECORD's data in its record.
fn data_of(body: &[Tag]) -> Option<Range<usize>> {
    let end = xdata_at(body);
    let start = body.get(..end)?.iter().position(|t| is(t, 100, "AcDbXrecord"))? + 1;
    Some(start..end)
}

fn rebuilt(tags: Vec<Tag>, mut changes: Changes) -> Vec<Tag> {
    let mut out = Vec::with_capacity(tags.len());
    let mut replaced = false;
    for (i, t) in tags.into_iter().enumerate() {
        if t.code == 0 {
            let change = changes.remove(&i);
            replaced = change.is_some();
            out.extend(change.into_iter().flatten());
        }
        if !replaced {
            out.push(t);
        }
    }
    out
}

/// A handle that names an object: `0` names none.
fn named(handle: Option<String>) -> Option<String> {
    handle.filter(|h| h != "0")
}

/// The records both passes look up, as indices into the file's records.
#[derive(Default)]
struct Found {
    /// Each ATTRIB and ATTDEF, with what the lines of one attribute share: whether it is a
    /// definition, and the reference (for an ATTRIB) or the block (for an ATTDEF) it is in.
    attributes: Vec<(usize, (bool, usize))>,
    /// The dictionaries and the XRECORDs, by handle.
    dictionaries: HashMap<String, usize>,
    xrecords: HashMap<String, usize>,
    /// How often each object is named in the file (see [`pointers`]). What is named twice is no
    /// attribute's own.
    names: HashMap<String, usize>,
    /// The end of the OBJECTS section.
    objects_end: Option<usize>,
}

impl Found {
    fn new(recs: &Recs) -> Self {
        let mut found = Found::default();
        let mut section = String::new();
        let (mut reference, mut block) = (0, 0);
        for (i, (kind, _, body)) in recs.iter().enumerate() {
            for h in pointers(kind, body) {
                *found.names.entry(h).or_default() += 1;
            }
            if *kind != "ATTRIB" {
                reference = i;
            }
            match *kind {
                "SECTION" => {
                    section = body.iter().find(|t| t.code == 2).map(|t| up(&t.str())).unwrap_or_default();
                    block = i;
                }
                "BLOCK" => block = i,
                "ENDSEC" if section == "OBJECTS" => found.objects_end = Some(i),
                "ATTRIB" if matches!(section.as_str(), "ENTITIES" | "BLOCKS") => found.attributes.push((i, (false, reference))),
                "ATTDEF" if matches!(section.as_str(), "ENTITIES" | "BLOCKS") => found.attributes.push((i, (true, block))),
                "DICTIONARY" | "XRECORD" if section == "OBJECTS" => {
                    if let Some(h) = named(head(body).handle) {
                        let map = if *kind == "XRECORD" { &mut found.xrecords } else { &mut found.dictionaries };
                        map.entry(h).or_insert(i);
                    }
                }
                _ => {}
            }
        }
        found
    }

    fn named_once(&self, handle: &str) -> bool {
        self.names.get(handle) == Some(&1)
    }

    /// The extension dictionary of the attribute with the groups `body`, when it is its alone.
    fn dictionary(&self, recs: &Recs, body: &[Tag]) -> Option<usize> {
        let h = head(body);
        let at = *self.dictionaries.get(h.xdict.as_ref().filter(|x| self.named_once(x))?)?;
        let owner = head(recs.get(at)?.2).owner;
        (owner.is_none() || owner == h.handle).then_some(at)
    }

    /// Whether something else is about the line `body` itself: another object names it, or it has
    /// extended data, or there is something in its extension dictionary, or in one it shares (its
    /// annotation scales, or what another program keeps with it).
    fn has_data(&self, recs: &Recs, body: &[Tag]) -> bool {
        let h = head(body);
        if has_groups_but(body, &["{ACAD_REACTORS", XDICT]) || h.handle.is_some_and(|h| self.names.contains_key(&h)) {
            return true;
        }
        if h.xdict.is_none_or(|x| !self.dictionaries.contains_key(&x)) {
            return false;
        }
        let own = self.dictionary(recs, body).and_then(|d| recs.get(d));
        own.is_none_or(|(_, _, groups)| has_application_data(groups) || groups.iter().any(|t| matches!(t.code, 350 | 360)))
    }

    /// The attribute at `at` as the first line of a multiline one, when it is.
    fn first<'a>(&self, recs: &Recs<'a>, at: usize, place: (bool, usize)) -> Option<First<'a>> {
        let own = recs.get(at)?.2;
        let dictionary = self.dictionary(recs, own).filter(|_| own.iter().all(|t| t.code != 101))?;
        // Another program's data is no entry: a dictionary with that alone would not stay.
        let keys = entries(recs.get(dictionary).map(|r| r.2).filter(|d| !has_application_data(d))?);
        let (_, record) = keys.iter().find(|(k, h)| up(k) == RECORD && self.named_once(h))?;
        let record = *self.xrecords.get(record)?;
        let stored = Stored::read(recs.get(record).map(|r| r.2).filter(|r| !has_application_data(r))?)?;
        Some(First { at, place, dictionary, keys, record, stored, others: Vec::new() })
    }
}

/// The tag of an attribute, in upper case.
fn tag_of(body: &[Tag]) -> Option<String> {
    body.iter().find(|t| t.code == 2).map(|t| up(&t.str()))
}

/// Whether `line` is the tag of a line of the attribute `tag`: `<tag>_001` and so on.
fn numbered(line: &str, tag: &str) -> bool {
    let number = line.strip_prefix(&up(tag)).and_then(|rest| rest.strip_prefix('_'));
    number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The handles a record names, without its owner, its reactors and, for an `ACAD_MLATT` record,
/// the other lines. A block's draw order names all it sorts, and does without one.
fn pointers(kind: &str, body: &[Tag]) -> Vec<String> {
    let mut out = Vec::new();
    if kind == "SORTENTSTABLE" || (kind == "XRECORD" && Stored::read(body).is_some()) {
        return out;
    }
    // The owner is before the record's own groups, and in none of an application.
    let (mut data, mut group, mut reactors) = (false, false, false);
    for t in body {
        match t.code {
            100 => data = true,
            102 => {
                group = t.str_ref().is_some_and(|s| s.trim().starts_with('{'));
                reactors = is(t, 102, "{ACAD_REACTORS");
            }
            330 if reactors || !(data || group) => {}
            320..=369 | 390..=399 | 480 | 481 | 1005 => out.extend(t.str_ref().map(norm)),
            _ => {}
        }
    }
    out
}

/// The first line of a multiline attribute, and what goes with it.
struct First<'a> {
    at: usize,
    place: (bool, usize),
    dictionary: usize,
    /// The entries of its extension dictionary.
    keys: Vec<(String, String)>,
    record: usize,
    stored: Stored<'a>,
    /// The other lines the record names, `None` for one that is missing.
    others: Vec<Option<usize>>,
}

/// An attribute that can be a further line of another one.
struct Line {
    at: usize,
    place: (bool, usize),
    tag: String,
}

impl Line {
    /// Whether this is a line of the attribute `tag` in `place`.
    fn is_of(&self, tag: &str, place: (bool, usize)) -> bool {
        self.place == place && numbered(&self.tag, tag)
    }
}

/// The lines of each multiline attribute as one attribute with its MTEXT embedded, as a 2018 file
/// has it. A line whose record cannot be read stays the attribute it is.
pub(crate) fn join(tags: Vec<Tag>) -> Vec<Tag> {
    if !tags.iter().any(|t| is(t, 3, RECORD)) {
        return tags;
    }
    let changes = joined(&tags);
    rebuilt(tags, changes)
}

/// The multiline attributes of a file. One that names a line another one names too is left out.
fn firsts<'a>(recs: &Recs<'a>, found: &Found) -> Vec<First<'a>> {
    let mut lines: HashMap<String, Line> = HashMap::new();
    let mut firsts = Vec::new();
    for &(at, place) in &found.attributes {
        if let Some(first) = found.first(recs, at, place) {
            firsts.push(first);
            continue;
        }
        let body = recs.get(at).map_or(&[][..], |r| r.2);
        if let Some(handle) = named(head(body).handle) {
            let tag = tag_of(body).unwrap_or_default();
            lines.entry(handle).or_insert(Line { at, place, tag });
        }
    }
    let mut claims: HashMap<usize, usize> = HashMap::new();
    for First { place, stored, others, .. } in &mut firsts {
        others.extend(stored.lines.iter().map(|h| lines.get(h).filter(|l| l.is_of(&stored.tag, *place)).map(|l| l.at)));
        for line in others.iter().flatten() {
            *claims.entry(*line).or_default() += 1;
        }
    }
    firsts.retain(|f| f.others.iter().flatten().all(|l| claims.get(l) == Some(&1)));
    // A tag given since, by a program that knows nothing of the record, is not to be undone.
    firsts.retain(|f| {
        let tag = recs.get(f.at).and_then(|r| tag_of(r.2));
        tag.is_none_or(|t| t == up(&f.stored.tag) || numbered(&t, &f.stored.tag))
    });
    firsts
}

fn joined(tags: &[Tag]) -> Changes {
    let recs = split(tags);
    let found = Found::new(&recs);
    let body = |i: usize| recs.get(i).map_or(&[][..], |r| r.2);
    let mut changes = Changes::new();
    let mut whole = Vec::new();
    for first in firsts(&recs, &found) {
        let (at, others) = (first.at, &first.others);
        // What one attribute has no place for stays with the lines.
        let own = properties(body(at));
        if others.iter().flatten().any(|&l| found.has_data(&recs, body(l)) || properties(body(l)) != own) {
            continue;
        }
        let lines: Vec<Option<&[Tag]>> = std::iter::once(Some(at)).chain(others.iter().copied()).map(|l| l.map(body)).collect();
        if let Some(text) = first.stored.text(&lines) {
            whole.push((first, text));
        }
    }
    let apart = apart(&recs, &found, &whole.iter().map(|(f, _)| ((f.place, up(&f.stored.tag)), f.at)).collect());
    for (First { at, place, dictionary, keys, record, stored, others }, text) in whole {
        if block_of(&recs, place).is_some_and(|b| apart.contains(&(b, up(&stored.tag)))) {
            continue;
        }
        let kept = without_record(&recs, &found, dictionary, &keys, &mut changes);
        changes.insert(record_start(&recs, record), Vec::new());
        changes.insert(record_start(&recs, at), stored.attribute(body(at), place.0, text, kept));
        for line in others.into_iter().flatten() {
            changes.insert(record_start(&recs, line), Vec::new());
            // Its extension dictionary goes with it.
            if let Some(d) = found.dictionary(&recs, body(line)) {
                changes.insert(record_start(&recs, d), Vec::new());
            }
        }
    }
    changes
}

/// The block an attribute in `place` is of: the one its definition is in, or its reference names.
fn block_of(recs: &Recs, (_, holder): (bool, usize)) -> Option<String> {
    let (kind, _, body) = recs.get(holder)?;
    if matches!(*kind, "BLOCK" | "INSERT") { tag_of(body) } else { None }
}

/// The blocks and tags of attributes that stay lines in the definition or in a reference: that have
/// lines there and are not in `joined` (with their first line), or whose tag another attribute has.
/// ATTSYNC finds a reference's values by the tags of the definition, so the two are lines or one
/// attribute together, and no two have one tag.
fn apart(recs: &Recs, found: &Found, joined: &HashMap<((bool, usize), String), usize>) -> HashSet<(String, String)> {
    let mut out = HashSet::new();
    let tags: HashSet<&str> = joined.keys().map(|(_, tag)| tag.as_str()).collect();
    for &(at, place) in &found.attributes {
        let tag = recs.get(at).and_then(|r| tag_of(r.2)).unwrap_or_default();
        if tags.contains(tag.as_str())
            && joined.get(&(place, tag.clone())) != Some(&at)
            && let Some(block) = block_of(recs, place)
        {
            out.insert((block, tag.clone()));
        }
        if let Some((whole, number)) = tag.rsplit_once('_')
            // The lines are numbered with three digits: `ROOM_2` is an attribute of its own.
            && number.len() >= 3
            && number.bytes().all(|b| b.is_ascii_digit())
            && !joined.contains_key(&(place, whole.to_string()))
            && let Some(block) = block_of(recs, place)
        {
            out.insert((block, whole.to_string()));
        }
    }
    out
}

fn record_start(recs: &Recs, i: usize) -> usize {
    recs.get(i).map_or(usize::MAX, |r| r.1)
}

/// Takes the attribute's records out of its extension dictionary (`keys`). Whether anything is
/// left there; when nothing is, the dictionary goes too.
fn without_record(recs: &Recs, found: &Found, dictionary: usize, keys: &[(String, String)], changes: &mut Changes) -> bool {
    let body = |i: usize| recs.get(i).map_or(&[][..], |r| r.2);
    let mut gone = vec![RECORD];
    if let Some(&shared) = keys.iter().find(|(k, h)| up(k) == SHARED && found.named_once(h)).and_then(|(_, h)| found.xrecords.get(h))
        && let Some(rest) = without_height(body(shared))
    {
        // Only the cloning flag left: the record was for this alone.
        let flag_only = data_of(&rest).and_then(|r| rest.get(r)).is_some_and(|data| data.iter().all(|t| t.code == 280));
        let empty = flag_only && !has_application_data(&rest);
        let mut record = Vec::new();
        if empty {
            gone.push(SHARED);
        } else {
            record.push(Tag::s(0, "XRECORD"));
            record.extend(rest);
        }
        changes.insert(record_start(recs, shared), record);
    }
    let own = body(dictionary);
    let kept = keys.iter().any(|(k, _)| !gone.contains(&up(k).as_str()));
    let mut record = Vec::new();
    if kept {
        record.push(Tag::s(0, "DICTIONARY"));
        let mut skip = false;
        for t in own {
            match t.code {
                3 => skip = gone.iter().any(|k| is(t, 3, k)),
                350 | 360 => {}
                _ => skip = false,
            }
            if !skip {
                record.push(t.clone());
            }
        }
    }
    changes.insert(record_start(recs, dictionary), record);
    kept
}

/// An `ACAD_XREC_ROUNDTRIP` record's groups without the text height; `None` when it has none.
fn without_height(body: &[Tag]) -> Option<Vec<Tag>> {
    let at = body.iter().position(|t| is(t, 102, HEIGHT))?;
    let end = if body.get(at + 1).is_some_and(|t| t.code == 140) { at + 2 } else { at + 1 };
    Some(body.iter().take(at).chain(body.iter().skip(end)).cloned().collect())
}

/// An `ACAD_XREC_ROUNDTRIP` record with the groups `height`, in place of any it has.
fn with_height(body: &[Tag], height: &[Tag]) -> Vec<Tag> {
    let own = without_height(body).unwrap_or_else(|| body.to_vec());
    let (data, xdata) = own.split_at(xdata_at(&own));
    let mut out = vec![Tag::s(0, "XRECORD")];
    out.extend(data.iter().chain(height).chain(xdata).cloned());
    out
}

/// The layer, the colour and the other properties a line has as an object, where it names them,
/// and its attribute flags (hidden, constant).
fn properties(body: &[Tag]) -> Vec<(i32, String)> {
    let mut group = false;
    let mut out = Vec::new();
    for t in body.iter().take_while(|t| !is(t, 100, "AcDbText")) {
        if t.code == 102 {
            group = t.str().trim().starts_with('{');
        }
        let unset = match t.code {
            _ if group => continue,
            6 => "BYLAYER",
            8 | 60 | 440 => "0",
            48 => "1",
            62 => "256",
            370 => "-1",
            390 | 420 | 430 => "",
            _ => continue,
        };
        let value = up(&t.str());
        if value != unset {
            out.push((t.code, value));
        }
    }
    let class = body.iter().skip_while(|t| !(t.code == 100 && up(&t.str()).starts_with("ACDBATTRIBUTE")));
    let flags = class.take_while(|t| t.code < 1000).find(|t| t.code == 70).map_or(0, Tag::i64);
    if flags != 0 {
        out.push((70, flags.to_string()));
    }
    out.sort();
    out
}

/// Whether the lines have the same width, slant and direction of their characters. Codes in the
/// text can give each line its own width and slant.
fn same_shape(lines: &[&[Tag]], contents: &str) -> bool {
    let coded = |code: char| {
        let mut chars = contents.chars();
        std::iter::from_fn(|| chars.find(|c| *c == '\\').and_then(|_| chars.next())).any(|c| c == code)
    };
    [(41, 1.0, coded('W')), (51, 0.0, coded('Q')), (71, 0.0, false)].into_iter().all(|(code, default, coded)| {
        let mut own = lines.iter().map(|l| {
            let text = l.iter().skip_while(|t| !is(t, 100, "AcDbText")).skip(1).take_while(|t| t.code != 100);
            text.into_iter().find(|t| t.code == code).map_or(default, Tag::f64)
        });
        let first = own.next().unwrap_or(default);
        coded || own.all(|v| (v - first).abs() <= 1e-6)
    })
}

/// The characters of the MTEXT `contents` that are drawn, as [`paragraphs`] has them, each with its
/// height: `base`, or the one the codes set. `None` when no code sets one.
fn sized(contents: &str, base: f64) -> Option<Vec<(char, f64)>> {
    let (mut now, mut outer, mut out) = (base, Vec::new(), Vec::new());
    let (mut run, mut coded) = (String::new(), false);
    let mut chars = contents.chars();
    loop {
        let c = chars.next();
        let next = if c == Some('\\') { chars.next() } else { None };
        if matches!((c, next), (Some('\\'), n) if n != Some('H')) || !matches!(c, None | Some('{' | '}' | '\\')) {
            run.extend(c.into_iter().chain(next));
            continue;
        }
        out.extend(paragraphs(&std::mem::take(&mut run)).iter().flat_map(|p| shown(p)).map(|c| (c, now)));
        match c {
            None => return coded.then_some(out),
            Some('{') => outer.push(now),
            Some('}') => now = outer.pop().unwrap_or(now),
            _ => {
                coded = true;
                let value: String = chars.by_ref().take_while(|c| *c != ';').collect();
                let factor = value.trim().strip_suffix(['x', 'X']);
                if let Ok(v) = factor.unwrap_or(value.trim()).parse::<f64>() {
                    now = if factor.is_some() { now * v } else { v };
                }
            }
        }
    }
}

/// The height each of `lines` has in the text `sized`: that of its first character, as a line has
/// one height only; `None` for a blank line. `None` for all when they are not the text's lines.
fn line_heights(lines: &[impl AsRef<str>], sized: Vec<(char, f64)>) -> Option<Vec<Option<f64>>> {
    let mut sized = sized.into_iter();
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let mut height = None;
        for c in shown(line.as_ref()) {
            let mut at = sized.next()?;
            if at.0 == STACKED && !matches!(c, '/' | '#' | '^' | STACKED) {
                at = sized.next()?;
            }
            if at.0 != c && at.0 != STACKED {
                return None;
            }
            height.get_or_insert(at.1);
        }
        out.push(height);
    }
    sized.all(|(c, _)| c == STACKED).then_some(out)
}

/// How many times the height of the text `m` that of its `lines` is, and their text style when it
/// is another one: a program that knows nothing of the record leaves these behind too. `texts` are
/// the lines' own. `None` when one attribute cannot have what the lines have: they differ, and not
/// as the codes in it say, each line at its own place in the text.
fn look(lines: &[&[Tag]], texts: &[&str], m: &MText) -> Option<(f64, Option<String>)> {
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-6 * b.abs();
    let of = |l: &[Tag], c: i32| l.iter().skip_while(|t| !is(t, 100, "AcDbText")).find(|t| t.code == c).cloned();
    let tall: Vec<f64> = lines.iter().map(|l| of(l, 40).map_or(m.height, |t| t.f64())).collect();
    let first = *tall.first()?;
    let scale = if let Some(sized) = sized(&m.contents, m.height) {
        let own = line_heights(texts, sized)?;
        if !tall.iter().zip(own).all(|(h, own)| own.is_none_or(|own| same(*h, own))) {
            return None;
        }
        1.0
    } else if !tall.iter().all(|h| same(*h, first)) {
        return None;
    } else if same(first, m.height) {
        1.0
    } else {
        Some(first / m.height).filter(|s| s.is_finite() && *s > 0.0)?
    };
    let mut styles = lines.iter().map(|l| style_of(l));
    let style = styles.next()?;
    let one = styles.all(|s| s.eq_ignore_ascii_case(&style));
    one.then(|| (scale, Some(style).filter(|s| !s.eq_ignore_ascii_case(m.style.trim()))))
}

/// The text style of a line.
fn style_of(line: &[Tag]) -> String {
    let style = line.iter().skip_while(|t| !is(t, 100, "AcDbText")).find(|t| t.code == 7);
    style.map_or_else(|| "Standard".to_string(), |t| t.str().trim().to_string())
}

/// A line's text as an attribute shows it.
fn line_text(body: &[Tag]) -> String {
    let text = body.iter().find(|t| t.code == 1).map(|t| mtext_dxf::decode_line(&t.str())).unwrap_or_default();
    // As MTEXT's characters written by their code are read.
    unescape_codes(&text).into_owned()
}

/// The characters of a line, with any blank one as a space.
fn spaced(line: &str) -> impl Iterator<Item = char> {
    let chars = cadcraft_fonts::decode_controls(line).into_iter().map(|(c, _, _)| if c.is_whitespace() { ' ' } else { c });
    chars.filter(|c| !c.is_control())
}

/// Those that are drawn.
fn shown(line: &str) -> impl Iterator<Item = char> {
    spaced(line).filter(|c| *c != ' ')
}

/// The paragraphs of the MTEXT `contents`, with [`STACKED`] for the separators in stacked text.
fn paragraphs(contents: &str) -> Vec<String> {
    cadcraft_fonts::plain_mtext(&with_marked_stacks(contents)).split('\n').map(str::to_string).collect()
}

/// Whether the characters `line` are `text`, of [`paragraphs`]. A fraction drawn stacked can have
/// any separator in a line, or none.
fn alike(line: impl Iterator<Item = char>, text: impl Iterator<Item = char>) -> bool {
    let mut line = line.peekable();
    for c in text {
        if c == STACKED {
            line.next_if(|s| matches!(*s, '/' | '#' | '^' | STACKED));
        } else if line.next() != Some(c) {
            return false;
        }
    }
    line.next().is_none()
}

/// Whether `lines` are another text than that of the MTEXT `contents`. It can be broken into lines
/// anywhere, and where a line was wrapped the two have different blanks; a line that is a whole
/// paragraph has the paragraph's.
fn edited(lines: &[impl AsRef<str>], contents: &str) -> bool {
    let text = paragraphs(contents);
    let lines: Vec<&str> = lines.iter().map(|l| l.as_ref()).collect();
    !alike(lines.iter().flat_map(|l| shown(l)), text.iter().flat_map(|p| shown(p)))
        || respaced(text, &lines.into_iter().map(Some).collect::<Vec<_>>(), 0) == Some(true)
}

/// Whether one of `lines` has other blanks than its paragraph of `text`. `None` when they are not
/// the paragraphs, each in its place: of a wrapped text it is not known which part a missing line
/// had. `after` more lines are missing behind `lines`.
fn respaced(text: Vec<String>, lines: &[Option<&str>], after: usize) -> Option<bool> {
    // A blank line may have been left out.
    let filled: Vec<String> = text.iter().filter(|p| shown(p).next().is_some()).cloned().collect();
    let are_lines =
        |text: &Vec<String>| text.len() == lines.len() + after && lines.iter().zip(text).all(|(l, p)| l.is_none_or(|l| alike(shown(l), shown(p))));
    let text = [text, filled].into_iter().find(are_lines)?;
    // How a line has a tab, or the blanks around a fraction, is not known.
    let known = |p: &str| !p.contains(['\t', STACKED]);
    let blanks = |l: &str| spaced(l).collect::<String>().trim_end().to_string();
    Some(lines.iter().zip(&text).any(|(l, p)| l.is_some_and(|l| known(p) && blanks(l) != blanks(p))))
}

/// MTEXT contents with [`STACKED`] for the separators in stacked text (`\S1/2;`).
fn with_marked_stacks(contents: &str) -> String {
    let mut out = String::with_capacity(contents.len());
    let mut chars = contents.chars();
    let mut stacked = false;
    while let Some(c) = chars.next() {
        out.push(if stacked && matches!(c, '/' | '#' | '^') { STACKED } else { c });
        if c == ';' {
            stacked = false;
        } else if c == '\\'
            && let Some(next) = chars.next()
        {
            stacked |= next == 'S';
            out.push(next);
        }
    }
    out
}

/// An `ACAD_MLATT` record.
struct Stored<'a> {
    locked: Option<bool>,
    /// The handles of the other lines the record names; `0` names none.
    lines: Vec<String>,
    /// How many more lines it counts than it names. They follow those it names.
    missing: usize,
    at: Vec<Tag>,
    tag: String,
    mtext: Vec<&'a Tag>,
}

impl<'a> Stored<'a> {
    fn read(body: &'a [Tag]) -> Option<Self> {
        let data = body.get(data_of(body)?)?;
        let mark = data.iter().position(|t| is(t, 1, EMBEDDED) || is(t, 101, EMBEDDED))?;
        let own = data.get(..mark)?;
        let tag = own.iter().find(|t| t.code == 2).map(Tag::str).filter(|t| !t.trim().is_empty())?;
        // The groups MTEXT has; no other may pass for one of the attribute's own.
        let mtext: Vec<&Tag> =
            data.iter().skip(mark + 1).filter(|t| matches!(t.code, 1 | 3 | 7 | 10..=59 | 63 | 71..=79 | 90..=99 | 210..=239 | 420..=449)).collect();
        // Without its place or its height it cannot be drawn: the lines can.
        if ![10, 20, 40].iter().all(|c| mtext.iter().any(|t| t.code == *c)) {
            return None;
        }
        let point = |c: i32| own.iter().find(|t| t.code == c).map(|t| Tag::new(c + 1, t.value.clone()));
        let at = if own.iter().any(|t| t.code == 10) { [10, 20, 30].into_iter().filter_map(point).collect() } else { Vec::new() };
        // A line named twice is still one line. The handle of a line that is missing can be `0`, but
        // so can one that names nothing: the record counts its lines after its Lock position.
        let mut seen = HashSet::new();
        let mut lines: Vec<String> = own.iter().filter(|t| t.code == 340).map(|t| norm(&t.str())).collect();
        lines.retain(|h| h == "0" || seen.insert(h.clone()));
        let mut missing = 0;
        if let Some(count) = own.iter().filter(|t| t.code == 70).nth(2).and_then(|t| usize::try_from(t.i64()).ok()) {
            let mut extra = lines.len().saturating_sub(count);
            lines.retain(|h| {
                let none = extra > 0 && h == "0";
                extra -= usize::from(none);
                !none
            });
            missing = count.min(MAX_LINES).saturating_sub(lines.len());
        }
        Some(Stored { locked: own.iter().filter(|t| t.code == 70).nth(1).map(|t| t.i64() != 0), lines, missing, at, tag, mtext })
    }

    /// The MTEXT's groups with the text, the place, the height and the style of the lines, the first one first, where
    /// these are not the record's: a program that knows nothing of the record (CADCraft was one)
    /// leaves it as it was when a line is edited, so the lines are the newer ones. Whether the
    /// place is theirs comes with it. `None` when one attribute cannot be both, or cannot be known
    /// to be: a line was moved alone, they have no [`look`] in common, all of them are blank, or one is missing (`None`, or
    /// counted and not named) and the others may have been edited. `lines` are the first one and those the record names.
    fn text(&self, lines: &[Option<&[Tag]>]) -> Option<(Vec<Tag>, bool)> {
        let text = |t: &&&Tag| matches!(t.code, 1 | 3);
        let contents: String = self.mtext.iter().filter(text).map(|t| t.str()).collect();
        let contents = mtext_dxf::decode_contents(&contents);
        let texts: Vec<Option<String>> = lines.iter().map(|l| l.map(line_text)).collect();
        let texts: Vec<Option<&str>> = texts.iter().map(Option::as_deref).collect();
        let written: Vec<&str> = texts.iter().flatten().copied().collect();
        let there: Vec<&[Tag]> = lines.iter().flatten().copied().collect();
        let complete = there.len() == lines.len() && self.missing == 0;
        let count = lines.len() + self.missing;
        let empty = cadcraft_fonts::plain_mtext(&contents).trim().is_empty();
        let blank = written.iter().all(|l| l.trim().is_empty());
        if !empty && (blank || (!complete && respaced(paragraphs(&contents), &texts, self.missing) != Some(false))) {
            return None;
        }
        let edited = (complete || empty) && !blank && edited(&written, &contents);
        let mut tags: Vec<Tag> = self.mtext.iter().filter(|t| !(edited && text(t))).map(|t| (*t).clone()).collect();
        if edited {
            tags.push(Tag::s(1, mtext_dxf::encode_contents(&mtext_literal(&written.join("\n")))));
        }
        let first = there.first()?;
        let mut m = embedded_mtext(&tags);
        if !same_shape(&there, &m.contents) {
            return None;
        }
        let (scale, style) = look(&there, &written, &m)?;
        let scaled = scale != 1.0;
        if scaled {
            // The height, the width of the box, the size of the text and the columns.
            tags.iter_mut().filter(|t| matches!(t.code, 40..=43 | 46 | 48 | 49)).for_each(|t| *t = Tag::f(t.code, t.f64() * scale));
        }
        if let Some(style) = style {
            tags.retain(|t| t.code != 7);
            tags.push(Tag::s(7, style));
        }
        m = embedded_mtext(&tags);
        let extent = Extent::new(first, &m, count);
        // The place in the record is not that of the scaled text, however near.
        let moved_to = if scaled { Some(hung(first, &m, &extent).filter(|_| normal(first).is_none())?) } else { moved(first, &m, &extent) };
        if let Some((at, turn)) = moved_to {
            tags.retain(|t| !matches!(t.code, 10 | 11 | 20 | 21 | 30 | 31 | 50));
            let along = [Tag::f(11, turn.cos()), Tag::f(21, turn.sin()), Tag::f(31, 0.0)];
            tags.extend([Tag::f(10, at.x), Tag::f(20, at.y), Tag::f(30, at.z)].into_iter().chain(along));
            (m.insert, m.rotation) = (at, turn);
        }
        // A blank line can be anywhere.
        let along = direction(&tags);
        let away = |l: &[Tag]| normal(l).map_or_else(|| moved(l, &m, &extent).is_some(), |n| !in_plane(l, n, along, &m, &extent));
        let strays = there.iter().zip(&written).enumerate().any(|(i, (l, text))| (i == 0 || !text.trim().is_empty()) && away(l));
        (!strays).then_some((tags, moved_to.is_some()))
    }

    /// The first line's record `own` as the whole attribute, with the groups [`Self::text`] gave.
    fn attribute(&self, own: &[Tag], definition: bool, (mtext, moved): (Vec<Tag>, bool), keep_dictionary: bool) -> Vec<Tag> {
        let (own, xdata) = own.split_at(xdata_at(own));
        let dictionary = if keep_dictionary { None } else { dictionary_group(own) };
        let class = own.iter().position(|t| t.code == 100 && up(&t.str()).starts_with("ACDBATTRIBUTE")).unwrap_or(0);
        let mut out = vec![Tag::s(0, if definition { "ATTDEF" } else { "ATTRIB" })];
        // Its first line can be of another height, which the codes in the text set.
        let height = mtext.iter().find(|t| t.code == 40).cloned();
        let height_at = own.iter().position(|t| is(t, 100, "AcDbText")).and_then(|s| Some(s + own.get(s..)?.iter().position(|t| t.code == 40)?));
        let mut tagged = false;
        let mut locked = self.locked;
        for (i, t) in own.iter().enumerate() {
            if dictionary.as_ref().is_some_and(|d| d.contains(&i)) {
                continue;
            }
            // The groups after the tag have the Lock position (280); before it, 280 is a version.
            match t.code {
                40 if Some(i) == height_at => out.push(height.clone().unwrap_or_else(|| t.clone())),
                2 if i >= class && !tagged => {
                    tagged = true;
                    out.push(Tag::s(2, self.tag.clone()));
                }
                280 if tagged && locked.is_some() => out.push(Tag::i(280, i64::from(locked.take().unwrap_or_default()))),
                _ => out.push(t.clone()),
            }
        }
        if !tagged {
            out.push(Tag::s(2, self.tag.clone()));
        }
        out.extend(locked.map(|l| Tag::i(280, i64::from(l))));
        // A 2018 file has a 72 next, which the reader would take for the justification of a text
        // that names none.
        out.push(Tag::i(71, if definition { 4 } else { 2 }));
        if self.at.is_empty() || moved {
            let from = if own.iter().any(|t| t.code == 11) { 11 } else { 10 };
            out.extend([0, 10, 20].into_iter().filter_map(|c| own.iter().find(|t| t.code == from + c).map(|t| Tag::new(11 + c, t.value.clone()))));
        } else {
            out.extend(self.at.iter().cloned());
        }
        out.push(Tag::s(101, EMBEDDED));
        out.extend(mtext);
        out.extend(xdata.iter().cloned());
        out
    }
}

/// How far a multiline text goes: the height of all its lines, and the farthest one of them can be
/// from its place.
struct Extent {
    all: f64,
    reach: f64,
}

impl Extent {
    /// That of the text `m` of `lines` lines, whose first one is `own`.
    fn new(own: &[Tag], m: &MText, lines: usize) -> Self {
        let widened = own.iter().find(|t| t.code == 41).map(Tag::f64).filter(|w| w.is_finite()).map_or(1.0, |w| w.abs().max(1.0));
        // As it is laid out: with the heights and the indents in its codes, and wrapped.
        let setting = cadcraft_geom::MTextSetting {
            height: m.height,
            advance: 1.0,
            line_spacing: m.line_spacing,
            line_spacing_exact: m.line_spacing_exact,
            width_factor: widened,
            ..Default::default()
        };
        let size = cadcraft_geom::mtext_size(&m.contents, &setting);
        let pitch = m.height * m.line_spacing.max(0.0) * 5.0 / 3.0;
        let all = size.height.max(m.height + pitch * lines.saturating_sub(1) as f64);
        Extent { all, reach: size.width.max(m.width) + size.offset + all }
    }
}

/// The normal of the plane a line is in, when that is not the drawing's own.
fn normal(own: &[Tag]) -> Option<Vec3> {
    let value = |c: i32, or: f64| own.iter().find(|t| t.code == c).map_or(or, Tag::f64);
    let n = Vec3::new(value(210, 0.0), value(220, 0.0), value(230, 1.0));
    (n.x != 0.0 || n.y != 0.0 || n.z <= 0.0).then_some(n)
}

/// A line's own point, and its rotation.
fn place(own: &[Tag]) -> Option<(Vec3, f64)> {
    let value = |c: i32| own.iter().find(|t| t.code == c).map(Tag::f64);
    let at = |c: i32| Some(Vec3::new(value(c)?, value(c + 10)?, value(c + 20).unwrap_or(0.0)));
    let justified = [72, 74].iter().any(|c| value(*c).is_some_and(|j| j != 0.0));
    let point = if justified { at(11).or_else(|| at(10)) } else { at(10) }?;
    Some((point, value(50).unwrap_or(0.0).to_radians()))
}

/// Which way the text of the MTEXT groups `mtext` runs.
fn direction(mtext: &[Tag]) -> Vec3 {
    let vector = |c: i32| {
        let value = |c: i32| mtext.iter().find(|t| t.code == c).map(Tag::f64);
        Some(Vec3::new(value(c)?, value(c + 10)?, value(c + 20).unwrap_or(0.0)))
    };
    let turned = mtext.iter().find(|t| t.code == 50).map_or(0.0, Tag::f64).to_radians();
    vector(11).filter(|v| *v != Vec3::ZERO).unwrap_or_else(|| along(vector(210).unwrap_or(Vec3::Z), turned)).normalized()
}

/// The direction at `turn` in the plane of the normal `n`.
fn along(n: Vec3, turn: f64) -> Vec3 {
    Mat4::ocs(n).apply(Vec3::new(turn.cos(), turn.sin(), 0.0))
}

/// Whether the line `own`, in the plane of the normal `n`, is in the text `m` as the record has it,
/// running the way `text` does. The line's point and rotation are in that plane, the text's are not.
fn in_plane(own: &[Tag], n: Vec3, text: Vec3, m: &MText, extent: &Extent) -> bool {
    let Some((at, turn)) = place(own) else { return false };
    let from = Mat4::ocs(n).apply(at) - m.insert;
    let height = own.iter().find(|t| t.code == 40).map_or(m.height, Tag::f64);
    let level = from.dot(n.normalized()).abs() <= 1e-6 * at.len().max(1.0);
    level && from.len() <= extent.reach + 2.0 * height && along(n, turn).dot(text) > 0.9999
}

/// Where the line `own` puts the multiline text `m`, and its rotation, when that is not where the
/// record has it: a program that knows nothing of the record leaves it behind when it moves or
/// turns the block reference. The line is somewhere in the text it is a line of, so only one
/// farther away than the text reaches was moved.
fn moved(own: &[Tag], m: &MText, extent: &Extent) -> Option<(Vec3, f64)> {
    // In another plane the line's point and the text's are in different coordinates.
    if normal(own).is_some() {
        return None;
    }
    let (line, turn) = place(own)?;
    let height = own.iter().find(|t| t.code == 40).map_or(m.height, Tag::f64);
    let turned = (turn - m.rotation).sin().abs() > 0.01 || (turn - m.rotation).cos() < 0.0;
    if !turned && line.xy().dist(m.insert.xy()) <= extent.reach + 2.0 * height {
        let level = (line.z - m.insert.z).abs() <= 1e-9 * line.z.abs().max(1.0);
        return (!level && line.z.is_finite()).then(|| (Vec3::new(m.insert.x, m.insert.y, line.z), m.rotation));
    }
    hung(own, m, extent)
}

/// The place and the rotation of the text `m` with `own` as its first line.
fn hung(own: &[Tag], m: &MText, extent: &Extent) -> Option<(Vec3, f64)> {
    let (line, turn) = place(own)?;
    let value = |c: i32| own.iter().find(|t| t.code == c).map(Tag::f64);
    let rise = value(74).unwrap_or(0.0);
    let height = value(40).unwrap_or(m.height);
    // From the line's point up to its top, then down to the row the text hangs from.
    let top = if rise == 3.0 {
        0.0
    } else if rise == 2.0 {
        height / 2.0
    } else {
        height
    };
    let hangs = match m.attach {
        1..=3 => 0.0,
        4..=6 => extent.all / 2.0,
        _ => extent.all,
    };
    let up = top - hangs;
    let to = Vec3::new(line.x - turn.sin() * up, line.y + turn.cos() * up, line.z);
    (to.is_finite() && turn.is_finite()).then_some((to, turn))
}

/// The groups that name a record's extension dictionary, with the `102` ones around them.
fn dictionary_group(body: &[Tag]) -> Option<Range<usize>> {
    let start = body.iter().position(|t| is(t, 102, XDICT))?;
    let inside = body.get(start + 1..)?.iter().position(|t| t.code != 360)?;
    let end = start + 1 + inside;
    body.get(end).is_some_and(|t| is(t, 102, "}")).then_some(start..end + 1)
}

/// Writes each multiline attribute of a finished file of 2007 to 2013 as its lines and their
/// record. An older file has the whole text in one line (its writer embeds nothing).
pub(crate) fn split_into_lines(tags: &mut Vec<Tag>, d: &Drawing, version: Version) {
    if !(Version::R2007..Version::R2018).contains(&version) || !tags.iter().any(|t| t.code == 101) {
        return;
    }
    let mut fresh = Fresh::beside_arbitrary(tags);
    let changes = lines_of(tags, d, &mut fresh);
    if changes.is_empty() {
        return;
    }
    *tags = rebuilt(std::mem::take(tags), changes);
    if seed(tags) < fresh.next
        && let Some(t) = seed_index(tags).and_then(|i| tags.get_mut(i))
    {
        *t = Tag::s(5, format!("{:X}", fresh.next));
    }
}

fn lines_of(tags: &[Tag], d: &Drawing, fresh: &mut Fresh) -> Changes {
    let recs = split(tags);
    let found = Found::new(&recs);
    let body = |i: usize| recs.get(i).map_or(&[][..], |r| r.2);
    let mut changes = Changes::new();
    let mut objects = Vec::new();
    // Each dictionary is for the first multiline attribute that names it, whether it takes the record or not.
    let mut asked = HashSet::new();
    // Without an OBJECTS section the records have no place: the attributes stay as they are.
    let Some(end) = found.objects_end else { return changes };
    for &(i, (definition, _)) in &found.attributes {
        let own = body(i);
        let Some(whole) = Whole::read(own) else { continue };
        // A kept extension dictionary takes the record in, unless it is missing or has one that
        // CADCraft cannot read.
        let named = head(own).xdict;
        let kept = named.as_ref().and_then(|x| found.dictionaries.get(x)).copied().filter(|at| asked.insert(*at));
        let kept = kept.map(|at| (at, entries(body(at))));
        let free = |(at, keys): &(usize, Vec<(String, String)>)| {
            !changes.contains_key(&record_start(&recs, *at)) && !keys.iter().any(|(k, _)| up(k) == RECORD)
        };
        if named.is_some() && !kept.as_ref().is_some_and(free) {
            continue;
        }
        let texts = whole.lines(d);
        // [`joined`] takes lines away from their text for moved ones, and their style for a newer
        // one.
        let placed = whole.at_its_text(texts.len());
        let whole = placed.as_deref().and_then(Whole::read).unwrap_or(whole);
        let alike = whole.like_its_text();
        let whole = alike.as_deref().and_then(Whole::read).unwrap_or(whole);
        let heights = whole.heights(&texts);
        let height_of = |n: usize| heights.get(n).copied().unwrap_or(whole.mtext.height);
        // MTEXT lines are 5/3 of the text height apart, times the spacing factor.
        let pitch = whole.mtext.line_spacing * 5.0 / 3.0;
        let mut down = 0.0;
        let kind = if definition { "ATTDEF" } else { "ATTRIB" };
        let mut handles = Vec::new();
        let mut records = Vec::new();
        for (n, text) in texts.iter().enumerate().skip(1) {
            let h = hex(fresh);
            records.push(Tag::s(0, kind));
            records.push(Tag::s(5, h.clone()));
            down += height_of(n) * pitch;
            records.extend(whole.line(n, text, height_of(n), down));
            handles.push(h);
        }
        let (record, height) = (hex(fresh), [Tag::s(102, HEIGHT), Tag::f(140, whole.mtext.height)]);
        let mut added = vec![(RECORD, record.clone())];
        let shared = kept.as_ref().and_then(|(_, keys)| keys.iter().find(|(k, _)| up(k) == SHARED));
        let mut round_trip = None;
        if let Some((_, h)) = shared {
            // One that another dictionary names too is not this attribute's alone.
            if let Some(&at) = found.xrecords.get(h).filter(|_| found.named_once(h)) {
                changes.entry(record_start(&recs, at)).or_insert_with(|| with_height(body(at), &height));
            }
        } else {
            let h = hex(fresh);
            added.push((SHARED, h.clone()));
            round_trip = Some(h);
        }
        let added = added.into_iter().flat_map(|(k, h)| [Tag::s(3, k), Tag::s(360, h)]);
        let (dictionary, new) = match &kept {
            Some((at, _)) => {
                let own = body(*at);
                let (keys, xdata) = own.split_at(xdata_at(own));
                let mut joint = vec![Tag::s(0, "DICTIONARY")];
                joint.extend(keys.iter().cloned().chain(added).chain(xdata.iter().cloned()));
                changes.insert(record_start(&recs, *at), joint);
                (head(own).handle.unwrap_or_default(), None)
            }
            None => {
                let h = hex(fresh);
                let owner = head(own).handle.unwrap_or_default();
                objects.extend(object("DICTIONARY", &h, &owner, "AcDbDictionary"));
                objects.push(Tag::i(281, 1));
                objects.extend(added);
                (h.clone(), Some(h))
            }
        };
        objects.extend(object("XRECORD", &record, &dictionary, "AcDbXrecord"));
        objects.extend(whole.record(definition, &handles));
        if let Some(h) = round_trip {
            objects.extend(object("XRECORD", &h, &dictionary, "AcDbXrecord"));
            objects.extend(height);
        }
        let first = texts.first().map_or("", String::as_str);
        let mut all = vec![Tag::s(0, kind)];
        all.extend(whole.first_line(first, height_of(0), new.as_deref()));
        all.extend(records);
        changes.insert(record_start(&recs, i), all);
    }
    if !objects.is_empty() {
        objects.push(Tag::s(0, "ENDSEC"));
        changes.insert(record_start(&recs, end), objects);
    }
    changes
}

fn hex(fresh: &mut Fresh) -> String {
    format!("{:X}", fresh.take())
}

/// The groups an object of type `kind` starts with: `owner` is its reactor too, and `280 1` keeps
/// the one there when a copy meets it.
fn object(kind: &str, handle: &str, owner: &str, class: &str) -> Vec<Tag> {
    let reactors = [Tag::s(102, "{ACAD_REACTORS"), Tag::s(330, owner), Tag::s(102, "}")];
    let mut out = vec![Tag::s(0, kind), Tag::s(5, handle)];
    out.extend(reactors);
    out.extend([Tag::s(330, owner), Tag::s(100, class), Tag::i(280, 1)]);
    out
}

/// A written attribute with its MTEXT embedded.
struct Whole<'a> {
    body: &'a [Tag],
    /// The attribute's own groups, up to those of its multiline form.
    own: &'a [Tag],
    /// Its alignment point (11, 21, 31) among those.
    at: &'a [Tag],
    embedded: &'a [Tag],
    xdata: &'a [Tag],
    mtext: MText,
    tag: String,
    text_at: usize,
    tag_at: usize,
    lock_at: Option<usize>,
    height_at: Option<usize>,
}

impl<'a> Whole<'a> {
    fn read(body: &'a [Tag]) -> Option<Self> {
        let (groups, xdata) = body.split_at(xdata_at(body));
        let mark = groups.iter().position(|t| is(t, 101, EMBEDDED))?;
        let embedded = groups.get(mark + 1..)?;
        let form = groups.get(..mark)?.iter().rposition(|t| t.code == 71)?;
        let (own, at) = (groups.get(..form)?, groups.get(form + 1..mark)?);
        let text_at = own.iter().position(|t| is(t, 100, "AcDbText"))?;
        let class = own.iter().position(|t| t.code == 100 && t.str().starts_with("AcDbAttribute"))?;
        let after = |from: usize, code: i32| own.iter().enumerate().skip(from).find(|(_, t)| t.code == code).map(|(i, _)| i);
        let tag_at = after(class, 2)?;
        Some(Whole {
            body,
            own,
            at,
            embedded,
            xdata,
            mtext: embedded_mtext(embedded),
            tag: own.get(tag_at)?.str(),
            text_at: after(text_at, 1)?,
            tag_at,
            lock_at: after(tag_at, 280),
            height_at: after(text_at, 40),
        })
    }

    /// The attribute's groups with its own point and rotation those of its MTEXT, when that is
    /// drawn away from them.
    fn at_its_text(&self, lines: usize) -> Option<Vec<Tag>> {
        moved(self.own, &self.mtext, &Extent::new(self.own, &self.mtext, lines))?;
        let (at, turn) = (self.mtext.insert, self.mtext.rotation);
        let mut out = Vec::with_capacity(self.body.len() + 1);
        for (i, t) in self.body.iter().enumerate() {
            match t.code {
                _ if i >= self.own.len() => out.push(t.clone()),
                10 | 11 => out.push(Tag::f(t.code, at.x)),
                20 | 21 => out.push(Tag::f(t.code, at.y)),
                30 | 31 => out.push(Tag::f(t.code, at.z)),
                50 => {}
                _ => out.push(t.clone()),
            }
            if i == self.text_at && turn != 0.0 {
                out.push(Tag::f(50, turn.to_degrees()));
            }
        }
        Some(out)
    }

    /// The attribute's groups with its own text style that of its MTEXT, when they differ.
    fn like_its_text(&self) -> Option<Vec<Tag>> {
        if style_of(self.own).eq_ignore_ascii_case(self.mtext.style.trim()) {
            return None;
        }
        let start = self.own.iter().position(|t| is(t, 100, "AcDbText"))?;
        let end = start + 1 + self.own.get(start + 1..)?.iter().position(|t| t.code == 100)?;
        let mut out = Vec::with_capacity(self.body.len() + 1);
        for (i, t) in self.body.iter().enumerate() {
            if t.code != 7 || !(start..end).contains(&i) {
                out.push(t.clone());
            }
            if i == self.text_at {
                out.push(Tag::s(7, self.mtext.style.clone()));
            }
        }
        Some(out)
    }

    /// The height of each of its lines `texts`.
    fn heights(&self, texts: &[String]) -> Vec<f64> {
        let base = self.mtext.height;
        let own = sized(&self.mtext.contents, base).and_then(|s| line_heights(texts, s)).unwrap_or_default();
        own.into_iter().map(|h| h.unwrap_or(base)).collect()
    }

    /// The plain text of each line, as the text is wrapped.
    fn lines(&self, d: &Drawing) -> Vec<String> {
        let plain = cadcraft_fonts::plain_mtext(&self.mtext.contents);
        let mut lines = cadcraft_render::layout_mtext_entity(d, &self.mtext).lines;
        // Not all of it was laid out: [`join`] would take that for an edit.
        if lines.is_empty() || edited(&lines, &self.mtext.contents) {
            lines = plain.split('\n').map(str::to_string).collect();
        }
        if lines.len() > MAX_LINES {
            let rest = lines.split_off(MAX_LINES - 1);
            lines.push(rest.join(" "));
        }
        lines
    }

    /// The group at `i` of line `n`'s record, when it differs from the attribute's own.
    fn changed(&self, i: usize, n: usize, text: &str, height: f64) -> Option<Tag> {
        match i {
            _ if i == self.text_at => Some(Tag::s(1, mtext_dxf::encode_line(text))),
            _ if Some(i) == self.height_at => Some(Tag::f(40, height)),
            _ if i == self.tag_at => Some(Tag::s(2, format!("{}_{:03}", self.tag, n + 1))),
            _ if Some(i) == self.lock_at => Some(Tag::i(280, 1)),
            _ => None,
        }
    }

    /// The groups of the attribute as its first line; `dictionary` is its new extension dictionary.
    fn first_line(&self, text: &str, height: f64, dictionary: Option<&str>) -> Vec<Tag> {
        // After the reactors, else after the handle.
        let handle = self.own.iter().position(|t| t.code == 5);
        let reactors = self.own.iter().position(|t| is(t, 102, "{ACAD_REACTORS"));
        let reactors_end = reactors.and_then(|s| Some(s + self.own.get(s..)?.iter().position(|t| is(t, 102, "}"))?));
        let mut out = Vec::new();
        for (i, t) in self.own.iter().enumerate() {
            out.push(self.changed(i, 0, text, height).unwrap_or_else(|| t.clone()));
            if let Some(h) = dictionary
                && Some(i) == reactors_end.or(handle)
            {
                out.extend([Tag::s(102, XDICT), Tag::s(360, h), Tag::s(102, "}")]);
            }
        }
        out.extend(self.xdata.iter().cloned());
        out
    }

    /// The groups after the handle of the attribute's line `n`, `down` under the first one.
    fn line(&self, n: usize, text: &str, height: f64, down: f64) -> Vec<Tag> {
        let turn = self.own.iter().skip(self.text_at).find(|t| t.code == 50).map_or(0.0, Tag::f64).to_radians();
        let mut out = Vec::new();
        let mut in_group = false;
        for (i, t) in self.own.iter().enumerate() {
            match t.code {
                // Reactors, the extension dictionary and applications' groups are the first line's.
                102 => in_group = t.str().trim().starts_with('{'),
                5 => {}
                _ if in_group => {}
                10 | 11 => out.push(Tag::f(t.code, t.f64() + turn.sin() * down)),
                20 | 21 => out.push(Tag::f(t.code, t.f64() - turn.cos() * down)),
                _ => out.push(self.changed(i, n, text, height).unwrap_or_else(|| t.clone())),
            }
        }
        out
    }

    /// The data of the attribute's record; `lines` are the handles of the lines after the first.
    fn record(&self, definition: bool, lines: &[String]) -> Vec<Tag> {
        let locked = self.lock_at.and_then(|i| self.own.get(i)).is_some_and(|t| t.i64() != 0);
        let mut out = vec![Tag::i(70, if definition { 4 } else { 2 }), Tag::i(70, i64::from(locked))];
        out.push(Tag::i(70, i64::try_from(lines.len()).unwrap_or_default()));
        out.extend(lines.iter().map(|h| Tag::s(340, h.clone())));
        out.extend(self.at.iter().filter(|t| matches!(t.code, 11 | 21 | 31)).map(|t| Tag::new(t.code - 1, t.value.clone())));
        // The current annotation scale.
        out.extend([Tag::f(40, 1.0), Tag::s(2, self.tag.clone()), Tag::s(1, EMBEDDED)]);
        out.extend(self.embedded.iter().cloned());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_counted_and_not_named_are_a_number() {
        let groups = |count: i64| {
            let start = [Tag::s(100, "AcDbXrecord"), Tag::i(70, 2), Tag::i(70, 0), Tag::i(70, count), Tag::s(340, "42")];
            let rest = [Tag::s(2, "T"), Tag::s(1, EMBEDDED), Tag::f(10, 0.0), Tag::f(20, 0.0), Tag::f(40, 1.0)];
            start.into_iter().chain(rest).collect::<Vec<_>>()
        };
        for (count, missing) in [(1, 0), (3, 2), (i64::from(i16::MAX), MAX_LINES - 1)] {
            let body = groups(count);
            let stored = Stored::read(&body).unwrap();
            assert_eq!((stored.lines.len(), stored.missing), (1, missing), "{count}");
        }
    }
}
