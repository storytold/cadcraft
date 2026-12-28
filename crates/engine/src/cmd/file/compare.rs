//! COMPARE: compare the drawing with another one (a file read through the io hooks, or an open
//! drawing). Objects are matched by geometry and properties first (preferring the same handle),
//! then by handle: the same handle with other geometry or properties is a change. What is left
//! is only in this drawing or only in the other. With `xdata: true`, objects that only differ in
//! their xdata are changes too. The comparison stays on the session for the
//! canvas overlay, next/previous navigation and COMPAREEXPORT until COMPARECLOSE.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use cadcraft_doc::{Block, BlockBoundsCache, Drawing, Entity, EntityKind, Handle, MAX_BLOCK_DEPTH, Space, entity_bounds_cached, xdata_apps};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Value, json};

use super::super::{CommandSpec, bad, str_param};

use super::{base64_decode, io};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

mod detail;
mod export;

/// Objects compared per drawing; more are left out (and the result says so).
pub const MAX_OBJECTS: usize = 200_000;
/// Objects listed per kind of difference in the JSON result.
const MAX_LISTED: usize = 1000;
/// Block definition objects hashed into a reference's signature, per drawing.
const MAX_BLOCK_WORK: usize = 1_000_000;
/// The change areas: the extents are cut into at most this many cells per side.
const GRID: usize = 32;

/// A drawing comparison: what differs between the current drawing and another one.
#[derive(Clone, Debug)]
pub struct Comparison {
    /// The drawing compared ([`crate::DocState::uid`]).
    pub uid: u64,
    /// The other open drawing's [`crate::DocState::uid`], when COMPARE ran on `{document}`.
    pub other_uid: Option<u64>,
    /// The space compared (the tab shown when COMPARE ran).
    pub space: Space,
    /// The other drawing's name.
    pub other_name: String,
    /// The other drawing (its objects are drawn where they differ).
    pub other: Arc<Drawing>,
    /// The other drawing's file, when it has one: COMPAREEXPORT resolves its relative xref
    /// paths from that file's folder.
    pub other_path: Option<String>,
    /// Whether the objects' xdata was compared too.
    pub xdata: bool,
    /// Only in this drawing (handles here).
    pub added: Vec<Handle>,
    /// Only in the other drawing (handles there).
    pub removed: Vec<Handle>,
    /// The same handle in both with other geometry or properties, or (when compared) the same
    /// object with other xdata: (here, there).
    pub changed: Vec<(Handle, Handle)>,
    /// Objects found in both.
    pub common: usize,
    /// The object or block-definition work budget was exceeded: not everything was compared.
    pub truncated: bool,
    /// Areas holding differences, in reading order (top to bottom, left to right).
    pub regions: Vec<Bounds2>,
    /// The area shown last by next/previous (`None` before the first).
    pub at: Option<usize>,
}

impl Comparison {
    pub fn differences(&self) -> usize {
        self.added.len() + self.removed.len() + self.changed.len()
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("compare", "Compare Drawings...", run_compare)
            .menu(&["Tools", "Compare Drawings..."])
            .params(
                "{path} | {data: base64, name} | {document: index or title}, xdata: false → {other, added: [{handle, type}], removed, \
                 changed: [{handle, other, type, what, detail, xdata}], counts: {added, removed, changed, common}, regions, truncated, message}. \
                 `xdata: true` also compares the objects' xdata (not that of objects inside blocks, nor extension dictionaries): \
                 an object that differs only there is changed, with `what` = xdata, and its `xdata` lists the applications that \
                 differ. Handles in xdata are compared only between objects with the same handle. \
                 detail says what changed inside the object; \"old\" is the value in the other drawing (the one compared with), \"new\" the value in this drawing: \
                 {text: {old, new}} for TEXT and MTEXT, {attribs: [{tag, old, new}]} for a block reference (null when only one has the tag; the nth attribute of a repeated tag is compared with the nth of the other), \
                 {moved} for TEXT, MTEXT and a reference, {scaled, rotated, block: {old, new}} for a reference, an attribs entry {tag, moved} for an attribute moved by itself (with old and new only if its value changed too; one that follows its moved, rotated or scaled reference is not listed), {properties: [layer, color, linetype, lineweight, ltscale]} for changed properties; {} when only other geometry or xdata changed",
            )
            .noundo()
            .report_only()
            .interactive(|_| Ok(Box::new(CompareM))),
        CommandSpec::new("compare.next", "Next Change", |s, _| step(s, 1)).params("→ {region, of}: zoom to the next area with changes").noundo(),
        CommandSpec::new("compare.previous", "Previous Change", |s, _| step(s, -1)).params("→ {region, of}").noundo(),
        CommandSpec::new("compareclose", "Close Comparison", run_close).params("{}: end the comparison and its overlay").noundo(),
        export::spec(),
    ]
}

