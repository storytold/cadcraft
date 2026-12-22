//! Data from a drawing file that CADCraft does not model, kept so that saving the drawing writes
//! it back: other programs' objects, extension dictionaries, xdata and properties (#528).
//!
//! It is kept as the file's own DXF groups, with the file's handles. The file reader fills it and
//! the writer puts it back, pointing references at whatever now has the referenced role (the
//! named object dictionary, a table record, a block, an entity); references to objects that are
//! gone are dropped. Detaching a dimension removes its kept association.

use std::collections::{BTreeMap, BTreeSet};

use crate::geom::{Mat3, Vec2};
use crate::{Handle, RawTag};

/// What a file handle stood for when the object it named is one CADCraft writes itself (under a
/// new handle on save): a kind and an upper-case name, e.g. `("LAYER", "WALLS")`,
/// `("TABLE", "LAYER")`, `("BLOCK", "DOOR")`, `("NOD", "")` for the named object dictionary and
/// `("NOD", "ACAD_GROUP")` for one of its entries.
pub type ForeignKey = (String, String);

/// A non-graphical object of a type or role CADCraft does not model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForeignObject {
    /// Its handle in the file it came from (kept on save).
    pub handle: Handle,
    /// Its DXF type (group 0), e.g. `XRECORD`.
    pub kind: String,
    /// Its groups after the type, as read.
    pub tags: Vec<RawTag>,
}

/// What an entity, table record or block carries beyond what CADCraft models.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForeignExtra {
    /// Its extension dictionary (one of [`Foreign::objects`]).
    pub xdict: Option<Handle>,
    /// Objects of [`Foreign::objects`] that react to it (persistent reactors).
    pub reactors: Vec<Handle>,
    /// Other applications' extended data of a table record or block: groups from `1001` on. An
    /// entity's is part of the entity ([`crate::Common::xdata`]), so it follows the entity's copies.
    pub xdata: Vec<RawTag>,
    /// The colour book colour (group 430) and the true colour (group 420) it was read with: it is
    /// written back while the colour is unchanged.
    pub color_book: Option<(String, String)>,
    /// Other unmodelled property groups (material 347, shadow mode 284).
    pub props: Vec<RawTag>,
    /// Unmodelled groups of the record's own last subclass, written just before its xdata. Filled
    /// on save from the entity itself ([`crate::Viewport::extra`]), so that copies keep them.
    pub tail: Vec<RawTag>,
    /// A lightweight polyline's vertex identifiers (group 91, DXF 2010 and later) as read: one per
    /// vertex in the polyline's order; empty when the file gave none. Geometric constraints name the
    /// polyline's segments by them, so they are written back while the polyline's vertices are
    /// where they were read ([`vertex_ids_for`]).
    pub vertex_ids: Vec<VertexId>,
}

/// A vertex of a lightweight polyline as it was read: its identifier and its point as the
/// polyline has it once read (a polyline whose normal points down is read mirrored in x).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VertexId {
    /// The identifier (group 91); 0 for a vertex without one.
    pub id: i32,
    pub x: f64,
    pub y: f64,
}

/// The identifiers `kept` gives the vertices at `points`, in their order, while every vertex is
/// where it was read. `None` once a vertex was added, removed, moved or the order changed: the
/// identifiers no longer say which vertex is which.
pub fn vertex_ids_for(kept: &[VertexId], points: impl ExactSizeIterator<Item = (f64, f64)> + Clone) -> Option<Vec<i32>> {
    if kept.is_empty() || kept.len() != points.len() {
        return None;
    }
    kept.iter().zip(points).all(|(k, (x, y))| k.x == x && k.y == y).then(|| kept.iter().map(|k| k.id).collect())
}

impl ForeignExtra {
    pub fn is_empty(&self) -> bool {
        self.xdict.is_none()
            && self.reactors.is_empty()
            && self.xdata.is_empty()
            && self.color_book.is_none()
            && self.props.is_empty()
            && self.tail.is_empty()
            && self.vertex_ids.is_empty()
    }
}

/// An imported DIMASSOC the standard writer cannot reproduce completely. Only its body
/// after the dimension handle is kept. Its owner and reactors are allocated again on save.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptDimAssoc {
    pub kind: crate::DimKind,
    /// The editable subset at import. A replacement must never inherit the previous paths.
    pub links: Vec<crate::DimAssoc>,
    pub flags: i64,
    pub origins: [crate::geom::Vec3; 4],
    pub body: Vec<RawTag>,
    /// Each main, secondary and dependent path in order, including its terminal shape.
    pub paths: Vec<DimPath>,
    /// The path members that carry the DIMASSOC reactor. A shared block definition
    /// need not carry a reactor just because one of its inserts does.
    pub sources: BTreeSet<Handle>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DimPath {
    pub handles: Vec<Handle>,
    target: &'static str,
    polyline: Option<(usize, bool)>,
    /// Primary picks have a dimension origin even inside inserts. A last point
    /// has one only when it uniquely repeats an editable pick.
    pub origin_slot: Option<usize>,
    pick: Option<Pick>,
}

