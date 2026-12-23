//! Visual LISP ActiveX (`vla-` and `vlax-`): the everyday subset that AutoLISP routines use (#2997).
//!
//! A drawing's objects are VLA-OBJECTs ([`Vla`]): the application, the active document, a
//! drawing entity (the same handle its entity name has), a model or paper space collection, and
//! the variants and safearrays the `vlax-` functions build. Two objects of the same handle are
//! `eq` and `equal`, so routines can compare them and use them as association keys.
//!
//! Names are resolved generically ([`resolve`]): `vla-get-X` reads property X, `vla-put-X` writes
//! it, and `vla-X` calls method X. The name is looked up where a function name is resolved (see
//! [`function_value`]), so `(mapcar 'vla-get-Layer …)`, `(apply …)`, `(function …)` and callbacks
//! all reach the same code. An unknown `vla-` name is not a function here: calling it is "no
//! function definition", as for any other undefined name. Resolving a `vla-` name binds no
//! variable, so `boundp` is nil for it unless the routine has set a variable of that name.
//!
//! Writes go through the entity path that `entmod` uses (the entity's DXF list is changed and
//! handed to `entmod`), so they share its validation, its change to the drawing and its undo. An
//! entity whose data its list cannot carry is refused first, and a put the drawing did not keep is
//! rolled back.
//! A write to an entity on a locked layer is refused with an error, which `entmod` itself does not
//! do; `vla-put` raises rather than returning nil, so a refused write is never mistaken for success.
//!
//! The behaviour follows Autodesk's public AutoLISP/ActiveX reference (see docs/autolisp.md).
//! Where that reference says nothing (the wording of errors, `vlax-dump-object`'s output, the
//! ObjectID numbers, which are session-local here), the choice is CADCraft's and documented there.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use cadcraft_doc::Handle;

use super::Env;
use super::LispError;
use super::drawing::{arity, entget, entmod, entmod_keeps_all};
use super::eval::{Ctx, Flow};
use super::value::{Sym, Value, charge_bytes, charge_work, drain_for_drop, equal, keep_for_drop, to_text};

/// VARIANT type codes (the ones these functions use).
const VT_EMPTY: i32 = 0;
const VT_I2: i32 = 2;
const VT_I4: i32 = 3;
const VT_R8: i32 = 5;
const VT_BSTR: i32 = 8;
const VT_DISPATCH: i32 = 9;
const VT_VARIANT: i32 = 12;
const VT_ARRAY: i32 = 0x2000;

/// Most elements one safearray may hold, so a routine can't make a huge array by accident.
const MAX_ELEMENTS: usize = 1 << 20;
/// How many ObjectIDs, and how many released references, a session keeps. The run's memory budget
/// starts afresh with each run, so it does not bound what the session accumulates.
const MAX_SESSION_IDS: usize = 1 << 20;

/// Most nodes and elements one check that a safearray doesn't hold itself may visit. A structure
/// this large is refused rather than walked, so a long chain of puts stays bounded.
const HOLD_NODES: usize = 1 << 20;

/// The elements of a safearray. Shared, so `vlax-safearray-fill` fills the array a routine holds.
pub type Elements = Arc<Mutex<Vec<Value>>>;

/// A collection of the drawing's objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Coll {
    /// `vla-get-ModelSpace`.
    Model,
    /// `vla-get-PaperSpace`: the entities of the layout the session is on (`layout.set`).
    Paper,
}

/// A VLA-OBJECT or a value the `vlax-` functions make.
#[derive(Debug, Clone)]
pub enum Vla {
    /// The AutoCAD application (`vlax-get-acad-object`).
    Application,
    /// The active drawing (`vla-get-ActiveDocument`).
    Document,
    /// A drawing entity: its handle, and this reference's own number (`r`). Two references to one
    /// entity are the same object (`same` compares handles), but `vlax-release-object` releases
    /// only the reference it is given, so each reference is numbered when it is made.
    Entity { h: Handle, r: u64 },
    /// A collection of the drawing's entities.
    Collection(Coll),
    /// A VARIANT: a type code and the value it holds.
    Variant { vt: i32, value: Value },
    /// A safearray with `(lower . upper)` bounds per dimension. Its elements are row-major.
    SafeArray { vt: i32, bounds: Vec<(i32, i32)>, data: Elements },
}

impl Drop for Vla {
    /// Frees what the object holds one level at a time (see `drain_for_drop`), so a chain of
    /// variants or safearrays any length long is dropped without recursion.
    fn drop(&mut self) {
        let mut work = Vec::new();
        self.take_children(&mut work);
        drain_for_drop(work);
    }
}

impl Vla {
    /// Move the values this object holds onto `work`, leaving it holding nothing. A safearray's
    /// elements are taken only when nothing else shares its storage.
    pub(super) fn take_children(&mut self, work: &mut Vec<Value>) {
        match self {
            Vla::Variant { value, .. } => keep_for_drop(work, std::mem::replace(value, Value::Nil)),
            Vla::SafeArray { data, .. } => {
                let shared = std::mem::replace(data, Arc::new(Mutex::new(Vec::new())));
                if let Ok(cell) = Arc::try_unwrap(shared) {
                    for v in cell.into_inner().unwrap_or_else(|e| e.into_inner()) {
                        keep_for_drop(work, v);
                    }
                }
            }
            Vla::Entity { .. } | Vla::Collection(_) | Vla::Application | Vla::Document => {}
        }
    }

    /// What `type` answers for it.
    pub fn type_name(&self) -> &'static str {
        match self {
            Vla::Application | Vla::Document | Vla::Entity { .. } | Vla::Collection(_) => "VLA-OBJECT",
            Vla::Variant { .. } => "VARIANT",
            Vla::SafeArray { .. } => "SAFEARRAY",
        }
    }

    /// How it prints.
    pub fn print(&self) -> String {
        match self {
            Vla::Application => "#<VLA-OBJECT IAcadApplication>".into(),
            Vla::Document => "#<VLA-OBJECT IAcadDocument>".into(),
            Vla::Entity { h, .. } => format!("#<VLA-OBJECT {:X}>", h.0),
            Vla::Collection(Coll::Model) => "#<VLA-OBJECT IAcadModelSpace>".into(),
            Vla::Collection(Coll::Paper) => "#<VLA-OBJECT IAcadPaperSpace>".into(),
            Vla::Variant { vt, value } => format!("#<VARIANT {vt} {}>", to_text(value, true)),
            // The count is read under the lock: copying the elements out would cost a whole array per print.
            Vla::SafeArray { vt, data, .. } => format!("#<SAFEARRAY {vt} {} elements>", data.lock().map_or(0, |d| d.len())),
        }
    }
}

/// The elements of a safearray, copied out. `None` only if the lock was poisoned by a panic.
fn elements_of(data: &Elements) -> Option<Vec<Value>> {
    let copy = data.lock().ok().map(|d| d.clone())?;
    // Copying the array is work in proportion to its length, which the interpreter's step limit sees.
    charge_work(u64::try_from(copy.len()).unwrap_or(u64::MAX));
    Some(copy)
}