/// Read the drawing to compare with from `{path}`, `{data, name}` or `{document}`.
fn other_drawing(s: &Session, p: &Value) -> Result<(Arc<Drawing>, String, Option<u64>)> {
    const CMD: &str = "compare";
    if let Some(d) = p.get("document").filter(|v| !v.is_null()) {
        let st = match (d.as_u64(), d.as_str()) {
            (Some(i), _) => usize::try_from(i).ok().and_then(|i| s.docs.get(i)),
            (_, Some(t)) => s.docs.iter().find(|st| st.title.eq_ignore_ascii_case(t.trim())),
            _ => None,
        };
        let st = st.ok_or_else(|| bad(CMD, format!("no open drawing {d}")))?;
        return Ok((st.drawing().clone(), st.title.clone(), Some(st.uid)));
    }
    let hooks = io().ok_or_else(|| bad(CMD, "file formats are not available in this build"))?;
    if let Some(path) = str_param(p, "path") {
        let bytes = read_path(path)?;
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
        let d = (hooks.read)(&bytes, path).map_err(|e| bad(CMD, format!("{name}: {e}")))?;
        return Ok((Arc::new(d), name, None));
    }
    let data = str_param(p, "data").ok_or_else(|| bad(CMD, "`path`, `data` (base64) or `document` is required"))?;
    let bytes = base64_decode(data).ok_or_else(|| bad(CMD, "invalid base64"))?;
    let name = str_param(p, "name").unwrap_or("Drawing.dxf").to_string();
    let d = (hooks.read)(&bytes, &name).map_err(|e| bad(CMD, format!("{name}: {e}")))?;
    Ok((Arc::new(d), name, None))
}

/// The bytes of the drawing to compare with, held to the automation roots.
fn read_path(_path: &str) -> Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::file_access::check_read(_path).map_err(|e| bad("compare", e))?;
        crate::capped_read::read_capped(std::path::Path::new(_path), super::MAX_DRAWING_BYTES).map_err(|e| bad("compare", format!("{_path}: {e}")))
    }
    #[cfg(target_arch = "wasm32")]
    Err(bad("compare", "paths are not available on the web: open the other drawing and compare with it by name (`document`)"))
}

/// A number rounded to 1e-6, the precision at which two drawings are compared.
pub(super) fn rounded(f: f64) -> f64 {
    let r = (f * 1e6).round() / 1e6;
    if r == 0.0 { 0.0 } else { r }
}

/// Rounds coordinates (1e-6) so that a drawing written and read back still matches itself.
fn round(v: &mut Value, depth: usize) {
    if depth > 64 {
        return;
    }
    match v {
        Value::Number(n) if n.is_f64() => {
            if let Some(f) = n.as_f64() {
                *v = json!(rounded(f));
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| round(x, depth + 1)),
        Value::Object(o) => o.values_mut().for_each(|x| round(x, depth + 1)),
        _ => {}
    }
}

/// Signatures of objects: geometry and properties hashed separately; references include their
/// block definition's contents.
struct Signer<'a> {
    d: &'a Drawing,
    /// What each block holds: a hash of it without the blocks it refers to, and their names. It is
    /// read once, from whatever depths the block is reached.
    contents: HashMap<String, Arc<(u64, Vec<String>)>>,
    /// Blocks read whole: the signature, and how many levels of blocks are nested below.
    blocks: HashMap<String, (u64, usize)>,
    /// Blocks read from some depth that hold others past [`MAX_BLOCK_DEPTH`], signed by name only:
    /// the signature from that depth.
    cut: HashMap<(String, usize), u64>,
    /// The deepest level reached in the block being signed.
    reached: usize,
    work: usize,
    work_limit: usize,
    /// An object in a block definition was left out at the work limit.
    block_truncated: bool,
    /// When set, a block's signature also covers its base point, units, annotative and overlay
    /// flags and xref file, with relative xref, image and data link paths taken from the folder
    /// given, and the
    /// signatures of a multileader and a dimension cover their blocks'. Each object in a block
    /// then also counts with its visibility, transparency, thickness and extrusion, and an
    /// anonymous block's signature leaves out its name (a dimension also leaves its block's name
    /// out of its own geometry; an INSERT or MLEADER keeps it).
    frames: Option<Option<&'a std::path::Path>>,
}

