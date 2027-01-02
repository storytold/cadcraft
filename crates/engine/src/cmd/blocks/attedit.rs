//! ATTEDIT / EATTEDIT: one block reference's attribute values, asked for one after another.
//! -ATTEDIT: the attributes picked by block name, tag and value specifications, edited one at a
//! time or by replacing a string in all of them. Attribute tags match in any case, as in AutoCAD.

use cadcraft_doc::color::Color;
use cadcraft_doc::{Attrib, AttribProps, Common, Drawing, EntityKind, HAlign, Handle, Text, VAlign};
use cadcraft_geom::Vec3;
use serde_json::{Map, Value, json};

use crate::cmd::curves::KW;
use crate::cmd::machines::{SelOutcome, SelectPhase};
use crate::cmd::qselect::wildcard;
use crate::cmd::text_contents::{attmode_of, drawn};
use crate::cmd::{CommandSpec, bad, str_param, targets};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

/// Longest attribute value a string replacement may produce (bytes).
const MAX_VALUE: usize = 65_536;

pub(super) fn attedit_spec() -> CommandSpec {
    CommandSpec::new("attedit", "Single...", run)
        .menu(&["Modify", "Object", "Attribute", "Single..."])
        .alias(&["ate", "eattedit"])
        .params("{handle | handles (every block reference gets the values), values?: {TAG: value} (tags in any case; every attribute with the tag), at?: {index: value} (one attribute, by its place in the reference, for repeated tags; with one `handle`, or `handles` that are one reference); constant attributes are left alone; among several `handles` the references on locked layers (`locked`) and, during REFEDIT, outside the working set (`outside`) are left out and multiline attributes, attributes whose value has line breaks and values with line breaks are left alone; no handle: the first selected object} → {changed, locked?, outside?, unknownTags?, constantTags?, multilineTags?, warnings?: a line break given to a single-line attribute, which saving makes a space}")
        .interactive(|_| Ok(Box::new(AtteditM::default())))
}

pub(super) fn dash_attedit_spec() -> CommandSpec {
    CommandSpec::new("-attedit", "Global", run_global)
        .menu(&["Modify", "Object", "Attribute", "Global"])
        .alias(&["-ate", "atte"])
        .params("{find, replace? (without it, lists the matches and changes nothing, as FIND; replace:\"\" deletes the match), block?, tag?, value? (wildcard specifications, default *), handles? (default: every block reference in the current space); references on locked layers (`locked`) and, during REFEDIT, outside the working set (`outside`) are left out} → {changed, locked, outside} with replace; {matches: [{handle, block, tag, value}], total, locked, outside} without")
        .interactive(|_| Ok(Box::new(DashAtteditM::default())))
}

/// The value `values` gives for `tag`, matching the tag in any case. Numbers and booleans count
/// as their text.
pub(super) fn value_for(values: &Map<String, Value>, tag: &str) -> Option<String> {
    text_of(values.get(tag).or_else(|| values.iter().find(|(k, _)| k.eq_ignore_ascii_case(tag)).map(|(_, v)| v))?)
}

