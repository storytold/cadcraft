//! Drawing access from LISP: `command`, system variables, entity lists (`entget`, `entmake`,
//! `entmod`, `entdel`, `entlast`, `entnext`, `handent`; non-graphic objects are in
//! [`super::objects`]), selection sets (`ssget` and friends),
//! symbol tables (`tblsearch`, `tblnext`) and unit conversions (`rtos`, `angtos`, `distof`,
//! `angtof`).
//!
//! Entity lists use the DXF groups the file reader and writer use (through
//! [`crate::cmd::file::entity_codec`]), so what `entget` shows is what a DXF file holds, except
//! for angles, which are radians in a list and degrees in a file. Extended data (xdata) is the
//! `-3` group, as in AutoCAD: `(entget ename '("APP" …))` adds `(-3 ("APP" (1000 . "…") …))` for
//! the applications named (wildcards allowed), `entmake` and `entmod` take it, and `regapp`
//! registers an application name.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use std::sync::{Arc, Mutex};

use cadcraft_doc::{Entity, Handle, RawTag, Space, XrefStatus};
use cadcraft_geom::Vec2;
use craft_dxf::Tag;

use super::builtins::args_err;
use super::eval::{Ctx, Flow, Need};
use super::value::{PickSet, RecordName, Value, equal, to_text};
use super::{BlockSlots, LispError};
use crate::{Input, Session};

pub(super) fn arity(a: &[Value], min: usize, max: usize) -> Result<(), LispError> {
    if a.len() < min {
        return Err(args_err(true));
    }
    if a.len() > max {
        return Err(args_err(false));
    }
    Ok(())
}

pub(super) fn ename(v: &Value) -> Result<Handle, LispError> {
    match v {
        Value::Ename(h) => Ok(*h),
        other => Err(LispError::bad_arg("lentityp", other)),
    }
}

pub(super) fn string(v: &Value) -> Result<String, LispError> {
    match v {
        Value::Str(s) => Ok(s.to_string()),
        other => Err(LispError::bad_arg("stringp", other)),
    }
}

fn pickset(v: &Value) -> Result<PickSet, LispError> {
    match v {
        Value::PickSet(p) => Ok(p.clone()),
        other => Err(LispError::bad_arg("lselsetp", other)),
    }
}

fn new_pickset(ctx: &mut Ctx<'_>, items: Vec<Handle>) -> Value {
    let id = ctx.env.next_pickset;
    ctx.env.next_pickset = ctx.env.next_pickset.wrapping_add(1);
    Value::PickSet(PickSet { id, items: Arc::new(Mutex::new(items)) })
}

#[cfg(test)]
thread_local! {
    pub(super) static COPIED_HANDLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Read in place. Copying the set for each ssname makes a walk quadratic.
fn with_items<T: Default>(p: &PickSet, read: impl FnOnce(&[Handle]) -> T) -> T {
    p.items.lock().map(|v| read(&v)).unwrap_or_default()
}

fn items(p: &PickSet) -> Vec<Handle> {
    let copy = with_items(p, <[Handle]>::to_vec);
    #[cfg(test)]
    COPIED_HANDLES.set(COPIED_HANDLES.get() + copy.len());
    copy
}

// ---------------- command ----------------

/// `(command arg…)`: arguments go to the command line as typed input: a string starts a command
/// or answers a prompt ("" is Enter), a number or a point is entered, an entity name or a
/// selection set picks objects (a name, alone or with a point as `entsel` gives it, also answers
/// a prompt picking one object: [`Session::input_object`]), and `pause` waits for the user. A
/// command not finished by the arguments stays active for the next `command` call. No
/// arguments: cancel the active command. Whatever it feeds is the program's input
/// ([`crate::Origin::Program`]): the command it starts here, and the one a `'command` token
/// starts while another command runs, never open a dialog.
pub fn command(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    if a.is_empty() {
        if ctx.s.running.is_some() {
            ctx.s.cancel();
        }
        return Ok(Flow::Value(Value::Nil));
    }
    for (i, arg) in a.iter().enumerate() {
        match arg {
            Value::Nil => {}
            Value::Str(s) if &**s == "\\" => {
                // `pause`: the user answers this prompt, then the rest goes in.
                if ctx.s.running.is_some() {
                    let rest = a[i + 1..].to_vec();
                    let f = super::eval::lookup(ctx.env, &super::value::Sym::new("COMMAND"));
                    return Ok(if rest.is_empty() { Flow::Wait(Need::Pause) } else { Flow::WaitThen(Need::Pause, f, rest) });
                }
            }
            Value::Str(s) => {
                let r = if ctx.s.running.is_none() {
                    if s.trim().is_empty() { Ok(()) } else { ctx.s.start_programmatic(&command_line_form(s)) }
                } else if s.is_empty() {
                    ctx.s.input(Input::Enter)
                } else {
                    ctx.s.typed(s)
                };
                if let Err(e) = r {
                    ctx.s.echo(e.to_string());
                }
            }
            Value::Int(_) | Value::Real(_) => {
                if ctx.s.running.is_some() {
                    let text = match arg {
                        Value::Int(n) => n.to_string(),
                        Value::Real(r) => format!("{r}"),
                        _ => String::new(),
                    };
                    if let Err(e) = ctx.s.typed(&text) {
                        ctx.s.echo(e.to_string());
                    }
                }
            }
            Value::Ename(h) => named(ctx.s, *h, None),
            // An INSERT's record (#1660) is no object of the drawing: it picks nothing.
            Value::Record(_) => feed(ctx.s, Input::Pick(Vec::new())),
            Value::PickSet(p) => feed(ctx.s, Input::Pick(items(p))),
            Value::Cons(_) => {
                if let Some(p) = arg.as_point() {
                    if ctx.s.running.is_some()
                        && let Err(e) = ctx.s.input_lisp_point(p, arg.iter().nth(2).is_some())
                    {
                        ctx.s.echo(e.to_string());
                    }
                } else if let Value::Ename(h) = arg.car() {
                    // An `entsel` result: (ename point).
                    // The pick point is what `entsel` gave: a UCS point, like the ones above.
                    let frame = ctx.s.input_ucs();
                    named(ctx.s, h, arg.cdr().car().as_point().map(|p| frame.to_wcs(Vec2::new(p[0], p[1]))));
                } else {
                    return Err(LispError::bad_arg("command argument", arg));
                }
            }
            other => return Err(LispError::bad_arg("command argument", other)),
        }
        // The routine belongs to its drawing: once a command of its own (NEW, CLOSE) has
        // made another one current and ended, nothing more of it may run there, the rest of
        // this call included. A quit passes `vl-catch-all-apply`; the run ends it as a notice.
        if ctx.s.running.is_none() && ctx.s.lisp_left_its_drawing() {
            return Err(LispError::quit(super::LEFT_DRAWING));
        }
    }
    Ok(Flow::Value(Value::Nil))
}

/// The command `command` starts for `name`: BLOCK (any of its names, with or without `'`, `_`/`.`)
/// starts its command-line form -BLOCK, which erases the selected objects once the block is
/// defined; typed at Command:, BLOCK converts them into a reference. Only BLOCK is mapped: other
/// dash twins (-ARRAY…) are not what `command` runs for the plain name.
fn command_line_form(name: &str) -> String {
    let trimmed = name.trim();
    let (prefix, rest) = match trimmed.strip_prefix('\'') {
        Some(rest) => ("'", rest),
        None => ("", trimmed),
    };
    let id = crate::cmd::resolve_alias(&rest.trim_start_matches(['_', '.']).to_ascii_lowercase());
    if id == "block" { format!("{prefix}-block") } else { name.to_string() }
}

fn feed(s: &mut Session, input: Input) {
    if s.running.is_some()
        && let Err(e) = s.input(input)
    {
        s.echo(e.to_string());
    }
}

fn named(s: &mut Session, h: Handle, at: Option<Vec2>) {
    if s.running.is_some()
        && let Err(e) = s.input_object(h, at)
    {
        s.echo(e.to_string());
    }
}

// ---------------- system variables ----------------

/// A JSON value as LISP: integers, reals, strings, lists (points).
pub fn from_json(v: &serde_json::Value) -> Value {
    match v {
        serde_json::Value::Null => Value::Nil,
        serde_json::Value::Bool(b) => Value::Int(i32::from(*b)),
        serde_json::Value::Number(n) => match n.as_i64().and_then(|i| i32::try_from(i).ok()) {
            Some(i) => Value::Int(i),
            None => Value::Real(n.as_f64().unwrap_or(0.0)),
        },
        serde_json::Value::String(s) => Value::str(s),
        serde_json::Value::Array(items) => Value::list(items.iter().map(from_json).collect::<Vec<_>>()),
        serde_json::Value::Object(_) => Value::str(&v.to_string()),
    }
}

/// A LISP value as JSON (for `setvar`), bounded so a shared cons structure cannot expand into
/// exponentially many owned array elements before the setter can reject it (CWE-400).
///
/// Largest number of elements it may expand, and the deepest nesting it follows.
const TO_JSON_BUDGET: u64 = 2_000_000;
const TO_JSON_MAX_DEPTH: usize = 256;

/// Convert a LISP value to owned JSON within element and nesting limits.
/// Return `None` before a shared cons structure can expand beyond the remaining budget.
fn to_json_bounded(v: &Value, depth: usize, budget: &mut u64) -> Option<serde_json::Value> {
    if depth > TO_JSON_MAX_DEPTH || *budget == 0 {
        return None;
    }
    *budget -= 1;
    Some(match v {
        Value::Nil => serde_json::Value::Null,
        Value::Int(i) => serde_json::json!(i),
        Value::Real(r) => serde_json::json!(r),
        Value::Str(s) => {
            // A string is copied whole each time it occurs: it spends the allowance by its length
            // (one unit per 16 bytes, so about 32 MB in all), shared or not.
            *budget = budget.checked_sub(s.len() as u64 / 16)?;
            serde_json::json!(&**s)
        }
        Value::Cons(_) => {
            let mut arr = Vec::new();
            for x in v.iter() {
                arr.push(to_json_bounded(&x, depth + 1, budget)?);
            }
            serde_json::Value::Array(arr)
        }
        other => serde_json::json!(to_text(other, false)),
    })
}

/// Angle variables CADCraft reports and takes in degrees, as the SETVAR command shows them, which
/// AutoLISP's `getvar` and `setvar` give and take in radians, as AutoCAD 2024's do: each of these
/// set to 30 by the SETVAR command, or to `(/ pi 6)` by `setvar`, reads 0.5235987755982987.
/// VIEWTWIST is read-only, so only `getvar` applies to it.
const RADIAN_VARS: [&str; 7] = ["ANGBASE", "CHAMFERD", "DIMJOGANG", "HPANG", "POLARANG", "SNAPANG", "VIEWTWIST"];

fn in_radians(name: &str) -> bool {
    RADIAN_VARS.iter().any(|v| v.eq_ignore_ascii_case(name.trim()))
}

pub fn getvar(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let name = string(&a[0])?;
    Ok(Flow::Value(match crate::sysvars::get(ctx.s, &name) {
        Some(serde_json::Value::Number(n)) if in_radians(&name) => Value::Real(n.as_f64().unwrap_or(0.0).to_radians()),
        Some(serde_json::Value::Object(o)) if o.contains_key("x") => point_list(&o, &name),
        v => v.map(|v| from_json(&v)).unwrap_or_default(),
    }))
}

/// Header point variables are stored as `{x, y, z}`; AutoLISP gives a point list. LIMMIN, LIMMAX,
/// SNAPBASE and HPORIGIN are 2D points, so they lose z; the rest (INSBASE, UCSORG, ...) keep all three.
fn point_list(o: &serde_json::Map<String, serde_json::Value>, name: &str) -> Value {
    let coord = |k: &str| Value::Real(o.get(k).and_then(serde_json::Value::as_f64).unwrap_or(0.0));
    let planar = ["LIMMIN", "LIMMAX", "SNAPBASE", "HPORIGIN"].iter().any(|v| v.eq_ignore_ascii_case(name.trim()));
    if planar { Value::list(vec![coord("x"), coord("y")]) } else { Value::list(vec![coord("x"), coord("y"), coord("z")]) }
}

/// Set a system variable after bounded JSON conversion, reporting invalid or oversized values as LISP errors.
pub fn setvar(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let name = string(&a[0])?;
    let mut budget: u64 = TO_JSON_BUDGET;
    let Some(json) = to_json_bounded(&a[1], 0, &mut budget) else {
        return Err(LispError::new(format!("AutoCAD variable setting rejected: {} value too large", to_text(&a[0], true))));
    };
    let json = match json {
        serde_json::Value::Number(n) if in_radians(&name) => serde_json::json!(n.as_f64().unwrap_or(0.0).to_degrees()),
        other => other,
    };
    match crate::sysvars::set(ctx.s, &name, &json) {
        Ok(()) => Ok(Flow::Value(a[1].clone())),
        Err(_) => Err(LispError::new(format!("AutoCAD variable setting rejected: {} {}", to_text(&a[0], true), to_text(&a[1], true)))),
    }
}

// ---------------- entity lists ----------------

/// Groups whose value is a point: 10–18, 110–112, 210, 1010–1013 (x), with y and z 10 and 20
/// higher.
fn point_group(code: i32) -> bool {
    (10..=18).contains(&code) || (110..=112).contains(&code) || code == 210 || (1010..=1013).contains(&code)
}

/// Groups 50–58 are angles: degrees in a DXF file, radians in entity lists (DXF Reference,
/// group code value types). `f` converts each one; an MTEXT's 50 after its column type (75) is
/// a column height.
pub(super) fn convert_angles(kind: &str, tags: &mut [Tag], f: fn(f64) -> f64) {
    let mtext = kind.eq_ignore_ascii_case("MTEXT");
    for t in tags {
        if mtext && t.code == 75 {
            break;
        }
        if !(50..=58).contains(&t.code) {
            continue;
        }
        let v = match t.value {
            craft_dxf::Value::Real(r) => r,
            craft_dxf::Value::Int(i) => i as f64,
            _ => continue,
        };
        t.value = craft_dxf::Value::Real(f(v));
    }
}

fn tag_value(t: &Tag) -> Value {
    match &t.value {
        craft_dxf::Value::Str(s) | craft_dxf::Value::Hex(s) | craft_dxf::Value::Invalid(s) => Value::str(s),
        craft_dxf::Value::Real(r) => Value::Real(*r),
        craft_dxf::Value::Int(i) => Value::Int(i32::try_from(*i).unwrap_or(if *i < 0 { i32::MIN } else { i32::MAX })),
        craft_dxf::Value::Bool(b) => Value::Int(i32::from(*b)),
    }
}

/// DXF groups as an association list: points combined into lists `(10 x y z)`.
pub(super) fn groups_to_list(tags: &[Tag]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(t) = tags.get(i) {
        if point_group(t.code) {
            let x = tag_value(t).as_number().unwrap_or(0.0);
            let y = tags.get(i + 1).filter(|n| n.code == t.code + 10).and_then(|n| tag_value(n).as_number());
            let z = tags.get(i + 2).filter(|n| n.code == t.code + 20 && y.is_some()).and_then(|n| tag_value(n).as_number());
            match (y, z) {
                (Some(y), Some(z)) => {
                    out.push(Value::list(vec![Value::Int(t.code), Value::Real(x), Value::Real(y), Value::Real(z)]));
                    i += 3;
                }
                (Some(y), None) => {
                    out.push(Value::list(vec![Value::Int(t.code), Value::Real(x), Value::Real(y)]));
                    i += 2;
                }
                _ => {
                    out.push(Value::cons(Value::Int(t.code), Value::Real(x)));
                    i += 1;
                }
            }
            continue;
        }
        out.push(Value::cons(Value::Int(t.code), tag_value(t)));
        i += 1;
    }
    out
}

/// The most string bytes an entity list may hold (counted per occurrence, shared or not).
const MAX_GROUP_TEXT: usize = 32 << 20;

/// An association list back to DXF groups (points split into x, y, z groups). The type
/// (`0`), the entity name (`-1`), the owner of a record (`-2`) and of the entity (`330`), the
/// handle (`5`) and the layout (`410`) are left out: they aren't the entity's to set. So are the
/// groups of an application-defined group (`102 "{..."` to `102 "}"`): their codes are the
/// application's, and without the delimiters the reader would take them for the entity's own
/// layer, colour, visibility and so on. A group never closed runs to the end of the list, as in
/// a file. Each item must still be a group pair.
fn list_to_groups(list: &Value) -> Result<(String, Vec<Tag>), LispError> {
    let mut kind = None;
    let mut tags = Vec::new();
    let mut text_left = MAX_GROUP_TEXT;
    let mut in_app = false;
    for item in list.iter() {
        let Value::Cons(c) = &item else { return Err(LispError::bad_arg("listp", &item)) };
        let Value::Int(code) = c.car else { return Err(LispError::bad_arg("fixnump", &c.car)) };
        let v = c.cdr.clone();
        if code == 102 {
            in_app = matches!(&v, Value::Str(s) if s.starts_with('{'));
            continue;
        }
        if in_app {
            continue;
        }
        match code {
            0 => {
                kind = Some(match &v {
                    Value::Str(s) => s.to_ascii_uppercase(),
                    other => return Err(LispError::bad_arg("stringp", other)),
                })
            }
            -1 | -2 | -3 | 5 | 330 | 360 | 410 => {}
            _ if point_group(code) && matches!(v, Value::Cons(_)) => {
                let p = v.as_point().ok_or_else(|| LispError::bad_arg("2D/3D point", &v))?;
                tags.push(Tag::f(code, p[0]));
                tags.push(Tag::f(code + 10, p[1]));
                tags.push(Tag::f(code + 20, p[2]));
            }
            _ => tags.push(match &v {
                Value::Int(i) => Tag::i(code, i64::from(*i)),
                Value::Real(r) => Tag::f(code, *r),
                Value::Str(s) => {
                    // Each occurrence of a shared string becomes its own copy in the tag.
                    text_left = text_left.checked_sub(s.len()).ok_or_else(|| LispError::new("out of memory: the entity list holds too much text"))?;
                    Tag::s(code, &**s)
                }
                Value::Ename(h) => Tag::s(code, h.hex()),
                other => return Err(LispError::bad_arg("DXF group value", other)),
            }),
        }
    }
    Ok((kind.ok_or_else(|| LispError::new("bad DXF group: no entity type (0)"))?, tags))
}

fn codec() -> Result<&'static crate::cmd::file::EntityCodec, LispError> {
    crate::cmd::file::entity_codec().ok_or_else(|| LispError::new("entity lists are not available in this build"))
}