impl<'a> Signer<'a> {
    fn new(d: &'a Drawing) -> Self {
        Signer {
            d,
            contents: HashMap::new(),
            blocks: HashMap::new(),
            cut: HashMap::new(),
            reached: 0,
            work: 0,
            work_limit: MAX_BLOCK_WORK,
            block_truncated: false,
            frames: None,
        }
    }
    /// A signer whose block signatures also cover what changes how a reference draws the block.
    fn with_frames(d: &'a Drawing, folder: Option<&'a std::path::Path>) -> Self {
        Signer { frames: Some(folder), ..Signer::new(d) }
    }
    /// The signature of a top-level object's geometry, with the blocks it refers to.
    fn geometry(&mut self, k: &EntityKind) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        own_geometry(k).hash(&mut h);
        if let Some(n) = self.reference(k) {
            self.block(n, 0).hash(&mut h);
        }
        h.finish()
    }
    /// The block an object's signature covers.
    fn reference<'k>(&self, k: &'k EntityKind) -> Option<&'k str> {
        match k {
            EntityKind::Insert(i) => Some(&i.block),
            EntityKind::MLeader(m) if self.frames.is_some() => m.block.as_ref().map(|b| b.block.as_str()),
            EntityKind::Dimension(dm) if self.frames.is_some() => dm.block.as_deref(),
            _ => None,
        }
    }
    /// The signature of a block reached at `depth`. It does not depend on what was signed before:
    /// a cached one is used only where reading the block again would give the same.
    fn block(&mut self, name: &str, depth: usize) -> u64 {
        let block = self.d.block(name);
        // As the block is named itself: two blocks can have names that differ only in case.
        let key = block.map_or(name, |b| &b.name).to_string();
        if let Some(&(v, below)) = self.blocks.get(&key)
            && depth + below < MAX_BLOCK_DEPTH
        {
            self.reached = self.reached.max(depth + below);
            return v;
        }
        let at = (key, depth);
        if let Some(v) = self.cut.get(&at) {
            self.reached = MAX_BLOCK_DEPTH;
            return *v;
        }
        let key = at.0;
        let outer = std::mem::replace(&mut self.reached, depth);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        // With frames, an anonymous block (`*D3`, `*U7`) is signed by its contents only: the
        // same block can have another generated name in another drawing. Only a dimension's
        // geometry leaves the name out, so this matches renamed `*D` blocks, not `*U` references.
        if !(self.frames.is_some() && block.is_some_and(|b| b.anonymous)) {
            name.to_ascii_lowercase().hash(&mut h);
        }
        if depth < MAX_BLOCK_DEPTH
            && let Some(b) = block
        {
            let contents = self.contents(b);
            contents.0.hash(&mut h);
            for n in &contents.1 {
                self.block(n, depth + 1).hash(&mut h);
            }
        }
        let v = h.finish();
        if self.reached < MAX_BLOCK_DEPTH {
            self.blocks.insert(key, (v, self.reached - depth));
        } else {
            self.cut.insert((key, depth), v);
        }
        self.reached = self.reached.max(outer);
        v
    }
    /// What block `b` holds itself.
    fn contents(&mut self, b: &Block) -> Arc<(u64, Vec<String>)> {
        if let Some(c) = self.contents.get(&b.name) {
            return c.clone();
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut refs = Vec::new();
        if let Some(folder) = self.frames {
            let mut xref = b.xref_path.clone();
            if let Some(x) = xref.as_mut() {
                export::rebase_path(x, folder);
            }
            (format!("{:?}", b.base), b.units, b.annotative, b.xref_overlay, xref).hash(&mut h);
        }
        for e in b.entities.iter() {
            if self.work >= self.work_limit {
                self.block_truncated = true;
                break;
            }
            self.work += 1;
            match self.frames {
                // An image's file and a table's data link, from the folder given.
                Some(folder) if matches!(e.kind, EntityKind::Image(_) | EntityKind::Table(_)) => {
                    let mut k = e.kind.clone();
                    export::rebase(&mut k, folder);
                    own_geometry(&k).hash(&mut h);
                }
                _ => own_geometry(&e.kind).hash(&mut h),
            }
            // Whether there is a block is part of the hash, so the names line up with the objects.
            let reference = self.reference(&e.kind);
            reference.is_some().hash(&mut h);
            refs.extend(reference.map(str::to_string));
            properties(e).hash(&mut h);
            if self.frames.is_some() {
                let c = &e.common;
                format!("{:?}|{}|{}|{:?}", c.transparency, c.visible, (c.thickness * 1e6).round(), c.extrusion).hash(&mut h);
            }
        }
        let c = Arc::new((h.finish(), refs));
        self.contents.insert(b.name.clone(), c.clone());
        c
    }
}