/// A value given for an attribute as its text (numbers and booleans count as their text).
fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::String(t) => Some(t.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// `r` with `unknownTags`: the keys of `values` that block reference `h` has no attribute for
/// (left out when there are none).
fn with_unknown_tags(s: &Session, h: Handle, values: &Map<String, Value>, mut r: Value) -> Value {
    let tags: Vec<&str> = match s.doc().ok().and_then(|d| d.entity(h)).map(|e| &e.kind) {
        Some(EntityKind::Insert(i)) => i.attribs.iter().map(|a| a.tag.as_str()).collect(),
        _ => Vec::new(),
    };
    let unknown: Vec<&String> = values.keys().filter(|k| !tags.iter().any(|t| t.eq_ignore_ascii_case(k))).collect();
    if !unknown.is_empty()
        && let Some(o) = r.as_object_mut()
    {
        o.insert("unknownTags".into(), json!(unknown));
    }
    r
}

/// `r` with `unknownTags`: the keys of `values` that none of the block references `hs` has an
/// attribute for (left out when there are none).
fn with_unknown_tags_of_all(s: &Session, hs: &[Handle], values: &Map<String, Value>, mut r: Value) -> Value {
    let Ok(d) = s.doc() else { return r };
    let known = |k: &str| {
        hs.iter()
            .any(|h| matches!(d.entity(*h).map(|e| &e.kind), Some(EntityKind::Insert(i)) if i.attribs.iter().any(|a| a.tag.eq_ignore_ascii_case(k))))
    };
    let unknown: Vec<&String> = values.keys().filter(|k| !known(k)).collect();
    if !unknown.is_empty()
        && let Some(o) = r.as_object_mut()
    {
        o.insert("unknownTags".into(), json!(unknown));
    }
    r
}

/// Say in `r` and on the command line that the single-line attributes `tags` were given a line break
/// (nothing when there are none): a drawing file has none in them, so saving makes it a space.
fn warn_line_breaks(s: &mut Session, h: Handle, r: &mut Value, mut tags: Vec<String>) {
    // ROOMTAG already replaced this value. After ATTEDIT the same calculation runs at the end of the command.
    if !tags.is_empty()
        && let Some(field) = s.try_doc().and_then(|d| super::roomtag::refreshed_field(d, h))
    {
        tags.retain(|tag| !tag.eq_ignore_ascii_case(&field));
    }
    if !tags.is_empty() {
        let note = format!("A single-line attribute can't keep a line break: saving the drawing makes it a space. Attributes: {}", tags.join(", "));
        crate::cmd::file::report_notes(s, r, vec![note]);
    }
}

/// `r` as INSERT answers for the new block reference `h`, given `values`: with [`with_unknown_tags`],
/// and [`warn_line_breaks`] for the values given.
pub(super) fn inserted(s: &mut Session, h: Handle, values: &Map<String, Value>, r: Value) -> Value {
    let mut r = with_unknown_tags(s, h, values, r);
    let tags: Vec<String> = match s.doc().ok().and_then(|d| d.entity(h)).map(|e| &e.kind) {
        Some(EntityKind::Insert(i)) => {
            let broken = |a: &&Attrib| a.multiline.is_none() && value_for(values, &a.tag).is_some_and(|v| v.contains(['\n', '\r']));
            i.attribs.iter().filter(broken).map(|a| a.tag.clone()).collect()
        }
        _ => Vec::new(),
    };
    warn_line_breaks(s, h, &mut r, tags);
    r
}

/// An attribute a batch edit leaves alone: a multiline attribute (its text is drawn from the multiline
/// content, which a value edit does not reach) or a value with line breaks.
pub(super) fn keeps_lines(a: &Attrib) -> bool {
    a.multiline.is_some() || a.text.value.contains(['\n', '\r'])
}

/// ATTEDIT on `handle` or `handles`: every block reference gets the values. The whole request is
/// checked before the first edit, so a refused one changes nothing: each target must be a block
/// reference and no value may be too long. A `handle` on a locked layer is refused; among several
/// `handles` the references on locked layers are left out and counted in `locked`, as CHPROP does
/// (all of them locked is refused). Constant attributes are left alone and named in `constantTags`. Among several
/// `handles` an attribute whose value has line breaks, or that would be given a value with line breaks, is left alone too and named in `multilineTags`; with
/// neither `handle` nor `handles` only the first selected object is edited.
fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let mut hs = targets(s, p)?;
    // Neither `handle` nor `handles`: the first of the selection, as before several handles were taken.
    if ["handle", "handles"].iter().all(|k| p.get(*k).is_none_or(Value::is_null)) {
        hs.truncate(1);
    }
    if hs.is_empty() {
        return Err(bad("attedit", "`handle` or `handles` is required"));
    }
    let vals = p.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    // Values by place (`at`): one attribute each, where a tag repeats (a DXF reference may carry
    // two attributes with one tag; `values` changes both). A place means one reference's attribute.
    let mut at: Vec<(usize, String)> = Vec::new();
    if let Some(m) = p.get("at").filter(|v| !v.is_null()) {
        let m = m.as_object().ok_or_else(|| bad("attedit", "`at` must be an object of {index: value}"))?;
        if !m.is_empty() && hs.len() != 1 {
            return Err(bad("attedit", "`at` goes with one `handle`: places differ from one reference to the next"));
        }
        for (k, v) in m {
            let i =
                k.trim().parse::<usize>().map_err(|_| bad("attedit", format!("`at`: {k} is not the index of one of the reference's attributes")))?;
            at.push((i, text_of(v).ok_or_else(|| bad("attedit", format!("`at`: the value for {k} must be text")))?));
        }
    }
    // Every value given is checked, whether or not a reference has an attribute for it, and whether or
    // not an `at` place replaces it.
    let named = vals.iter().filter_map(|(k, v)| text_of(v).map(|t| (k.clone(), t)));
    let placed = at.iter().map(|(i, v)| (format!("place {i}"), v.clone()));
    if let Some((k, _)) = named.chain(placed).find(|(_, t)| t.len() > MAX_VALUE) {
        return Err(bad("attedit", format!("the value for {k} is longer than {MAX_VALUE} bytes")));
    }
    let given = |i: usize, tag: &str| at.iter().find(|(j, _)| *j == i).map(|(_, v)| v.clone()).or_else(|| value_for(&vals, tag));
    // Among several references a batch edit leaves to the Edit Attributes dialog an attribute that holds line
    // breaks, and one that would be given a value with line breaks: it would flatten or spread them.
    let kept = |i: usize, a: &Attrib| hs.len() > 1 && (keeps_lines(a) || given(i, &a.tag).is_some_and(|v| v.contains(['\n', '\r'])));
    let mut constant: Vec<String> = Vec::new();
    let mut multiline: Vec<String> = Vec::new();
    let mut free: Vec<Handle> = Vec::new();
    let mut left = LeftOut::default();
    for h in &hs {
        let Some(entity) = s.doc()?.entity(*h) else {
            return Err(bad("attedit", format!("no object has handle {}", h.hex())));
        };
        let EntityKind::Insert(ins) = &entity.kind else {
            return Err(bad("attedit", format!("{} is not a block reference", h.hex())));
        };
        if let Some(why) = barred(s.doc()?, *h) {
            if hs.len() == 1 {
                let reason = if why == Barred::Outside { "not in the working set" } else { "on a locked layer" };
                return Err(bad("attedit", format!("the reference {} is {reason}", h.hex())));
            }
            match why {
                Barred::Outside => left.outside += 1,
                Barred::Locked => left.locked += 1,
            }
            continue;
        }
        free.push(*h);
        if let Some((i, _)) = at.iter().find(|(i, _)| *i >= ins.attribs.len()) {
            return Err(bad("attedit", format!("`at`: {i} is not the index of one of the reference's attributes")));
        }
        for (_, a) in ins.attribs.iter().enumerate().filter(|(i, a)| !a.constant && kept(*i, a) && given(*i, &a.tag).is_some()) {
            if !multiline.iter().any(|t| t.eq_ignore_ascii_case(&a.tag)) {
                multiline.push(a.tag.clone());
            }
        }
        for (_, a) in ins.attribs.iter().enumerate().filter(|(i, a)| a.constant && given(*i, &a.tag).is_some()) {
            if !constant.iter().any(|t| t.eq_ignore_ascii_case(&a.tag)) {
                constant.push(a.tag.clone());
            }
        }
    }
    if free.is_empty() {
        return Err(bad("attedit", "every reference is on a locked layer or not in the working set"));
    }
    let mut n = 0;
    let mut broken: Vec<String> = Vec::new();
    for h in &free {
        s.doc_mut()?.modify_entity(*h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                for (j, a) in i.attribs.iter_mut().enumerate().filter(|(j, a)| !a.constant && !kept(*j, a)) {
                    if let Some(v) = given(j, &a.tag) {
                        if a.multiline.is_none() && v.contains(['\n', '\r']) {
                            broken.push(a.tag.clone());
                        }
                        set_value(&mut a.text, v);
                        n += 1;
                    }
                }
            }
        })?;
    }
    let mut r = with_unknown_tags_of_all(s, &hs, &vals, json!({ "changed": n }));
    if let Some(o) = r.as_object_mut() {
        if left.locked > 0 {
            o.insert("locked".into(), json!(left.locked));
        }
        if left.outside > 0 {
            o.insert("outside".into(), json!(left.outside));
        }
    }
    for note in left.notes() {
        s.echo(note);
    }
    if !constant.is_empty()
        && let Some(o) = r.as_object_mut()
    {
        o.insert("constantTags".into(), json!(constant));
    }
    if !multiline.is_empty()
        && let Some(o) = r.as_object_mut()
    {
        o.insert("multilineTags".into(), json!(multiline));
    }
    if let [h] = free.as_slice() {
        warn_line_breaks(s, *h, &mut r, broken);
    }
    Ok(r)
}