/// Only the geometry needed to check a planar snap. This is an in-memory
/// baseline, never written to the file or advanced by saving.
#[derive(Clone, Debug, PartialEq)]
struct Pick {
    snap: i64,
    segment: i64,
    /// None for a blank endpoint. Its position comes from the dimension.
    at: Option<Vec2>,
    original: [Vec2; 2],
    has_last: bool,
}

impl DimPath {
    /// Walk from the dimension's own space through the viewport or nested inserts.
    /// Changing a block reference must invalidate a path even if all its handles exist.
    fn end<'a>(d: &'a crate::Drawing, mut st: &'a crate::EntityStore, path: &[Handle]) -> Option<&'a crate::EntityKind> {
        let (last, prefix) = path.split_last()?;
        for (i, h) in prefix.iter().enumerate() {
            st = match &st.get(*h)?.kind {
                crate::EntityKind::Insert(ins) => &d.block(&ins.block)?.entities,
                crate::EntityKind::Viewport(_) if i == 0 => &d.model,
                _ => return None,
            };
        }
        Some(&st.get(*last)?.kind)
    }

    fn shape(kind: &crate::EntityKind) -> Option<(usize, bool)> {
        match kind {
            crate::EntityKind::LwPolyline(p) => Some((p.vertices.len(), p.closed)),
            _ => None,
        }
    }

    pub fn new(d: &crate::Drawing, st: &crate::EntityStore, handles: Vec<Handle>, segment: i64) -> Option<Self> {
        let end = Self::end(d, st, &handles)?;
        let polyline = Self::shape(end);
        if let Some((n, closed)) = polyline
            && usize::try_from(segment).ok()? > n.saturating_sub(usize::from(!closed))
        {
            return None;
        }
        Some(Self { handles, target: end.type_name(), polyline, origin_slot: None, pick: None })
    }

    /// Use the actual instance chain, including block base points. A viewport
    /// or an array needs more information than a path of handles supplies.
    fn geometry<'a>(&self, d: &'a crate::Drawing, mut st: &'a crate::EntityStore, snap: i64, segment: i64) -> Option<[Vec2; 2]> {
        use crate::EntityKind::*;
        let (last, prefix) = self.handles.split_last()?;
        let mut m = Mat3::IDENTITY;
        for h in prefix {
            let Insert(ins) = &st.get(*h)?.kind else { return None };
            if ins.array_size() != (1, 1) {
                return None;
            }
            let block = d.block(&ins.block)?;
            m = m.then_before(ins.transform(block.base.xy()));
            st = &block.entities;
        }
        let ends = match (&st.get(*last)?.kind, snap) {
            (Line(l), 1 | 2 | 8 | 10 | 13) => [l.a.xy(), l.b.xy()],
            (LwPolyline(p), 1 | 2 | 8 | 10 | 13) if segment > 0 => {
                let i = usize::try_from(segment).ok()?.checked_sub(1)?;
                let a = p.vertices.get(i)?;
                if a.bulge != 0. {
                    return None;
                }
                let b = p.vertices.get(i + 1).or_else(|| p.vertices.first().filter(|_| p.closed))?;
                [a.p, b.p]
            }
            (Point(p), 1 | 3 | 4 | 13) => [p.p.xy(); 2],
            (Circle(c), 3 | 4) => [c.center.xy(); 2],
            (Arc(a), 3 | 4) => [a.center.xy(); 2],
            _ => return None,
        };
        Some(ends.map(|p| m.apply(p)))
    }

    fn blank_endpoint(snap: i64, at: Vec2) -> bool {
        matches!(snap, 1 | 13) && at == Vec2::ZERO
    }

    pub fn is_line_start(&self) -> bool {
        self.target == "Line" && self.pick.as_ref().is_some_and(|pick| pick.snap == 13)
    }

    pub fn remember_pick(&mut self, d: &crate::Drawing, st: &crate::EntityStore, snap: i64, segment: i64, at: Vec2, has_last: bool) {
        if let Some(original @ [a, b]) = self.geometry(d, st, snap, segment) {
            // As in the reader, code 1 can also name the start of a line.
            // Decide once. After a move the other end may be nearer.
            let at = (!Self::blank_endpoint(snap, at)).then_some(at);
            let snap = if self.target == "Line" && snap == 1 && at.is_some_and(|p| a.dist(p) <= b.dist(p)) { 13 } else { snap };
            self.pick = Some(Pick { snap, segment, at, original, has_last });
        }
    }
}

impl KeptDimAssoc {
    /// A single radial circle reference constrains both measured points, even
    /// when only flag 2 is set. Neither point is the text position.
    pub fn origins(dm: &crate::Dimension) -> [crate::geom::Vec3; 4] {
        match dm.kind {
            crate::DimKind::Radius | crate::DimKind::Diameter => [dm.defpt, dm.p15, crate::geom::Vec3::ZERO, crate::geom::Vec3::ZERO],
            _ => [dm.p13, dm.p14, dm.p15, dm.p16],
        }
    }