/// A hash of an object's geometry, without the block it refers to.
fn own_geometry(k: &EntityKind) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut v = serde_json::to_value(k).unwrap_or(Value::Null);
    // What is derived from the geometry is not compared: a dimension's generated block, its
    // cached measurement, and its text position unless the user placed the text.
    if let (Some(o), EntityKind::Dimension(dm)) = (v.as_object_mut(), k) {
        o.remove("block");
        o.remove("measurement");
        if !dm.user_text_pos {
            o.remove("textMid");
        }
    }
    round(&mut v, 0);
    v.to_string().hash(&mut h);
    h.finish()
}

fn properties(e: &Entity) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let c = &e.common;
    c.layer.to_ascii_lowercase().hash(&mut h);
    format!("{:?}|{}|{:?}|{}", c.color, c.linetype.to_ascii_lowercase(), c.lineweight, (c.ltscale * 1e6).round()).hash(&mut h);
    h.finish()
}

/// An object's xdata by application (upper case), whatever their order, with each value in one
/// form: numbers by their exact value, layer names in lower case. Handles are kept only when
/// `handles` is set; otherwise only whether there is one, as another program numbers them anew.
fn xdata_groups(e: &Entity, handles: bool) -> BTreeMap<String, Vec<(i32, String)>> {
    let mut out: BTreeMap<String, Vec<(i32, String)>> = BTreeMap::new();
    for (app, groups) in xdata_apps(&e.common.xdata) {
        out.entry(app.to_ascii_uppercase()).or_default().extend(groups.iter().map(|t| {
            let v = t.value.trim();
            let v = match t.code {
                1002 => v.to_string(),
                1003 => v.to_ascii_lowercase(),
                1004 => v.to_ascii_uppercase(),
                1005 => match Handle::parse_hex(v) {
                    Some(h) if handles || h.0 == 0 => h.hex(),
                    Some(_) => "handle".to_string(),
                    None => v.to_string(),
                },
                1010..=1059 => v.parse::<f64>().map_or_else(|_| v.to_string(), |f| format!("{:e}", if f == 0.0 { 0.0 } else { f })),
                1060..=1071 => v.parse::<i64>().map_or_else(|_| v.to_string(), |n| n.to_string()),
                _ => t.value.clone(),
            };
            (t.code, v)
        }));
    }
    out
}

/// The applications whose xdata differs between two matched objects, as written.
fn xdata_changes(a: &Entity, b: &Entity) -> Vec<String> {
    let handles = a.handle == b.handle;
    let (x, y) = (xdata_groups(a, handles), xdata_groups(b, handles));
    let mut out = BTreeMap::new();
    for (app, _) in xdata_apps(&a.common.xdata).into_iter().chain(xdata_apps(&b.common.xdata)) {
        let key = app.to_ascii_uppercase();
        if x.get(&key) != y.get(&key) {
            out.entry(key).or_insert_with(|| app.to_string());
        }
    }
    out.into_values().collect()
}

struct Obj<'a> {
    e: &'a Arc<Entity>,
    geom: u64,
    props: u64,
    /// Its xdata without the handles in it; the same for all objects when xdata is not compared.
    xdata: u64,
}

/// Which budgets left part of the drawing unexamined.
#[derive(Clone, Copy, Default)]
pub(crate) struct Truncation {
    objects: bool,
    blocks: bool,
}

impl Truncation {
    pub(crate) fn any(self) -> bool {
        self.objects || self.blocks
    }

    fn notes(self) -> Vec<String> {
        let mut notes = Vec::new();
        if self.objects {
            notes.push(format!("only the first {MAX_OBJECTS} objects of each drawing were compared"));
        }
        if self.blocks {
            notes.push(format!(
                "the block definition work limit of {MAX_BLOCK_WORK} objects per drawing was reached; some block contents were not compared"
            ));
        }
        notes
    }
}