/// One attribute of a block reference, as the Properties palette and the Edit Attributes dialog
/// list it.
#[derive(Clone, Debug, PartialEq)]
pub struct AttributeRow {
    pub tag: String,
    /// The definition's prompt (the tag when it has none).
    pub prompt: String,
    pub value: String,
    /// Where the attribute's text is inserted: two attributes can share a tag and a value, and a
    /// reorder of the block's definitions moves them.
    pub at: Vec3,
    /// Not constant: the value can be changed.
    pub editable: bool,
    pub invisible: bool,
    /// A multiline attribute: its value may hold line breaks.
    pub multiline: bool,
    /// The whole stored attribute this row was made from. The fields above are what a list shows;
    /// this is what a pending edit is bound to, so a row is stale when any stored property differs
    /// (text height, rotation, alignment point, justification, style, its own layer/colour/
    /// linetype/lineweight overrides, its modes, …) and not only when the shown ones do.
    pub record: Attrib,
}

/// The attributes of block reference `h`, in order (empty for other objects). The prompt comes
/// from the attribute, else from its definition in the reference's block.
pub fn attributes(d: &cadcraft_doc::Drawing, h: Handle) -> Vec<AttributeRow> {
    let Some(EntityKind::Insert(ins)) = d.entity(h).map(|e| &e.kind) else { return Vec::new() };
    let block = d.block(&ins.block);
    let def_prompt = |tag: &str| {
        block.and_then(|b| {
            b.entities.iter().find_map(|e| match &e.kind {
                EntityKind::AttDef(ad) if ad.tag.eq_ignore_ascii_case(tag) && !ad.prompt.is_empty() => Some(ad.prompt.clone()),
                _ => None,
            })
        })
    };
    ins.attribs
        .iter()
        .map(|a| AttributeRow {
            tag: a.tag.clone(),
            prompt: if a.prompt.is_empty() { def_prompt(&a.tag).unwrap_or_else(|| a.tag.clone()) } else { a.prompt.clone() },
            value: a.text.value.clone(),
            at: a.text.insert,
            editable: !a.constant,
            invisible: a.invisible,
            multiline: a.multiline.is_some(),
            record: a.clone(),
        })
        .collect()
}

/// A block name, tag or value specification: comma-separated wildcard patterns, any case. For
/// values, `\` matches an empty value.
pub(crate) fn spec_matches(spec: &str, text: &str) -> bool {
    spec.split(',').any(|p| if p.trim() == "\\" { text.is_empty() } else { wildcard(p.trim(), text) })
}

/// Specifications choosing attributes: block name, tag, value.
#[derive(Clone, Debug)]
struct Specs {
    block: String,
    tag: String,
    value: String,
}

impl Default for Specs {
    fn default() -> Self {
        Specs { block: "*".into(), tag: "*".into(), value: "*".into() }
    }
}

/// Why a block reference can't be changed, as `properties.set` leaves objects out: while a
/// reference is edited in place (REFEDIT), it is not in the working set; else its layer is locked.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Barred {
    Outside,
    Locked,
}

fn barred(d: &Drawing, h: Handle) -> Option<Barred> {
    if super::refedit::locked(d, h) {
        Some(Barred::Outside)
    } else if d.entity(h).and_then(|e| d.layer(&e.common.layer)).is_some_and(|l| l.locked) {
        Some(Barred::Locked)
    } else {
        None
    }
}

/// How many references with a matching attribute were left out, for each reason.
#[derive(Debug, Default, PartialEq)]
struct LeftOut {
    locked: usize,
    outside: usize,
}

impl LeftOut {
    /// What the command line says about the references left out, in the words `properties.set`
    /// uses.
    fn notes(&self) -> impl Iterator<Item = String> {
        let say = |n: usize, why: &str| match n {
            0 => None,
            1 => Some(format!("1 object was {why}.")),
            n => Some(format!("{n} objects were {why}.")),
        };
        [say(self.locked, "on a locked layer"), say(self.outside, "not in the working set")].into_iter().flatten()
    }
}