/// Does the value hold the array `target`, directly or inside a variant, a list, a function body
/// or another array? A safearray put into itself would make a cycle that nothing frees, so the
/// writes refuse it. Pass a list of values as one value, so a part shared by several of them is
/// walked once. Walks without recursing, visiting each object once (a shared part is walked once,
/// however many paths reach it), and refuses when the walk exceeds `HOLD_NODES`. The nodes
/// visited count as work done in the running step, so the interpreter's step limit sees them. A
/// poisoned lock counts as holding it. Called before the target's lock is taken.
fn holds_array(v: &Value, target: &Elements) -> Result<bool, LispError> {
    let mut budget = HOLD_NODES;
    let found = hold_walk(v, target, &mut budget);
    charge_work(u64::try_from(HOLD_NODES - budget).unwrap_or(u64::MAX));
    found
}

fn hold_walk(v: &Value, target: &Elements, budget: &mut usize) -> Result<bool, LispError> {
    let too_large = || LispError::new("a safearray is too large to check for a cycle");
    let mut work = vec![v.clone()];
    let mut seen: HashSet<usize> = HashSet::new();
    while let Some(x) = work.pop() {
        match &x {
            Value::Cons(c) => {
                *budget = budget.checked_sub(1).ok_or_else(too_large)?;
                if seen.insert(Arc::as_ptr(c) as usize) {
                    work.push(c.car.clone());
                    work.push(c.cdr.clone());
                }
            }
            // A function's body can hold a safearray, so it is walked like a list.
            Value::Func(f) => {
                *budget = budget.checked_sub(1).ok_or_else(too_large)?;
                if seen.insert(Arc::as_ptr(f) as usize) {
                    work.push(f.body.clone());
                }
            }
            Value::Vla(o) => {
                *budget = budget.checked_sub(1).ok_or_else(too_large)?;
                if !seen.insert(Arc::as_ptr(o) as usize) {
                    continue;
                }
                match &**o {
                    Vla::Variant { value, .. } => work.push(value.clone()),
                    Vla::SafeArray { data, .. } => {
                        if Arc::ptr_eq(data, target) {
                            return Ok(true);
                        }
                        if seen.insert(Arc::as_ptr(data) as usize) {
                            let Ok(items) = data.lock() else { return Ok(true) };
                            *budget = budget.checked_sub(items.len()).ok_or_else(too_large)?;
                            work.extend(items.iter().cloned());
                        }
                    }
                    Vla::Entity { .. } | Vla::Collection(_) | Vla::Application | Vla::Document => {}
                }
            }
            _ => {}
        }
    }
    Ok(false)
}

/// Two VLA values are the same object: objects compare by what they stand for. Variants and
/// safearrays are the same only when they are the same value (the caller checks `Arc::ptr_eq`).
pub fn same(a: &Vla, b: &Vla) -> bool {
    match (a, b) {
        (Vla::Application, Vla::Application) | (Vla::Document, Vla::Document) => true,
        (Vla::Entity { h: x, .. }, Vla::Entity { h: y, .. }) => x == y,
        (Vla::Collection(x), Vla::Collection(y)) => x == y,
        _ => false,
    }
}

/// What a resolved name does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Get,
    Put,
    Method,
}

/// A `vla-` function name resolved to a property or method.
#[derive(Debug, Clone)]
pub struct Dispatch {
    /// The name as written, upper case (what `to_text` prints).
    pub name: String,
    pub op: Op,
    /// The property or method's name, upper case.
    pub member: String,
}

/// The properties this subset has, by name (upper case).
const PROPS: &[&str] = &[
    "ACTIVEDOCUMENT",
    "MODELSPACE",
    "PAPERSPACE",
    "COUNT",
    "HANDLE",
    "OBJECTID",
    "OWNERID",
    "LAYER",
    "LINETYPE",
    "COLOR",
    "CENTER",
    "INSERTIONPOINT",
    "STARTPOINT",
    "ENDPOINT",
    "RADIUS",
    "HEIGHT",
    "TEXTSTRING",
];

/// The properties a `vla-put-` may write.
const WRITABLE: &[&str] = &["LAYER", "LINETYPE", "COLOR", "CENTER", "INSERTIONPOINT", "STARTPOINT", "ENDPOINT", "RADIUS", "HEIGHT", "TEXTSTRING"];

/// The methods this subset has (upper case).
const METHODS: &[&str] = &["REGEN", "OBJECTIDTOOBJECT", "ITEM"];

/// The function a `vla-` name stands for, if this subset has it: `GET-`/`PUT-` prefixed
/// properties, and the methods in `METHODS`. Any other name is not a function.
pub fn resolve(name: &str) -> Option<Dispatch> {
    let up = name.to_ascii_uppercase();
    let rest = up.strip_prefix("VLA-")?;
    let mk = |op, member: &str| Some(Dispatch { name: up.clone(), op, member: member.to_string() });
    if let Some(p) = rest.strip_prefix("GET-")
        && PROPS.contains(&p)
    {
        return mk(Op::Get, p);
    }
    if let Some(p) = rest.strip_prefix("PUT-")
        && WRITABLE.contains(&p)
    {
        return mk(Op::Put, p);
    }
    // A bare `vla-X` is a method name only: a property is read with `vla-get-X`, as in AutoCAD.
    if METHODS.contains(&rest) {
        return mk(Op::Method, rest);
    }
    None
}

/// The value of a `vla-` symbol that is not a variable: its function, or nil when it isn't one.
pub fn function_value(name: &str) -> Value {
    if !name.starts_with("VLA-") {
        return Value::Nil;
    }
    resolve(name).map_or(Value::Nil, |d| Value::VlaFn(Arc::new(d)))
}

// ---------------- object identity ----------------

/// What an ObjectID stands for: a drawing entity, or a collection (the owner of an entity).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    Entity(Handle),
    /// Model space.
    Model,
    /// The paper space of the layout with this name: an ID given for one layout is not another's.
    Layout(Arc<str>),
}

/// The session's ObjectIDs, and the object references released with `vlax-release-object`. IDs
/// are local to the session: they are counted from 1 as objects are first asked for, and never
/// reused (the session is out of them after 2^31 - 2, which is refused, not repeated). An ID
/// belongs to the drawing (by its `uid`) whose object was asked for: in another drawing it is
/// not an object. A reference is numbered from `next_ref` when it is made; a release keys on that
/// number, so releasing one reference leaves the others to the same entity usable.
#[derive(Debug)]
pub struct Ids {
    by_key: HashMap<(u64, Key), i32>,
    by_id: HashMap<i32, (u64, Key)>,
    next: i32,
    next_ref: u64,
    released: HashSet<u64>,
    /// Most ObjectIDs, and most released references, the session keeps.
    cap: usize,
}

impl Default for Ids {
    fn default() -> Ids {
        Ids { by_key: HashMap::new(), by_id: HashMap::new(), next: 1, next_ref: 1, released: HashSet::new(), cap: MAX_SESSION_IDS }
    }
}

impl Ids {
    /// Lower the cap, so a test reaches it without making a million objects.
    #[cfg(test)]
    pub(crate) fn set_cap(&mut self, n: usize) {
        self.cap = n;
    }

    fn id(&mut self, uid: u64, k: Key) -> Result<i32, LispError> {
        if let Some(i) = self.by_key.get(&(uid, k.clone())) {
            return Ok(*i);
        }
        if self.next == i32::MAX || self.by_key.len() >= self.cap {
            return Err(LispError::new("no more ObjectIDs are available in this session"));
        }
        // The session keeps each ObjectID it gives out, so a new one counts against the run's memory
        // budget (charged before it is kept), as a release does.
        charge_bytes(2 * (std::mem::size_of::<(u64, Key)>() + std::mem::size_of::<i32>()))?;
        let i = self.next;
        self.next += 1;
        self.by_key.insert((uid, k.clone()), i);
        self.by_id.insert(i, (uid, k));
        Ok(i)
    }