    /// A common change of frame carries every saved point, including the last
    /// point of a perpendicular. A copy changes only the outer handles: nested
    /// entities still live in the same shared definition.
    pub fn transform(&mut self, m: &crate::geom::Mat3, scale_z: Option<(f64, f64)>, moved: &std::collections::HashMap<Handle, Handle>) {
        let remap = |h: Handle| moved.get(&h).copied().unwrap_or(h);
        for path in &mut self.paths {
            if let Some(pick) = &mut path.pick {
                pick.at = pick.at.map(|p| m.apply(p));
                pick.original = pick.original.map(|p| m.apply(p));
            }
            if let Some(h) = path.handles.first_mut() {
                *h = remap(*h);
            }
        }
        self.sources = self.sources.iter().copied().map(remap).collect();
        for link in &mut self.links {
            link.handle = remap(link.handle);
            if let crate::AssocSnap::Intersection { other } = &mut link.snap {
                *other = remap(*other);
            }
        }
        let height = |z| scale_z.map_or(z, |(base, f)| base + f * (z - base));
        for p in &mut self.origins {
            let xy = m.apply(p.xy());
            *p = crate::geom::Vec3::new(xy.x, xy.y, height(p.z));
        }
        for point in self.body.split_mut(|t| t.code == 1).skip(1) {
            let value = |code| point.iter().find(|t| t.code == code)?.value.trim().parse::<f64>().ok();
            let at = value(10).zip(value(20)).map(|(x, y)| Vec2::new(x, y));
            let snap = point.iter().find(|t| t.code == 72).and_then(|t| t.value.trim().parse().ok());
            let blank = snap.zip(at).is_some_and(|(s, p)| DimPath::blank_endpoint(s, p));
            let xy = at.filter(|_| !blank).map(|p| m.apply(p));
            for t in point {
                match t.code {
                    331 | 332 => {
                        if let Some(h) = Handle::parse_hex(&t.value).and_then(|h| moved.get(&h)) {
                            t.value = h.hex();
                        }
                    }
                    10 | 20 => {
                        if let Some(p) = xy {
                            t.value = if t.code == 10 { p.x } else { p.y }.to_string();
                        }
                    }
                    30 if !blank && scale_z.is_some() => {
                        if let Ok(z) = t.value.trim().parse() {
                            t.value = height(z).to_string();
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn stale(&self, d: &crate::Drawing, st: &crate::EntityStore, dm: &crate::Dimension) -> bool {
        let current = Self::origins(dm);
        let moved = |path: &DimPath| {
            let i = path.origin_slot?;
            let now = current.get(i)?;
            (Some(now) != self.origins.get(i)).then(|| now.xy())
        };
        let position = |path: &DimPath| moved(path).or_else(|| path.pick.as_ref()?.at).or_else(|| current.get(path.origin_slot?).map(|p| p.xy()));
        self.paths.iter().enumerate().any(|(i, path)| {
            let Some(pick) = &path.pick else { return false };
            let Some([a, b]) = path.geometry(d, st, pick.snap, pick.segment) else { return false };
            let next = self.paths.get(i + 1).filter(|_| pick.has_last && pick.snap == 8);
            let Some(p) = position(path) else { return false };
            let edge = b - a;
            let tol = 1e-9 + 16. * f64::EPSILON * a.len().max(b.len()).max(p.len());
            let [old_a, old_b] = pick.original;
            if a.dist(old_a) <= tol && b.dist(old_b) <= tol && next.and_then(moved).is_none() {
                return false;
            }
            match pick.snap {
                1 => p.dist(b) > tol,
                2 => p.dist(a.mid(b)) > tol,
                3 | 4 | 13 => p.dist(a) > tol,
                8 | 10 => {
                    let axis = edge.normalized();
                    let along = (p - a).dot(axis);
                    edge.len() <= tol
                        || (p - a).cross(axis).abs() > tol
                        // Perpendicular projects onto the line, nearest onto the segment.
                        || (pick.snap == 10 && (along < -tol || along > edge.len() + tol))
                        || next.and_then(position).is_some_and(|q| (q - p).dot(axis).abs() > tol)
                }
                _ => false,
            }
        })
    }

    fn origins_match(&self, d: &crate::Drawing, dm: &crate::Dimension) -> bool {
        let current = Self::origins(dm);
        if matches!(dm.kind, crate::DimKind::Radius | crate::DimKind::Diameter) {
            // A single circle constrains both points regardless of flags. A direct
            // edit can leave the old links in place, so check the actual snap too.
            return ["defpt", "p15"].into_iter().zip(self.origins).zip(current).all(|((name, was), now)| {
                if was == now {
                    return true;
                }
                let Some(link) = self.links.iter().find(|l| l.point == name) else { return false };
                let (center, radius) = match d.entity(link.handle).map(|e| &e.kind) {
                    Some(crate::EntityKind::Circle(c)) => (c.center.xy(), c.radius),
                    Some(crate::EntityKind::Arc(a)) => (a.center.xy(), a.radius),
                    _ => return false,
                };
                let snap = match link.snap {
                    crate::AssocSnap::Center => center,
                    crate::AssocSnap::OnCircle { angle } => center + crate::geom::Vec2::from_angle(angle) * radius,
                    _ => return false,
                };
                now.z == was.z && now.xy().dist(snap) <= 1e-9 * (1.0 + radius.abs())
            });
        }
        self.origins
            .iter()
            .zip(current)
            .zip(["p13", "p14", "p15", "p16"])
            .enumerate()
            .all(|(i, ((was, now), name))| self.flags & (1 << i) == 0 || *was == now || self.links.iter().any(|link| link.point == name))
    }

    pub fn applies_to(&self, d: &crate::Drawing, st: &crate::EntityStore, dm: &crate::Dimension) -> bool {
        self.kind == dm.kind
            && self.links == dm.assoc
            && self.origins_match(d, dm)
            && self
                .paths
                .iter()
                .all(|p| DimPath::end(d, st, &p.handles).is_some_and(|k| p.target == k.type_name() && p.polyline == DimPath::shape(k)))
    }
}

impl crate::Drawing {
    /// Only surviving dimensions need a warning. An explicit detach removes the entry.
    pub fn lost_dimassocs(&self) -> Vec<Handle> {
        self.dimassoc_issues(false).0
    }

    /// Count a retained but stale reference separately from a discarded one.
    /// Only saves need geometry checks. The post-command pass needs losses alone.
    pub fn dimassoc_issues(&self, check_picks: bool) -> (Vec<Handle>, usize) {
        let mut lost = Vec::new();
        let mut stale = 0;
        if !self.foreign.dimassocs.is_empty() {
            let stores =
                std::iter::once(&self.model).chain(self.layouts.iter().map(|l| &l.entities)).chain(self.blocks.values().map(|b| &b.entities));
            for st in stores {
                for e in st.iter() {
                    if let crate::EntityKind::Dimension(dm) = &e.kind
                        && let Some(a) = self.foreign.dimassocs.get(&e.handle)
                    {
                        match a {
                            Some(a) if a.applies_to(self, st, dm) => {
                                stale += usize::from(check_picks && a.stale(self, st, dm));
                            }
                            _ => lost.push(e.handle),
                        }
                    }
                }
            }
        }
        (lost, stale)
    }
}

/// Everything of a file CADCraft keeps without modelling it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Foreign {
    /// Complete point references of partly or wholly unmodelled dimension associations.
    /// `None` records a broken link for save warnings without retaining a path that could revive.
    pub dimassocs: BTreeMap<Handle, Option<KeptDimAssoc>>,
    /// Original two-point text (justified, aligned or fit) and style, by entity handle and
    /// attribute position.
    /// Kept with imported metadata so new entities never inherit another entity's fitting. A
    /// copy (COPY and other copying transforms, a paste from the clipboard into this drawing or
    /// another) is given its original's on purpose: it is as its original was read until it
    /// differs from it.
    /// The style is the one the text named when it was read: one copy for each style, shared.
    pub text_fits: BTreeMap<Handle, Vec<(crate::Text, std::sync::Arc<crate::TextStyle>)>>,
    /// The tag, as read, of each justified attribute definition with no default value. Such a
    /// definition draws its tag, so the tag is part of what places its baseline start, and the
    /// copy in [`Foreign::text_fits`] does not hold it. By entity handle.
    pub text_fit_tags: BTreeMap<Handle, String>,

    /// CLASS records (groups after `0 CLASS`) of the kept objects' and entities' types.
    pub classes: Vec<Vec<RawTag>>,
    /// Classes retain every source position, including duplicate names.
    pub complete_class_table: bool,
    /// Kept objects, in file order.
    pub objects: Vec<ForeignObject>,
    /// Entries of the named object dictionary that CADCraft doesn't write itself: (key, object).
    pub dictionary: Vec<(String, Handle)>,
    /// Extras of entities, by handle.
    pub entities: BTreeMap<Handle, ForeignExtra>,
    /// Extras of table records (`("LAYER", "WALLS")`), tables (`("TABLE", "LAYER")`) and blocks
    /// (`("BLOCK", "DOOR")`), by [`ForeignKey`].
    pub records: BTreeMap<ForeignKey, ForeignExtra>,
    /// The roles of the file handles the kept data refers to, for objects CADCraft rewrites.
    pub targets: BTreeMap<Handle, ForeignKey>,
    /// The upper-case names of the file's classes in its CLASSES order, kept when the file has
    /// proxy objects or entities: a proxy's class number (group 91) is 500 plus its class's place
    /// here, and saving renumbers it to the written CLASSES (#1812).
    pub class_order: Vec<String>,
    /// The roles of every file handle of an object CADCraft writes itself (table records, tables,
    /// blocks, the named object dictionary and its entries), so that AutoLISP names those objects
    /// as the file did (`handent`). Saving gives them new handles; not part of [`Foreign::is_empty`].
    pub handles: BTreeMap<Handle, ForeignKey>,
    /// The file's data store section (ACDSDATA, AutoCAD 2013 and later), as read: its groups
    /// after the section name. It holds the ACIS geometry of 3D solids, regions, bodies and
    /// surfaces, which from 2013 on those entities don't carry themselves: each `ACDSRECORD`
    /// names its entity with a 320 handle (see [`Foreign::data_store_entities`]).
    pub data_store: Vec<RawTag>,
    /// The `$ACADVER` of the file all this was read from: its groups are in that version's form.
    /// The drawing's own `$ACADVER` is the version it is saved as, which SAVEAS changes, so a
    /// later save must not take it for this one (#2471).
    pub version: Option<String>,
    /// Block references with kept annotation scale contexts, as they were read: what a context
    /// is brought up to date from (see [`KeptPlacement`]), by handle.
    pub placements: BTreeMap<Handle, KeptPlacement>,
    /// The file's registered applications (APPID names as read, in file order). Saving writes
    /// them all back, whether or not any xdata still names them.
    pub appids: Vec<String>,
}

/// A block reference as read: its insertion point, rotation (radians) and scale, and each of its
/// attributes as read, in order. Its kept contexts were written for it then; what it did since
/// moves them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptPlacement {
    pub insert: crate::geom::Vec3,
    pub rotation: f64,
    pub scale: crate::geom::Vec3,
    pub attribs: Vec<KeptAttrib>,
}

/// An attribute of a block reference as read: its tag, insertion and alignment points and
/// rotation (radians). Found again by tag and place among the reference's attributes with that
/// tag, since the attributes can be reordered or replaced (ATTSYNC) after the file is read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptAttrib {
    pub tag: String,
    pub insert: crate::geom::Vec3,
    pub align: crate::geom::Vec3,
    pub rotation: f64,
}

impl Foreign {
    /// Whether the dimension has a retained association, including a partially modelled one.
    pub fn has_dimassoc(&self, dim: Handle) -> bool {
        self.dimassocs.get(&dim).is_some_and(Option::is_some)
    }

    /// Explicit detach or reassociation, including when the editable subset is empty or
    /// unchanged (adapted from CADCraft #2096). Removing a loss marker also counts.
    /// The undo snapshot still holds the old map.
    pub fn drop_dimassoc(this: &mut std::sync::Arc<Self>, dim: Handle) -> bool {
        this.dimassocs.contains_key(&dim) && std::sync::Arc::make_mut(this).dimassocs.remove(&dim).is_some()
    }

    /// The class of the file's CLASSES a proxy's group 91 names (see [`class_number`]), if any.
    /// Saving as DWG keeps a proxy with that class and leaves out one whose class it can't name.
    pub fn proxy_class(&self, tags: &[RawTag]) -> Option<&str> {
        class_index(class_number(tags.iter().map(|r| (r.code, r.value.as_str())))).and_then(|i| self.class_order.get(i)).map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
            && self.dimassocs.is_empty()
            && self.dictionary.is_empty()
            && self.entities.is_empty()
            && self.records.is_empty()
            && self.classes.is_empty()
            && self.targets.is_empty()
            && self.class_order.is_empty()
            && self.data_store.is_empty()
            && self.placements.is_empty()
            && self.appids.is_empty()
    }

    /// Re-key what is kept for the record named `from` under each of `kinds` (e.g. `["LAYER"]`, or
    /// `["BLOCK_RECORD", "BLOCK", "ENDBLK"]` for a block) to the name `to`, after a rename: its
    /// extras ([`Foreign::records`]) and the roles of its file handles ([`Foreign::targets`]), so
    /// saving writes its xdata, extension dictionary and reactors on the renamed record. Names
    /// compare trimmed and upper-case, as the reader keys them, so a rename that only changes case
    /// changes nothing.
    pub fn rename(&mut self, kinds: &[&str], from: &str, to: &str) {
        let (from, to) = (from.trim().to_ascii_uppercase(), to.trim().to_ascii_uppercase());
        if from == to {
            return;
        }
        for kind in kinds {
            let old: ForeignKey = ((*kind).to_string(), from.clone());
            let new: ForeignKey = ((*kind).to_string(), to.clone());
            if let Some(extra) = self.records.remove(&old) {
                self.records.insert(new.clone(), extra);
            }
            self.targets.values_mut().filter(|k| **k == old).for_each(|k| *k = new.clone());
        }
    }

    /// Whether anything is kept for the record named `from` under one of `kinds`: what
    /// [`Foreign::rename`] would re-key.
    pub fn names(&self, kinds: &[&str], from: &str) -> bool {
        let from = from.trim().to_ascii_uppercase();
        let hit = |k: &ForeignKey| k.1 == from && kinds.contains(&k.0.as_str());
        self.records.keys().any(hit) || self.targets.values().any(hit)
    }

    /// [`Foreign::rename`] on a drawing's shared copy, which is cloned only when it keeps
    /// something for the renamed record and the name really changes (not only its case).
    pub fn rename_shared(this: &mut std::sync::Arc<Foreign>, kinds: &[&str], from: &str, to: &str) {
        if !from.trim().eq_ignore_ascii_case(to.trim()) && this.names(kinds, from) {
            std::sync::Arc::make_mut(this).rename(kinds, from, to);
        }
    }

    /// The entities with a geometry record in the data store: an `ACDSRECORD` naming the entity
    /// (320) that holds its `ASM_Data`. A 320 without one doesn't keep an entity's geometry.
    pub fn data_store_entities(&self) -> std::collections::BTreeSet<Handle> {
        let mut out = std::collections::BTreeSet::new();
        for rec in data_store_records(&self.data_store) {
            let is_record = rec.first().is_some_and(|t| t.value.trim().eq_ignore_ascii_case("ACDSRECORD"));
            if is_record && rec.iter().any(|t| t.code == 2 && t.value.trim().eq_ignore_ascii_case("ASM_Data")) {
                out.extend(data_store_owner(rec).and_then(|t| Handle::parse_hex(t.value.trim())));
            }
        }
        out
    }
}

/// Whether a solid modeler entity (3DSOLID, REGION, BODY) holds its ACIS geometry as SAT text
/// (groups 1 and 3), which DXF 2013 and later no longer has: those files keep it in the data
/// store section, so an entity with SAT text and no record there can't be written to one (#2334).
pub fn sat_text_acis(u: &crate::Unknown, handle: Handle, stored: &std::collections::BTreeSet<Handle>) -> bool {
    ["3DSOLID", "REGION", "BODY"].iter().any(|t| u.dxf_type.eq_ignore_ascii_case(t)) && !stored.contains(&handle) && has_sat_text(&u.tags)
}

/// Whether a solid modeler entity can't be written to a DXF of 2013 and later (`modern`: SAT text
/// with no data store record, [`sat_text_acis`]) or of 2010 and earlier (geometry only in the data
/// store, which those files don't have, and no SAT text to write instead) (#2334).
pub fn acis_left_out(u: &crate::Unknown, handle: Handle, stored: &std::collections::BTreeSet<Handle>, modern: bool) -> bool {
    if modern {
        return sat_text_acis(u, handle, stored);
    }
    ["3DSOLID", "REGION", "BODY"].iter().any(|t| u.dxf_type.eq_ignore_ascii_case(t)) && stored.contains(&handle) && !has_sat_text(&u.tags)
}

/// The entities a DXF of 2013 or later leaves out because they hold SAT-text ACIS data
/// ([`sat_text_acis`]), counted by DXF type, across model space, layouts and block definitions.
pub fn sat_text_dropped(d: &crate::Drawing) -> BTreeMap<String, usize> {
    acis_dropped(d, true)
}

/// The entities a DXF leaves out by [`acis_left_out`], counted like [`sat_text_dropped`].
pub fn acis_dropped(d: &crate::Drawing, modern: bool) -> BTreeMap<String, usize> {
    let stored = d.foreign.data_store_entities();
    let mut out = BTreeMap::new();
    for e in saved_entities(d) {
        if let crate::EntityKind::Unknown(u) = &e.kind
            && acis_left_out(u, e.handle, &stored, modern)
        {
            count(&mut out, &u.dxf_type);
        }
    }
    out
}

/// The entities a DXF file holds: model space, layouts and block definitions. The writer saves
/// xrefs as references: their blocks (and `xref|` ones) hold nothing in the file.
fn saved_entities(d: &crate::Drawing) -> impl Iterator<Item = &std::sync::Arc<crate::Entity>> {
    let own_blocks = d.blocks.values().filter(|b| b.xref_path.is_none() && !xref_dependent(&b.name));
    let stores = std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities)).chain(own_blocks.map(|b| &b.entities));
    stores.flat_map(|s| s.iter())
}

/// Add one record of DXF type `kind` to `out`.
fn count(out: &mut BTreeMap<String, usize>, kind: &str) {
    let n: &mut usize = out.entry(kind.to_ascii_uppercase()).or_default();
    *n = n.saturating_add(1);
}

/// Whether a DXF type is a proxy (ACAD_PROXY_OBJECT, ACAD_PROXY_ENTITY).
pub fn is_proxy(kind: &str) -> bool {
    let k = kind.trim();
    k.eq_ignore_ascii_case("ACAD_PROXY_OBJECT") || k.eq_ignore_ascii_case("ACAD_PROXY_ENTITY")
}

/// Whether a proxy's groups (after its type) give it a separate string stream: a size above 0 in
/// group 96 (2007) or 162 (2010 and later) after the `AcDbProxy…` marker. Before 2007 a proxy's
/// strings are part of its data, so a file of an earlier version has no form for one that keeps
/// them apart (#3229).
pub fn proxy_has_string_stream<S: AsRef<str>>(groups: impl IntoIterator<Item = (i32, S)>) -> bool {
    let mut own = false;
    for (code, value) in groups {
        let v = value.as_ref().trim();
        match code {
            100 => own = own || v.to_ascii_lowercase().starts_with("acdbproxy"),
            96 | 162 if own && v.parse::<i64>().is_ok_and(|n| n > 0) => return true,
            _ => {}
        }
    }
    false
}

/// The proxies a DXF earlier than 2007 leaves out because they have a separate string stream
/// ([`proxy_has_string_stream`]), counted by DXF type.
pub fn proxies_dropped_before_2007(d: &crate::Drawing) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    let has_strings = |tags: &[RawTag]| proxy_has_string_stream(tags.iter().map(|t| (t.code, t.value.as_str())));
    for e in saved_entities(d) {
        if let crate::EntityKind::Unknown(u) = &e.kind
            && is_proxy(&u.dxf_type)
            && has_strings(&u.tags)
        {
            count(&mut out, &u.dxf_type);
        }
    }
    for o in d.foreign.objects.iter().filter(|o| is_proxy(&o.kind) && has_strings(&o.tags)) {
        count(&mut out, &o.kind);
    }
    out
}