/// The attributes of block references `hs` that match `specs`, as (block reference, attribute
/// index), and how many references with a matching attribute were left out. A reference given more
/// than once is taken once. Attributes that are not drawn count only with `undrawn`.
fn matching(s: &Session, hs: &[Handle], specs: &Specs, undrawn: bool) -> Result<(Vec<(Handle, usize)>, LeftOut)> {
    let d = s.doc()?;
    let attmode = attmode_of(d);
    let mut out = Vec::new();
    let mut left = LeftOut::default();
    let mut seen = std::collections::HashSet::new();
    for h in hs.iter().filter(|h| seen.insert(**h)) {
        let Some(EntityKind::Insert(ins)) = d.entity(*h).map(|e| &e.kind) else { continue };
        // A dynamic block reference with values of its own shows an anonymous copy (`*U12`):
        // it is still a reference to its dynamic block.
        if !spec_matches(&specs.block, &ins.block) && !super::bedit::dynamic_definition(d, &ins.block).is_some_and(|n| spec_matches(&specs.block, &n))
        {
            continue;
        }
        let found = ins.attribs.iter().enumerate().filter(|(_, a)| {
            !a.constant && (undrawn || drawn(a, attmode)) && spec_matches(&specs.tag, &a.tag) && spec_matches(&specs.value, &a.text.value)
        });
        match barred(d, *h) {
            Some(Barred::Outside) => left.outside += usize::from(found.count() > 0),
            Some(Barred::Locked) => left.locked += usize::from(found.count() > 0),
            None => out.extend(found.map(|(k, _)| (*h, k))),
        }
    }
    Ok((out, left))
}

/// Refuse to change block reference `h` when it can no longer be changed: it was erased, or, since
/// it was chosen, its layer was locked or a reference edit in place left it out of the working set.
pub(super) fn editable(s: &Session, h: Handle) -> Result<()> {
    let d = s.doc()?;
    let why = match (d.entity(h), barred(d, h)) {
        (None, _) => "the reference was erased",
        (Some(_), Some(Barred::Outside)) => "the reference is not in the working set",
        (Some(_), Some(Barred::Locked)) => "the reference is on a locked layer",
        (Some(_), None) => return Ok(()),
    };
    Err(EngineError::Other(why.into()))
}

/// Every object in the current space.
fn all_in_space(s: &Session) -> Result<Vec<Handle>> {
    let d = s.doc()?;
    Ok(d.space(&s.space()).map(|st| st.iter().map(|e| e.handle).collect()).unwrap_or_default())
}

/// Change attribute `k` of block reference `h`; returns whether its value changed.
fn edit(s: &mut Session, (h, k): (Handle, usize), f: impl FnOnce(&str) -> Option<String>) -> Result<bool> {
    let mut changed = false;
    s.doc_mut()?.modify_entity(h, |e| {
        if let EntityKind::Insert(ins) = &mut e.kind
            && let Some(a) = ins.attribs.get_mut(k)
            && let Some(v) = f(&a.text.value).filter(|v| *v != a.text.value)
        {
            set_value(&mut a.text, v);
            changed = true;
        }
    })?;
    Ok(changed)
}

/// Refresh the derived baseline after a value change, even one within the writer's
/// imported-font tolerance. Equal XY points request recomputation on export; retain
/// both elevations and the independent endpoints used by Aligned/Fit text.
pub(crate) fn set_value(text: &mut Text, value: String) {
    if text.value == value {
        return;
    }
    text.value = value;
    spend_baseline(text);
}

/// Spend a justified text's insertion point to its alignment point: the
/// writer's signal that the baseline start must be recomputed on save (its
/// metrics changed), for a value edit as for a height/style/width edit.
pub(crate) fn spend_baseline(text: &mut Text) {
    if !matches!((text.halign, text.valign), (HAlign::Left, VAlign::Baseline) | (HAlign::Aligned | HAlign::Fit, _))
        && let Some(anchor) = text.align_pt
    {
        text.insert.x = anchor.x;
        text.insert.y = anchor.y;
    }
}

/// Move `text` so the point it is placed by lands on `to`: the alignment point of justified text,
/// else the insertion point. Both points move by the same offset, so aligned and fit text keep the
/// baseline between them.
fn move_text(text: &mut Text, to: cadcraft_geom::Vec2) {
    let anchor = match text.align_pt {
        Some(ap) if !matches!((text.halign, text.valign), (HAlign::Left, VAlign::Baseline) | (HAlign::Aligned | HAlign::Fit, _)) => ap,
        _ => text.insert,
    };
    let d = Vec3::new(to.x - anchor.x, to.y - anchor.y, 0.0);
    text.insert = text.insert + d;
    text.align_pt = text.align_pt.map(|ap| ap + d);
}

/// Move attribute `a` so the point it is placed by lands on `to`. A multiline attribute is drawn
/// as its multiline text: that text's insertion point lands on `to`, and the single-line text
/// moves with it.
fn move_attrib(a: &mut cadcraft_doc::Attrib, to: cadcraft_geom::Vec2) {
    match &mut a.multiline {
        Some(m) => {
            let d = Vec3::new(to.x - m.mtext.insert.x, to.y - m.mtext.insert.y, 0.0);
            m.mtext.insert = m.mtext.insert + d;
            a.text.insert = a.text.insert + d;
            a.text.align_pt = a.text.align_pt.map(|ap| ap + d);
        }
        None => move_text(&mut a.text, to),
    }
}

/// Turn `text` to angle `ang` (radians). Aligned and fit text is drawn along its baseline from
/// the insertion point to the alignment point, so that baseline turns about the insertion point,
/// its length kept.
fn turn_text(text: &mut Text, ang: f64) {
    text.rotation = ang;
    if matches!(text.halign, HAlign::Aligned | HAlign::Fit)
        && let Some(ap) = text.align_pt
    {
        let to = text.insert.xy() + cadcraft_geom::Vec2::from_angle(ang) * ap.xy().dist(text.insert.xy());
        text.align_pt = Some(to.to3(ap.z));
    }
}

/// Change the properties set on attribute `k` of block reference `h`.
fn set_props(s: &mut Session, (h, k): (Handle, usize), f: impl FnOnce(&mut AttribProps)) -> Result<()> {
    editable(s, h)?;
    s.doc_mut()?.modify_entity(h, |e| {
        if let EntityKind::Insert(ins) = &mut e.kind
            && let Some(a) = ins.attribs.get_mut(k)
        {
            f(&mut a.props);
        }
    })?;
    Ok(())
}