fn objects<'a>(d: &'a Drawing, space: &Space, xdata: bool, truncated: &mut Truncation, block_limit: usize) -> Vec<Obj<'a>> {
    let mut sg = Signer { work_limit: block_limit, ..Signer::new(d) };
    let Some(store) = d.space(space) else { return Vec::new() };
    let mut out = Vec::new();
    for e in store.iter() {
        if out.len() >= MAX_OBJECTS {
            truncated.objects = true;
            break;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        if xdata {
            xdata_groups(e, false).hash(&mut h);
        }
        out.push(Obj { e, geom: sg.geometry(&e.kind), props: properties(e), xdata: h.finish() });
    }
    truncated.blocks |= sg.block_truncated;
    out
}

/// What differs between two drawings' spaces.
pub(crate) struct Diff {
    pub(crate) added: Vec<Handle>,
    pub(crate) removed: Vec<Handle>,
    /// (here, there, geometry differs, properties differ, applications whose xdata differs).
    pub(crate) changed: Vec<(Handle, Handle, bool, bool, Vec<String>)>,
    pub(crate) common: usize,
    pub(crate) truncated: Truncation,
}

/// Pair the objects left with equal geometry and properties (and equal xdata, when `exact`),
/// whatever their handles.
fn pair_equal<'o, 'd>(a: &'o [Obj<'d>], b: &'o [Obj<'d>], a_left: &mut [bool], b_left: &mut [bool], exact: bool) -> Vec<(&'o Obj<'d>, &'o Obj<'d>)> {
    let key = |o: &Obj<'_>| (o.geom, o.props, if exact { o.xdata } else { 0 });
    let mut by_sig: HashMap<(u64, u64, u64), Vec<usize>> = HashMap::new();
    for (j, q) in b.iter().enumerate().rev() {
        if b_left.get(j).copied().unwrap_or(false) {
            by_sig.entry(key(q)).or_default().push(j);
        }
    }
    let mut pairs = Vec::new();
    for (i, o) in a.iter().enumerate() {
        if !a_left.get(i).copied().unwrap_or(false) {
            continue;
        }
        if let Some(j) = by_sig.get_mut(&key(o)).and_then(Vec::pop)
            && let Some(q) = b.get(j)
            && let (Some(al), Some(bl)) = (a_left.get_mut(i), b_left.get_mut(j))
        {
            (*al, *bl) = (false, false);
            pairs.push((o, q));
        }
    }
    pairs
}

/// Compare `cur`'s `space` with the same space of `other`, with the objects' xdata when `xdata`.
pub(crate) fn diff(cur: &Drawing, other: &Drawing, space: &Space, xdata: bool) -> Diff {
    #[cfg(not(test))]
    let block_limit = MAX_BLOCK_WORK;
    #[cfg(test)]
    let block_limit = tests::BLOCK_LIMIT.with(std::cell::Cell::get);
    let mut truncated = Truncation::default();
    let a = objects(cur, space, xdata, &mut truncated, block_limit);
    let b = objects(other, space, xdata, &mut truncated, block_limit);
    let mut b_left: Vec<bool> = vec![true; b.len()];
    let mut a_left: Vec<bool> = vec![true; a.len()];
    let by_handle: HashMap<Handle, usize> = b.iter().enumerate().map(|(i, o)| (o.e.handle, i)).collect();
    let mut pairs = Vec::new();
    // 1. The same handle, geometry and properties.
    for (i, o) in a.iter().enumerate() {
        if let Some(&j) = by_handle.get(&o.e.handle)
            && let Some(q) = b.get(j)
            && q.geom == o.geom
            && q.props == o.props
            && let (Some(al), Some(bl)) = (a_left.get_mut(i), b_left.get_mut(j))
        {
            (*al, *bl) = (false, false);
            pairs.push((o, q));
        }
    }
    // 2. Equal geometry and properties under another handle (a file from another program).
    // Those with equal xdata first, so that one of several identical objects finds its own.
    pairs.extend(pair_equal(&a, &b, &mut a_left, &mut b_left, true));
    if xdata {
        pairs.extend(pair_equal(&a, &b, &mut a_left, &mut b_left, false));
    }
    let apps = |o: &Obj<'_>, q: &Obj<'_>| if xdata { xdata_changes(o.e, q.e) } else { Vec::new() };
    // 3. The same handle and type, other geometry or properties: changed.
    let mut changed = Vec::new();
    for (i, o) in a.iter().enumerate() {
        if !a_left.get(i).copied().unwrap_or(false) {
            continue;
        }
        if let Some(&j) = by_handle.get(&o.e.handle)
            && b_left.get(j).copied().unwrap_or(false)
            && let Some(q) = b.get(j)
            && q.e.kind.type_name() == o.e.kind.type_name()
            && let (Some(al), Some(bl)) = (a_left.get_mut(i), b_left.get_mut(j))
        {
            (*al, *bl) = (false, false);
            changed.push((o.e.handle, q.e.handle, o.geom != q.geom, o.props != q.props, apps(o, q)));
        }
    }
    // 4. Equal geometry and properties, other xdata: changed too.
    let mut common = 0;
    for (o, q) in pairs {
        let apps = apps(o, q);
        if apps.is_empty() {
            common += 1;
        } else {
            changed.push((o.e.handle, q.e.handle, false, false, apps));
        }
    }
    let added = a.iter().zip(&a_left).filter(|(_, l)| **l).map(|(o, _)| o.e.handle).collect();
    let removed = b.iter().zip(&b_left).filter(|(_, l)| **l).map(|(o, _)| o.e.handle).collect();
    Diff { added, removed, changed, common, truncated }
}