fn space_of(d: &cadcraft_doc::Drawing, h: Handle) -> Option<Space> {
    d.space_of(h)
}

// ---------------- an INSERT's ATTRIBs and SEQEND ----------------

/// The most names one drawing's LISP holds for an INSERT's records at once: a routine can't fill
/// memory by walking. At the limit `entnext` gives no *new* name (`nil`) until names end (an
/// erased reference, Undo, ATTSYNC) and make room; the names already given still hold.
const MAX_RECORD_NAMES: usize = 65_536;

/// What a name given to an INSERT's ATTRIB or SEQEND stands for, while it holds.
struct Record {
    owner: Handle,
    /// The record's place after the INSERT's own: an ATTRIB's index, or `attribs.len()` for the
    /// SEQEND.
    slot: usize,
    /// The ATTRIB's tag, which can be empty. A SEQEND has no tag.
    tag: Option<String>,
}

impl Record {
    /// Whether the reference still has the same kind of record in this slot, with the same tag.
    fn holds(&self, attribs: &[cadcraft_doc::Attrib]) -> bool {
        match (attribs.get(self.slot), self.tag.as_deref()) {
            (Some(a), Some(tag)) => a.tag.eq_ignore_ascii_case(tag),
            (None, None) => self.slot == attribs.len(),
            _ => false,
        }
    }
}

/// The names a drawing's LISP gave to INSERTs' ATTRIBs and SEQENDs (#1660). These records have no
/// handle of their own in the drawing, and their names are not handles ([`RecordName`]): nothing
/// a drawing, a copy of it or another session gives out can ever be one. A name holds while its
/// reference keeps the record in that place with that tag, in the drawing's name epoch it was
/// given in (`DocState::expire_names`); otherwise it names nothing (`nil`), never another record.
#[derive(Default)]
pub(crate) struct RecordNames {
    /// Names by INSERT and then by slot. Removing an INSERT ends all its names, even after a
    /// change to the length of its attribute run.
    by_owner: HashMap<Handle, HashMap<usize, RecordName>>,
    /// What each name that still holds stands for, by its number.
    by_name: HashMap<u64, Record>,
    /// The drawing's name epoch the names were given in.
    epoch: u64,
}

impl RecordNames {
    /// Forget every name once the drawing's name epoch moved on: the records they named may be
    /// gone or rebuilt.
    fn expire(&mut self, epoch: u64) {
        if self.epoch != epoch {
            self.by_owner.clear();
            self.by_name.clear();
            self.epoch = epoch;
        }
    }

    /// Drop the name numbered `id`: it names nothing from now on.
    fn retire(&mut self, id: u64) {
        if let Some(r) = self.by_name.remove(&id)
            && let Some(slots) = self.by_owner.get_mut(&r.owner)
            && slots.get(&r.slot).is_some_and(|n| n.id == id)
        {
            slots.remove(&r.slot);
            if slots.is_empty() {
                self.by_owner.remove(&r.owner);
            }
        }
    }

    /// End the names of the removed reference. Restoring it does not revive any of its names.
    pub(crate) fn erased(&mut self, e: &Entity) {
        if let Some(slots) = self.by_owner.remove(&e.handle) {
            for n in slots.into_values() {
                self.by_name.remove(&n.id);
            }
        }
    }

    /// How many names hold now (tests).
    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.by_name.len()
    }

    /// The INSERT and place `name` stands for in `d` now. A name that no longer holds is dropped:
    /// it names nothing from then on, also if its record comes back.
    fn lookup(&mut self, epoch: u64, d: &cadcraft_doc::Drawing, name: RecordName) -> Option<(Handle, usize)> {
        self.expire(epoch);
        let r = self.by_name.get(&name.id)?;
        let at = insert_attribs(d, r.owner).filter(|attribs| r.holds(attribs)).map(|_| (r.owner, r.slot));
        if at.is_none() {
            self.retire(name.id);
        }
        at
    }

    /// The name of record `slot` after INSERT `owner`'s own (its attributes, then its SEQEND),
    /// given now if it has none that holds: the same one while the record holds, so a repeated
    /// walk is stable. None past the SEQEND, at the limit of names, or when the numbers run out.
    fn name(&mut self, epoch: u64, attribs: &[cadcraft_doc::Attrib], owner: Handle, slot: usize) -> Option<RecordName> {
        self.expire(epoch);
        if let Some(n) = self.by_owner.get(&owner).and_then(|slots| slots.get(&slot)).copied() {
            if self.by_name.get(&n.id).is_some_and(|r| r.holds(attribs)) {
                return Some(n);
            }
            self.retire(n.id);
        }
        let tag = match attribs.get(slot) {
            Some(a) => Some(a.tag.clone()),
            None if slot == attribs.len() => None,
            None => return None,
        };
        if self.by_name.len() >= MAX_RECORD_NAMES {
            return None;
        }
        let name = RecordName::fresh(owner)?;
        self.by_owner.entry(owner).or_default().insert(slot, name);
        self.by_name.insert(name.id, Record { owner, slot, tag });
        Some(name)
    }
}

/// The attributes of the block reference `h` in `d` (none for anything else, and for a reference
/// with no attributes: an empty run of records is not written).
fn insert_attribs(d: &cadcraft_doc::Drawing, h: Handle) -> Option<&[cadcraft_doc::Attrib]> {
    match d.entity(h).map(|e| &e.kind) {
        Some(cadcraft_doc::EntityKind::Insert(i)) if !i.attribs.is_empty() => Some(&i.attribs),
        _ => None,
    }
}

/// The drawing and its name epoch, without holding a borrow of the session.
fn doc_and_epoch(ctx: &Ctx<'_>) -> Option<(Arc<cadcraft_doc::Drawing>, u64)> {
    let st = ctx.s.state().ok()?;
    Some((st.doc.clone(), st.names_epoch))
}

/// The INSERT and record the name `name` stands for now (none when it no longer holds).
fn record_of(ctx: &mut Ctx<'_>, name: RecordName) -> Option<(Handle, usize)> {
    let (d, epoch) = doc_and_epoch(ctx)?;
    ctx.s.record_names()?.lookup(epoch, &d, name)
}

/// The name of record `slot` after INSERT `owner`'s own (#1660): an ATTRIB, or its SEQEND (one
/// past the last attribute). None when it has no such record, when the host has no record
/// mapping, or when no name is left to give.
fn name_record(ctx: &mut Ctx<'_>, owner: Handle, slot: usize) -> Option<RecordName> {
    crate::cmd::file::entity_sub_record()?;
    let (d, epoch) = doc_and_epoch(ctx)?;
    let attribs = insert_attribs(&d, owner)?;
    ctx.s.record_names()?.name(epoch, attribs, owner, slot)
}

/// An entity list: `head` (its name, type and, for an INSERT's record, its owner), then the
/// groups of its record with the layout name after the AcDbEntity marker, as AutoCAD lists it.
/// The layout is the one object `at` is in; without a layout of its own (an entity of a block
/// definition) it has none.
fn entity_list(d: &cadcraft_doc::Drawing, mut items: Vec<Value>, at: Handle, tags: &[Tag], in_block: bool) -> Value {
    let layout = match space_of(d, at) {
        Some(Space::Paper(name)) => name,
        _ => "Model".into(),
    };
    let mut placed_layout = in_block;
    for v in groups_to_list(tags) {
        // The layout name follows the AcDbEntity marker, as AutoCAD lists it.
        let after_marker = !placed_layout && v.car().as_number() == Some(100.0) && matches!(v.cdr(), Value::Str(ref s) if &**s == "AcDbEntity");
        items.push(v);
        if after_marker {
            items.push(Value::cons(Value::Int(410), Value::str(&layout)));
            placed_layout = true;
        }
    }
    Value::list(items)
}

/// The list of record `slot` of the reference `owner` named `name`: the DXF writer's record,
/// its name (`-1`), type (`0`) and reference (`-2`). None when the host has no record mapping.
fn record_list(d: &cadcraft_doc::Drawing, name: RecordName, owner: Handle, slot: usize) -> Option<(Value, Vec<Tag>)> {
    let e = d.entity(owner)?;
    let (kind, mut tags) = (crate::cmd::file::entity_sub_record()?)(d, e, slot)?;
    convert_angles(&kind, &mut tags, f64::to_radians);
    let head = vec![
        Value::cons(Value::Int(-1), Value::Record(name)),
        Value::cons(Value::Int(0), Value::str(&kind)),
        Value::cons(Value::Int(-2), Value::Ename(owner)),
    ];
    Some((entity_list(d, head, owner, &tags, false), tags))
}

/// `entget` of an INSERT's ATTRIB or SEQEND (#1660), while `name` names one.
fn record_entget(ctx: &mut Ctx<'_>, name: RecordName) -> Option<Value> {
    let (owner, slot) = record_of(ctx, name)?;
    let d = ctx.s.doc().ok()?;
    record_list(d, name, owner, slot).map(|(list, _)| list)
}

/// What an ATTRIB's submitted list asks to change: `Some(None)` when it asks for nothing, and
/// `Some(Some(value))` for its value (group 1). `None` when it asks for any other edit: a group
/// added, dropped, moved or changed other than the attribute's own value.
fn value_edit(now: &[Tag], asked: &[Tag]) -> Option<Option<String>> {
    if now.len() != asked.len() {
        return None;
    }
    let mut value = None;
    let mut seen = false;
    for (n, a) in now.iter().zip(asked) {
        if n.code != a.code {
            return None;
        }
        if n.code == 1 {
            // A multiline attribute's embedded text has a group 1 of its own, after its marker
            // (101): only the attribute's value, before it, may differ.
            match (&n.value, &a.value) {
                (craft_dxf::Value::Str(old), craft_dxf::Value::Str(new)) if !seen => {
                    seen = true;
                    if old != new {
                        value = Some(new.clone());
                    }
                }
                _ if n == a => {}
                _ => return None,
            }
        } else if n != a {
            return None;
        }
    }
    Some(value)
}