/// Whether a symbol name belongs to an attached xref (`xref|name`): the DXF writer leaves such
/// symbols out, and the contents of xref blocks too ([`Block::xref_path`](crate::Block::xref_path)).
pub fn xref_dependent(name: &str) -> bool {
    name.contains('|')
}

/// The records of a data store section's groups: each starts at a `0` group and runs to the next
/// (the section's own groups before the first record are not part of one).
pub fn data_store_records(tags: &[RawTag]) -> Vec<&[RawTag]> {
    let mut out = Vec::new();
    let mut start = tags.iter().position(|t| t.code == 0).unwrap_or(tags.len());
    while start < tags.len() {
        let end = tags.iter().skip(start + 1).position(|t| t.code == 0).map_or(tags.len(), |k| start + 1 + k);
        out.push(tags.get(start..end).unwrap_or(&[]));
        start = end;
    }
    out
}

/// The ACIS version a modeler entity's SAT text declares (the first number of its first line:
/// 400, 700, 21800…), if it has SAT text.
pub fn sat_version(tags: &[RawTag]) -> Option<u32> {
    let marked = tags.iter().take_while(|r| r.code < 1000).any(|r| r.code == 100);
    let mut in_modeler = !marked;
    for r in tags.iter().take_while(|r| r.code < 1000) {
        if r.code == 100 {
            in_modeler = r.value.trim().eq_ignore_ascii_case("AcDbModelerGeometry");
        } else if in_modeler && r.code == 1 {
            let first = r.value.split_whitespace().next()?;
            // DXF before 2013 encodes SAT text: each character but a space is 159 minus it ("hoo" is 700).
            return first.parse().ok().or_else(|| first.bytes().map(|b| char::from(159u8.wrapping_sub(b))).collect::<String>().parse().ok());
        }
    }
    None
}