    fn new_ref(&mut self) -> u64 {
        let r = self.next_ref;
        self.next_ref = self.next_ref.saturating_add(1);
        r
    }
}

/// The unique id of the drawing the routine is working in (an ObjectID belongs to it).
fn drawing_uid(ctx: &Ctx<'_>) -> Result<u64, LispError> {
    ctx.s.state().map(|s| s.uid).map_err(|_| LispError::new("no drawing is open"))
}

/// The ObjectID of an entity or collection of the current drawing.
fn object_id(ctx: &mut Ctx<'_>, k: Key) -> Result<i32, LispError> {
    let uid = drawing_uid(ctx)?;
    ctx.s.lisp.vla.id(uid, k)
}

/// A new reference to the entity `h`, numbered for release (see `Ids`).
fn entity_object(ctx: &mut Ctx<'_>, h: Handle) -> Value {
    let r = ctx.s.lisp.vla.new_ref();
    Value::Vla(Arc::new(Vla::Entity { h, r }))
}

// ---------------- helpers ----------------

fn object(v: &Value) -> Result<Arc<Vla>, LispError> {
    match v {
        Value::Vla(o) => Ok(o.clone()),
        _ => Err(LispError::bad_arg("vla-object-p", v)),
    }
}

/// Is the entity in the drawing (in model space, on a layout or in a block definition)?
fn exists(ctx: &Ctx<'_>, h: Handle) -> bool {
    ctx.s.doc().is_ok_and(|d| d.entity(h).is_some() || d.blocks.values().any(|b| b.entities.contains(h)))
}

/// The object is usable: an entity that is in the drawing and this reference is not released.
fn live(ctx: &Ctx<'_>, h: Handle, r: u64) -> Result<(), LispError> {
    if ctx.s.lisp.vla.released.contains(&r) {
        return Err(LispError::new("the object has been released (vlax-release-object)"));
    }
    if !exists(ctx, h) {
        return Err(LispError::new("the object has been erased"));
    }
    Ok(())
}

/// The handles of a collection, in order. Listing them is work proportional to their number, which
/// counts against the step limit (a loop of `vla-Item` over a large space is not one step each).
fn coll_handles(ctx: &Ctx<'_>, c: Coll) -> Vec<Handle> {
    let v = space_handles(ctx, c);
    charge_work(u64::try_from(v.len()).unwrap_or(u64::MAX));
    v
}

fn space_handles(ctx: &Ctx<'_>, c: Coll) -> Vec<Handle> {
    let Ok(d) = ctx.s.doc() else { return Vec::new() };
    match c {
        Coll::Model => d.model.iter().map(|e| e.handle).collect(),
        Coll::Paper => current_layout(ctx).and_then(|n| d.layout(&n)).map_or_else(Vec::new, |l| l.entities.iter().map(|e| e.handle).collect()),
    }
}

/// The layout PaperSpace is: the tab being displayed (also while a viewport is active, when the
/// session edits model space). On the Model tab, the drawing's active layout, which the document
/// lists first.
fn current_layout(ctx: &Ctx<'_>) -> Option<String> {
    match ctx.s.layout_space() {
        cadcraft_doc::Space::Paper(n) => Some(n),
        cadcraft_doc::Space::Model => ctx.s.doc().ok()?.paper_space_layouts().first().map(|l| l.name.clone()),
    }
}

/// The key of a collection's ObjectID: model space, or the layout the paper space is now.
fn coll_key(ctx: &Ctx<'_>, c: Coll) -> Result<Key, LispError> {
    match c {
        Coll::Model => Ok(Key::Model),
        Coll::Paper => current_layout(ctx).map(|n| Key::Layout(n.into())).ok_or_else(|| LispError::new("the drawing has no layout")),
    }
}

/// The collection that owns an entity. A paper space entity on a layout other than the current one
/// has no collection here (PaperSpace is the current layout's), so its owner is an error.
fn space_coll(ctx: &Ctx<'_>, h: Handle) -> Result<Coll, LispError> {
    let Ok(d) = ctx.s.doc() else { return Ok(Coll::Model) };
    match d.space_of(h) {
        Some(cadcraft_doc::Space::Paper(name)) => {
            if current_layout(ctx).is_some_and(|n| n == name) {
                Ok(Coll::Paper)
            } else {
                Err(LispError::new("the object is on a layout that is not the current one"))
            }
        }
        Some(cadcraft_doc::Space::Model) => Ok(Coll::Model),
        None => Err(LispError::new("the object is in a block definition")),
    }
}

/// A point from a list of two or three numbers, or a variant or safearray of them.
fn point_of(v: &Value) -> Option<Vec<f64>> {
    // Variants inside variants are unwrapped in a loop, so a chain of any depth is not recursed.
    let mut v = v;
    while let Value::Vla(o) = v {
        let Vla::Variant { value, .. } = &**o else { break };
        charge_work(1);
        v = value;
    }
    let items: Vec<Value> = match v {
        Value::Vla(o) => match &**o {
            Vla::SafeArray { data, .. } => {
                // The length is checked before the elements are copied.
                let d = data.lock().ok()?;
                if !(2..=3).contains(&d.len()) {
                    return None;
                }
                d.clone()
            }
            _ => return None,
        },
        Value::Cons(_) => return v.as_point().map(|p| p.to_vec()),
        _ => return None,
    };
    let nums: Vec<f64> = items.iter().map(Value::as_number).collect::<Option<_>>()?;
    if nums.len() != 2 && nums.len() != 3 {
        return None;
    }
    let mut p = nums;
    p.resize(3, 0.0);
    Some(p)
}

fn doubles(p: &[f64]) -> Elements {
    Arc::new(Mutex::new(p.iter().map(|x| Value::Real(*x)).collect()))
}

/// A 3D point as AutoCAD hands it out: a variant holding a three-element double safearray.
fn point_variant(p: &[f64]) -> Result<Value, LispError> {
    // A variant and its three-element array are memory the routine holds: they count against the budget.
    charge_bytes(2 * std::mem::size_of::<Vla>() + 3 * std::mem::size_of::<Value>())?;
    Ok(Value::Vla(Arc::new(Vla::Variant {
        vt: VT_ARRAY | VT_R8,
        value: Value::Vla(Arc::new(Vla::SafeArray { vt: VT_R8, bounds: vec![(0, 2)], data: doubles(p) })),
    })))
}

/// The properties an entity answers with a default when its list has no group for them (the writer
/// leaves out a group that holds its default).
fn has_default(prop: &str) -> bool {
    matches!(prop, "COLOR" | "LINETYPE")
}

/// Is the name a linetype the drawing can use: one of the three built-in names, or one it has loaded?
fn linetype_known(ctx: &Ctx<'_>, name: &str) -> bool {
    ["BYLAYER", "BYBLOCK", "CONTINUOUS"].iter().any(|n| n.eq_ignore_ascii_case(name)) || ctx.s.doc().is_ok_and(|d| d.linetype(name).is_some())
}

/// The index of the group `code` in the entity's list.
fn locate(items: &[Value], code: i32) -> Option<usize> {
    items.iter().position(|p| p.car().as_number() == Some(f64::from(code)))
}

/// A DXF group an entity property reads and writes, and what kind of value it holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Str,
    Int,
    Real,
    Point,
}