/// The submitted list has the items `entget` would return, in order, except at group 1 (the
/// value): `value_edit` checks which group 1 may differ. Every other group, including the ones
/// an entity cannot set (`-2`, `5`, `330`, `360`, `410`, `102`), must be the same.
fn only_value_diff(expected: &Value, asked: &Value) -> bool {
    let (mut expected, mut asked) = (expected.iter(), asked.iter());
    loop {
        match (expected.next(), asked.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) => {
                let code = x.car().as_number();
                if code != y.car().as_number() {
                    return false;
                }
                if code != Some(1.0) && !equal(&x, &y, 0.0) {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

/// `entmod` of the INSERT's record `name` stands for (#1660): only an ATTRIB's value may change,
/// the group 1 value; its tag, place, flags and properties are the reference's. A SEQEND holds
/// nothing to change, and a name that no longer holds names nothing: both give `nil`, the drawing
/// as it is.
fn entmod_attrib(ctx: &mut Ctx<'_>, list: &Value, name: RecordName) -> Value {
    let Some((owner, slot)) = record_of(ctx, name) else { return Value::Nil };
    // An outer list with an atom tail is not the list `entget` returned: iterating it would drop
    // the tail and accept the malformed list. The group pairs inside are dotted, as DXF has them.
    if !list.is_list() {
        return Value::Nil;
    }
    let Ok((kind, asked)) = list_to_groups(list) else { return Value::Nil };
    if !kind.eq_ignore_ascii_case("ATTRIB") {
        return Value::Nil;
    }
    let Ok(d) = ctx.s.doc() else { return Value::Nil };
    if crate::cmd::blocks::refedit::locked(d, owner) {
        return Value::Nil;
    }
    let Some((expected, now)) = record_list(d, name, owner, slot) else { return Value::Nil };
    // The type, layout, owner, handle and any other group are not the attribute's to change: a
    // list that differs from `entget` anywhere but its group 1 value is refused (a SEQEND's
    // list too), the drawing untouched.
    if !only_value_diff(&expected, list) {
        return Value::Nil;
    }
    match value_edit(&now, &asked) {
        None => Value::Nil,
        Some(None) => list.clone(),
        Some(Some(value)) => {
            let ok = ctx.s.doc_mut().is_ok_and(|d| {
                d.modify_entity(owner, |e| {
                    if let cadcraft_doc::EntityKind::Insert(i) = &mut e.kind
                        && let Some(a) = i.attribs.get_mut(slot)
                    {
                        crate::cmd::blocks::attedit::set_value(&mut a.text, value.clone());
                    }
                })
                .is_ok()
            });
            if ok {
                ctx.s.touch();
            }
            if ok {
                // Return the record as it now stands (its group 10 may have moved
                // with the baseline recompute), not the submitted list. Deliberate
                // divergence from the other entmod paths, which return the argument:
                // a submitted list here would present a stale group 10 that the
                // next entget contradicts. (Not checked against AutoCAD.)
                match ctx.s.doc().ok().and_then(|d| record_list(d, name, owner, slot)) {
                    Some((fresh, _)) => fresh,
                    None => Value::Nil,
                }
            } else {
                Value::Nil
            }
        }
    }
}

pub fn entget(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 2)?;
    // An INSERT's ATTRIB or SEQEND (#1660) is not an entity of the drawing: its name reaches it.
    if let Value::Record(r) = &a[0] {
        return Ok(Flow::Value(record_entget(ctx, *r).unwrap_or_default()));
    }
    let h = ename(&a[0])?;
    // The applications whose xdata to list: names or wildcard patterns ("*": every application).
    let apps: Option<Vec<String>> = match a.get(1) {
        None | Some(Value::Nil) => None,
        Some(v) if v.is_list() => Some(v.iter().map(|x| string(&x)).collect::<Result<_, _>>()?),
        Some(other) => return Err(LispError::bad_arg("listp", other)),
    };
    let drawn = ctx.s.doc().is_ok_and(|d| d.entity(h).is_some());
    let from_block = if drawn { None } else { block_entity(ctx, h) };
    let Ok(d) = ctx.s.doc() else { return Ok(Flow::Value(Value::Nil)) };
    // An entity of a block definition (#1700) has no layout.
    let (e, in_block) = match (d.entity(h), &from_block) {
        (Some(e), _) => (e, false),
        (None, Some(e)) => (e, true),
        // Not an entity: a table record, layout or dictionary (#1659, #1661).
        (None, None) => return Ok(Flow::Value(super::objects::entget(ctx, h))),
    };
    let (kind, mut tags) = (codec()?.groups)(d, e);
    let xdata = apps.map(|apps| xdata_to_list(&e.common.xdata, &apps)).filter(|v| !v.is_nil());
    convert_angles(&kind, &mut tags, f64::to_radians);
    let head = vec![Value::cons(Value::Int(-1), Value::Ename(h)), Value::cons(Value::Int(0), Value::str(&kind))];
    let mut items = entity_list(d, head, h, &tags, in_block).to_vec();
    if let Some(x) = xdata {
        items.push(Value::cons(Value::Int(-3), x));
    }
    Ok(Flow::Value(Value::list(items)))
}

/// A group kept raw, typed by its code (so a 1070 lists as an integer, a 1040 as a real, and a
/// 1071 as a real per AutoLISP's `entget`, though the file holds a 32-bit integer).
fn typed_tag(r: &RawTag) -> Tag {
    use craft_dxf::{Kind, Value as V, kind_of};
    let v = r.value.trim();
    let value = if r.code == 1071 {
        v.parse::<i64>().ok().map(|n| V::Real(n as f64))
    } else {
        match kind_of(r.code) {
            Kind::Real => v.parse::<f64>().ok().filter(|x| x.is_finite()).map(V::Real),
            Kind::Int16 | Kind::Int32 | Kind::Int64 => v.parse::<i64>().ok().map(V::Int),
            Kind::Bool => v.parse::<i64>().ok().map(|x| V::Bool(x != 0)),
            Kind::Hex => Some(V::Hex(v.to_string())),
            Kind::Str => None,
        }
    };
    Tag::new(r.code, value.unwrap_or_else(|| V::Str(r.value.clone())))
}

/// The `-3` group's value: `(("APP" (1000 . "…") (1070 . 3) (1010 x y z) …) …)` for the
/// applications of `xdata` matching one of `patterns` (any case; `wcmatch` wildcards).
fn xdata_to_list(xdata: &[RawTag], patterns: &[String]) -> Value {
    let patterns: Vec<String> = patterns.iter().map(|p| p.trim().to_ascii_uppercase()).collect();
    // A file may hold several runs of one application, `ACME` and `acme` among them; they are
    // one application to `set_xdata_app`, so they are one list here (first spelling, all the
    // groups), or `(entmod (entget e '("*")))` would keep only the last run.
    let mut apps: Vec<(&str, Vec<RawTag>)> = Vec::new();
    for (name, groups) in cadcraft_doc::xdata_apps(xdata) {
        let up = name.to_ascii_uppercase();
        if !patterns.iter().any(|p| super::builtins::wild_match(&up, p)) {
            continue;
        }
        match apps.iter_mut().find(|(app, _)| app.eq_ignore_ascii_case(name)) {
            Some((_, all)) => all.extend_from_slice(groups),
            None => apps.push((name, groups.to_vec())),
        }
    }
    let lists: Vec<Value> = apps
        .into_iter()
        .map(|(name, groups)| {
            let tags: Vec<Tag> = groups.iter().map(typed_tag).collect();
            Value::list_with_tail(vec![Value::str(name)], Value::list(groups_to_list(&tags)))
        })
        .collect();
    Value::list(lists)
}

/// The applications of a list's `-3` group, each with its groups (checked as xdata): `None`
/// when the list has no `-3`. An application with no groups removes its data in `entmod`. The
/// reserved applications (written from the model) are refused unless `allowed` names them.
fn xdata_from_list(list: &Value, allowed: &[&str]) -> Result<Option<Vec<(String, Vec<RawTag>)>>, LispError> {
    let Some(x) = list.iter().find(|v| v.car().as_number() == Some(-3.0)).map(|v| v.cdr()) else { return Ok(None) };
    // `(-3 . 7)` is not a list of applications: refused, not read as "no applications".
    if !x.is_list() {
        return Err(LispError::bad_arg("listp", &x));
    }
    let bad = |what: &str| LispError::new(format!("bad DXF group: {what}"));
    let mut out = Vec::new();
    for app in x.iter() {
        let name = match app.car() {
            Value::Str(s) => s.to_string(),
            other => return Err(LispError::bad_arg("stringp", &other)),
        };
        cadcraft_doc::check_xdata_app_name(&name).map_err(|e| bad(&e.to_string()))?;
        if cadcraft_doc::is_reserved_xdata_app(&name) && !allowed.iter().any(|a| a.eq_ignore_ascii_case(name.trim())) {
            return Err(bad(&format!("xdata application {name} is reserved")));
        }
        // The application's groups must be a proper list too: `("ACME" . 7)` would otherwise
        // read as "no groups" and remove the data in `entmod`, and a dotted tail after real
        // groups would be dropped.
        let tail = app.cdr();
        if !tail.is_list() {
            return Err(LispError::bad_arg("listp", &tail));
        }
        let mut groups: Vec<RawTag> = Vec::new();
        for g in tail.iter() {
            if groups.len() >= cadcraft_doc::MAX_XDATA_GROUPS {
                return Err(bad("too many xdata groups"));
            }
            let Value::Cons(c) = &g else { return Err(LispError::bad_arg("consp", &g)) };
            let Value::Int(code) = c.car else { return Err(LispError::bad_arg("fixnump", &c.car)) };
            match &c.cdr {
                Value::Cons(_) if (1010..=1013).contains(&code) => {
                    let p = c.cdr.as_point().ok_or_else(|| LispError::bad_arg("3D point", &c.cdr))?;
                    if p.iter().any(|v| !v.is_finite()) {
                        return Err(bad("xdata point must be finite"));
                    }
                    groups.push(RawTag { code, value: craft_dxf::format_real(p[0]) });
                    groups.push(RawTag { code: code + 10, value: craft_dxf::format_real(p[1]) });
                    groups.push(RawTag { code: code + 20, value: craft_dxf::format_real(p[2]) });
                }
                Value::Int(i) => groups.push(RawTag { code, value: i.to_string() }),
                Value::Real(r) if code == 1071 => {
                    if r.is_finite() && r.fract() == 0.0 && *r >= f64::from(i32::MIN) && *r <= f64::from(i32::MAX) {
                        groups.push(RawTag { code, value: (*r as i32).to_string() });
                    } else {
                        return Err(bad("group 1071 must be a 32-bit integer"));
                    }
                }
                Value::Real(r) => groups.push(RawTag { code, value: craft_dxf::format_real(*r) }),
                Value::Str(s) => groups.push(RawTag { code, value: s.to_string() }),
                Value::Ename(h) => groups.push(RawTag { code, value: h.hex() }),
                other => return Err(LispError::bad_arg("DXF group value", other)),
            }
        }
        cadcraft_doc::check_xdata_groups(&groups).map_err(|e| bad(&e.to_string()))?;
        out.push((name, groups));
    }
    Ok(Some(out))
}

/// `(regapp "name")`: register an application for xdata. The name when it is new, nil when it
/// is already registered (by `regapp` or by xdata an object carries) or invalid. Saving writes
/// an APPID record for every application with xdata, so nothing else is needed.
pub fn regapp(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let name = string(&a[0])?;
    if cadcraft_doc::check_xdata_app_name(&name).is_err() {
        return Ok(Flow::Value(Value::Nil));
    }
    let up = name.trim().to_ascii_uppercase();
    let known = ctx.env.regapps.contains(&up) || ctx.s.doc().is_ok_and(|d| xdata_app_names(d).contains(&up));
    if known {
        return Ok(Flow::Value(Value::Nil));
    }
    ctx.env.regapps.insert(up);
    Ok(Flow::Value(Value::str(name.trim())))
}

/// The most bytes of text `textbox` measures.
const MAX_TEXTBOX_TEXT: usize = 64 << 10;

/// `(textbox elist)`: the smallest box around a TEXT that `elist` describes (an `entget` list, or
/// a partial one with at least the string, group 1), as its lower-left and upper-right corners
/// relative to the insertion point, the text unrotated and left-justified. Groups the list
/// leaves out take the current text style (TEXTSTYLE) and that style's height (TEXTSIZE when
/// the style's is 0), width factor and obliquing. The text is shaped as it is drawn, so the box
/// is that of the drawn glyphs (control codes such as `%%u` as drawn): its first corner is the
/// insertion point unless letters reach below the baseline or lean left of it. A string that
/// draws nothing (spaces) gives the line's advance by the text height. nil for a list that is
/// not a TEXT.
pub fn textbox(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let list = &a[0];
    let nil = || Ok(Flow::Value(Value::Nil));
    if !matches!(list, Value::Cons(_)) {
        return nil();
    }
    let group = |code: i32| list.iter().find(|p| matches!(p.car(), Value::Int(c) if c == code)).map(|p| p.cdr());
    if group(1).is_none() || group(0).is_some_and(|k| !matches!(&k, Value::Str(s) if s.eq_ignore_ascii_case("TEXT"))) {
        return nil();
    }
    // Shaping makes many points for each character, which the run's string budget does not
    // count: a text too long to measure in bounded memory is an error, not a box.
    if let Some(Value::Str(s)) = group(1)
        && s.len() > MAX_TEXTBOX_TEXT
    {
        return Err(LispError::new(format!("textbox: text longer than {MAX_TEXTBOX_TEXT} bytes")));
    }
    let Ok(d) = ctx.s.doc() else { return nil() };
    let style = match group(7) {
        Some(Value::Str(s)) => s.to_string(),
        _ => d.header.str("TEXTSTYLE", "Standard"),
    };
    let ts = d.text_style(&style).cloned().unwrap_or_default();
    let pair = |c: i32, v: Value| Value::cons(Value::Int(c), v);
    let mut items = vec![pair(0, Value::str("TEXT"))];
    if group(7).is_none() {
        items.push(pair(7, Value::str(&style)));
    }
    if group(40).is_none() {
        let h = if ts.height.is_finite() && ts.height > 0.0 { ts.height } else { d.header.f64("TEXTSIZE", 0.2) };
        items.push(pair(40, Value::Real(h)));
    }
    if group(41).is_none() {
        items.push(pair(41, Value::Real(ts.width_factor)));
    }
    if group(51).is_none() {
        items.push(pair(51, Value::Real(ts.oblique)));
    }
    items.extend(list.iter().filter(|p| !matches!(p.car(), Value::Int(0))));
    let Ok((_, _, cadcraft_doc::EntityKind::Text(t), _)) = entity_from_list(ctx, &Value::list(items)) else { return nil() };
    let t = cadcraft_doc::Text {
        insert: Default::default(),
        align_pt: None,
        rotation: 0.0,
        halign: cadcraft_doc::HAlign::Left,
        valign: cadcraft_doc::VAlign::Baseline,
        backwards: false,
        upside_down: false,
        ..t
    };
    let Ok(d) = ctx.s.doc() else { return nil() };
    // The line's box runs from the font's descent to the text height over the advance; the
    // drawn points give the smallest box. With nothing drawn, the advance from the baseline up.
    let (sh, line) = cadcraft_render::place_text_entity(d, &t, &t.value);
    let mut b = cadcraft_geom::Bounds2::from_points(sh.strokes.iter().flatten().chain(sh.glyphs.iter().flatten().flatten()).copied());
    if b.is_empty() {
        b = cadcraft_geom::Bounds2::from_points([cadcraft_geom::Vec2::new(0.0, 0.0), line.max]);
    }
    if b.is_empty() || ![b.min.x, b.min.y, b.max.x, b.max.y].iter().all(|v| v.is_finite()) {
        return nil();
    }
    Ok(Flow::Value(Value::list([Value::point(&[b.min.x, b.min.y, 0.0]), Value::point(&[b.max.x, b.max.y, 0.0])])))
}

/// The upper-case names of every application registered in the drawing or carrying xdata on an object.
fn xdata_app_names(d: &cadcraft_doc::Drawing) -> std::collections::BTreeSet<String> {
    std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .chain(d.blocks.values().map(|b| &b.entities))
        .flat_map(|s| s.iter())
        .flat_map(|e| cadcraft_doc::xdata_apps(&e.common.xdata).into_iter().map(|(n, _)| n.to_ascii_uppercase()).collect::<Vec<_>>())
        .chain(d.foreign.appids.iter().map(|n| n.to_ascii_uppercase()))
        .collect()
}

/// The plot style a list gives with its type (380): ByLayer (0) or ByBlock (1). Any other value,
/// a fraction or a text included, gives none. A list cannot give a named style. As for colour, the
/// first group after the entity's own subclass marker overrides earlier groups. Otherwise the
/// first group wins.
fn listed_plot_style(tags: &[Tag]) -> Option<&'static str> {
    let mut groups = tags.iter().take_while(|t| t.code != 101);
    let first = groups.clone().find(|t| t.code == 380)?;
    let has_subclass =
        groups.any(|t| t.code == 100 && t.str_ref() == Some("AcDbEntity")) && groups.any(|t| t.code == 100 && t.str_ref() != Some("AcDbEntity"));
    let late = if has_subclass { groups.find(|t| t.code == 380) } else { None };
    // Only a number exactly 0 or 1 counts: a fraction (1.5, 0.5) is ignored, not cut to an integer,
    // and a text ("1") is not read as a number.
    match late.unwrap_or(first).value {
        craft_dxf::Value::Int(0) | craft_dxf::Value::Real(0.0) => Some("ByLayer"),
        craft_dxf::Value::Int(1) | craft_dxf::Value::Real(1.0) => Some("ByBlock"),
        _ => None,
    }
}

/// The entity a list describes, as the reader makes it, with the applications of its `-3`
/// group (their xdata is on the entity); a missing layer (8) is the current one.
type ListedEntity = (String, cadcraft_doc::Common, cadcraft_doc::EntityKind, Option<Vec<(String, Vec<RawTag>)>>);
fn entity_from_list(ctx: &Ctx<'_>, list: &Value) -> Result<ListedEntity, LispError> {
    let (kind, tags) = list_to_groups(list)?;
    entity_from_groups_of(ctx, list, kind, tags)
}

/// [`entity_from_list`] for a list already read into its type and groups, so that a caller
/// that looked at the groups does not read the list a second time (each item of a list costs an
/// evaluator step).
fn entity_from_groups_of(ctx: &Ctx<'_>, list: &Value, kind: String, mut tags: Vec<Tag>) -> Result<ListedEntity, LispError> {
    let xdata = xdata_from_list(list, &[])?;
    convert_angles(&kind, &mut tags, f64::to_degrees);
    if !tags.iter().any(|t| t.code == 8) {
        let layer = crate::sysvars::get(ctx.s, "CLAYER").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| "0".into());
        tags.insert(0, Tag::s(8, layer));
    }
    match (codec()?.entity)(&kind, &tags) {
        // A type the reader only carries through (an unknown or invalid name) isn't made.
        Some((_, cadcraft_doc::EntityKind::Unknown(_))) | None => Err(LispError::new(format!("bad DXF group: {kind} can't be made from this list"))),
        Some((mut common, k)) => {
            if let Some(style) = listed_plot_style(&tags) {
                common.plot_style = style.into();
            }
            if let Some(apps) = &xdata {
                for (app, groups) in apps {
                    // `ACAD` on a dimension holds its overrides (DSTYLE), written from the model; on
                    // a leader its DSTYLE list does, and the rest of the run is kept.
                    if cadcraft_doc::is_model_xdata(app, groups, &k) {
                        return Err(LispError::new(format!("bad DXF group: xdata application {app} of a {kind} is written from its own properties")));
                    }
                    cadcraft_doc::set_xdata_app(&mut common.xdata, app, Some(groups));
                }
                // Each application's groups are checked one by one above; together they must
                // still fit what a file holds for one object.
                if common.xdata.len() > cadcraft_doc::MAX_XDATA_GROUPS {
                    return Err(LispError::new("bad DXF group: too many xdata groups"));
                }
            }
            Ok((kind, common, k, xdata))
        }
    }
}

/// Whether an entity can be given the linetype `name`: ByLayer, ByBlock or one with an LTYPE
/// record.
fn known_linetype(ctx: &Ctx<'_>, name: &str) -> bool {
    ["ByLayer", "ByBlock"].iter().any(|n| name.eq_ignore_ascii_case(n)) || ctx.s.doc().is_ok_and(|d| d.linetype(name).is_some())
}

/// `entmod` refuses shadow mode (284), a material handle (347), a plot style handle (390) or a
/// colour book name (430) anywhere in the list. This includes group 284 in a hand-written table
/// list.
fn asks_unsettable(tags: &[Tag]) -> bool {
    tags.iter().any(|t| matches!(t.code, 284 | 347 | 390 | 430))
}

/// Whether a common group (linetype, layer, linetype scale, visibility, colour, plot style,
/// lineweight, transparency) stands after an embedded object's marker (101), as in a multiline
/// attribute's list with a layer appended (#5499). The reader stops at the marker, as the
/// embedded object's groups follow it, so such a group is never applied: `entmod` refuses the
/// list rather than answer success and leave the property as it was.
fn common_group_after_embedded_object(tags: &[Tag]) -> bool {
    tags.iter().skip_while(|t| t.code != 101).any(|t| matches!(t.code, 6 | 8 | 48 | 60 | 62 | 370 | 380 | 420 | 440))
}

pub fn entmake(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 0, 1)?;
    let Some(list) = a.first().filter(|v| !v.is_nil()) else { return Ok(Flow::Value(Value::Nil)) };
    // A block definition is a BLOCK list, its entities, then an ENDBLK list (#1662).
    match list_to_groups(list) {
        Ok((k, tags)) if k == "BLOCK" => return Ok(Flow::Value(begin_block(ctx, list, &tags))),
        Ok((k, _)) if k == "ENDBLK" => return Ok(Flow::Value(end_block(ctx))),
        Ok((k, tags)) if k == "STYLE" => return Ok(Flow::Value(make_style(ctx, list, &tags))),
        _ => {}
    }
    let (_, common, mut kind, _) = match entity_from_list(ctx, list) {
        Ok(x) => x,
        Err(_) => return Ok(Flow::Value(Value::Nil)),
    };
    if ctx.s.doc().is_ok_and(|d| crate::cmd::unusable_xdata_layer(d, &mut Default::default(), &common.xdata, &[]).is_some()) {
        return Ok(Flow::Value(Value::Nil));
    }
    // A hatch's list does not hold the objects its loops were made from (`entget` shows
    // `(97 . 0)`), so a hatch made from one has no link to any. It is not associative then, even
    // when group 71 says so: HATCHEDIT would take the flag for links still to be filled in and
    // attach the hatch to whatever has its outline.
    if let cadcraft_doc::EntityKind::Hatch(h) = &mut kind
        && (!h.associative || h.loops.iter().any(|l| l.sources.is_empty()))
    {
        crate::cmd::hatch::detach(h);
    }
    if !known_linetype(ctx, &common.linetype) {
        return Ok(Flow::Value(Value::Nil));
    }
    if let Some((_, ents)) = ctx.env.pending_block.as_mut() {
        // Into the block being defined; it is added to the drawing, with handles and the layers
        // its entities name, at ENDBLK (a refused or dropped definition leaves nothing behind).
        if ents.len() >= MAX_PENDING_BLOCK_ENTITIES {
            return Ok(Flow::Value(Value::Nil));
        }
        ents.push(Entity { handle: Handle(0), common, kind });
        return Ok(Flow::Value(list.clone()));
    }
    let space = ctx.s.space();
    let Ok(d) = ctx.s.doc_mut() else { return Ok(Flow::Value(Value::Nil)) };
    // A layer entmake names that doesn't exist yet is created.
    d.ensure_layer(&common.layer);
    let xdata = common.xdata.clone();
    match d.add(&space, common, kind) {
        Ok(_) => {
            crate::cmd::ensure_xdata_layers(d, &xdata, &[]);
            ctx.s.touch();
            Ok(Flow::Value(list.clone()))
        }
        Err(_) => Ok(Flow::Value(Value::Nil)),
    }
}