/// Whether an entity's groups hold SAT text: groups 1 and 3 inside its `AcDbModelerGeometry`
/// subclass. A file of a version before the subclass markers has no `100` groups: all of its
/// groups (before the extended data) are the entity's.
pub fn has_sat_text(tags: &[RawTag]) -> bool {
    let own = tags.iter().take_while(|r| r.code < 1000);
    let marked = tags.iter().take_while(|r| r.code < 1000).any(|r| r.code == 100);
    let mut in_modeler = !marked;
    for r in own {
        if r.code == 100 {
            in_modeler = r.value.trim().eq_ignore_ascii_case("AcDbModelerGeometry");
        } else if in_modeler && (r.code == 1 || r.code == 3) {
            return true;
        }
    }
    false
}

/// The group naming the entity a data store record belongs to: its first `320`. A record is kept
/// or dropped by this handle alone, in the writer and wherever the store is read.
pub fn data_store_owner(record: &[RawTag]) -> Option<&RawTag> {
    record.iter().find(|t| t.code == 320)
}

impl Foreign {
    /// The kept objects by handle (the first of any that share one).
    fn object_index(&self) -> BTreeMap<Handle, &ForeignObject> {
        let mut m = BTreeMap::new();
        for o in &self.objects {
            m.entry(o.handle).or_insert(o);
        }
        m
    }