/// The DXF entity name of a list (its group 0), or empty for a list without one.
fn kind_of(list: &Value) -> String {
    list.iter()
        .find(|p| p.car().as_number() == Some(0.0))
        .and_then(|p| if let Value::Str(s) = p.cdr() { Some(s.to_string()) } else { None })
        .unwrap_or_default()
}

/// Does an entity of this DXF kind have the property? A group number alone does not say: a LINE's
/// group 10 is its start point, a CIRCLE's is its centre, and a TEXT's group 40 is its height,
/// where a CIRCLE's is its radius. Properties with no kind test are the ones every entity has.
fn has_property(prop: &str, kind: &str) -> bool {
    match prop {
        "CENTER" => matches!(kind, "CIRCLE" | "ARC" | "ELLIPSE"),
        "STARTPOINT" | "ENDPOINT" => kind == "LINE",
        "INSERTIONPOINT" => matches!(kind, "TEXT" | "MTEXT" | "INSERT" | "ATTRIB" | "ATTDEF"),
        "RADIUS" => matches!(kind, "CIRCLE" | "ARC"),
        "HEIGHT" => matches!(kind, "TEXT" | "MTEXT" | "ATTRIB" | "ATTDEF"),
        // A TEXT's string is its group 1. An MTEXT keeps its text in chunks and a caret encoding, so it
        // is not a property here.
        "TEXTSTRING" => kind == "TEXT",
        _ => true,
    }
}

fn group_of(prop: &str) -> Option<(i32, Kind)> {
    Some(match prop {
        "LAYER" => (8, Kind::Str),
        "LINETYPE" => (6, Kind::Str),
        "COLOR" => (62, Kind::Int),
        "CENTER" | "INSERTIONPOINT" | "STARTPOINT" => (10, Kind::Point),
        "ENDPOINT" => (11, Kind::Point),
        "RADIUS" | "HEIGHT" => (40, Kind::Real),
        "TEXTSTRING" => (1, Kind::Str),
        _ => return None,
    })
}

/// The entity's DXF list (from `entget`), or an error when it has none.
fn dxf_list(ctx: &mut Ctx<'_>, h: Handle) -> Result<Value, LispError> {
    match entget(ctx, vec![Value::Ename(h)])? {
        Flow::Value(v) if !v.is_nil() => Ok(v),
        _ => Err(LispError::new("the object has been erased")),
    }
}

// ---------------- properties ----------------

/// `vla-get-X` on an object.
fn get(ctx: &mut Ctx<'_>, o: &Vla, prop: &str) -> Result<Value, LispError> {
    match o {
        Vla::Application => match prop {
            "ACTIVEDOCUMENT" => Ok(Value::Vla(Arc::new(Vla::Document))),
            _ => Err(invalid(prop)),
        },
        Vla::Document => match prop {
            "MODELSPACE" => Ok(Value::Vla(Arc::new(Vla::Collection(Coll::Model)))),
            "PAPERSPACE" => Ok(Value::Vla(Arc::new(Vla::Collection(Coll::Paper)))),
            _ => Err(invalid(prop)),
        },
        Vla::Collection(c) => match prop {
            "COUNT" => Ok(Value::Int(i32::try_from(coll_handles(ctx, *c).len()).unwrap_or(i32::MAX))),
            "OBJECTID" => {
                let k = coll_key(ctx, *c)?;
                Ok(Value::Int(object_id(ctx, k)?))
            }
            _ => Err(invalid(prop)),
        },
        Vla::Entity { h, r } => {
            let (h, r) = (*h, *r);
            live(ctx, h, r)?;
            match prop {
                "HANDLE" => Ok(Value::str(&format!("{:X}", h.0))),
                "OBJECTID" => Ok(Value::Int(object_id(ctx, Key::Entity(h))?)),
                "OWNERID" => {
                    let c = space_coll(ctx, h)?;
                    let k = coll_key(ctx, c)?;
                    Ok(Value::Int(object_id(ctx, k)?))
                }
                _ => {
                    let Some((code, kind)) = group_of(prop) else { return Err(invalid(prop)) };
                    let list = dxf_list(ctx, h)?;
                    if !has_property(prop, &kind_of(&list)) {
                        return Err(LispError::new(format!("property {prop} is not available for this object")));
                    }
                    let items: Vec<Value> = list.iter().collect();
                    let found = locate(&items, code).map(|i| items[i].cdr());
                    match (found, kind) {
                        (Some(v), Kind::Point) => {
                            let p = point_of(&v).ok_or_else(|| LispError::new(format!("{prop} has no point value")))?;
                            point_variant(&p)
                        }
                        (Some(v), _) => Ok(v),
                        (None, _) if prop == "LINETYPE" => Ok(Value::str("BYLAYER")),
                        (None, _) if prop == "COLOR" => Ok(Value::Int(256)),
                        (None, _) => Err(LispError::new(format!("property {prop} is not available for this object"))),
                    }
                }
            }
        }
        Vla::Variant { .. } | Vla::SafeArray { .. } => Err(LispError::new("a variant has no properties")),
    }
}