/// The most text styles `entmake` can leave in a drawing (a runaway loop can't fill memory).
const MAX_TEXT_STYLES: usize = 100_000;

/// The first `1070` flag of an `AcadAnnotative` run's `AnnotativeData` list after the version, as
/// the DXF reader reads a style's annotative flag: set when it is not 0.
fn style_annotative(groups: &[RawTag]) -> bool {
    let Some(at) = groups.iter().position(|t| t.code == 1000 && t.value.trim().eq_ignore_ascii_case("AnnotativeData")) else { return false };
    if !groups.get(at + 1).is_some_and(|t| t.code == 1002 && t.value.trim() == "{") {
        return false;
    }
    let mut depth = 0usize;
    let mut flags = Vec::new();
    for t in groups.get(at + 2..).unwrap_or(&[]) {
        match (t.code, t.value.trim()) {
            (1002, "{") => depth += 1,
            (1002, "}") if depth == 0 => break,
            (1002, "}") => depth -= 1,
            (1070, v) => flags.push(v.parse::<i64>().unwrap_or(0)),
            _ => {}
        }
    }
    flags.get(1).is_some_and(|f| *f != 0)
}

/// `entmake` of a STYLE list (2 name, 70 flags, 40 height, 41 width factor, 50 oblique angle in
/// radians, as in every entity list, 71 generation flags, 3 font file, 4 big font, and a `-3`
/// group): add a text style to the table. A font file that is empty or missing takes the
/// typeface of the `ACAD` xdata (how AutoCAD stores a TrueType style), else the default font;
/// `AcadAnnotative` xdata sets the annotative flag. The dimensions that use the style's name are
/// redrawn, as with STYLE. nil, with the table unchanged, for:
/// - a name that is empty, invalid or already in use (any case);
/// - a missing group 70, and a shape-file record (70 bit 1), which STYLE can't make;
/// - a number that isn't one, or isn't usable: a height below 0, a width factor that isn't in
///   (0, 100], an oblique angle that, wrapped to the range -180° to 180° (345° is -15°, and any
///   number of turns is taken), is beyond ±85°, a value that isn't finite;
/// - text that isn't text (a number in group 2, 3 or 4);
/// - a `-3` group that is malformed, or names an application other than `ACAD` and
///   `AcadAnnotative` (there is nowhere to keep its data);
/// - a table that already holds `MAX_TEXT_STYLES` styles.
fn make_style(ctx: &mut Ctx<'_>, list: &Value, tags: &[Tag]) -> Value {
    let group = |code: i32| tags.iter().find(|t| t.code == code);
    // A name or a font is text: a number in its group is refused, not read as its digits.
    let text = |code: i32| match group(code) {
        None => Some(String::new()),
        Some(t) => t.str_ref().map(|s| s.trim().to_string()),
    };
    let (Some(name), Some(font), Some(big_font)) = (text(2), text(3), text(4)) else { return Value::Nil };
    if !crate::cmd::blocks::valid_block_name(&name) || group(70).is_none() {
        return Value::Nil;
    }
    let Ok(xdata) = xdata_from_list(list, &["AcadAnnotative"]) else { return Value::Nil };
    let xdata = xdata.unwrap_or_default();
    if xdata.iter().any(|(app, _)| !app.trim().eq_ignore_ascii_case("ACAD") && !app.trim().eq_ignore_ascii_case("AcadAnnotative")) {
        return Value::Nil;
    }
    let xdata_app = |app: &str| xdata.iter().find(|(a, _)| a.trim().eq_ignore_ascii_case(app)).map(|(_, g)| g.as_slice());
    let face = xdata_app("ACAD").and_then(|g| g.iter().find(|t| t.code == 1000)).map(|t| t.value.trim().to_string()).filter(|f| !f.is_empty());
    let annotative = xdata_app("AcadAnnotative").is_some_and(style_annotative);
    let font = Some(font).filter(|f| !f.is_empty()).or(face);
    // A number must be a number: text in a numeric group is refused, not read as zero.
    let real = |code: i32, default: f64| match group(code).map(|t| &t.value) {
        None => Some(default),
        Some(craft_dxf::Value::Real(r)) => Some(*r),
        Some(craft_dxf::Value::Int(i)) => Some(*i as f64),
        Some(_) => None,
    };
    let integer = |code: i32| match group(code).map(|t| &t.value) {
        None => Some(0),
        Some(craft_dxf::Value::Int(i)) => Some(*i),
        Some(craft_dxf::Value::Real(r)) if r.is_finite() => Some(*r as i64),
        Some(_) => None,
    };
    let last_height = real(42, cadcraft_doc::TextStyle::default().last_height);
    let (Some(flags), Some(gen_flags), Some(height), Some(last_height), Some(width_factor), Some(oblique)) =
        (integer(70), integer(71), real(40, 0.0), last_height, real(41, 1.0), real(50, 0.0))
    else {
        return Value::Nil;
    };
    // A file may hold a slant to the left as 345° instead of -15°, and `entget` lists it so. The
    // list's angle is wrapped to -180°..180° before the limit is checked, and the style keeps the
    // wrapped angle; the list returned is the one given.
    let limit = 85f64.to_radians();
    let oblique = if oblique.abs() > PI {
        let wrapped = (oblique + PI).rem_euclid(TAU) - PI;
        // The turns taken off round the result: an angle within that rounding of ±85° is the limit.
        if (wrapped.abs() - limit).abs() < 1e-9 { limit.copysign(wrapped) } else { wrapped }
    } else {
        oblique
    };
    // A shape-file record (70 bit 1) can't be made this way; STYLE's oblique limit is ±85°.
    if flags & 1 != 0 || oblique.abs() > limit {
        return Value::Nil;
    }
    let style = cadcraft_doc::TextStyle {
        font: font.unwrap_or_else(|| cadcraft_doc::TextStyle::default().font),
        big_font,
        height,
        last_height,
        width_factor,
        oblique,
        backwards: gen_flags & 2 != 0,
        upside_down: gen_flags & 4 != 0,
        vertical: flags & 4 != 0,
        name,
        annotative,
    };
    if !(style.height.is_finite()
        && style.height >= 0.0
        && style.last_height.is_finite()
        && style.width_factor.is_finite()
        && style.width_factor > 0.0
        && style.width_factor <= 100.0
        && style.oblique.is_finite())
    {
        return Value::Nil;
    }
    let Ok(d) = ctx.s.doc() else { return Value::Nil };
    if d.text_style(&style.name).is_some() || d.text_styles.len() >= MAX_TEXT_STYLES {
        return Value::Nil;
    }
    let Ok(d) = ctx.s.doc_mut() else { return Value::Nil };
    let name = style.name.clone();
    d.text_styles.push(style);
    // Dimensions whose text names the new style drop the geometry they were read with: their text
    // changes with it, as when STYLE makes it.
    if crate::cmd::props::regen_dims_using_text_style(d, &name).is_err() {
        d.text_styles.pop();
        return Value::Nil;
    }
    ctx.s.touch();
    list.clone()
}

/// `entmake` of a BLOCK list (2 name, 70 flags, 10 base point, 4 description): begin a block
/// definition. Flag 1 makes an anonymous block (`*U…`, named at ENDBLK); xrefs (flag 4) can't be
/// made this way. nil, and the definition already begun kept, when one is open.
fn begin_block(ctx: &mut Ctx<'_>, list: &Value, tags: &[Tag]) -> Value {
    if ctx.env.pending_block.is_some() {
        return Value::Nil;
    }
    let group = |code: i32| tags.iter().find(|t| t.code == code);
    let flags = group(70).map(Tag::i64).unwrap_or(0);
    let name = group(2).map(|t| t.str().trim().to_string()).unwrap_or_default();
    let anonymous = flags & 1 != 0;
    if flags & 4 != 0 || !(anonymous && name.starts_with('*') || crate::cmd::blocks::valid_block_name(&name)) {
        return Value::Nil;
    }
    let mut b = cadcraft_doc::Block::new(&name);
    b.anonymous = anonymous;
    b.base = cadcraft_geom::Vec3::new(
        group(10).map(Tag::f64).unwrap_or(0.0),
        group(20).map(Tag::f64).unwrap_or(0.0),
        group(30).map(Tag::f64).unwrap_or(0.0),
    );
    if !b.base.is_finite() {
        return Value::Nil;
    }
    b.description = group(4).map(Tag::str).unwrap_or_default();
    ctx.env.pending_block = Some((b, Vec::new()));
    list.clone()
}

/// The most entities one `entmake` block definition takes (a runaway loop can't fill memory).
const MAX_PENDING_BLOCK_ENTITIES: usize = 1_000_000;

/// `entmake` of an ENDBLK list: add the block begun to the drawing (redefining one of the same
/// name) and return its name, generated for an anonymous block. nil without one begun, when its
/// entities reference the block itself, or when the XDATA of one names a layer that has gone and
/// can't be made.
fn end_block(ctx: &mut Ctx<'_>) -> Value {
    let Some((mut b, ents)) = ctx.env.pending_block.take() else { return Value::Nil };
    let Ok(d) = ctx.s.doc_mut() else { return Value::Nil };
    if b.anonymous {
        // Its kind letter (`*U`, `*X`…) is kept; a name that isn't one gets `*U`.
        let prefix: String = b.name.chars().take(2).collect();
        let prefix = if prefix.chars().count() == 2 && prefix.starts_with('*') { prefix.as_str() } else { "*U" };
        b.name = d.anonymous_block_name(prefix);
    } else {
        if let Some((key, _)) = crate::cmd::blocks::block_entry(d, &b.name) {
            b.name.clone_from(key);
        }
        // As BLOCK: a block being edited in place isn't redefined until REFCLOSE.
        if crate::cmd::blocks::refedit::holds_block(d, &b.name) {
            return Value::Nil;
        }
    }
    // Named or anonymous (a routine can know the name an anonymous block will get), a block
    // that inserts itself isn't added.
    if crate::cmd::blocks::references_block(d, &ents, &b.name) {
        return Value::Nil;
    }
    if let Some(why) = crate::cmd::blocks::roomtag::invalid_redefinition(d, &b.name, ents.iter()) {
        ctx.s.echo(why);
        return Value::Nil;
    }
    // A layer a member's XDATA names can have gone since it was listed (its xref detached).
    if ents.iter().any(|e| crate::cmd::gone_xdata_layer(d, &e.common.xdata)) {
        return Value::Nil;
    }
    for mut e in ents {
        d.ensure_layer(&e.common.layer);
        e.handle = d.new_handle();
        b.entities.push(e);
    }
    let xdata: Vec<cadcraft_doc::RawTag> = b.entities.iter().flat_map(|e| e.common.xdata.iter().cloned()).collect();
    let name = b.name.clone();
    d.blocks.insert(name.clone(), Arc::new(b));
    // After the members' own layers, so XDATA that spells one in other letters makes no second one.
    crate::cmd::ensure_xdata_layers(d, &xdata, &[]);
    ctx.env.block_next = None;
    ctx.s.touch();
    Value::str(&name)
}

/// A hatch loop's vertices without the last ones that repeat the first. A loop made from a
/// polyline drawn back to its start has them, and a list read back has one fewer.
fn without_closing_vertex(v: &[cadcraft_geom::PolyVertex]) -> &[cadcraft_geom::PolyVertex] {
    let Some((first, rest)) = v.split_first() else { return v };
    let repeats = rest.iter().rev().take_while(|w| w.p.near(first.p, 1e-9)).count();
    &v[..v.len() - repeats]
}

/// Whether two hatch loops have the same outline: the same vertices and bulges, within the
/// rounding of a list that was read back. A vertex may be off by a billionth of the loop's size,
/// and by the rounding of a coordinate as far from the origin as the loop is; the distance from
/// the origin alone does not widen that, so a small edit of a far loop is still a change.
fn same_outline(a: &[cadcraft_geom::PolyVertex], b: &[cadcraft_geom::PolyVertex]) -> bool {
    let (a, b) = (without_closing_vertex(a), without_closing_vertex(b));
    let Some(first) = b.first() else { return a.is_empty() };
    let size = b.iter().map(|v| v.p.dist(first.p)).fold(0.0, f64::max);
    let far = b.iter().map(|v| v.p.len()).fold(0.0, f64::max);
    let tol = 1e-9 * size + 4.0 * f64::EPSILON * far;
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.p.near(q.p, tol) && (p.bulge - q.bulge).abs() <= 1e-9)
}

/// A hatch's pattern definition groups: the line count (78) and the groups of each line after
/// it (angle 53, base point 43/44, offset 45/46, dash count 79 and dashes 49).
fn pattern_line_groups(tags: &[Tag]) -> &[Tag] {
    let Some(at) = tags.iter().position(|t| t.code == 78) else { return &[] };
    let (_, from) = tags.split_at(at);
    let lines = from.iter().skip(1).take_while(|t| matches!(t.code, 53 | 43 | 44 | 45 | 46 | 79 | 49)).count();
    from.get(..=lines).unwrap_or(from)
}