    /// The kept object `root` and the kept objects it owns, directly or not (dictionary entries
    /// and child pointers, groups 350 and 360), `root` first.
    pub fn tree(&self, root: Handle) -> Vec<Handle> {
        // Indexed once: a file can keep many objects, and a lookup per pointer would grow with
        // their product.
        let by_handle = self.object_index();
        let mut out = vec![root];
        let mut seen = BTreeSet::from([root]);
        let mut i = 0;
        while let Some(&h) = out.get(i) {
            i += 1;
            let Some(o) = by_handle.get(&h) else { continue };
            for c in o.tags.iter().filter(|t| matches!(t.code, 350 | 360)).filter_map(|t| Handle::parse_hex(t.value.trim())) {
                if out.len() < 4096 && by_handle.contains_key(&c) && seen.insert(c) {
                    out.push(c);
                }
            }
        }
        out
    }

    /// Copy the objects of `tree` (see [`Foreign::tree`]) of `src` into this one under the handles
    /// `fresh` (the same order; two more follow for a field list), `owner` taking the place of the
    /// root's owner. References to objects outside the tree become null. Fields keep a field
    /// list: this one gets a copy of the source's if it has none.
    pub fn adopt_tree(&mut self, src: &Foreign, tree: &[Handle], fresh: &[Handle], owner: Handle) {
        if fresh.len() < tree.len() + 2 {
            return;
        }
        let map: BTreeMap<Handle, Handle> = tree.iter().copied().zip(fresh.iter().copied()).collect();
        let by_handle = src.object_index();
        let mut kinds = Vec::new();
        for (n, h) in tree.iter().enumerate() {
            let Some(o) = by_handle.get(h) else { continue };
            let mut c = (*o).clone();
            let Some(&new) = fresh.get(n) else { continue };
            c.handle = new;
            for t in &mut c.tags {
                if t.code == 5 {
                    t.value = new.hex();
                } else if matches!(t.code, 320..=369 | 390..=399) {
                    let to = Handle::parse_hex(t.value.trim()).and_then(|h| map.get(&h).copied()).or((n == 0 && t.code == 330).then_some(owner));
                    t.value = to.map_or_else(|| "0".to_string(), Handle::hex);
                }
            }
            kinds.push(c.kind.clone());
            self.objects.push(c);
        }
        if let Some(list) = src.objects.iter().find(|o| o.kind == "FIELDLIST").filter(|_| !self.objects.iter().any(|o| o.kind == "FIELDLIST")) {
            let (Some(&h), Some(&nod)) = (fresh.get(tree.len()), fresh.get(tree.len() + 1)) else { return };
            let mut c = list.clone();
            c.handle = h;
            for t in &mut c.tags {
                match t.code {
                    5 => t.value = h.hex(),
                    330 => t.value = "0".to_string(),
                    _ => {}
                }
            }
            if let Some(t) = c.tags.iter_mut().find(|t| t.code == 330) {
                t.value = nod.hex();
            }
            self.targets.insert(nod, ("NOD".to_string(), String::new()));
            self.dictionary.push(("ACAD_FIELDLIST".to_string(), h));
            kinds.push(c.kind.clone());
            self.objects.push(c);
        }
        for k in kinds {
            let named = |c: &Vec<RawTag>| c.iter().any(|t| t.code == 1 && t.value.eq_ignore_ascii_case(&k));
            if !self.classes.iter().any(named) {
                self.classes.extend(src.classes.iter().filter(|c| named(c)).cloned());
            }
        }
    }
}