/// Modify the attribute `k` of block reference `h`.
fn modify_attrib(s: &mut Session, (h, k): (Handle, usize), f: impl FnOnce(&mut cadcraft_doc::Attrib)) -> Result<()> {
    editable(s, h)?;
    s.doc_mut()?.modify_entity(h, |e| {
        if let EntityKind::Insert(ins) = &mut e.kind
            && let Some(a) = ins.attribs.get_mut(k)
        {
            f(a);
        }
    })?;
    Ok(())
}

/// The layer and colour attribute `k` of block reference `h` is drawn with: its own, else its
/// definition's (layer 0 from the definition is the reference's layer).
fn current_props(s: &Session, (h, k): (Handle, usize)) -> Option<(String, Color)> {
    let d = s.doc().ok()?;
    let e = d.entity(h)?;
    let EntityKind::Insert(ins) = &e.kind else { return None };
    let a = ins.attribs.get(k)?;
    let def = d
        .block(&ins.block)
        .and_then(|b| b.entities.iter().find(|be| matches!(&be.kind, EntityKind::AttDef(ad) if ad.tag.eq_ignore_ascii_case(&a.tag))));
    let c = a.props.over(&def.map(|de| de.common.clone()).unwrap_or_else(Common::default));
    let layer = if a.props.layer.is_none() && c.layer == "0" { e.common.layer.clone() } else { c.layer };
    Some((layer, c.color))
}

/// The current text properties of attribute `k` of block reference `h`: a multiline attribute's
/// height, rotation and style are its multiline text's, which is what is drawn.
fn current_text(s: &Session, (h, k): (Handle, usize)) -> Option<cadcraft_doc::Text> {
    let d = s.doc().ok()?;
    let e = d.entity(h)?;
    let EntityKind::Insert(ins) = &e.kind else { return None };
    let a = ins.attribs.get(k)?;
    let mut t = a.text.clone();
    if let Some(m) = &a.multiline {
        t.height = m.mtext.height;
        t.rotation = m.mtext.rotation;
        t.style.clone_from(&m.mtext.style);
    }
    Some(t)
}

/// The point attribute `k` of block reference `h` is placed by, which a picked height or angle is
/// measured from: a multiline attribute's multiline text insertion point, else the text's
/// alignment point when justified, else its insertion point.
fn placement_point(s: &Session, (h, k): (Handle, usize)) -> Option<cadcraft_geom::Vec2> {
    let d = s.doc().ok()?;
    let EntityKind::Insert(ins) = &d.entity(h)?.kind else { return None };
    let a = ins.attribs.get(k)?;
    Some(a.multiline.as_ref().map_or_else(|| a.text.justify_point(), |m| m.mtext.insert.xy()))
}

/// Replace every `find` in `value` with `with`, unless the result would be too long.
fn replaced(value: &str, find: &str, with: &str) -> Option<String> {
    if find.is_empty() || !value.contains(find) {
        return None;
    }
    let n = value.matches(find).count();
    let len = value.len().checked_sub(n.checked_mul(find.len())?)?.checked_add(n.checked_mul(with.len())?)?;
    (len <= MAX_VALUE).then(|| value.replace(find, with))
}

/// Replace `find` with `with` in the given attributes; returns how many changed. Every reference is
/// checked before the first write, so a refused replacement changes nothing and can be retried
/// without applying it twice: once each reference exists, a write can't fail.
fn replace_all(s: &mut Session, items: &[(Handle, usize)], find: &str, with: &str) -> Result<usize> {
    for (h, _) in items {
        editable(s, *h)?;
    }
    let mut n = 0;
    for it in items {
        if edit(s, *it, |v| replaced(v, find, with))? {
            n += 1;
        }
    }
    Ok(n)
}

fn run_global(s: &mut Session, p: &Value) -> Result<Value> {
    let find = str_param(p, "find").filter(|f| !f.is_empty()).ok_or_else(|| bad("-attedit", "`find` (a non-empty string) is required"))?;
    let with = str_param(p, "replace");
    let spec = |k| str_param(p, k).unwrap_or("*").to_string();
    let specs = Specs { block: spec("block"), tag: spec("tag"), value: spec("value") };
    let hs = if p.get("handles").is_some() || p.get("handle").is_some() { targets(s, p)? } else { all_in_space(s)? };
    let (items, left) = matching(s, &hs, &specs, true)?;
    let find = find.to_string();
    match with {
        Some(with) => Ok(json!({ "changed": replace_all(s, &items, &find, with)?, "locked": left.locked, "outside": left.outside })),
        // Without `replace`, list the matches and change nothing, as FIND does (#4577): the
        // empty string used to delete every match silently. Deleting takes replace:"" now.
        None => {
            let d = s.doc()?;
            let matches: Vec<Value> = items
                .iter()
                .filter_map(|(h, k)| {
                    let EntityKind::Insert(ins) = &d.entity(*h)?.kind else { return None };
                    let a = ins.attribs.get(*k)?;
                    a.text.value.contains(&find).then(|| {
                        // The dynamic block's name, as the Edit Attributes dialog shows it.
                        let block = super::bedit::dynamic_definition(d, &ins.block).unwrap_or_else(|| ins.block.clone());
                        json!({ "handle": h.hex(), "block": block, "tag": a.tag, "value": a.text.value })
                    })
                })
                .collect();
            let total = matches.len();
            Ok(json!({ "matches": matches, "total": total, "locked": left.locked, "outside": left.outside }))
        }
    }
}

// ---------------- ATTEDIT / EATTEDIT ----------------

#[derive(Default)]
struct AtteditM {
    block: Option<Handle>,
    /// Index, tag and current value of each editable attribute of the picked block reference.
    attribs: Vec<(usize, String, String)>,
    /// The values answered so far, in attribute order.
    values: Vec<String>,
}