/// Whether a hatch list (`listed`) holds the pattern lines the hatch itself is written with
/// (`own`), and holds any: the same groups with the same values, within the rounding of an
/// angle that a list has in radians.
fn same_pattern_lines(listed: &[Tag], own: &[Tag]) -> bool {
    let (listed, own) = (pattern_line_groups(listed), pattern_line_groups(own));
    let same = |a: f64, b: f64| (a - b).abs() <= 8.0 * f64::EPSILON * a.abs().max(b.abs());
    listed.len() > 1 && listed.len() == own.len() && listed.iter().zip(own).all(|(l, o)| l.code == o.code && same(l.f64(), o.f64()))
}

/// The groups of a MULTILEADER list with one of `wanted` (level, code), in order. A code means
/// different things at each level of the record: 0 the entity, 1 `CONTEXT_DATA{`, 2 `LEADER{`,
/// 3 `LEADER_LINE{`. None when a block is opened again while open, is closed without being open or
/// while a block inside it is open, or is still open at the end, and when the context has a 302
/// that opens no leader: the levels of the groups after it can't be told.
fn mleader_groups(list: &Value, wanted: &[(u8, i32)]) -> Result<Option<Vec<(u8, i32, String)>>, LispError> {
    let mut level = 0;
    let mut found = Vec::new();
    for t in list_to_groups(list)?.1 {
        let value = t.str();
        level = match (level, t.code) {
            (0, 300) if value.trim_start().starts_with("CONTEXT_DATA") => 1,
            (1, 302) if value.trim_start().starts_with("LEADER") => 2,
            (2, 304) if value.trim_start().starts_with("LEADER_LINE") => 3,
            (1.., 300) if value.trim_start().starts_with("CONTEXT_DATA") => return Ok(None),
            (2.., 302) if value.trim_start().starts_with("LEADER") => return Ok(None),
            (3, 304) if value.trim_start().starts_with("LEADER_LINE") => return Ok(None),
            (0, 301 | 303 | 305) => return Ok(None),
            (1, 302 | 303 | 305) | (2, 301 | 305) | (3, 301 | 303) => return Ok(None),
            (3, 305) => 2,
            (2, 303) => 1,
            (1, 301) => 0,
            _ => level,
        };
        if wanted.contains(&(level, t.code)) {
            found.push((level, t.code, value));
        }
    }
    Ok((level == 0).then_some(found))
}

/// A multileader's list names no multileader style, text style or block, and the reader puts a
/// default where a value is not usable (an arrow size of 0), so reading `list` alone loses both.
/// Where the value read equals what the object's own `entget` list reads as, and the groups it
/// is read from are the same in both lists, the caller changed nothing and the object's value
/// stays. False when the change can't be made and is refused rather than dropped: `list` gives a
/// style or block handle (340, 341, 343, 344) or a block attribute's value (302) that `entget` did
/// not, asks for block content without naming a block, or has a block of groups without its start
/// or its end.
fn keep_unlisted_mleader(
    ctx: &Ctx<'_>,
    list: &Value,
    old: &Entity,
    new: &mut cadcraft_doc::MLeader,
    was: &cadcraft_doc::MLeader,
) -> Result<bool, LispError> {
    let Ok(d) = ctx.s.doc() else { return Ok(false) };
    let (kind, mut tags) = (codec()?.groups)(d, old);
    convert_angles(&kind, &mut tags, f64::to_radians);
    let mut items = vec![Value::cons(Value::Int(0), Value::str(&kind))];
    items.extend(groups_to_list(&tags));
    let own = Value::list(items);
    const NOT_TAKEN: [(u8, i32); 6] = [(0, 340), (1, 340), (1, 341), (0, 343), (0, 344), (0, 302)];
    let (Some(given), Some(listed)) = (mleader_groups(&own, &NOT_TAKEN)?, mleader_groups(list, &NOT_TAKEN)?) else {
        return Ok(false);
    };
    if listed.iter().any(|g| !given.contains(g)) {
        return Ok(false);
    }
    let (_, _, cadcraft_doc::EntityKind::MLeader(base), _) = entity_from_list(ctx, &own)? else { return Ok(false) };
    macro_rules! keep {
        ($new:expr, $base:expr, $was:expr, $($field:ident $codes:tt),+) => {
            $(if $new.$field == $base.$field && mleader_groups(list, &$codes)? == mleader_groups(&own, &$codes)? {
                $new.$field.clone_from(&$was.$field);
            })+
        };
    }
    // Text and block are one content: a list that leaves it alone keeps all of it.
    if new.text == base.text && new.block == base.block {
        new.text.clone_from(&was.text);
        new.block.clone_from(&was.block);
    } else if let (Some(n), Some(b), Some(w)) = (&mut new.text, &base.text, &was.text) {
        keep!(
            n, b, w, insert [], height [(1, 41)], width [(1, 43)], attach [], rotation [], style [], contents [], line_spacing [(1, 45)],
            line_spacing_exact [], columns [], background []
        );
    }
    keep!(new, base, was, leaders [], landing [], dogleg [(2, 40), (0, 41), (0, 291)], style [], arrow_size [(0, 42), (1, 140)], spline [(0, 170)]);
    // The reader names no block, so one that was not kept would draw nothing.
    Ok(new.block.as_ref().is_none_or(|b| !b.block.is_empty()))
}

pub fn entmod(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let list = &a[0];
    let name = list.iter().find(|v| v.car().as_number() == Some(-1.0)).map(|v| v.cdr());
    // An INSERT's record takes a value edit only (#1660); any other edit of one is refused.
    if let Some(Value::Record(r)) = name {
        return Ok(Flow::Value(entmod_attrib(ctx, list, r)));
    }
    let Some(Value::Ename(h)) = name else {
        return Err(LispError::bad_arg("lentityp", &Value::Nil));
    };
    let Some(old) = ctx.s.doc().ok().and_then(|d| d.entity(h)).cloned() else { return Ok(Flow::Value(Value::Nil)) };
    // The list is read once: its groups are checked for what a list cannot set, then made into
    // the entity.
    let Ok((listed_kind, listed_tags)) = list_to_groups(list) else { return Ok(Flow::Value(Value::Nil)) };
    if asks_unsettable(&listed_tags) || common_group_after_embedded_object(&listed_tags) {
        return Ok(Flow::Value(Value::Nil));
    }
    let (kind_name, mut common, mut kind, xdata) = match entity_from_groups_of(ctx, list, listed_kind, listed_tags.clone()) {
        Ok(x) => x,
        Err(_) => return Ok(Flow::Value(Value::Nil)),
    };
    // entmod changes an entity, never its type.
    if !kind_name.eq_ignore_ascii_case(old.kind.dxf_name()) {
        return Ok(Flow::Value(Value::Nil));
    }
    // A linetype without a record isn't given to an entity; one it already names is left as it is.
    if !common.linetype.eq_ignore_ascii_case(&old.common.linetype) && !known_linetype(ctx, &common.linetype) {
        return Ok(Flow::Value(Value::Nil));
    }
    // `entget` lists no named plot style: it stays unless the list gives another.
    if listed_plot_style(&list_to_groups(list)?.1).is_none() {
        common.plot_style.clone_from(&old.common.plot_style);
    }
    // Xdata stays unless the list has a -3 group, which replaces the data of the applications it
    // names (one with no groups removes it) and leaves the others alone, as in AutoCAD.
    common.xdata = old.common.xdata.clone();
    // What the list leaves in the applications it names: one given twice, or given and then
    // removed, in other letters leaves only the last, and only that can name a layer to make.
    let mut given: Vec<cadcraft_doc::RawTag> = Vec::new();
    if let Some(apps) = &xdata {
        // The position lock is the picture's own data, and this list is raw xdata: a call that
        // would add or remove it is refused whole, as the lock command is the only writer. A
        // call that gives the same lock data back stays allowed.
        if crate::image_lock::xdata_changes_lock(&old, apps.iter().map(|(app, groups)| (app.as_str(), Some(groups.as_slice())))) {
            return Ok(Flow::Value(Value::Nil));
        }
        for (app, groups) in apps {
            cadcraft_doc::set_xdata_app(&mut common.xdata, app, Some(groups));
            cadcraft_doc::set_xdata_app(&mut given, app, Some(groups));
        }
        if common.xdata.len() > cadcraft_doc::MAX_XDATA_GROUPS || crate::cmd::hatch::changes_record(&old, &common.xdata) {
            return Ok(Flow::Value(Value::Nil));
        }
    }
    // A block reference's attributes are entities of their own in AutoCAD, which entmod of the
    // INSERT leaves alone; its list doesn't hold them, so they are kept from the reference.
    if let (cadcraft_doc::EntityKind::Insert(new), cadcraft_doc::EntityKind::Insert(was)) = (&mut kind, &old.kind)
        && new.attribs.is_empty()
    {
        new.attribs = was.attribs.clone();
    }
    // A multiline ATTDEF's single-line fields as read (#4174) are not in its list, which holds the
    // whole value as group 1: a list that gives back the text and the multiline text as they were
    // read is no edit of them, so they are kept. Any other list makes them again from its values.
    if let (cadcraft_doc::EntityKind::AttDef(new), cadcraft_doc::EntityKind::AttDef(was)) = (&mut kind, &old.kind)
        && let (Some(now), Some(read)) = (new.multiline.as_mut(), was.single_line_as_read())
        && new.text == read.text
        && now.mtext == read.mtext
    {
        now.single_line = was.multiline.as_ref().and_then(|m| m.single_line.clone());
    }
    // An image's position lock is the entity's own metadata, and entmod rebuilds the entity from
    // a list that need not carry it. A locked placement is not changed through entmod at all
    // (the lock command is the only way to unlock); otherwise the metadata is kept, so an
    // ordinary value edit does not silently unlock the image.
    if let (cadcraft_doc::EntityKind::Image(was), cadcraft_doc::EntityKind::Image(now)) = (&old.kind, &kind)
        && old.common.image_position_locked()
    {
        // The list is stored as given, so the comparison is exact: a requested value that
        // differs at all is a different placement, however small the difference.
        if !crate::image_lock::same_placement_exactly(was, now) {
            return Ok(Flow::Value(Value::Nil));
        }
        common.set_image_position_locked(true);
    }
    if let (cadcraft_doc::EntityKind::MLeader(new), cadcraft_doc::EntityKind::MLeader(was)) = (&mut kind, &old.kind)
        && !keep_unlisted_mleader(ctx, list, &old, new, was)?
    {
        return Ok(Flow::Value(Value::Nil));
    }
    // A leader's style overrides are read from its `ACAD` DSTYLE xdata with the file's handle
    // tables, which a list has not: they are kept from the leader, and a list that gives a
    // DSTYLE list as raw xdata was refused above (`entity_from_list`).
    if let (cadcraft_doc::EntityKind::Leader(new), cadcraft_doc::EntityKind::Leader(was)) = (&mut kind, &old.kind) {
        new.overrides.clone_from(&was.overrides);
    }
    if ctx.s.doc().is_ok_and(|d| crate::cmd::unusable_xdata_layer(d, &mut Default::default(), &common.xdata, &old.common.xdata).is_some()) {
        return Ok(Flow::Value(Value::Nil));
    }
    // A hatch's list holds its pattern lines as they are drawn: at the hatch's scale and angle.
    // A list that still holds the hatch's own lines, as `entget` gave them, means the pattern
    // the hatch has, so the hatch keeps its definition and a new scale (41) or angle (52) in
    // the list changes how it is drawn; read from the list, the old lines would be taken for
    // lines of the new scale and drawn as before. Under another pattern name (2) the hatch
    // takes that pattern's lines, as HATCHEDIT's pattern edit does: the library's, else the
    // ones another hatch of the drawing carries under that name, else a loaded pattern's. A
    // name none of them knows is a new name for the lines the hatch draws. A list with other
    // lines defines them itself.
    if let (cadcraft_doc::EntityKind::Hatch(new), cadcraft_doc::EntityKind::Hatch(was)) = (&mut kind, &old.kind)
        && !new.solid
        && !was.solid
    {
        let groups = codec()?.groups;
        let mut listed = listed_tags;
        convert_angles(&kind_name, &mut listed, f64::to_degrees);
        let Ok(d) = ctx.s.doc() else { return Ok(Flow::Value(Value::Nil)) };
        if same_pattern_lines(&listed, &(groups)(d, &old).1) {
            use crate::cmd::hatch::{drawing_lines, user_pattern};
            new.pattern_lines = if new.pattern.eq_ignore_ascii_case(&was.pattern) {
                was.pattern_lines.clone()
            } else if cadcraft_doc::library::pattern(&new.pattern).is_some() {
                Vec::new()
            } else if let Some(lines) = drawing_lines(d, &new.pattern).or_else(|| user_pattern(&new.pattern).map(|p| p.lines)) {
                lines
            } else if was.pattern_lines.is_empty() {
                cadcraft_doc::library::pattern_for(d, &was.pattern).map(|p| p.lines).unwrap_or_default()
            } else {
                was.pattern_lines.clone()
            };
        }
    }
    // The objects a hatch's loops were made from are not in its list (which objects still
    // stand by the hatch is the drawing's to say, not one entity's): they are kept while the
    // list leaves every loop with the outline it had, so an associative hatch stays linked. A
    // list that gives a loop another outline, or other loops, is a hatch reshaped on its own:
    // it is unlinked, as the pass after a command unlinks one, since a later change of its
    // objects would put their outline back. That pass does not run for an expression typed at
    // the command line, so it is done here. The same goes for a list that turns associativity
    // off (71), gives a loop the other role (outer or island, group 92) or moves the hatch to
    // another elevation: none of those leaves the links the hatch had to follow.
    if let (cadcraft_doc::EntityKind::Hatch(new), cadcraft_doc::EntityKind::Hatch(was)) = (&mut kind, &old.kind)
        && was.loops.iter().any(|l| !l.sources.is_empty())
    {
        // The elevation runs along the hatch's normal, and the list of a hatch facing down gives it
        // along +Z, so the two are compared as heights in the world.
        let height = |elevation: f64, normal_z: f64| if normal_z < 0.0 { -elevation } else { elevation };
        let (now, before) = (height(new.elevation, common.extrusion.z), height(was.elevation, old.common.extrusion.z));
        let same_elevation = (now - before).abs() <= 4.0 * f64::EPSILON * now.abs().max(before.abs());
        let same = new.associative
            && same_elevation
            && new.loops.len() == was.loops.len()
            && new.loops.iter().zip(&was.loops).all(|(l, kept)| l.outer == kept.outer && same_outline(&l.vertices, &kept.vertices));
        if same {
            for (l, kept) in new.loops.iter_mut().zip(&was.loops).filter(|(l, _)| l.sources.is_empty()) {
                l.sources.clone_from(&kept.sources);
            }
        } else {
            crate::cmd::hatch::detach(new);
        }
    }
    let Ok(d) = ctx.s.doc_mut() else { return Ok(Flow::Value(Value::Nil)) };
    d.ensure_layer(&common.layer);
    let ok = d
        .modify_entity(h, |e| {
            e.common = common;
            e.kind = kind;
        })
        .is_ok();
    if ok {
        crate::cmd::ensure_xdata_layers(d, &given, &old.common.xdata);
        ctx.s.touch();
    }
    Ok(Flow::Value(if ok { list.clone() } else { Value::Nil }))
}

/// `(entupd ename)`: redraw an entity (the canvas redraws on its own). For an INSERT's record
/// (#1660) its reference: the record's name while it holds.
pub fn entupd(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    if let Value::Record(r) = &a[0] {
        let holds = record_of(ctx, *r).is_some();
        ctx.s.touch();
        return Ok(Flow::Value(if holds { a[0].clone() } else { Value::Nil }));
    }
    let h = ename(&a[0])?;
    ctx.s.touch();
    Ok(Flow::Value(if ctx.s.doc().is_ok_and(|d| d.entity(h).is_some()) { Value::Ename(h) } else { Value::Nil }))
}