/// Group the differences into areas: one per occupied cell of a grid over their extents.
fn regions(boxes: &[Bounds2]) -> Vec<Bounds2> {
    let mut all = Bounds2::EMPTY;
    for b in boxes {
        all = all.union(b);
    }
    if all.is_empty() {
        return Vec::new();
    }
    let (w, h) = (all.width().max(1e-9), all.height().max(1e-9));
    let mut cells: HashMap<(usize, usize), Bounds2> = HashMap::new();
    for b in boxes.iter().filter(|b| !b.is_empty()) {
        let c = b.center();
        let cell = |v: f64, lo: f64, size: f64| (((v - lo) / size * GRID as f64).floor().max(0.0) as usize).min(GRID - 1);
        let k = (cell(c.x, all.min.x, w), cell(c.y, all.min.y, h));
        let cell = cells.entry(k).or_insert(Bounds2::EMPTY);
        *cell = cell.union(b);
    }
    let mut out: Vec<((usize, usize), Bounds2)> = cells.into_iter().collect();
    // Reading order: top row first, left to right.
    out.sort_by(|a, b| b.0.1.cmp(&a.0.1).then(a.0.0.cmp(&b.0.0)));
    out.into_iter().map(|(_, b)| b).collect()
}

fn listed(d: &Drawing, hs: &[Handle]) -> Vec<Value> {
    hs.iter().take(MAX_LISTED).filter_map(|h| d.entity(*h)).map(|e| json!({ "handle": e.handle.hex(), "type": e.kind.type_name() })).collect()
}

/// The areas holding the differences between `cur` and `other`, in reading order.
///
/// Kept apart from `run_compare` so the drawing-history overlay can lay a revision under the
/// drawing and zoom to the same regions without walking the difference twice.
pub(crate) fn diff_regions(cur: &Drawing, other: &Drawing, d: &Diff) -> Vec<Bounds2> {
    let mut boxes = Vec::new();
    // One block-bounds cache for each drawing, so a block many differing entities refer to is
    // measured once, not once per entity.
    let (mut cur_cache, mut other_cache) = (BlockBoundsCache::default(), BlockBoundsCache::default());
    fn bound<'a>(boxes: &mut Vec<Bounds2>, d: &'a Drawing, h: Handle, cache: &mut BlockBoundsCache<'a>) {
        if let Some(b) = d.entity(h).map(|e| entity_bounds_cached(d, e, 0, cache)).filter(|b| !b.is_empty() && b.min.is_finite() && b.max.is_finite())
        {
            boxes.push(b);
        }
    }
    d.added.iter().for_each(|h| bound(&mut boxes, cur, *h, &mut cur_cache));
    d.removed.iter().for_each(|h| bound(&mut boxes, other, *h, &mut other_cache));
    for (a, b, ..) in &d.changed {
        bound(&mut boxes, cur, *a, &mut cur_cache);
        bound(&mut boxes, other, *b, &mut other_cache);
    }
    regions(&boxes)
}