/// `vla-put-X` on an object: refused on a read-only property, a locked layer or an erased entity.
/// The change goes through `entmod`, so it is validated, changes the drawing and is undone as
/// `entmod`'s is.
fn put(ctx: &mut Ctx<'_>, o: &Vla, prop: &str, v: &Value) -> Result<(), LispError> {
    let Vla::Entity { h, r } = o else {
        return Err(LispError::new(format!("property {prop} is read-only for this object")));
    };
    let (h, r) = (*h, *r);
    live(ctx, h, r)?;
    // An entity of a block definition reads, but `entmod` (and so a put) has no way to change it.
    if ctx.s.doc().is_ok_and(|d| d.entity(h).is_none()) {
        return Err(LispError::new("the object is in a block definition and cannot be changed here"));
    }
    if crate::cmd::curves::is_locked(ctx.s, h) {
        return Err(LispError::new("the object is on a locked layer"));
    }
    let Some((code, kind)) = group_of(prop).filter(|_| WRITABLE.contains(&prop)) else {
        return Err(LispError::new(format!("property {prop} is read-only for this object")));
    };
    let new = match kind {
        Kind::Point => {
            let p = point_of(v).ok_or_else(|| LispError::bad_arg("point", v))?;
            if !p.iter().all(|x| x.is_finite()) {
                return Err(LispError::new(format!("{prop} needs finite numbers")));
            }
            Value::point(&p)
        }
        Kind::Str if matches!(v, Value::Str(_)) => v.clone(),
        Kind::Str => return Err(LispError::bad_arg("stringp", v)),
        Kind::Int if matches!(v, Value::Int(_)) => v.clone(),
        Kind::Int => return Err(LispError::bad_arg("fixp", v)),
        Kind::Real => Value::Real(v.as_number().ok_or_else(|| LispError::bad_arg("numberp", v))?),
    };
    // A value the drawing would change into another one (it takes the size of a radius, keeps the
    // low 16 bits of a colour) is refused here, before the entity is touched.
    match &new {
        Value::Real(x) if !x.is_finite() => return Err(LispError::new(format!("{prop} needs a finite number"))),
        Value::Real(x) if matches!(prop, "RADIUS" | "HEIGHT") && *x <= 0.0 => {
            return Err(LispError::new(format!("{prop} must be above zero")));
        }
        // The reader keeps a height of at least 1e-9, so a smaller one would be read back as another value.
        Value::Real(x) if prop == "HEIGHT" && *x < 1e-9 => return Err(LispError::new("Height must be at least 1e-9")),
        Value::Str(n) if prop == "LAYER" && !crate::cmd::valid_layer_name(n.as_ref()) => {
            return Err(LispError::new("a layer needs a name the drawing accepts (not empty, no control or reserved characters)"));
        }
        Value::Str(n) if prop == "LINETYPE" && !linetype_known(ctx, n.as_ref()) => {
            return Err(LispError::new(format!("linetype {n} is not loaded in the drawing")));
        }
        Value::Int(c) if prop == "COLOR" && !(0..=256).contains(c) => return Err(LispError::new("a colour is an index from 0 to 256")),
        _ => {}
    }
    let list = dxf_list(ctx, h)?;
    if !has_property(prop, &kind_of(&list)) {
        return Err(LispError::new(format!("property {prop} is not available for this object")));
    }
    // Replace the group in place. A colour or linetype the entity does not carry yet (its default) is
    // inserted right after its layer group, inside the entity's common part: appended at the end it
    // could fall after a `101` embedded object (a multiline attribute), where the reader does not look.
    let mut items: Vec<Value> = list.iter().collect();
    if prop == "COLOR" {
        // A true colour (group 420) wins over the colour index when read, so a new index drops it.
        items.retain(|p| !matches!(p.car().as_number(), Some(c) if c == 420.0 || c == 430.0));
    }
    let mut done = false;
    if let Some(i) = locate(&items, code) {
        items[i] = Value::cons(Value::Int(code), new.clone());
        done = true;
    }
    if !done {
        let at = match prop {
            "COLOR" | "LINETYPE" => {
                let layer = items.iter().position(|p| p.car().as_number() == Some(8.0));
                Some(layer.map_or(0, |i| i + 1))
            }
            _ => None,
        };
        if let Some(at) = at {
            items.insert(at, Value::cons(Value::Int(code), new.clone()));
            done = true;
        }
    }
    if !done {
        return Err(LispError::new(format!("property {prop} is not available for this object")));
    }
    let refused = || LispError::new(format!("the object's {prop} could not be changed"));
    // An entity that holds data its list cannot (a dimension's overrides, an image's file) would lose it.
    if !entmod_keeps_all(ctx, h) {
        return Err(LispError::new("the object holds data an entity list cannot carry, so it cannot be changed here"));
    }
    let before = ctx.s.doc().ok().and_then(|d| d.entity(h)).cloned();
    match entmod(ctx, vec![Value::list(items)])? {
        Flow::Value(v) if !v.is_nil() => {}
        _ => return Err(refused()),
    }
    // Read it back: a write the drawing did not keep is an error, not a success.
    let back = if matches!(kind, Kind::Point) {
        // The stored point itself: no point variant is made (that is charged, and could fail after the change).
        let list = dxf_list(ctx, h)?;
        let items: Vec<Value> = list.iter().collect();
        locate(&items, code).map_or(Value::Nil, |i| items[i].cdr())
    } else {
        get(ctx, &Vla::Entity { h, r }, prop)?
    };
    let kept = match kind {
        Kind::Point => point_of(&new).zip(point_of(&back)).is_some_and(|(a, b)| a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= 1e-9)),
        // Layer and linetype names are not case-sensitive, and a ByLayer linetype is read back as BYLAYER.
        Kind::Str if matches!(prop, "LAYER" | "LINETYPE") => {
            matches!((&new, &back), (Value::Str(a), Value::Str(b)) if a.eq_ignore_ascii_case(b))
        }
        _ => equal(&new, &back, 1e-9),
    };
    if kept {
        return Ok(());
    }
    // The drawing stored another value than the one given (a justified text moves its own point):
    // the entity goes back as it was, so a refused put changes nothing.
    if let (Some(was), Ok(d)) = (before, ctx.s.doc_mut()) {
        let _ = d.modify_entity(h, |e| {
            e.common = was.common.clone();
            e.kind = was.kind.clone();
        });
        ctx.s.touch();
    }
    Err(refused())
}

/// Does the object have the property (`vlax-property-available-p`)?
fn available(ctx: &mut Ctx<'_>, o: &Vla, prop: &str) -> bool {
    if !PROPS.contains(&prop) {
        return false;
    }
    match o {
        Vla::Application => prop == "ACTIVEDOCUMENT",
        Vla::Document => matches!(prop, "MODELSPACE" | "PAPERSPACE"),
        Vla::Collection(_) => matches!(prop, "COUNT" | "OBJECTID"),
        Vla::Entity { h, r } => {
            if ctx.s.lisp.vla.released.contains(r) || !exists(ctx, *h) {
                return false;
            }
            match prop {
                "HANDLE" | "OBJECTID" => true,
                "OWNERID" => space_coll(ctx, *h).is_ok(),
                // Layer is on every entity, and the others only where the entity's list has them.
                _ if prop == "LAYER" => true,
                _ if matches!(prop, "COLOR" | "LINETYPE") => true,
                _ => group_of(prop).is_some_and(|(code, _)| {
                    dxf_list(ctx, *h).is_ok_and(|l| {
                        let items: Vec<Value> = l.iter().collect();
                        has_property(prop, &kind_of(&l)) && (has_default(prop) || locate(&items, code).is_some())
                    })
                }),
            }
        }
        Vla::Variant { .. } | Vla::SafeArray { .. } => false,
    }
}

fn invalid(prop: &str) -> LispError {
    LispError::new(format!("invalid property name: {prop}"))
}

// ---------------- methods ----------------

/// `vla-X` on an object: `Regen` (the drawing's), `ObjectIDToObject` (the document's), `Item` (a
/// collection's, 0-based).
fn invoke(ctx: &mut Ctx<'_>, o: &Vla, method: &str, args: &[Value]) -> Result<Value, LispError> {
    match (o, method) {
        (Vla::Document, "REGEN") => {
            ctx.s.touch();
            Ok(Value::Nil)
        }
        (Vla::Document, "OBJECTIDTOOBJECT") => {
            arity(args, 1, 1)?;
            let Value::Int(id) = args[0] else { return Err(LispError::bad_arg("fixp", &args[0])) };
            let uid = drawing_uid(ctx)?;
            // An ID counts only in the drawing whose object it was given for.
            match ctx.s.lisp.vla.by_id.get(&id).cloned() {
                Some((u, Key::Entity(h))) if u == uid && exists(ctx, h) => Ok(entity_object(ctx, h)),
                Some((u, Key::Model)) if u == uid => Ok(Value::Vla(Arc::new(Vla::Collection(Coll::Model)))),
                // A layout's ID names that layout: it is the PaperSpace object only while it is the current one.
                Some((u, Key::Layout(n))) if u == uid && current_layout(ctx).is_some_and(|c| *c == *n) => {
                    Ok(Value::Vla(Arc::new(Vla::Collection(Coll::Paper))))
                }
                Some((u, Key::Layout(_))) if u == uid => Err(LispError::new("the layout of this object is not the current one")),
                _ => Err(LispError::new(format!("no object has ObjectID {id}"))),
            }
        }
        (Vla::Collection(c), "ITEM") => {
            arity(args, 1, 1)?;
            let Value::Int(i) = args[0] else { return Err(LispError::bad_arg("fixp", &args[0])) };
            let items = coll_handles(ctx, *c);
            let h =
                usize::try_from(i).ok().and_then(|i| items.get(i).copied()).ok_or_else(|| LispError::new(format!("index {i} is out of range")))?;
            Ok(entity_object(ctx, h))
        }
        _ => Err(LispError::new(format!("invalid method name: {method}"))),
    }
}