/// `(entdel ename)`: delete an entity, or bring back one this routine's drawing deleted.
pub fn entdel(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    use crate::cmd::blocks::roomtag;
    arity(&a, 1, 1)?;
    // An INSERT's ATTRIB or SEQEND is the reference's: it is not deleted on its own (#1660).
    if matches!(a[0], Value::Record(_)) {
        return Ok(Flow::Value(Value::Nil));
    }
    let h = ename(&a[0])?;
    // An object whose layout is gone can't come back, and nothing is made or changed for it. Its
    // entry stays, so after UNDO of the layout's removal it can still be brought back.
    let stranded = ctx.env.deleted.get(&h).is_some_and(|t| ctx.s.doc().is_ok_and(|d| d.space_of(h).is_none() && d.space(&t.space).is_none()));
    if stranded {
        return Ok(Flow::Value(Value::Nil));
    }
    let Ok(d) = ctx.s.doc() else { return Ok(Flow::Value(Value::Nil)) };
    if let Some(space) = d.space_of(h) {
        let Ok(d) = ctx.s.doc_mut() else { return Ok(Flow::Value(Value::Nil)) };
        if let Some(e) = d.remove_entity(h) {
            let label_definition = roomtag::saved_definition(d, &e);
            // The names of its records went with it: `entdel` bringing it back brings none back.
            if let Some(names) = ctx.s.record_names() {
                names.erased(&e);
            }
            ctx.env.deleted.insert(h, super::DeletedEntity { space, entity: e, label_definition });
            ctx.s.touch();
            return Ok(Flow::Value(Value::Ename(h)));
        }
        return Ok(Flow::Value(Value::Nil));
    }
    if let Some(t) = ctx.env.deleted.get(&h) {
        roomtag::check_restoration(d, "entdel", &t.entity, t.label_definition.as_deref()).map_err(|e| LispError::new(e.to_string()))?;
    }
    let Some(t) = ctx.env.deleted.remove(&h) else { return Ok(Flow::Value(Value::Nil)) };
    let Ok(d) = ctx.s.doc_mut() else { return Ok(Flow::Value(Value::Nil)) };
    // A layer of an xref detached since can't be made again: the reference takes layer 0, as
    // the detach gave it to the objects that stayed.
    let mut entity = Entity::clone(&t.entity);
    crate::cmd::free_detached_xdata_layers(d, &mut crate::cmd::LayerKeys::default(), &mut entity.common.xdata);
    let restored = d.space_mut(&t.space).map(|store| store.push(entity)).is_some();
    // A layer only its XDATA named may have been purged since.
    if restored {
        crate::cmd::ensure_xdata_layers(d, &t.entity.common.xdata, &[]);
        crate::cmd::ensure_kept_xdata_layers(d, &std::iter::once(h).collect());
    }
    ctx.s.touch();
    Ok(Flow::Value(if restored { Value::Ename(h) } else { Value::Nil }))
}

/// `b` holds the same handles as `a`, in the same chunks and order. A chunk `b` still shares
/// with `a` (which is held, so its chunks stay alive) is the same; only a chunk an edit copied is
/// compared handle by handle.
fn same_handles(a: &cadcraft_doc::EntityStore, b: &cadcraft_doc::EntityStore) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let (mut x, mut y) = (a.chunk_slices(), b.chunk_slices());
    loop {
        match (x.next(), y.next()) {
            (None, None) => return true,
            (Some((ka, sa)), Some((kb, sb))) => {
                if ka != kb && (sa.len() != sb.len() || sa.iter().zip(sb).any(|(p, q)| p.handle != q.handle)) {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

/// Every entity's handle in creation order (model space and layouts), cached per drawing.
///
/// The cache is keyed by content identity, as the spatial index is: it holds clones of the
/// spaces it was taken from, so any edit (`entmake`, `entmod`, `entdel`, a command, undo) copies
/// the chunk it touches and the cache no longer matches. The drawing's address is no key: an
/// edit in place keeps it, and a new drawing can be given the address of a dropped one.
fn handles_in_order(ctx: &mut Ctx<'_>) -> Arc<Vec<Handle>> {
    let Ok(d) = ctx.s.doc() else { return Arc::default() };
    let spaces = || std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities));
    if let Some((stores, v)) = &mut ctx.env.order
        && stores.len() == 1 + d.layouts.len()
        && stores.iter().zip(spaces()).all(|(a, b)| same_handles(a, b))
    {
        // An edit that left every handle in place (a property `entmod`) keeps the order: hold
        // the spaces as they are now, so the next call finds their chunks shared again.
        if !stores.iter().zip(spaces()).all(|(a, b)| a.same_as(b)) {
            *stores = spaces().cloned().collect();
        }
        return v.clone();
    }
    let mut v: Vec<Handle> = spaces().flat_map(|s| s.iter().map(|e| e.handle)).collect();
    v.sort_unstable();
    let v = Arc::new(v);
    ctx.env.order = Some((spaces().cloned().collect(), v.clone()));
    v
}

/// Every block-definition entity with its successor within its block, cached per drawing like
/// [`handles_in_order`]: one pass over the blocks, then `entnext`, `entget` and `handent` on a
/// block's entity are hash lookups instead of scans of the block (and of every block, to find
/// which holds the entity).
fn block_slots(ctx: &mut Ctx<'_>) -> Arc<BlockSlots> {
    let Ok(st) = ctx.s.state() else { return Arc::default() };
    let key = Arc::as_ptr(&st.doc) as usize;
    if let Some((k, v)) = &ctx.env.block_next
        && *k == key
    {
        return v.clone();
    }
    let mut m = HashMap::new();
    for b in crate::blockedit::blocks(&st.doc) {
        let mut it = b.entities.iter().peekable();
        while let Some(e) = it.next() {
            m.insert(e.handle, (e.clone(), it.peek().map(|n| n.handle)));
        }
    }
    let m = Arc::new(m);
    ctx.env.block_next = Some((key, m.clone()));
    m
}

pub fn entlast(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 0, 0)?;
    Ok(Flow::Value(handles_in_order(ctx).last().map(|h| Value::Ename(*h)).unwrap_or_default()))
}

pub fn entnext(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 0, 1)?;
    let after = match a.first() {
        None | Some(Value::Nil) => None,
        // From a record of an INSERT (#1660): the next record of its run, and after its SEQEND the
        // next main entity after the INSERT. A name that no longer holds names nothing.
        Some(Value::Record(r)) => {
            let Some((owner, slot)) = record_of(ctx, *r) else { return Ok(Flow::Value(Value::Nil)) };
            let attribs = ctx.s.doc().ok().and_then(|d| insert_attribs(d, owner)).map_or(0, <[cadcraft_doc::Attrib]>::len);
            if slot < attribs {
                return Ok(Flow::Value(name_record(ctx, owner, slot.saturating_add(1)).map(Value::Record).unwrap_or_default()));
            }
            Some(owner)
        }
        Some(v) => {
            let h = ename(v)?;
            // From an entity of a block definition: the next one in that block, nil after the last (#1700).
            if ctx.s.doc().is_ok_and(|d| d.entity(h).is_none())
                && let Some((_, next)) = block_slots(ctx).get(&h)
            {
                return Ok(Flow::Value(next.map(Value::Ename).unwrap_or_default()));
            }
            // An INSERT with attributes is followed by its ATTRIBs and its SEQEND (#1660): its
            // first ATTRIB, or nil when no name is left to give (the walk stops rather than skip
            // records it can't name). A host without the optional record mapping has no such
            // records: the walk goes on to the next entity, as it always did.
            if crate::cmd::file::entity_sub_record().is_some() && ctx.s.doc().is_ok_and(|d| insert_attribs(d, h).is_some()) {
                return Ok(Flow::Value(name_record(ctx, h, 0).map(Value::Record).unwrap_or_default()));
            }
            Some(h)
        }
    };
    let order = handles_in_order(ctx);
    let next = match after {
        Some(h) => order.get(order.partition_point(|x| *x <= h)).copied(),
        None => order.first().copied(),
    };
    Ok(Flow::Value(next.map(Value::Ename).unwrap_or_default()))
}

pub fn handent(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let s = string(&a[0])?;
    let Some(h) = Handle::parse_hex(&s) else { return Ok(Flow::Value(Value::Nil)) };
    let found = ctx.s.doc().is_ok_and(|d| d.entity(h).is_some()) || block_entity(ctx, h).is_some() || super::objects::exists(ctx, h);
    Ok(Flow::Value(if found { Value::Ename(h) } else { Value::Nil }))
}

/// Entity `h` of a block definition (#1700), by the cached index.
fn block_entity(ctx: &mut Ctx<'_>, h: Handle) -> Option<Arc<Entity>> {
    block_slots(ctx).get(&h).map(|(e, _)| e.clone())
}

// ---------------- selection sets ----------------

/// `(ssget [mode] [pt1 [pt2]] [filter])`. Modes: "X" every entity, "L" the last, "P" the
/// previous selection, "I" the implied (pickfirst) one, "W"/"C" window and crossing with two
/// points, "F" fence, "WP"/"CP" polygons with a point list. With no mode the pickfirst
/// selection, or the user selects objects. The filter is a list of DXF groups (`-4` operators,
/// wildcards). nil when nothing matches.
pub fn ssget(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    let mut args = a.into_iter().peekable();
    let mode = match args.peek() {
        Some(Value::Str(s)) => {
            let m = s.trim_start_matches(['_', '+', '.', ':']).to_ascii_uppercase();
            args.next();
            Some(m)
        }
        _ => None,
    };
    let rest: Vec<Value> = args.collect();
    // A trailing list of dotted pairs is the filter.
    let (pts, filter) = match rest.last() {
        Some(f @ Value::Cons(_)) if f.car().car().as_number().is_some() && f.car().as_point().is_none() => {
            (rest[..rest.len() - 1].to_vec(), Some(f.clone()))
        }
        _ => (rest, None),
    };
    // The points are UCS points, as `getpoint` and `getcorner` give them: the selection runs in
    // the world.
    let frame = ctx.s.input_ucs();
    let point = |i: usize| -> Result<Vec2, LispError> {
        let v = pts.get(i).ok_or_else(|| args_err(true))?;
        let p = v.as_point().ok_or_else(|| LispError::bad_arg("2D/3D point", v))?;
        Ok(frame.to_wcs(Vec2::new(p[0], p[1])))
    };
    let s = &mut *ctx.s;
    let all = |s: &Session, all_spaces: bool| -> Vec<Handle> {
        let Ok(d) = s.doc() else { return Vec::new() };
        if all_spaces {
            let mut v = d.model.handles();
            for l in &d.layouts {
                v.extend(l.entities.handles());
            }
            v
        } else {
            d.space(&s.state().map(|st| st.edit_space()).unwrap_or(Space::Model)).map(|st| st.handles()).unwrap_or_default()
        }
    };
    let space = s.state().map(|st| st.edit_space()).unwrap_or(Space::Model);
    let mut found: Vec<Handle> = match mode.as_deref() {
        Some("X") => all(s, true),
        Some("L") => {
            let order = handles_in_order(ctx);
            // Inside an MSPACE viewport, the objects that viewport does not draw are passed over. So is
            // a layout's own viewport: it stands for the sheet, and a save can give it the newest handle.
            let st = ctx.s.state().ok();
            let sheet = |d: &cadcraft_doc::Drawing, e: &Entity| d.space_of(e.handle).is_some_and(|sp| crate::select::is_sheet_viewport(&sp, e));
            let taken = |h: &Handle| st.is_none_or(|st| st.doc.entity(*h).is_none_or(|e| !st.hidden_in_viewport(e) && !sheet(&st.doc, e)));
            order.iter().rev().copied().find(taken).into_iter().collect()
        }
        Some("P") => ctx.s.state().map(|st| st.drawn_in_viewport(&st.previous_selection)).unwrap_or_default(),
        Some("I") => ctx.s.selection(),
        Some("W") | Some("C") => {
            // A selection window is the box around its corners in the world, like SELECT's: the
            // same corners typed at either pick the same objects.
            let (p1, p2) = (point(0)?, point(1)?);
            let s = &*ctx.s;
            let Ok(d) = s.pick_doc() else { return Ok(Flow::Value(Value::Nil)) };
            let bx = cadcraft_geom::Bounds2::from_points([p1, p2]);
            crate::select::select_window_in(&d, &space, s.viewport_frozen(), bx, mode.as_deref() == Some("C"))
        }
        Some("F") | Some("WP") | Some("CP") => {
            let poly: Vec<Vec2> =
                pts.first().map(|l| l.iter().filter_map(|p| p.as_point().map(|q| frame.to_wcs(Vec2::new(q[0], q[1])))).collect()).unwrap_or_default();
            let s = &*ctx.s;
            let Ok(d) = s.pick_doc() else { return Ok(Flow::Value(Value::Nil)) };
            match mode.as_deref() {
                Some("F") => crate::select::select_fence_in(&d, &space, s.viewport_frozen(), &poly),
                m => crate::select::select_polygon_in(&d, &space, s.viewport_frozen(), &poly, m == Some("CP")),
            }
        }
        Some(":S") | Some("A") | None => {
            let implied = ctx.s.selection();
            if !implied.is_empty() {
                implied
            } else if pts.is_empty() {
                // The user selects objects; the result arrives when SELECT ends.
                return Ok(Flow::Value(Value::Nil)).and_then(|_| interactive_ssget(ctx, filter));
            } else {
                // A point: the object there.
                let p = point(0)?;
                let s = &*ctx.s;
                let ap = s.settings.pickbox.max(1.0) * s.pixel_size();
                let Ok(d) = s.pick_doc() else { return Ok(Flow::Value(Value::Nil)) };
                crate::select::pick_in(&d, &space, s.viewport_frozen(), p, ap).into_iter().collect()
            }
        }
        Some(m) => return Err(LispError::new(format!("bad argument value: ssget mode {m}"))),
    };
    if let Some(f) = &filter {
        let d = ctx.s.doc().map_err(|e| LispError::new(e.to_string()))?;
        let f = parse_filter(f)?;
        found.retain(|h| d.entity(*h).is_some_and(|e| matches_filter(d, e, &f)));
    }
    if found.is_empty() {
        return Ok(Flow::Value(Value::Nil));
    }
    Ok(Flow::Value(new_pickset(ctx, found)))
}

/// `ssget` asking the user: the SELECT command collects the objects.
fn interactive_ssget(ctx: &mut Ctx<'_>, filter: Option<Value>) -> Result<Flow, LispError> {
    if ctx.s.running.is_some() {
        return Ok(Flow::Value(Value::Nil));
    }
    if let Err(e) = ctx.s.start_programmatic("select") {
        return Err(LispError::new(e.to_string()));
    }
    let f = super::eval::lookup(ctx.env, &super::value::Sym::new("SSGET"));
    // When SELECT ends, its objects are the previous selection: (ssget "P" [filter]).
    let mut args = vec![Value::str("P")];
    args.extend(filter);
    Ok(Flow::WaitThen(Need::Pause, f, args))
}

/// A parsed `ssget` filter.
enum Filter {
    /// One group to test, with the relational operator of a preceding `(-4 . "op")`.
    Group {
        code: i32,
        value: Value,
        op: String,
    },
    Xdata(Vec<String>),
    And(Vec<Filter>),
    Or(Vec<Filter>),
    Xor(Vec<Filter>),
    Not(Box<Filter>),
}

fn parse_filter(list: &Value) -> Result<Filter, LispError> {
    let items = list.to_vec();
    let mut i = 0;
    let mut out = Vec::new();
    while i < items.len() {
        out.push(parse_filter_item(&items, &mut i, 0)?);
    }
    Ok(Filter::And(out))
}

fn parse_filter_item(items: &[Value], i: &mut usize, depth: usize) -> Result<Filter, LispError> {
    if depth > 64 {
        return Err(LispError::new("bad ssget filter: nested too deeply"));
    }
    let Some(item) = items.get(*i) else { return Err(LispError::new("bad ssget filter")) };
    *i += 1;
    let code = item.car().as_number().map(|c| c as i32).ok_or_else(|| LispError::bad_arg("ssget filter", item))?;
    let value = item.cdr();
    // AutoLISP Developer's Guide, “About Filtering for Extended Data”: each
    // application pattern in a -3 group must match on the same entity.
    if code == -3 {
        let mut patterns = Vec::new();
        if value.is_nil() || !value.is_list() {
            return Err(LispError::bad_arg("ssget filter", item));
        }
        for apps in value.iter() {
            if apps.is_nil() || !apps.is_list() {
                return Err(LispError::bad_arg("ssget filter", item));
            }
            for app in apps.iter() {
                patterns.push(string(&app)?.to_ascii_uppercase());
            }
        }
        return Ok(Filter::Xdata(patterns));
    }
    if code != -4 {
        return Ok(Filter::Group { code, value, op: "=".into() });
    }
    let op = match &value {
        Value::Str(s) => s.to_ascii_uppercase(),
        other => return Err(LispError::bad_arg("stringp", other)),
    };
    let group = |items: &[Value], i: &mut usize, depth: usize, end: &str| -> Result<Vec<Filter>, LispError> {
        let mut v = Vec::new();
        loop {
            let Some(next) = items.get(*i) else { return Err(LispError::new(format!("bad ssget filter: no {end}"))) };
            if next.car().as_number() == Some(-4.0) && matches!(next.cdr(), Value::Str(ref s) if s.eq_ignore_ascii_case(end)) {
                *i += 1;
                return Ok(v);
            }
            v.push(parse_filter_item(items, i, depth + 1)?);
        }
    };
    Ok(match op.as_str() {
        "<AND" => Filter::And(group(items, i, depth, "AND>")?),
        "<OR" => Filter::Or(group(items, i, depth, "OR>")?),
        "<XOR" => Filter::Xor(group(items, i, depth, "XOR>")?),
        "<NOT" => {
            let mut v = group(items, i, depth, "NOT>")?;
            Filter::Not(Box::new(if v.len() == 1 { v.remove(0) } else { Filter::And(v) }))
        }
        _ => {
            // A relational operator applies to the next group.
            let Some(next) = items.get(*i) else { return Err(LispError::new("bad ssget filter")) };
            *i += 1;
            let code = next.car().as_number().map(|c| c as i32).ok_or_else(|| LispError::bad_arg("ssget filter", next))?;
            Filter::Group { code, value: next.cdr(), op }
        }
    })
}