fn run_compare(s: &mut Session, p: &Value) -> Result<Value> {
    let xdata = match p.get("xdata") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad("compare", "`xdata` must be true or false")),
    };
    let (other, name, other_uid) = other_drawing(s, p)?;
    let other_path = export::source_path(s, p, other_uid);
    let st = s.state()?;
    let (uid, space, cur) = (st.uid, st.space.clone(), st.doc.clone());
    if other_uid == Some(uid) || Arc::ptr_eq(&cur, &other) {
        return Err(bad("compare", "a drawing can't be compared with itself"));
    }
    let Diff { added, removed, changed, common, truncated } = diff(&cur, &other, &space, xdata);
    let mut boxes = Vec::new();
    // One block-bounds cache for each drawing, so a block many differing entities refer to is
    // measured once, not once per entity.
    let (mut cur_cache, mut other_cache) = (BlockBoundsCache::default(), BlockBoundsCache::default());
    fn bound<'a>(boxes: &mut Vec<Bounds2>, d: &'a Drawing, h: Handle, cache: &mut BlockBoundsCache<'a>) {
        if let Some(b) = d.entity(h).map(|e| entity_bounds_cached(d, e, 0, cache)).filter(|b| !b.is_empty() && b.min.is_finite() && b.max.is_finite())
        {
            boxes.push(b);
        }
    }
    added.iter().for_each(|h| bound(&mut boxes, &cur, *h, &mut cur_cache));
    removed.iter().for_each(|h| bound(&mut boxes, &other, *h, &mut other_cache));
    for (a, b, ..) in &changed {
        bound(&mut boxes, &cur, *a, &mut cur_cache);
        bound(&mut boxes, &other, *b, &mut other_cache);
    }
    let regions = regions(&boxes);
    let ch: Vec<Value> = changed
        .iter()
        .take(MAX_LISTED)
        .filter_map(|(a, b, geom, props, apps)| {
            let x = cur.entity(*a)?;
            let what = match (geom, props) {
                (true, true) => "geometry and properties",
                (true, false) => "geometry",
                (false, true) => "properties",
                (false, false) => "xdata",
            };
            let detail = other.entity(*b).map_or_else(|| json!({}), |y| detail::detail(x, y, *props));
            let mut v = json!({ "handle": a.hex(), "other": b.hex(), "type": x.kind.type_name(), "what": what, "detail": detail });
            if let Some(o) = v.as_object_mut().filter(|_| !apps.is_empty()) {
                o.insert("xdata".into(), json!(apps));
            }
            Some(v)
        })
        .collect();
    let notes = truncated.notes();
    let message = format!(
        "Compared with {name}: {} only in this drawing, {} only in {name}, {} changed, {common} the same{}.",
        added.len(),
        removed.len(),
        changed.len(),
        if notes.is_empty() { String::new() } else { format!(" ({})", notes.join("; ")) }
    );
    let out = json!({
        "other": name,
        "added": listed(&cur, &added),
        "removed": listed(&other, &removed),
        "changed": ch,
        "counts": { "added": added.len(), "removed": removed.len(), "changed": changed.len(), "common": common },
        "regions": regions.iter().map(|b| json!([[b.min.x, b.min.y], [b.max.x, b.max.y]])).collect::<Vec<_>>(),
        "truncated": truncated.any(),
        "message": message,
    });
    let changed = changed.into_iter().map(|(a, b, ..)| (a, b)).collect();
    s.compare = Some(Comparison {
        uid,
        other_uid,
        space,
        other_name: name,
        other,
        other_path,
        xdata,
        added,
        removed,
        changed,
        common,
        truncated: truncated.any(),
        regions,
        at: None,
    });
    s.touch();
    Ok(out)
}

/// Zoom to the next (`dir` 1) or previous (-1) area with changes.
fn step(s: &mut Session, dir: i64) -> Result<Value> {
    let uid = s.state()?.uid;
    let c = s.compare.as_mut().filter(|c| c.uid == uid).ok_or_else(|| bad("compare", "no comparison: run COMPARE first"))?;
    let n = c.regions.len();
    if n == 0 {
        return Ok(json!({ "region": Value::Null, "of": 0, "message": "No differences." }));
    }
    let i = match (c.at, dir > 0) {
        (None, true) => 0,
        (None, false) => n - 1,
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
    };
    c.at = Some(i);
    let Some(b) = c.regions.get(i).copied() else { return Err(bad("compare", "no such area")) };
    // The area with as much room around it (and a size for a single point).
    let pad = b.width().max(b.height()).max(1e-3);
    let (p1, p2) = (b.min - Vec2::new(pad, pad), b.max + Vec2::new(pad, pad));
    s.execute("zoom", &json!({ "mode": "window", "p1": [p1.x, p1.y], "p2": [p2.x, p2.y] }))?;
    Ok(json!({ "region": i, "of": n, "message": format!("Change area {} of {n}.", i + 1) }))
}