// ---------------- the dispatch for `vla-` names ----------------

/// Call a resolved `vla-` function.
pub fn call(ctx: &mut Ctx<'_>, d: &Dispatch, args: Vec<Value>) -> Result<Flow, LispError> {
    match d.op {
        Op::Get => {
            arity(&args, 1, 1)?;
            let o = object(&args[0])?;
            Ok(Flow::Value(get(ctx, &o, &d.member)?))
        }
        Op::Put => {
            arity(&args, 2, 2)?;
            let o = object(&args[0])?;
            put(ctx, &o, &d.member, &args[1])?;
            Ok(Flow::Value(Value::Nil))
        }
        Op::Method => {
            let Some(first) = args.first() else { return Err(LispError::new("too few arguments")) };
            let o = object(first)?;
            Ok(Flow::Value(invoke(ctx, &o, &d.member, &args[1..])?))
        }
    }
}

/// The `vlax-` property or method named by a symbol or string, for the generic forms.
fn member_name(v: &Value) -> Result<String, LispError> {
    match v {
        Value::Sym(s) => Ok(s.name().to_string()),
        Value::Str(s) => Ok(s.to_ascii_uppercase()),
        _ => Err(LispError::bad_arg("stringp", v)),
    }
}

// ---------------- the vlax- functions ----------------

pub fn get_acad_object(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 0, 0)?;
    Ok(Flow::Value(Value::Vla(Arc::new(Vla::Application))))
}

pub fn ename_to_vla_object(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let Value::Ename(h) = a[0] else { return Err(LispError::bad_arg("enamep", &a[0])) };
    Ok(Flow::Value(if exists(ctx, h) { entity_object(ctx, h) } else { Value::Nil }))
}

pub fn vla_object_to_ename(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let o = object(&a[0])?;
    Ok(Flow::Value(match &*o {
        Vla::Entity { h, .. } => Value::Ename(*h),
        _ => Value::Nil,
    }))
}

pub fn release_object(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let o = object(&a[0])?;
    if let Vla::Entity { r, .. } = &*o
        && !ctx.s.lisp.vla.released.contains(r)
    {
        // The session keeps each released reference's number, so a release counts against the
        // run's memory budget (charged before it is kept): a loop that makes and releases
        // references stops with "out of memory" instead of growing the set without limit.
        if ctx.s.lisp.vla.released.len() >= ctx.s.lisp.vla.cap {
            return Err(LispError::new("too many objects have been released in this session"));
        }
        charge_bytes(2 * std::mem::size_of::<u64>())?;
        ctx.s.lisp.vla.released.insert(*r);
    }
    Ok(Flow::Value(Value::Nil))
}

pub fn object_released_p(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let o = object(&a[0])?;
    Ok(Flow::Value(Value::bool(matches!(&*o, Vla::Entity { r, .. } if ctx.s.lisp.vla.released.contains(r)))))
}

/// `vlax-erased-p`: T for an entity that is no longer in the drawing (given as an object or as a name).
pub fn erased_p(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let h = match &a[0] {
        Value::Ename(h) => *h,
        Value::Vla(o) => match &**o {
            Vla::Entity { h, .. } => *h,
            _ => return Ok(Flow::Value(Value::Nil)),
        },
        v => return Err(LispError::bad_arg("vla-object-p", v)),
    };
    Ok(Flow::Value(Value::bool(!exists(ctx, h))))
}

/// `vlax-typeinfo-available-p`: T for the objects this subset models (they have type information,
/// as AutoCAD's do); nil for variants and safearrays.
pub fn typeinfo_available_p(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let o = object(&a[0])?;
    Ok(Flow::Value(Value::bool(matches!(&*o, Vla::Application | Vla::Document | Vla::Entity { .. } | Vla::Collection(_)))))
}

pub fn get_property(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let o = object(&a[0])?;
    let prop = member_name(&a[1])?;
    Ok(Flow::Value(get(ctx, &o, &prop)?))
}

pub fn put_property(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 3, 3)?;
    let o = object(&a[0])?;
    let prop = member_name(&a[1])?;
    put(ctx, &o, &prop, &a[2])?;
    Ok(Flow::Value(Value::Nil))
}

pub fn invoke_method(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, usize::MAX)?;
    let o = object(&a[0])?;
    let m = member_name(&a[1])?;
    Ok(Flow::Value(invoke(ctx, &o, &m, &a[2..])?))
}

pub fn property_available_p(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 3)?;
    let o = object(&a[0])?;
    let prop = member_name(&a[1])?;
    // The optional third argument asks for a property that can also be changed (`vla-put-` has it).
    let writable = a.get(2).is_some_and(|v| !v.is_nil());
    let can_change = !writable
        || match &*o {
            // A put reaches model space and layouts, not the entities of a block definition.
            // ... and not an entity whose data a put would lose (the put refuses it).
            Vla::Entity { h, .. } => {
                WRITABLE.contains(&prop.as_str())
                    && ctx.s.doc().is_ok_and(|d| d.entity(*h).is_some())
                    && !crate::cmd::curves::is_locked(ctx.s, *h)
                    && entmod_keeps_all(ctx, *h)
            }
            _ => false,
        };
    Ok(Flow::Value(Value::bool(can_change && available(ctx, &o, &prop))))
}

pub fn method_applicable_p(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let o = object(&a[0])?;
    let m = member_name(&a[1])?;
    let ok = match &*o {
        Vla::Document => m == "REGEN" || m == "OBJECTIDTOOBJECT",
        Vla::Collection(_) => m == "ITEM",
        _ => false,
    };
    Ok(Flow::Value(Value::bool(ok)))
}

/// `vlax-dump-object`: the object and each of its properties, printed. Returns nil.
pub fn dump_object(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 2)?;
    let o = object(&a[0])?;
    let mut text = format!("object: {}\n", o.print());
    for p in PROPS {
        if available(ctx, &o, p)
            && let Ok(v) = get(ctx, &o, p)
        {
            text.push_str(&format!("  {p}: {}\n", to_text(&v, true)));
        }
    }
    super::builtins::emit(ctx, &text, None)?;
    Ok(Flow::Value(Value::Nil))
}

/// `(vlax-3d-point x y [z])` or `(vlax-3d-point '(x y [z]))`: a variant of a three-double array.
pub fn point_3d(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    let p = match a.as_slice() {
        [v] => point_of(v).ok_or_else(|| LispError::bad_arg("listp", v))?,
        [_, _] | [_, _, _] => {
            let mut p = Vec::with_capacity(3);
            for v in &a {
                p.push(v.as_number().ok_or_else(|| LispError::bad_arg("numberp", v))?);
            }
            p.resize(3, 0.0);
            p
        }
        _ => return Err(LispError::new("bad number of arguments")),
    };
    Ok(Flow::Value(point_variant(&p)?))
}

/// The parts of the safearray a `vlax-` function takes: a safearray, or a variant holding one.
fn safearray(v: &Value) -> Result<(Vec<(i32, i32)>, Elements), LispError> {
    // Variants inside variants are unwrapped in a loop, so a chain of any depth is not recursed.
    let mut cur = v;
    while let Value::Vla(o) = cur {
        match &**o {
            Vla::SafeArray { bounds, data, .. } => return Ok((bounds.clone(), data.clone())),
            Vla::Variant { value, .. } => {
                charge_work(1);
                cur = value;
            }
            _ => break,
        }
    }
    Err(LispError::bad_arg("safearrayp", v))
}