/// Where a proxy's class number is: its first group 91 outside the `102 {NAME` … `102 }` groups
/// (an application's can hold a 91 of its own) and before any xdata.
pub fn class_group<S: AsRef<str>>(groups: impl IntoIterator<Item = (i32, S)>) -> Option<usize> {
    let mut in_group = false;
    for (i, (code, value)) in groups.into_iter().enumerate() {
        match code {
            1000.. => return None,
            102 => in_group = value.as_ref().trim().starts_with('{'),
            91 if !in_group => return Some(i),
            _ => {}
        }
    }
    None
}

/// A proxy's class number (see [`class_group`]).
pub fn class_number<S: AsRef<str>>(groups: impl IntoIterator<Item = (i32, S)> + Clone) -> Option<i64> {
    let i = class_group(groups.clone())?;
    groups.into_iter().nth(i).and_then(|(_, v)| v.as_ref().trim().parse().ok())
}

/// The place in CLASSES a class number names (500 is the first class).
pub fn class_index(number: Option<i64>) -> Option<usize> {
    usize::try_from(number?.checked_sub(500)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str, n: &str) -> ForeignKey {
        (k.to_string(), n.to_string())
    }

    #[test]
    fn rename_rekeys_records_and_targets_of_the_given_kinds_only() {
        let mut f = Foreign::default();
        let xdict = ForeignExtra { xdict: Some(Handle(0x40)), ..ForeignExtra::default() };
        f.records.insert(key("BLOCK_RECORD", "DOOR"), xdict.clone());
        f.records.insert(key("LAYER", "DOOR"), ForeignExtra { reactors: vec![Handle(0x41)], ..ForeignExtra::default() });
        f.targets.insert(Handle(0x10), key("BLOCK_RECORD", "DOOR"));
        f.targets.insert(Handle(0x11), key("BLOCK", "DOOR"));
        f.targets.insert(Handle(0x12), key("LAYER", "DOOR"));
        f.rename(&["BLOCK_RECORD", "BLOCK", "ENDBLK"], "Door", "Gate");
        assert_eq!(f.records.get(&key("BLOCK_RECORD", "GATE")), Some(&xdict));
        assert!(!f.records.contains_key(&key("BLOCK_RECORD", "DOOR")));
        assert!(f.records.contains_key(&key("LAYER", "DOOR")), "another kind with the same name stays");
        assert_eq!(f.targets.get(&Handle(0x10)), Some(&key("BLOCK_RECORD", "GATE")));
        assert_eq!(f.targets.get(&Handle(0x11)), Some(&key("BLOCK", "GATE")));
        assert_eq!(f.targets.get(&Handle(0x12)), Some(&key("LAYER", "DOOR")));
    }

    #[test]
    fn rename_shared_leaves_an_unrelated_drawing_shared() {
        let mut f = Foreign::default();
        f.records.insert(key("LAYER", "A"), ForeignExtra { xdict: Some(Handle(0x40)), ..ForeignExtra::default() });
        let mut a = std::sync::Arc::new(f);
        let snapshot = a.clone();
        Foreign::rename_shared(&mut a, &["LAYER"], "B", "C");
        assert!(std::sync::Arc::ptr_eq(&a, &snapshot));
        Foreign::rename_shared(&mut a, &["LAYER"], "a", "c");
        assert!(a.records.contains_key(&key("LAYER", "C")) && snapshot.records.contains_key(&key("LAYER", "A")));
    }
}