fn matches_filter(d: &cadcraft_doc::Drawing, e: &Entity, f: &Filter) -> bool {
    let groups = || match crate::cmd::file::entity_codec() {
        Some(c) => {
            let (kind, mut tags) = (c.groups)(d, e);
            convert_angles(&kind, &mut tags, f64::to_radians);
            let mut l = vec![Value::cons(Value::Int(0), Value::str(&kind))];
            l.extend(groups_to_list(&tags));
            l
        }
        None => vec![Value::cons(Value::Int(0), Value::str(e.kind.dxf_name())), Value::cons(Value::Int(8), Value::str(&e.common.layer))],
    };
    let mut groups = groups();
    // The layout tab (410) as `entget` lists it, and the space: 67 is 0 in model space too, where
    // the record has no such group.
    let (paper, tab) = match space_of(d, e.handle) {
        Some(Space::Paper(name)) => (1, name),
        _ => (0, "Model".into()),
    };
    groups.retain(|g| g.car().as_number() != Some(67.0));
    groups.push(Value::cons(Value::Int(67), Value::Int(paper)));
    groups.push(Value::cons(Value::Int(410), Value::str(&tab)));
    eval_filter(&groups, &e.common.xdata, f)
}

fn eval_filter(groups: &[Value], xdata: &[RawTag], f: &Filter) -> bool {
    match f {
        Filter::Xdata(patterns) => {
            let apps = cadcraft_doc::xdata_apps(xdata);
            patterns.iter().all(|p| apps.iter().any(|(name, _)| super::builtins::wild_match(&name.to_ascii_uppercase(), p)))
        }
        Filter::And(v) => v.iter().all(|x| eval_filter(groups, xdata, x)),
        Filter::Or(v) => v.iter().any(|x| eval_filter(groups, xdata, x)),
        Filter::Xor(v) => v.iter().filter(|x| eval_filter(groups, xdata, x)).count() == 1,
        Filter::Not(x) => !eval_filter(groups, xdata, x),
        Filter::Group { code, value, op } => {
            let found: Vec<Value> = groups.iter().filter(|g| g.car().as_number() == Some(f64::from(*code))).map(Value::cdr).collect();
            if found.is_empty() {
                // A group the entity doesn't have: layer 0 / colour BYLAYER defaults count.
                return match (code, value) {
                    (62, Value::Int(256)) => op == "=",
                    _ => false,
                };
            }
            found.iter().any(|have| group_matches(have, value, op))
        }
    }
}

fn group_matches(have: &Value, want: &Value, op: &str) -> bool {
    if op == "*" {
        return true;
    }
    match (have, want) {
        (Value::Str(h), Value::Str(w)) => {
            // Strings match as wildcards, case-insensitively (type and layer names).
            let hit = super::builtins::wild_match(&h.to_uppercase(), &w.to_uppercase());
            if op == "!=" || op == "/=" || op == "<>" { !hit } else { hit }
        }
        _ => {
            if let (Some(h), Some(w)) = (have.as_number(), want.as_number()) {
                return compare(h, w, op);
            }
            if let (Some(h), Some(w)) = (have.as_point(), want.as_point()) {
                // Points: an operator per coordinate ("<,>,*") or one for all.
                let ops: Vec<&str> = op.split(',').map(str::trim).collect();
                return (0..3).all(|i| compare(h[i], w[i], ops.get(i).or(ops.first()).copied().unwrap_or("=")));
            }
            super::value::equal(have, want, 0.0)
        }
    }
}

fn compare(h: f64, w: f64, op: &str) -> bool {
    match op {
        "=" => h == w,
        "!=" | "/=" | "<>" => h != w,
        "<" => h < w,
        "<=" => h <= w,
        ">" => h > w,
        ">=" => h >= w,
        "&" => (h as i64) & (w as i64) != 0,
        "&=" => (h as i64) & (w as i64) == (w as i64),
        "*" => true,
        _ => h == w,
    }
}

pub fn ssadd(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 0, 2)?;
    // A selection set holds objects of the drawing; an INSERT's record (#1660) is not one.
    if matches!(a.first(), Some(Value::Record(_))) {
        if let Some(ss) = a.get(1) {
            pickset(ss)?;
        }
        return Ok(Flow::Value(Value::Nil));
    }
    match (a.first(), a.get(1)) {
        (None, _) => Ok(Flow::Value(new_pickset(ctx, Vec::new()))),
        (Some(e), None) => {
            let h = ename(e)?;
            Ok(Flow::Value(new_pickset(ctx, vec![h])))
        }
        (Some(e), Some(ss)) => {
            let h = ename(e)?;
            let p = pickset(ss)?;
            if let Ok(mut v) = p.items.lock()
                && !v.contains(&h)
            {
                v.push(h);
            }
            Ok(Flow::Value(ss.clone()))
        }
    }
}

pub fn ssdel(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    // Never in a selection set (#1660).
    if matches!(a[0], Value::Record(_)) {
        pickset(&a[1])?;
        return Ok(Flow::Value(Value::Nil));
    }
    let h = ename(&a[0])?;
    let p = pickset(&a[1])?;
    let removed = p.items.lock().map(|mut v| {
        let n = v.len();
        v.retain(|x| *x != h);
        n != v.len()
    });
    Ok(Flow::Value(if removed.unwrap_or(false) { a[1].clone() } else { Value::Nil }))
}

pub fn sslength(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let len = with_items(&pickset(&a[0])?, <[Handle]>::len);
    Ok(Flow::Value(Value::Int(i32::try_from(len).unwrap_or(i32::MAX))))
}

pub fn ssname(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let p = pickset(&a[0])?;
    let i = a[1].as_number().ok_or_else(|| LispError::bad_arg("numberp", &a[1]))?;
    if i < 0.0 {
        return Ok(Flow::Value(Value::Nil));
    }
    let h = with_items(&p, |v| v.get(i as usize).copied());
    Ok(Flow::Value(h.map(Value::Ename).unwrap_or_default()))
}

pub fn ssmemb(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    // Never in a selection set (#1660).
    if matches!(a[0], Value::Record(_)) {
        pickset(&a[1])?;
        return Ok(Flow::Value(Value::Nil));
    }
    let h = ename(&a[0])?;
    Ok(Flow::Value(if with_items(&pickset(&a[1])?, |v| v.contains(&h)) { Value::Ename(h) } else { Value::Nil }))
}

pub fn sssetfirst(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 2)?;
    let sel = match a.get(1) {
        Some(Value::PickSet(p)) => items(p),
        _ => Vec::new(),
    };
    ctx.s.set_selection(sel);
    Ok(Flow::Value(Value::list(a)))
}

pub fn ssgetfirst(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 0, 0)?;
    let sel = ctx.s.selection();
    let ss = if sel.is_empty() { Value::Nil } else { new_pickset(ctx, sel) };
    Ok(Flow::Value(Value::list(vec![Value::Nil, ss])))
}

// ---------------- symbol tables ----------------

fn color_index(c: cadcraft_color::Color) -> i32 {
    match c {
        cadcraft_color::Color::Index(i) => i32::from(i),
        cadcraft_color::Color::ByBlock => 0,
        cadcraft_color::Color::ByLayer => 256,
        cadcraft_color::Color::True(_) => 7,
    }
}

/// A style's oblique angle for its record: as it is within ±180°, else the same slant brought
/// into that range (a file may give -15° as 345°). A slant that differs from ±85°, the limit
/// `make_style` takes, only by rounding (1885° brought into range) is given as that limit. A value
/// that isn't finite stays as it is.
fn style_record_angle(a: f64) -> f64 {
    let a = if a.is_finite() && a.abs() > cadcraft_geom::PI {
        let n = cadcraft_geom::norm_angle(a);
        if n > cadcraft_geom::PI { n - cadcraft_geom::TAU } else { n }
    } else {
        a
    };
    let limit = 85f64.to_radians();
    if (a.abs() - limit).abs() <= cadcraft_geom::EPS { limit.copysign(a) } else { a }
}

/// The records of a symbol table, as `tblsearch` lists them.
fn table_records(d: &cadcraft_doc::Drawing, table: &str) -> Vec<Value> {
    let pair = |c: i32, v: Value| Value::cons(Value::Int(c), v);
    match table {
        "LAYER" => d
            .layers
            .iter()
            .map(|l| {
                let flags = i32::from(l.frozen) | (i32::from(l.locked) << 2);
                let color = color_index(l.color);
                Value::list(vec![
                    pair(0, Value::str("LAYER")),
                    pair(2, Value::str(&l.name)),
                    pair(70, Value::Int(flags)),
                    pair(62, Value::Int(if l.on { color } else { -color })),
                    pair(6, Value::str(&l.linetype)),
                ])
            })
            .collect(),
        "LTYPE" => d
            .linetypes
            .iter()
            .map(|l| {
                Value::list(vec![
                    pair(0, Value::str("LTYPE")),
                    pair(2, Value::str(&l.name)),
                    pair(70, Value::Int(0)),
                    pair(3, Value::str(&l.description)),
                ])
            })
            .collect(),
        "STYLE" => d
            .text_styles
            .iter()
            .map(|s| {
                Value::list(vec![
                    pair(0, Value::str("STYLE")),
                    pair(2, Value::str(&s.name)),
                    // As `make_style` reads them: 70 bit 4 vertical, 50 the oblique angle in
                    // radians (a style read from a file keeps the angle as written, so one beyond a
                    // half turn, like 345° for -15°, is given as the same slant within ±180°, which
                    // `make_style` can take), 71 bits 2 and 4 backwards and upside down.
                    pair(70, Value::Int(if s.vertical { 4 } else { 0 })),
                    pair(40, Value::Real(s.height)),
                    pair(41, Value::Real(s.width_factor)),
                    pair(50, Value::Real(style_record_angle(s.oblique))),
                    pair(71, Value::Int(if s.backwards { 2 } else { 0 } | if s.upside_down { 4 } else { 0 })),
                    pair(3, Value::str(&s.font)),
                    pair(4, Value::str(&s.big_font)),
                ])
            })
            .collect(),
        "BLOCK" => crate::blockedit::blocks(d)
            .map(|b| {
                // Group 70: 4 = external reference, 8 = overlay, 32 = resolved (loaded).
                let flags = match b.xref_path {
                    Some(_) => 4 | if b.xref_overlay { 8 } else { 0 } | if b.xref_status == XrefStatus::Loaded { 32 } else { 0 },
                    None => 0,
                };
                let mut items = vec![
                    pair(0, Value::str("BLOCK")),
                    pair(2, Value::str(&b.name)),
                    pair(70, Value::Int(flags)),
                    Value::list(vec![Value::Int(10), Value::Real(b.base.x), Value::Real(b.base.y), Value::Real(b.base.z)]),
                ];
                if let Some(path) = &b.xref_path {
                    items.push(pair(1, Value::str(path)));
                }
                // Its first entity (-2): entnext walks the rest of the definition (#1700).
                if let Some(first) = b.entities.iter().next() {
                    items.push(pair(-2, Value::Ename(first.handle)));
                }
                Value::list(items)
            })
            .collect(),
        "DIMSTYLE" => d
            .dim_styles
            .iter()
            .map(|s| Value::list(vec![pair(0, Value::str("DIMSTYLE")), pair(2, Value::str(&s.name)), pair(70, Value::Int(0))]))
            .collect(),
        "APPID" => std::iter::once("ACAD".to_string())
            .chain(xdata_app_names(d).into_iter().filter(|n| n != "ACAD"))
            .map(|n| Value::list(vec![pair(0, Value::str("APPID")), pair(2, Value::str(&n)), pair(70, Value::Int(0))]))
            .collect(),
        _ => Vec::new(),
    }
}

/// [`table_records`] plus, for APPID, the applications `regapp` registered in this session.
fn table_records_with(ctx: &Ctx<'_>, d: &cadcraft_doc::Drawing, table: &str) -> Vec<Value> {
    let mut records = table_records(d, table);
    if table == "APPID" {
        let have: Vec<String> = records.iter().map(record_name).map(|n| n.to_ascii_uppercase()).collect();
        for app in ctx.env.regapps.iter().filter(|a| !have.contains(a)) {
            let pair = |c: i32, v: Value| Value::cons(Value::Int(c), v);
            records.push(Value::list(vec![pair(0, Value::str("APPID")), pair(2, Value::str(app)), pair(70, Value::Int(0))]));
        }
    }
    records
}

fn record_name(r: &Value) -> String {
    r.iter().find(|p| p.car().as_number() == Some(2.0)).map(|p| to_text(&p.cdr(), false)).unwrap_or_default()
}

pub fn tblsearch(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 3)?;
    let table = string(&a[0])?.to_ascii_uppercase();
    let name = string(&a[1])?;
    let Ok(d) = ctx.s.doc() else { return Ok(Flow::Value(Value::Nil)) };
    let records = table_records_with(ctx, d, &table);
    // The exact spelling first: block names can differ only by case.
    let found =
        records.iter().position(|r| record_name(r) == name).or_else(|| records.iter().position(|r| record_name(r).eq_ignore_ascii_case(&name)));
    if let Some(i) = found
        && a.get(2).is_some_and(|v| !v.is_nil())
    {
        ctx.env.tblnext.insert(table.clone(), i + 1);
    }
    Ok(Flow::Value(found.and_then(|i| records.get(i).cloned()).unwrap_or_default()))
}

pub fn tblnext(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 2)?;
    let table = string(&a[0])?.to_ascii_uppercase();
    let rewind = a.get(1).is_some_and(|v| !v.is_nil());
    let Ok(d) = ctx.s.doc() else { return Ok(Flow::Value(Value::Nil)) };
    let records = table_records_with(ctx, d, &table);
    let i = if rewind { 0 } else { ctx.env.tblnext.get(&table).copied().unwrap_or(0) };
    ctx.env.tblnext.insert(table, i + 1);
    Ok(Flow::Value(records.get(i).cloned().unwrap_or_default()))
}

// ---------------- units ----------------

fn int_var(s: &Session, name: &str, default: i64) -> i64 {
    crate::sysvars::get(s, name).and_then(|v| v.as_i64()).unwrap_or(default)
}

/// `(rtos number [mode [precision]])`: as LUNITS/LUPREC by default; decimal results honour
/// DIMZIN's zero suppression (4 leading, 8 trailing).
pub fn rtos(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 3)?;
    let v = a[0].as_number().ok_or_else(|| LispError::bad_arg("numberp", &a[0]))?;
    let mode = match a.get(1) {
        Some(Value::Int(m)) => i64::from(*m),
        _ => int_var(ctx.s, "LUNITS", 2),
    };
    let prec = match a.get(2) {
        Some(Value::Int(p)) => i64::from(*p),
        _ => int_var(ctx.s, "LUPREC", 4),
    };
    if !(1..=5).contains(&mode) {
        return Err(LispError::new(format!("bad argument value: rtos mode {mode}")));
    }
    let text = if mode == 2 {
        let dimzin = int_var(ctx.s, "DIMZIN", 0);
        decimal(v, prec.clamp(0, 8) as usize, dimzin)
    } else {
        crate::units::format_distance(v, mode, prec)
    };
    Ok(Flow::Value(Value::str(&text)))
}