/// Bounds from `(lower . upper)`, or from a list of such pairs (one per dimension).
fn bounds_of(v: &Value) -> Result<Vec<(i32, i32)>, LispError> {
    let pairs: Vec<Value> = match (v.car(), v.cdr()) {
        (Value::Int(_), Value::Int(_)) => vec![v.clone()],
        _ => v.to_vec(),
    };
    let mut bounds = Vec::with_capacity(pairs.len());
    for b in &pairs {
        let (Value::Int(lo), Value::Int(hi)) = (b.car(), b.cdr()) else { return Err(LispError::bad_arg("(lower . upper)", b)) };
        if hi < lo {
            return Err(LispError::new("safearray upper bound is below its lower bound"));
        }
        bounds.push((lo, hi));
    }
    if bounds.is_empty() {
        return Err(LispError::new("safearray needs bounds"));
    }
    Ok(bounds)
}

/// `(vlax-make-safearray type bounds)`: bounds are `(lower . upper)` or a list of them.
pub fn make_safearray(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let Value::Int(vt) = a[0] else { return Err(LispError::bad_arg("fixp", &a[0])) };
    // Each numeric type fills with zero, as AutoCAD does; a string with "", an object or variant
    // with nil. A type code this subset does not have is refused (before anything is charged),
    // not given a nil array.
    let fill = match vt {
        VT_I2 | VT_I4 => Value::Int(0),
        VT_R8 => Value::Real(0.0),
        VT_BSTR => Value::str(""),
        VT_DISPATCH | VT_VARIANT => Value::Nil,
        _ => return Err(LispError::new(format!("invalid safearray type: {vt}"))),
    };
    let bounds = bounds_of(&a[1])?;
    if bounds.len() != 1 {
        return Err(LispError::new("only one-dimensional safearrays are supported here"));
    }
    let mut count: usize = 1;
    for (lo, hi) in &bounds {
        let n = usize::try_from(i64::from(*hi) - i64::from(*lo) + 1).unwrap_or(usize::MAX);
        count = count.saturating_mul(n);
    }
    if count > MAX_ELEMENTS {
        return Err(LispError::new("out of memory: safearray too large"));
    }
    // The elements are Values held in memory, so they count against the run's memory budget like
    // the text a routine makes (charged before the allocation, so a refused array is never made).
    let bytes = count.checked_mul(std::mem::size_of::<Value>()).ok_or_else(|| LispError::new("out of memory: safearray too large"))?;
    charge_bytes(bytes)?;
    let data = Arc::new(Mutex::new(vec![fill; count]));
    Ok(Flow::Value(Value::Vla(Arc::new(Vla::SafeArray { vt, bounds, data }))))
}

/// `(vlax-safearray-fill sa list)`: the list must hold one value per element. The array is
/// filled in place and returned.
pub fn safearray_fill(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let (_, data) = safearray(&a[0])?;
    let values = a[1].to_vec();
    // The whole list is checked as one value: a part shared by many of its elements is walked once.
    if holds_array(&a[1], &data)? {
        return Err(LispError::new("a safearray cannot hold itself"));
    }
    let mut elems = data.lock().map_err(|_| LispError::new("the safearray is unavailable"))?;
    if values.len() != elems.len() {
        return Err(LispError::new(format!("safearray has {} elements, the list has {}", elems.len(), values.len())));
    }
    *elems = values;
    drop(elems);
    Ok(Flow::Value(a[0].clone()))
}

/// `(vlax-safearray->list sa)`: the elements, in order.
pub fn safearray_to_list(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let (_, data) = safearray(&a[0])?;
    let elems = elements_of(&data).ok_or_else(|| LispError::new("the safearray is unavailable"))?;
    Ok(Flow::Value(Value::list(elems)))
}

/// `(vlax-make-variant value [type])`: a variant holding the value; the type is worked out from the value when not given.
pub fn make_variant(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 2)?;
    // A variant is memory the routine holds: it counts against the run's budget like text does.
    charge_bytes(std::mem::size_of::<Vla>())?;
    let vt = match a.get(1) {
        Some(Value::Int(t)) => *t,
        Some(v) => return Err(LispError::bad_arg("fixp", v)),
        None => match &a[0] {
            Value::Int(_) => VT_I4,
            Value::Real(_) => VT_R8,
            Value::Str(_) => VT_BSTR,
            Value::Nil => VT_EMPTY,
            Value::Vla(o) if !matches!(&**o, Vla::Variant { .. } | Vla::SafeArray { .. }) => VT_DISPATCH,
            _ => VT_VARIANT,
        },
    };
    Ok(Flow::Value(Value::Vla(Arc::new(Vla::Variant { vt, value: a[0].clone() }))))
}

/// `(vlax-variant-value v)`: what the variant holds.
pub fn variant_value(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    match &a[0] {
        Value::Vla(o) => match &**o {
            Vla::Variant { value, .. } => Ok(Flow::Value(value.clone())),
            Vla::SafeArray { .. } => Ok(Flow::Value(a[0].clone())),
            _ => Err(LispError::bad_arg("variantp", &a[0])),
        },
        v => Err(LispError::bad_arg("variantp", v)),
    }
}

/// `(cadcraft-vla-collection->list coll)` (CADCraft's own name, not a `vla-` one): the objects of a collection, as the `vlax-for` loop walks them.
pub fn collection_to_list(ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 1, 1)?;
    let o = object(&a[0])?;
    let Vla::Collection(c) = &*o else { return Err(LispError::bad_arg("vla-collection-p", &a[0])) };
    let items: Vec<Value> = coll_handles(ctx, *c).into_iter().map(|h| entity_object(ctx, h)).collect();
    Ok(Flow::Value(Value::list(items)))
}

/// `vlax-safearray-get-element sa index`: a one-dimensional element by index (its bounds count).
pub fn safearray_get_element(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 2, 2)?;
    let (bounds, data) = safearray(&a[0])?;
    let i = element_index(&bounds, &a[1])?;
    // One element is read under the lock: the array is not copied for it.
    let elems = data.lock().map_err(|_| LispError::new("the safearray is unavailable"))?;
    Ok(Flow::Value(elems.get(i).cloned().unwrap_or_default()))
}

/// `vlax-safearray-put-element sa index value`.
pub fn safearray_put_element(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    arity(&a, 3, 3)?;
    let (bounds, data) = safearray(&a[0])?;
    let i = element_index(&bounds, &a[1])?;
    if holds_array(&a[2], &data)? {
        return Err(LispError::new("a safearray cannot hold itself"));
    }
    let mut elems = data.lock().map_err(|_| LispError::new("the safearray is unavailable"))?;
    let slot = elems.get_mut(i).ok_or_else(|| LispError::new("index out of range"))?;
    *slot = a[2].clone();
    Ok(Flow::Value(a[2].clone()))
}

/// The zero-based element for an index into a one-dimensional safearray.
fn element_index(bounds: &[(i32, i32)], idx: &Value) -> Result<usize, LispError> {
    let Value::Int(i) = idx else { return Err(LispError::bad_arg("fixp", idx)) };
    let [(lo, hi)] = bounds else { return Err(LispError::new("only one-dimensional safearrays are supported here")) };
    if *i < *lo || *i > *hi {
        return Err(LispError::new(format!("index {i} is out of range")));
    }
    usize::try_from(i64::from(*i) - i64::from(*lo)).map_err(|_| LispError::new("index out of range"))
}