impl AtteditM {
    fn pick(&mut self, s: &mut Session, hs: &[Handle], preselected: bool) -> Result<Step> {
        let d = s.doc()?;
        let mut msg = "Select a block reference.";
        for h in hs {
            let Some(EntityKind::Insert(ins)) = d.entity(*h).map(|e| &e.kind) else { continue };
            let atts: Vec<(usize, String, String)> =
                ins.attribs.iter().enumerate().filter(|(_, a)| !a.constant).map(|(k, a)| (k, a.tag.clone(), a.text.value.clone())).collect();
            if atts.is_empty() {
                msg = "That block reference has no editable attributes.";
                continue;
            }
            editable(s, *h)?;
            self.block = Some(*h);
            self.attribs = atts;
            if preselected {
                s.set_selection(Vec::new());
            }
            return Ok(Step::Continue);
        }
        // An unrelated preselection should fall through quietly to the pick prompt.
        if preselected { Ok(Step::Continue) } else { Err(EngineError::Other(msg.into())) }
    }
}

impl Interactive for AtteditM {
    fn name(&self) -> &'static str {
        "ATTEDIT"
    }
    /// A selected block reference is taken at once (Edit Attributes from the shortcut menu).
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        let pre = s.selection();
        if s.settings.pickfirst && !pre.is_empty() {
            return self.pick(s, &pre, true);
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match self.attribs.get(self.values.len()) {
            Some((_, tag, cur)) if self.block.is_some() => Prompt::new(format!("Enter value for {tag}"), Accept::TEXT).default(cur.clone()),
            _ => Prompt::new("Select block reference", Accept::SELECT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Some(h) = self.block else {
            return match i {
                Input::Pick(hs) => self.pick(s, &hs, false),
                Input::Enter => Ok(Step::Done),
                Input::Text(_) | Input::Keyword(_) => Err(EngineError::Other("Select a block reference.".into())),
                _ => Ok(Step::Continue),
            };
        };
        let value = match i {
            Input::Text(t) => t,
            Input::Enter => self.attribs.get(self.values.len()).map(|a| a.2.clone()).unwrap_or_default(),
            _ => return Ok(Step::Continue),
        };
        // The layer can be locked between prompts. A refused answer must not advance the prompt.
        editable(s, h)?;
        self.values.push(value);
        if self.values.len() < self.attribs.len() {
            return Ok(Step::Continue);
        }
        // All answered: apply them together (one undo step).
        for ((k, _, _), v) in self.attribs.iter().zip(&self.values) {
            edit(s, (h, *k), |_| Some(v.clone()))?;
        }
        Ok(Step::Done)
    }
}

// ---------------- -ATTEDIT ----------------

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    OneAtATime,
    VisibleOnly,
    BlockSpec,
    TagSpec,
    ValueSpec,
    Select,
    /// One at a time: what to do with the current attribute.
    Option,
    Position,
    Height,
    Angle,
    Style,
    ValueKind,
    NewValue,
    Layer,
    Color,
    TrueColor,
    Find,
    Replace,
}

#[derive(Default)]
struct DashAtteditM {
    stage: Stage,
    one_at_a_time: bool,
    visible_only: bool,
    specs: Specs,
    sel: SelectPhase,
    items: Vec<(Handle, usize)>,
    /// The attribute being edited one at a time (index into `items`).
    cur: usize,
    find: String,
}

/// A colour name, number or `r,g,b` (typed numbers are answers, not distances).
const NAME: Accept = Accept { number: true, ..Accept::TEXT };

fn invalid_keyword() -> EngineError {
    EngineError::Other("Invalid option keyword.".into())
}

impl DashAtteditM {
    fn yes(i: &Input) -> Result<bool> {
        match i {
            Input::Keyword(k) => Ok(k == "Yes"),
            Input::Enter => Ok(true),
            _ => Err(invalid_keyword()),
        }
    }
    /// The attributes are chosen: start editing them.
    fn chosen(&mut self, s: &mut Session, hs: &[Handle]) -> Result<Step> {
        let (items, left) = matching(s, hs, &self.specs, !self.visible_only && !self.one_at_a_time)?;
        self.items = items;
        s.set_selection(Vec::new());
        for note in left.notes() {
            s.echo(note);
        }
        let n = self.items.len();
        s.echo(format!("{n} attribute{} selected.", if n == 1 { "" } else { "s" }));
        if n == 0 {
            return Ok(Step::Done);
        }
        if self.one_at_a_time {
            self.cur = 0;
            self.show_current(s);
            self.stage = Stage::Option;
        } else {
            self.stage = Stage::Find;
        }
        Ok(Step::Continue)
    }
    fn show_current(&self, s: &mut Session) {
        let Some((h, k)) = self.items.get(self.cur).copied() else { return };
        if let Ok(d) = s.doc()
            && let Some(EntityKind::Insert(ins)) = d.entity(h).map(|e| &e.kind)
            && let Some(a) = ins.attribs.get(k)
        {
            let line = format!("{} = {}", a.tag, a.text.value);
            s.echo(line);
        }
    }
}