fn decimal(v: f64, prec: usize, dimzin: i64) -> String {
    let mut s = crate::units::fixed(v, prec);
    if s.starts_with("-0") && s.trim_start_matches(['-', '0', '.']).is_empty() {
        s = s.trim_start_matches('-').to_string();
    }
    if dimzin & 8 != 0 && s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if dimzin & 4 != 0 {
        if let Some(r) = s.strip_prefix("0.") {
            s = format!(".{r}");
        } else if let Some(r) = s.strip_prefix("-0.") {
            s = format!("-.{r}");
        }
    }
    s
}

pub fn angtos(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 3)?;
    let v = a[0].as_number().ok_or_else(|| LispError::bad_arg("numberp", &a[0]))?;
    let mode = match a.get(1) {
        Some(Value::Int(m)) => i64::from(*m),
        _ => int_var(ctx.s, "AUNITS", 0),
    };
    let prec = match a.get(2) {
        Some(Value::Int(p)) => i64::from(*p),
        _ => int_var(ctx.s, "AUPREC", 0),
    };
    Ok(Flow::Value(Value::str(&crate::units::format_angle(v, mode, prec))))
}

pub fn distof(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 2)?;
    let s = string(&a[0])?;
    Ok(Flow::Value(crate::units::parse_distance(&s).map(Value::Real).unwrap_or_default()))
}

pub fn angtof(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 2)?;
    let s = string(&a[0])?;
    // A pure string-to-angle conversion: ANGBASE and ANGDIR apply, the UCS does not.
    let mut settings = ctx.s.angle_settings().world();
    // AUNITS 0..=4; any other units argument is an error in AutoCAD, nil here.
    match a.get(1) {
        None | Some(Value::Nil) => {}
        Some(Value::Int(u)) if (0..=4).contains(u) => settings.aunits = i64::from(*u),
        Some(_) => return Ok(Flow::Value(Value::Nil)),
    }
    Ok(Flow::Value(settings.direction(&s).map(Value::Real).unwrap_or_default()))
}

/// A coordinate system `trans` converts from or to: its origin and axes in world coordinates.
fn trans_system(ctx: &mut Ctx<'_>, v: &Value) -> Result<crate::ucs::UcsFrame, LispError> {
    use crate::ucs::UcsFrame;
    match v {
        // 0 the WCS; 3 paper space's display system, which lines up with paper space's WCS (from
        // or to the active layout viewport's display system, `viewport_to_paper` applies).
        Value::Int(0 | 3) => Ok(UcsFrame::WORLD),
        // 2 the display system: in a plan view, the WCS turned back by the view's twist (X runs
        // right across the screen).
        Value::Int(2) => {
            let twist = cadcraft_geom::norm_angle(ctx.s.state().map_or(0.0, |st| st.view().twist));
            Ok(UcsFrame::WORLD.rotated_z(-twist))
        }
        Value::Int(1) => Ok(ctx.s.input_ucs()),
        // An object: its OCS. An entity of a block definition is found as `entget` finds it.
        // LINE and POINT keep their points in world coordinates whatever their extrusion (the
        // DXF Reference), so their system is the WCS.
        Value::Ename(h) => {
            let frame = |e: &Entity| match e.kind {
                cadcraft_doc::EntityKind::Line(_) | cadcraft_doc::EntityKind::Point(_) => Some(UcsFrame::WORLD),
                _ => ocs(e.common.extrusion),
            };
            let found = match ctx.s.doc().map_err(|e| LispError::new(e.to_string()))?.entity(*h) {
                Some(e) => frame(e),
                None => frame(&*block_entity(ctx, *h).ok_or_else(|| LispError::bad_arg("lentityp", v))?),
            };
            found.ok_or_else(|| LispError::bad_arg("lentityp", v))
        }
        // An extrusion direction: the OCS of objects with it.
        Value::Cons(_) => {
            let n = v.as_point().ok_or_else(|| LispError::bad_arg("coordinate system", v))?;
            ocs(cadcraft_geom::Vec3::new(n[0], n[1], n[2])).ok_or_else(|| LispError::bad_arg("coordinate system", v))
        }
        other => Err(LispError::bad_arg("coordinate system", other)),
    }
}

/// The object coordinate system of extrusion direction `n` (the arbitrary axis algorithm of the
/// DXF Reference): `None` for a direction with no length.
fn ocs(n: cadcraft_geom::Vec3) -> Option<crate::ucs::UcsFrame> {
    use cadcraft_geom::Vec3;
    let l = n.len();
    if !(l > 1e-12 && l.is_finite()) {
        return None;
    }
    let n = n * (1.0 / l);
    let w = if n.x.abs() < 1.0 / 64.0 && n.y.abs() < 1.0 / 64.0 { Vec3::new(0.0, 1.0, 0.0) } else { Vec3::Z };
    let ax = w.cross(n);
    crate::ucs::UcsFrame::new(Vec3::ZERO, ax, n.cross(ax))
}

/// `trans` between the display system (2) of the active layout viewport and paper space's
/// display system (3): the viewport's scale, and where its view sits on the sheet. `None` for any
/// other pair of systems, or with no active viewport (on the Model tab, or on the sheet itself,
/// the two line up).
fn viewport_to_paper(ctx: &Ctx<'_>, from: &Value, to: &Value, p: cadcraft_geom::Vec3, disp: bool) -> Option<cadcraft_geom::Vec3> {
    let to_paper = match (from, to) {
        (Value::Int(2), Value::Int(3)) => true,
        (Value::Int(3), Value::Int(2)) => false,
        _ => return None,
    };
    let (_, vp) = ctx.s.state().ok()?.active_viewport()?;
    // Paper units per model unit; display coordinates are the world turned by the view twist, so
    // the view centre in them is turned too.
    let k = vp.scale();
    let (view, sheet) = (vp.view_center.rotate(vp.view_twist()), vp.center.xy());
    let q = if to_paper {
        let xy = if disp { p.xy() * k } else { sheet + (p.xy() - view) * k };
        xy.to3(p.z * k)
    } else {
        let xy = if disp { p.xy() / k } else { view + (p.xy() - sheet) / k };
        xy.to3(p.z / k)
    };
    Some(q)
}

/// `(trans pt from to [disp])`: `pt` from coordinate system `from` to `to` (0 WCS, 1 UCS, 2 and 3
/// display, an entity name for its OCS, or an extrusion direction); with `disp` non-nil `pt` is a
/// displacement, which the systems' origins don't move.
pub fn trans(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 3, 4)?;
    let p = a[0].as_point().ok_or_else(|| LispError::bad_arg("2D/3D point", &a[0]))?;
    let from = trans_system(ctx, &a[1])?;
    let to = trans_system(ctx, &a[2])?;
    let disp = a.get(3).is_some_and(|v| !v.is_nil());
    let p = cadcraft_geom::Vec3::new(p[0], p[1], p[2]);
    let q = if let Some(q) = viewport_to_paper(ctx, &a[1], &a[2], p, disp) {
        q
    } else if disp {
        let w = from.x * p.x + from.y * p.y + from.z() * p.z;
        cadcraft_geom::Vec3::new(w.dot(to.x), w.dot(to.y), w.dot(to.z()))
    } else {
        to.to_ucs3(from.to_wcs3(p))
    };
    if !q.is_finite() {
        return Err(LispError::bad_arg("2D/3D point", &a[0]));
    }
    Ok(Flow::Value(Value::point(&[q.x, q.y, q.z])))
}

/// What `(load name)` reads: a file loaded through APPLOAD (the web), or one on disk, with
/// `.lsp` added when the name has no extension.
pub fn load_source(s: &Session, name: &str) -> Option<String> {
    // An absolute path names a file first: an APPLOAD entry sharing its base name is only the
    // fallback when no such file is on disk (a file registered where there is no file system).
    let absolute = std::path::Path::new(name).is_absolute();
    if !absolute && let Some(t) = s.lisp_file(name) {
        return Some(t);
    }
    let candidates =
        if std::path::Path::new(name).extension().is_none() { vec![format!("{name}.lsp"), name.to_string()] } else { vec![name.to_string()] };
    // An absolute path is read as given. A relative name is looked up in the support folder only,
    // never in the process working folder: that can be the folder of a drawing just opened from a
    // file manager, and a `tools.lsp` shipped beside it must not answer a startup file's
    // `(load "tools")` (#1927). Without a support folder (the command-line tool, which has no
    // startup files) a relative name is read as given.
    let dir = match s.lisp_support_dir() {
        Some(d) if !absolute => d,
        // A path in the support folder (an autoload target, see [`support_file`]) names that file
        // only: an APPLOAD entry of the same base name from another folder is not it.
        _ => {
            let in_support = s
                .lisp_support_dir()
                .is_some_and(|d| std::path::Path::new(name).starts_with(std::path::absolute(d).unwrap_or_else(|_| d.to_path_buf())));
            return read_module(candidates.iter().map(std::path::PathBuf::from))
                .or_else(|| if absolute && !in_support { s.lisp_file(name) } else { None });
        }
    };
    // A relative name stays inside the support folder: plain folder and file names only. `..` would
    // climb out of it, and on Windows a rooted name (`\tools`) or a drive-relative one (`C:tools`,
    // the working folder of drive C) is not absolute, yet joined to the folder it replaces it.
    use std::path::Component;
    if !std::path::Path::new(name).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
        return None;
    }
    read_module(candidates.iter().map(|c| dir.join(c)))
}

/// `name` in the support folder, as an absolute path, when a file it names is there: what an
/// autoload registration loads, so an APPLOAD entry of the same base name cannot take its place.
/// The path keeps `name` as given, so loading it tries the candidates in `load_source`'s order
/// (`name.lsp`, then `name`) and falls back between them as a relative load does. `None` for an
/// absolute path, no support folder, no such file there, or a folder path that is not valid UTF-8
/// (the relative name, loaded as before, keeps the native path intact).
pub fn support_file(s: &Session, name: &str) -> Option<String> {
    // Plain folder and file names only, as `load_source` takes: `..` would climb out of the folder,
    // and an absolute or rooted name would replace it.
    use std::path::Component;
    if !std::path::Path::new(name).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
        return None;
    }
    let dir = s.lisp_support_dir()?;
    let candidates =
        if std::path::Path::new(name).extension().is_none() { vec![format!("{name}.lsp"), name.to_string()] } else { vec![name.to_string()] };
    // Stating a candidate on a network path contacts its host: ask first, as `resolve_name_ignoring_case` does.
    if !candidates.iter().map(|c| dir.join(c)).any(|p| crate::file_access::check_read(&p).is_ok() && p.is_file()) {
        return None;
    }
    let p = dir.join(name);
    std::path::absolute(&p).unwrap_or(p).to_str().map(str::to_owned)
}

/// Read the first candidate that exists, trying each exact name first. A module written on Windows
/// names its include in one case and ships the file in another: Windows resolved that for free and
/// a case-sensitive file system does not, so when no candidate matched, retry with the case of the
/// name ignored. The folders in a candidate are used exactly as given.
fn read_module(paths: impl Iterator<Item = std::path::PathBuf>) -> Option<String> {
    let paths: Vec<std::path::PathBuf> = paths.collect();
    if let Some(text) = paths.iter().find_map(super::builtins::read_text_file) {
        return Some(text);
    }
    paths.iter().find_map(|path| resolve_name_ignoring_case(path).and_then(|found| super::builtins::read_text_file(&found)))
}

/// Find `path` when only the case of its last component differs from what is on disk.
///
/// Where a folder holds more than one spelling that matches, the smallest name wins, so the answer
/// does not depend on directory order.
#[cfg(not(target_arch = "wasm32"))]
fn resolve_name_ignoring_case(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let wanted = path.file_name()?.to_str()?.to_lowercase();
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => std::path::Path::new("."),
    };
    // Listing a folder opens it, and for a network path contacts its host: ask first.
    crate::file_access::check_read(dir).ok()?;
    let mut best: Option<std::path::PathBuf> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name();
        let Some(candidate) = name.to_str() else { continue };
        if candidate.to_lowercase() != wanted {
            continue;
        }
        let full = dir.join(candidate);
        // A link counts as the file it leads to. Following it opens its target, so ask first.
        if crate::file_access::check_read(&full).is_err() || !std::fs::metadata(&full).is_ok_and(|meta| meta.is_file()) {
            continue;
        }
        if best.as_ref().is_none_or(|prev| full < *prev) {
            best = Some(full);
        }
    }
    best
}

/// The web has no file system for path lookup.
#[cfg(target_arch = "wasm32")]
fn resolve_name_ignoring_case(_path: &std::path::Path) -> Option<std::path::PathBuf> {
    None
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod case_lookup_tests {
    use super::resolve_name_ignoring_case;
    use crate::file_access::{AutomationRoots, confine};

    /// Under automation roots the case fallback lists only a folder the roots let it read, and a
    /// link that leaves them is not a match.
    #[test]
    fn the_case_fallback_stays_inside_the_automation_roots() {
        let base = std::env::temp_dir().join(format!("cadcraft-case-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (inside, outside) = (base.join("in"), base.join("outside"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(inside.join("Tool.lsp"), "").unwrap();
        std::fs::write(outside.join("Tool.lsp"), "").unwrap();
        let roots = AutomationRoots::new(Some(&inside), None).unwrap();
        let find = |path: std::path::PathBuf| confine(roots.as_ref(), || resolve_name_ignoring_case(&path));

        assert!(find(inside.join("tool.lsp")).is_some(), "found inside the read root");
        assert!(find(outside.join("tool.lsp")).is_none(), "nothing is found outside the roots");
        #[cfg(unix)]
        {
            // A link's target is read from the link's own folder, so these hold even where the
            // temporary folder's path is relative.
            std::os::unix::fs::symlink("../outside/Tool.lsp", inside.join("Away.lsp")).unwrap();
            assert!(inside.join("Away.lsp").is_file(), "the link has a target");
            assert!(find(inside.join("away.lsp")).is_none(), "a link that leaves the roots");
            // This link may be read, since it leads back inside: only the check on the folder
            // itself keeps the fallback from listing that folder and finding it.
            std::os::unix::fs::symlink("../in/Tool.lsp", outside.join("Back.lsp")).unwrap();
            let back = confine(roots.as_ref(), || crate::file_access::check_read(outside.join("Back.lsp")));
            assert_eq!(back, Ok(()));
            assert!(find(outside.join("back.lsp")).is_none(), "a folder outside the roots is not listed");
        }
        // Without roots nothing is confined.
        assert!(resolve_name_ignoring_case(&outside.join("tool.lsp")).is_some());
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    #[test]
    fn autoload_prefers_the_support_folder_file() {
        let dir = std::env::temp_dir().join(format!("cadcraft-lisp-support-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("lazy.lsp"), "").unwrap();
        let mut s = Session::new();
        assert_eq!(support_file(&s, "lazy"), None);
        s.set_lisp_support_dir(Some(dir.clone()));
        // The name as given: loading it tries `lazy.lsp`, then `lazy`, as a relative load does.
        assert_eq!(support_file(&s, "lazy"), Some(dir.join("lazy").to_string_lossy().into_owned()));
        assert_eq!(load_source(&s, &support_file(&s, "lazy").unwrap()).as_deref(), Some(""));
        assert_eq!(support_file(&s, "other"), None);
        assert_eq!(support_file(&s, dir.join("lazy.lsp").to_str().unwrap()), None);
        // A name climbing out of the folder is refused, even when the file it names exists.
        let outside = dir.with_extension("lsp");
        std::fs::write(&outside, "").unwrap();
        assert_eq!(support_file(&s, &format!("../{}", dir.file_name().unwrap().to_string_lossy())), None);
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One 64 KB string occurring many times is charged by its length each time.
    #[test]
    fn shared_strings_spend_the_conversion_budgets() {
        let big = Value::str(&"x".repeat(64 << 10));
        // 600 x 64 KB is over the 32 MiB an entity list may hold; 100 x 64 KB is not.
        let list = |n: usize| {
            let mut items = vec![Value::cons(Value::Int(0), Value::str("TEXT"))];
            items.extend(std::iter::repeat_n(Value::cons(Value::Int(1), big.clone()), n));
            Value::list(items)
        };
        assert!(list_to_groups(&list(600)).is_err());
        assert!(list_to_groups(&list(100)).is_ok());
        // 1,000 x 64 KB is 4,096,000 units of the 2,000,000 SETVAR allows; 100 x 64 KB is not.
        let mut budget = TO_JSON_BUDGET;
        assert!(to_json_bounded(&Value::list(vec![big.clone(); 1_000]), 0, &mut budget).is_none());
        let mut budget = TO_JSON_BUDGET;
        assert!(to_json_bounded(&Value::list(vec![big; 100]), 0, &mut budget).is_some());
    }
}