/// The upper or lower bound of a dimension (dimensions count from 1).
fn bound(a: &[Value], upper: bool) -> Result<Flow, LispError> {
    arity(a, 2, 2)?;
    let (bounds, _) = safearray(&a[0])?;
    let Value::Int(d) = a[1] else { return Err(LispError::bad_arg("fixp", &a[1])) };
    let (lo, hi) = usize::try_from(d)
        .ok()
        .and_then(|d| d.checked_sub(1))
        .and_then(|d| bounds.get(d).copied())
        .ok_or_else(|| LispError::new(format!("dimension {d} is out of range")))?;
    Ok(Flow::Value(Value::Int(if upper { hi } else { lo })))
}

pub fn safearray_u_bound(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    bound(&a, true)
}

pub fn safearray_l_bound(_ctx: &mut Ctx<'_>, a: Vec<Value>) -> Result<Flow, LispError> {
    bound(&a, false)
}

/// The `vlax-vb…` type constants (the VARIANT codes the safearray functions take).
pub fn install_constants(env: &mut Env) {
    for (name, code) in [
        ("VLAX-VBINTEGER", VT_I2),
        ("VLAX-VBLONG", VT_I4),
        ("VLAX-VBDOUBLE", VT_R8),
        ("VLAX-VBSTRING", VT_BSTR),
        ("VLAX-VBOBJECT", VT_DISPATCH),
        ("VLAX-VBVARIANT", VT_VARIANT),
    ] {
        env.globals.insert(Sym::new(name), Value::Int(code));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::{Elements, HOLD_NODES, Ids, Key, Value, Vla, doubles, holds_array, point_of, safearray};
    use crate::lisp::value::take_work;

    /// An array of one element, which holds `inner`.
    fn wrap(inner: Value) -> Value {
        Value::Vla(Arc::new(Vla::SafeArray { vt: 12, bounds: vec![(0, 0)], data: Arc::new(Mutex::new(vec![inner])) }))
    }

    fn fresh() -> Elements {
        Arc::new(Mutex::new(vec![Value::Nil]))
    }

    /// The chain of arrays a put-element loop makes, `levels` long.
    fn chain(levels: usize) -> Value {
        let mut v = Value::Int(1);
        for _ in 0..levels {
            v = wrap(v);
        }
        v
    }

    #[test]
    fn a_long_chain_is_checked_within_the_budget() {
        let target = fresh();
        assert_eq!(holds_array(&chain(1_000), &target).ok(), Some(false));
    }

    #[test]
    fn a_chain_longer_than_the_budget_is_refused_not_walked() {
        // Each level costs two visits (the array and its element), so this needs more than HOLD_NODES.
        let target = fresh();
        let too_long = HOLD_NODES / 2 + 1;
        let e = holds_array(&chain(too_long), &target).unwrap_err();
        assert!(e.msg.contains("too large to check"), "{}", e.msg);
    }

    #[test]
    fn a_shared_dag_is_checked_once_per_array() {
        // Each level holds the one below twice: 2^60 paths, but 120 arrays.
        let mut v = Value::Int(1);
        for _ in 0..60 {
            let data = Arc::new(Mutex::new(vec![v.clone(), v]));
            v = Value::Vla(Arc::new(Vla::SafeArray { vt: 12, bounds: vec![(0, 1)], data }));
        }
        let target = fresh();
        assert_eq!(holds_array(&v, &target).ok(), Some(false));
        // And the array it reaches is found, though it is shared.
        let bottom = Arc::new(Mutex::new(vec![Value::Int(7)]));
        let mut w = Value::Vla(Arc::new(Vla::SafeArray { vt: 12, bounds: vec![(0, 0)], data: bottom.clone() }));
        for _ in 0..60 {
            let data = Arc::new(Mutex::new(vec![w.clone(), w]));
            w = Value::Vla(Arc::new(Vla::SafeArray { vt: 12, bounds: vec![(0, 1)], data }));
        }
        assert_eq!(holds_array(&w, &bottom).ok(), Some(true));
    }

    #[test]
    fn the_walk_counts_its_nodes_as_work_and_a_shared_part_once() {
        let target = fresh();
        let big = chain(2_000);
        take_work();
        assert_eq!(holds_array(&big, &target).ok(), Some(false));
        let single = take_work();
        // The walk is work the interpreter's step limit sees.
        assert!(single >= 2_000, "{single}");
        // A hundred elements that all share the one structure cost about one walk, not a hundred.
        let many = Value::list(vec![big; 100]);
        assert_eq!(holds_array(&many, &target).ok(), Some(false));
        let all = take_work();
        assert!(all < 2 * single, "{all} vs {single}");
    }

    #[test]
    fn a_function_body_that_holds_the_array_is_found() {
        use crate::lisp::value::Func;
        let bottom = Arc::new(Mutex::new(vec![Value::Int(7)]));
        let arr = Value::Vla(Arc::new(Vla::SafeArray { vt: 12, bounds: vec![(0, 0)], data: bottom.clone() }));
        let f = Value::Func(Arc::new(Func { name: None, params: Vec::new(), locals: Vec::new(), body: Value::list(vec![arr]) }));
        assert_eq!(holds_array(&f, &bottom).ok(), Some(true));
        assert_eq!(holds_array(&f, &fresh()).ok(), Some(false));
    }

    /// A chain of `levels` variants around a three-double safearray.
    fn variant_chain(levels: usize) -> Value {
        let mut v = Value::Vla(Arc::new(Vla::SafeArray { vt: 5, bounds: vec![(0, 2)], data: doubles(&[1.0, 2.0, 3.0]) }));
        for _ in 0..levels {
            v = Value::Vla(Arc::new(Vla::Variant { vt: 12, value: v }));
        }
        v
    }

    #[test]
    fn a_million_deep_variant_chain_is_looked_through_without_recursion() {
        // Run on the test thread's own stack: a recursive unwrap would overflow it.
        let v = variant_chain(1_000_000);
        assert_eq!(point_of(&v), Some(vec![1.0, 2.0, 3.0]));
        let (bounds, data) = safearray(&v).unwrap();
        assert_eq!(bounds, vec![(0, 2)]);
        assert_eq!(data.lock().unwrap().len(), 3);
        drop(v);
        // A chain with no safearray at its end is refused, not recursed either.
        let mut hollow = Value::Int(1);
        for _ in 0..1_000_000 {
            hollow = Value::Vla(Arc::new(Vla::Variant { vt: 12, value: hollow }));
        }
        assert!(safearray(&hollow).is_err());
        assert_eq!(point_of(&hollow), None);
    }

    #[test]
    fn the_session_runs_out_of_object_ids_instead_of_repeating_one() {
        let mut ids = Ids::default();
        let first = ids.id(1, Key::Model).unwrap();
        assert_eq!(ids.id(1, Key::Model).unwrap(), first, "the same object keeps its number");
        ids.next = i32::MAX;
        assert!(ids.id(1, Key::Layout("Layout1".into())).is_err(), "a new object gets no repeated number");
        assert_eq!(ids.id(1, Key::Model).unwrap(), first, "numbers already given stay valid");
        // The same object in another drawing is another object with its own number.
        let mut ids = Ids::default();
        assert_ne!(ids.id(1, Key::Model).unwrap(), ids.id(2, Key::Model).unwrap());
    }
}