fn run_close(s: &mut Session, _p: &Value) -> Result<Value> {
    let had = s.compare.take().is_some();
    s.touch();
    Ok(json!({ "closed": had }))
}

/// COMPARE at the command line: the drawing to compare with, a file path or an open drawing's name.
struct CompareM;

impl Interactive for CompareM {
    fn name(&self) -> &'static str {
        "COMPARE"
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        Prompt::new("Enter the drawing to compare with (an open drawing's name or a file path)", Accept::TEXT)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let Input::Text(t) = i else { return Ok(Step::Done) };
        let t = t.trim().trim_matches('"');
        if t.is_empty() {
            return Ok(Step::Done);
        }
        let open = s.docs.iter().enumerate().any(|(i, d)| i != s.active && d.title.eq_ignore_ascii_case(t));
        let p = if open { json!({ "document": t }) } else { json!({ "path": t }) };
        let r = run_compare(s, &p)?;
        if let Some(m) = r.get("message").and_then(Value::as_str) {
            s.echo(m.to_string());
        }
        Ok(Step::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::{Common, Insert, Line};
    use cadcraft_geom::Vec3;
    use std::cell::Cell;

    thread_local! {
        pub(super) static BLOCK_LIMIT: Cell<usize> = const { Cell::new(MAX_BLOCK_WORK) };
    }

    fn drawing(last_length: Option<f64>) -> Drawing {
        let mut d = Drawing::new_imperial();
        for (name, lengths) in [("BIG", vec![1.0, 2.0]), ("Z", last_length.into_iter().collect())] {
            let mut b = Block::new(name);
            for length in lengths {
                b.entities.push(Entity::new(d.new_handle(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(length, 0.0, 0.0) })));
            }
            d.blocks.insert(name.to_string(), Arc::new(b));
            let reference = Insert {
                block: name.to_string(),
                insert: Vec3::ZERO,
                scale: Vec3::new(1.0, 1.0, 1.0),
                rotation: 0.0,
                attribs: Vec::new(),
                cols: 1,
                rows: 1,
                col_spacing: 0.0,
                row_spacing: 0.0,
                clip: None,
            };
            d.add(&Space::Model, Common::default(), EntityKind::Insert(reference)).unwrap();
        }
        d
    }

    fn compared(left: Option<f64>, right: Option<f64>, limit: usize) -> Session {
        BLOCK_LIMIT.with(|cell| cell.set(limit));
        let mut s = Session::new();
        s.open_drawing(drawing(left), "A", None);
        s.open_drawing(drawing(right), "B", None);
        s
    }

    #[test]
    fn comparison_reports_unexamined_block_contents() {
        // A small work limit keeps the regression fast and still crosses two definitions (#5042).
        let mut s = compared(Some(3.0), Some(4.0), 2);
        let cut = s.execute("compare", &json!({ "document": "A" })).unwrap();
        assert_eq!(cut["truncated"], true);
        assert!(cut["message"].as_str().unwrap().contains("block contents were not compared"));
        assert!(s.compare.as_ref().unwrap().truncated);
        let exported = s.execute("compareexport", &json!({})).unwrap();
        assert_eq!(exported["truncated"], true);
        assert!(exported["message"].as_str().unwrap().contains("block contents were not compared"));

        // Spending the entire budget without leaving any objects out is not a truncation.
        let mut s = compared(Some(3.0), Some(4.0), 3);
        let complete = s.execute("compare", &json!({ "document": "A" })).unwrap();
        assert_eq!(complete["truncated"], false);
        assert_eq!(complete["counts"]["changed"], 1);

        // One drawing may exhaust its budget even when the other was fully compared.
        for (left, right) in [(Some(3.0), None), (None, Some(3.0))] {
            let mut s = compared(left, right, 2);
            assert_eq!(s.execute("compare", &json!({ "document": "A" })).unwrap()["truncated"], true);
        }
        BLOCK_LIMIT.with(|cell| cell.set(MAX_BLOCK_WORK));
    }
}