impl Interactive for DashAtteditM {
    fn name(&self) -> &'static str {
        "-ATTEDIT"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let cur = self.items.get(self.cur).and_then(|it| current_props(s, *it));
        let cur_text = self.items.get(self.cur).and_then(|it| current_text(s, *it));
        match self.stage {
            Stage::OneAtATime => Prompt::new("Edit attributes one at a time?", KW).kw(&["Yes", "No"]).default("Y"),
            Stage::VisibleOnly => Prompt::new("Edit only attributes visible on screen?", KW).kw(&["Yes", "No"]).default("Y"),
            Stage::BlockSpec => Prompt::new("Enter block name specification", Accept::TEXT).default("*"),
            Stage::TagSpec => Prompt::new("Enter attribute tag specification", Accept::TEXT).default("*"),
            Stage::ValueSpec => Prompt::new("Enter attribute value specification", Accept::TEXT).default("*"),
            Stage::Select => Prompt::new("Select attributes", Accept::SELECT),
            Stage::Option => {
                Prompt::new("Enter an option", KW).kw(&["Value", "Position", "Height", "Angle", "Style", "Layer", "Color", "Next"]).default("N")
            }
            Stage::Position => Prompt::new("Enter new text insertion point", Accept::POINT),
            Stage::Height => {
                let p = Prompt::new("Enter new text height", Accept::POINT_OR_NUMBER);
                match cur_text {
                    Some(t) => p.default(format!("{:.4}", t.height)),
                    None => p,
                }
            }
            Stage::Angle => {
                let p = Prompt::new("Enter new text rotation angle", Accept::POINT_OR_NUMBER);
                match cur_text {
                    Some(t) => p.default(format!("{:.4}", t.rotation.to_degrees())),
                    None => p,
                }
            }
            Stage::Style => {
                let p = Prompt::new("Enter new text style", Accept::TEXT).quoted_name();
                match cur_text {
                    Some(t) => p.default(t.style),
                    None => p,
                }
            }
            Stage::ValueKind => Prompt::new("Enter type of value modification", KW).kw(&["Change", "Replace"]).default("R"),
            Stage::NewValue => Prompt::new("Enter new attribute value", Accept::TEXT),
            Stage::Layer => {
                let p = Prompt::new("Enter new layer name", Accept::TEXT).quoted_name();
                match cur {
                    Some((layer, _)) => p.default(layer),
                    None => p,
                }
            }
            Stage::Color => {
                let p = Prompt::new("Enter new color", NAME).kw(&["Truecolor", "COlorbook"]);
                match cur {
                    Some((_, c)) => p.default(c.name()),
                    None => p,
                }
            }
            Stage::TrueColor => Prompt::new("Red, Green, Blue", NAME),
            Stage::Find => Prompt::new("Enter string to change", Accept::TEXT),
            Stage::Replace => Prompt::new("Enter new string", Accept::TEXT),
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        // Free-text answers; Enter gives "" (the specifications then take their default "*").
        let text = match &i {
            Input::Text(t) => Some(t.clone()),
            Input::Enter => Some(String::new()),
            _ => None,
        };
        match self.stage {
            Stage::OneAtATime => {
                self.one_at_a_time = Self::yes(&i)?;
                self.stage = if self.one_at_a_time {
                    Stage::BlockSpec
                } else {
                    s.echo("Performing global editing of attribute values.");
                    Stage::VisibleOnly
                };
            }
            Stage::VisibleOnly => {
                self.visible_only = Self::yes(&i)?;
                self.stage = Stage::BlockSpec;
            }
            Stage::BlockSpec | Stage::TagSpec | Stage::ValueSpec => {
                let Some(t) = text else { return Ok(Step::Continue) };
                let t = if t.trim().is_empty() { "*".to_string() } else { t.trim().to_string() };
                match self.stage {
                    Stage::BlockSpec => {
                        self.specs.block = t;
                        self.stage = Stage::TagSpec;
                    }
                    Stage::TagSpec => {
                        self.specs.tag = t;
                        self.stage = Stage::ValueSpec;
                    }
                    _ => {
                        self.specs.value = t;
                        if !self.one_at_a_time && !self.visible_only {
                            let hs = all_in_space(s)?;
                            return self.chosen(s, &hs);
                        }
                        self.stage = Stage::Select;
                    }
                }
            }
            Stage::Select => {
                return match self.sel.feed(s, &i)? {
                    SelOutcome::More => Ok(Step::Continue),
                    SelOutcome::Empty => self.chosen(s, &[]),
                    SelOutcome::Done(hs) => self.chosen(s, &hs),
                };
            }
            Stage::Option => match &i {
                Input::Keyword(k) if k == "Value" => self.stage = Stage::ValueKind,
                Input::Keyword(k) if k == "Position" => self.stage = Stage::Position,
                Input::Keyword(k) if k == "Height" => self.stage = Stage::Height,
                Input::Keyword(k) if k == "Angle" => self.stage = Stage::Angle,
                Input::Keyword(k) if k == "Style" => self.stage = Stage::Style,
                Input::Keyword(k) if k == "Layer" => self.stage = Stage::Layer,
                Input::Keyword(k) if k == "Color" => self.stage = Stage::Color,
                Input::Keyword(_) | Input::Enter => {
                    self.cur += 1;
                    if self.cur >= self.items.len() {
                        return Ok(Step::Done);
                    }
                    self.show_current(s);
                }
                Input::Text(t) => {
                    let tl = t.trim().to_ascii_lowercase();
                    let opts = ["Value", "Position", "Height", "Angle", "Style", "Layer", "Color", "Next"];
                    match opts.iter().find(|k| !tl.is_empty() && k.to_ascii_lowercase().starts_with(&tl)) {
                        Some(&"Value") => self.stage = Stage::ValueKind,
                        Some(&"Position") => self.stage = Stage::Position,
                        Some(&"Height") => self.stage = Stage::Height,
                        Some(&"Angle") => self.stage = Stage::Angle,
                        Some(&"Style") => self.stage = Stage::Style,
                        Some(&"Layer") => self.stage = Stage::Layer,
                        Some(&"Color") => self.stage = Stage::Color,
                        Some(&"Next") => {
                            self.cur += 1;
                            if self.cur >= self.items.len() {
                                return Ok(Step::Done);
                            }
                            self.show_current(s);
                        }
                        _ => return Err(invalid_keyword()),
                    }
                }
                _ => {}
            },
            Stage::Position => {
                let p = match i {
                    Input::Point(p) => p,
                    Input::Enter => {
                        self.stage = Stage::Option;
                        return Ok(Step::Continue);
                    }
                    _ => return Ok(Step::Continue),
                };
                if let Some(it) = self.items.get(self.cur).copied() {
                    modify_attrib(s, it, |a| move_attrib(a, p))?;
                }
                self.stage = Stage::Option;
            }
            Stage::Height => {
                let h = match &i {
                    Input::Point(p) => {
                        let cur_pt = self.items.get(self.cur).and_then(|it| placement_point(s, *it));
                        match cur_pt {
                            Some(base) => base.dist(*p).max(1e-9),
                            None => p.len().max(1e-9),
                        }
                    }
                    Input::Text(t) if !t.trim().is_empty() => crate::units::parse_distance(t.trim())
                        .filter(|v| *v > 0.0)
                        .ok_or_else(|| EngineError::Other("Requires a positive number.".into()))?,
                    Input::Enter => {
                        self.stage = Stage::Option;
                        return Ok(Step::Continue);
                    }
                    _ => return Ok(Step::Continue),
                };
                if let Some(it) = self.items.get(self.cur).copied() {
                    modify_attrib(s, it, |a| {
                        a.text.height = h;
                        if let Some(m) = &mut a.multiline {
                            m.mtext.height = h;
                        }
                    })?;
                }
                self.stage = Stage::Option;
            }
            Stage::Angle => {
                let ang = match &i {
                    Input::Point(p) => {
                        let cur_pt = self.items.get(self.cur).and_then(|it| placement_point(s, *it));
                        match cur_pt {
                            Some(base) => base.angle_to(*p),
                            None => p.y.atan2(p.x),
                        }
                    }
                    Input::Text(t) if !t.trim().is_empty() => {
                        s.angle_settings().direction(t.trim()).ok_or_else(|| EngineError::Other("Requires an angle.".into()))?
                    }
                    Input::Enter => {
                        self.stage = Stage::Option;
                        return Ok(Step::Continue);
                    }
                    _ => return Ok(Step::Continue),
                };
                if let Some(it) = self.items.get(self.cur).copied() {
                    modify_attrib(s, it, |a| {
                        turn_text(&mut a.text, ang);
                        if let Some(m) = &mut a.multiline {
                            m.mtext.rotation = ang;
                        }
                    })?;
                }
                self.stage = Stage::Option;
            }
            Stage::Style => {
                let Some(t) = text else { return Ok(Step::Continue) };
                let t = t.trim();
                if !t.is_empty() {
                    let st =
                        s.doc()?.text_style(t).map(|st| st.name.clone()).ok_or_else(|| EngineError::Other(format!("Cannot find style \"{t}\".")))?;
                    if let Some(it) = self.items.get(self.cur).copied() {
                        modify_attrib(s, it, |a| {
                            if let Some(m) = &mut a.multiline {
                                m.mtext.style.clone_from(&st);
                            }
                            a.text.style = st;
                        })?;
                    }
                }
                self.stage = Stage::Option;
            }
            Stage::ValueKind => match &i {
                Input::Keyword(k) if k == "Change" => self.stage = Stage::Find,
                Input::Keyword(_) | Input::Enter => self.stage = Stage::NewValue,
                _ => return Err(invalid_keyword()),
            },
            Stage::NewValue => {
                let Some(v) = text else { return Ok(Step::Continue) };
                if let Some(it) = self.items.get(self.cur).copied() {
                    editable(s, it.0)?;
                    edit(s, it, |_| Some(v))?;
                }
                self.show_current(s);
                self.stage = Stage::Option;
            }
            Stage::Layer => {
                let Some(t) = text else { return Ok(Step::Continue) };
                let t = t.trim();
                if !t.is_empty() {
                    let name = s.doc()?.layer(t).map(|l| l.name.clone()).ok_or_else(|| EngineError::Other(format!("Cannot find layer \"{t}\".")))?;
                    if let Some(it) = self.items.get(self.cur).copied() {
                        set_props(s, it, |p| p.layer = Some(name))?;
                    }
                }
                self.stage = Stage::Option;
            }
            Stage::Color | Stage::TrueColor => {
                if self.stage == Stage::Color
                    && let Input::Keyword(k) = &i
                {
                    if k == "Truecolor" {
                        self.stage = Stage::TrueColor;
                        return Ok(Step::Continue);
                    }
                    return Err(EngineError::Other("Color books are not available yet.".into()));
                }
                let Some(t) = text else { return Ok(Step::Continue) };
                if !t.trim().is_empty() {
                    let c = match (self.stage, Color::parse(&t)) {
                        (Stage::TrueColor, Some(c @ Color::True(_))) | (Stage::Color, Some(c)) => c,
                        (Stage::TrueColor, _) => return Err(EngineError::Other("Enter three values from 0 to 255, separated by commas.".into())),
                        _ => return Err(EngineError::Other("Enter a color name or a number from 0 to 256.".into())),
                    };
                    if let Some(it) = self.items.get(self.cur).copied() {
                        set_props(s, it, |p| p.color = Some(c))?;
                    }
                }
                self.stage = Stage::Option;
            }
            Stage::Find => match text {
                Some(t) if !t.is_empty() => {
                    self.find = t;
                    self.stage = Stage::Replace;
                }
                Some(_) => return Err(EngineError::Other("Requires the string to change.".into())),
                None => {}
            },
            Stage::Replace => {
                let Some(with) = text else { return Ok(Step::Continue) };
                // Kept until the replacement is made: a refused one (a reference locked or erased since it
                // was chosen) changes nothing and can be retried.
                let find = self.find.clone();
                if self.one_at_a_time {
                    let items: Vec<(Handle, usize)> = self.items.get(self.cur).copied().into_iter().collect();
                    replace_all(s, &items, &find, &with)?;
                    self.show_current(s);
                    self.stage = Stage::Option;
                } else {
                    let n = replace_all(s, &self.items, &find, &with)?;
                    s.echo(format!("{n} attribute{} changed.", if n == 1 { "" } else { "s" }));
                    return Ok(Step::Done);
                }
            }
        }
        Ok(Step::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_is_bounded_and_specs_take_lists() {
        assert_eq!(replaced("a-b-c", "-", "+").as_deref(), Some("a+b+c"));
        assert_eq!(replaced("abc", "x", "y"), None);
        assert_eq!(replaced("aaaa", "a", &"x".repeat(MAX_VALUE)), None);
        assert!(spec_matches("door,WIN*", "window"));
        assert!(spec_matches("\\", ""));
        assert!(!spec_matches("\\", "x"));
    }
}
