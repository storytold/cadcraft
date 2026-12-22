//! Raster image position locking.
//!
//! The lock is the image entity's own data ([`cadcraft_doc::IMAGE_LOCK_APP`]), so it belongs to
//! the image in whichever store holds it: model space, a layout, or a block definition — and so
//! to every reference of that block. It protects the image's *local* placement: its insertion
//! point, both basis vectors and its stored pixel size, plus a direct change of space. It does not
//! protect a containing INSERT's own transform: a deliberate parent move carries the image in its
//! local block position.
//!
//! This module does not change `EntityKind::transform` or `cmd::curves::is_locked`. The first is
//! mathematical and is also used for previews, copies and block editing; the second is layer and
//! REFEDIT policy. Instead, the commands that can change a direct image placement refuse the whole
//! edit before taking mutable drawing access, so a mixed selection changes nothing and records no
//! history. BEDIT and REFEDIT check that a definition rewrite kept the lock metadata.

use std::sync::Arc;

use cadcraft_doc::{Block, Drawing, Entity, EntityKind, EntityStore, Handle, Image, MAX_BLOCK_DEPTH};
use cadcraft_geom::{Bounds2, Mat3, Vec2, Vec3};

use crate::{EngineError, PickView, Result, Session};

/// Most clip vertices whose edge is turned into a pick outline (hostile clip boundaries).
pub const MAX_CLIP_VERTICES: usize = 4096;

/// Most points one picture's own clip may store for the lock to follow the outline the renderer
/// paints. The renderer's mask draws every stored point, so the lock reads them all rather than
/// sampling: a repeated path then paints what it really paints. The bound is four times the
/// renderer's own thinning cap, enough for a dense outline a drafter made by tracing or by
/// repeating a shape; above it the lock cannot know the painted boundary within its work limit,
/// says the scan is incomplete and keeps the interior closed rather than guess from a sample.
pub const MAX_OWN_CLIP_POINTS: usize = 4 * MAX_CLIP_VERTICES;

/// Where an image entity is kept: the coordinates its placement is in. A block definition's
/// coordinates are shared by every reference of that block.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ImageStore {
    Model,
    Paper(String),
    Block(String),
}

/// Whether `e` is a raster image whose position is locked.
pub fn is_locked(e: &Entity) -> bool {
    matches!(e.kind, EntityKind::Image(_)) && e.common.image_position_locked()
}

/// The image's placement: the fields a position lock protects.
pub fn placement(e: &Entity) -> Option<&Image> {
    match &e.kind {
        EntityKind::Image(i) => Some(i),
        _ => None,
    }
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    a == b || (a.is_finite() && b.is_finite() && (a - b).abs() <= tol)
}

fn near_point3(a: Vec3, b: Vec3, tol: f64) -> bool {
    near(a.x, b.x, tol) && near(a.y, b.y, tol) && near(a.z, b.z, tol)
}

/// A tolerance relative to the values themselves: for the basis vectors and the pixel size,
/// which are geometry-sized wherever the image sits.
fn relative(a: f64, b: f64) -> f64 {
    1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn near_point3_relative(a: Vec3, b: Vec3) -> bool {
    near_point3(a, b, 1e-9 * a.len().max(b.len()).max(1.0))
}

/// A direct placement change compared exactly: whether two images are in the same place, field
/// for field — insertion point, both basis vectors and stored pixel size. A writer that stores
/// the values it was given changes the placement whenever any field differs, however small the
/// difference is, so no roundoff allowance may authorize a direct write. Rotation, scaling,
/// mirroring and a Z change all show up here; clipping, display adjustments and brightness/fade
/// do not, so those deliberate edits pass.
pub fn same_placement_exactly(a: &Image, b: &Image) -> bool {
    a.insert == b.insert && a.u == b.u && a.v == b.v && a.size == b.size
}

/// The same, for an editor that mapped the placement through a transform and back (REFEDIT's
/// working copies, BEDIT's base translation): floating-point roundoff there is relative to the
/// coordinate magnitude, so at x = 1e9 a few 1e-7 is expected and legitimate. A deliberate
/// 0.5-unit edit is still far outside this tolerance. It decides only whether an editor moved a
/// picture at all; the values a save keeps are the block's own ([`same_placement_exactly`]).
pub fn same_placement_rounded(a: &Image, b: &Image) -> bool {
    let coord =
        a.insert.x.abs().max(b.insert.x.abs()).max(a.insert.y.abs()).max(b.insert.y.abs()).max(a.insert.z.abs()).max(b.insert.z.abs()).max(1.0);
    let extent = (a.u.xy().len() * a.size.x).max(a.v.xy().len() * a.size.y).max(1.0);
    near_point3(a.insert, b.insert, 1e-12 * coord.max(extent))
        && near_point3_relative(a.u, b.u)
        && near_point3_relative(a.v, b.v)
        && near(a.size.x, b.size.x, relative(a.size.x, b.size.x))
        && near(a.size.y, b.size.y, relative(a.size.y, b.size.y))
}

/// [`same_placement_rounded`] for two entities.
pub fn same_entity_placement_rounded(a: &Entity, b: &Entity) -> bool {
    match (&a.kind, &b.kind) {
        (EntityKind::Image(x), EntityKind::Image(y)) => same_placement_rounded(x, y),
        _ => true,
    }
}

/// A locked-image refusal that names what it protects.
pub fn refusal(handles: &[Handle]) -> EngineError {
    EngineError::Other(refusal_text(handles))
}

/// The explanation [`refusal`] gives, for a caller that must add what the refusal means for its
/// own command.
pub(crate) fn refusal_text(handles: &[Handle]) -> String {
    let mut names: Vec<String> = handles.iter().take(3).map(|h| h.hex()).collect();
    names.sort();
    let more = handles.len().saturating_sub(names.len());
    let list = if more > 0 { format!("{} and {more} more", names.join(", ")) } else { names.join(", ") };
    let what = if handles.len() == 1 { "image" } else { "images" };
    format!("The position of {what} {list} is locked. Select one of its edges and choose Unlock Position before changing its placement.")
}

/// Every store of the drawing, in a fixed order: model space, each layout, then each block
/// definition. The block list is what makes a nested image reachable without pixels.
pub fn stores(d: &Drawing) -> Vec<(ImageStore, &EntityStore)> {
    let mut out: Vec<(ImageStore, &EntityStore)> = Vec::with_capacity(2 + d.layouts.len() + d.blocks.len());
    out.push((ImageStore::Model, &d.model));
    out.extend(d.layouts.iter().map(|l| (ImageStore::Paper(l.name.clone()), &l.entities)));
    out.extend(d.blocks.values().map(|b| (ImageStore::Block(b.name.clone()), &b.entities)));
    out
}

/// Where `h` is an image, and the entity: model space, a layout, else a block definition.
/// Handles are unique in a drawing, so the first store that holds it is its own.
pub fn image_entry(d: &Drawing, h: Handle) -> Option<(ImageStore, &Entity)> {
    for (store, entities) in stores(d) {
        let Some(e) = entities.get(h) else { continue };
        if matches!(e.kind, EntityKind::Image(_)) {
            return Some((store, e.as_ref()));
        }
    }
    None
}

/// Refuse the whole edit when any of `handles` is an image whose position is locked. `copy` edits
/// place a new object instead of moving one, so COPY never needs the lock. An image on a locked
/// layer is skipped by the existing layer policy (see `cmd::modify::transform::edit_entities`), so
/// it is not refused here either: the refusal is for the image that would actually move.
pub fn refuse_entities(s: &Session, handles: impl IntoIterator<Item = Handle>, copy: bool) -> Result<()> {
    if copy {
        return Ok(());
    }
    let d = s.doc()?;
    let mut locked = Vec::new();
    for h in handles {
        let Some(e) = d.entity(h) else { continue };
        if !is_locked(e) {
            continue;
        }
        if d.layer(&e.common.layer).is_some_and(|l| l.locked) {
            continue;
        }
        locked.push(h);
    }
    if locked.is_empty() { Ok(()) } else { Err(refusal(&locked)) }
}

/// [`refuse_entities`] for a list of handles.
pub fn refuse_moved(s: &Session, hs: &[Handle], copy: bool) -> Result<()> {
    refuse_entities(s, hs.iter().copied(), copy)
}

/// Whether replacing an existing image's xdata applications with `changes` would change its
/// position lock. Other entity kinds retain unrestricted editing of this application name. The lock is the entity's own data ([`cadcraft_doc::IMAGE_LOCK_APP`]), so
/// a raw xdata writer that names that application can add or remove it; comparing the strict
/// predicate before and after lets a writer refuse such a call and accept one that gives the
/// same data back. A change that does not name the application changes nothing.
pub fn xdata_changes_lock<'a>(entity: &Entity, changes: impl IntoIterator<Item = (&'a str, Option<&'a [cadcraft_doc::RawTag]>)>) -> bool {
    if !matches!(entity.kind, EntityKind::Image(_)) {
        return false;
    }
    let xdata = &entity.common.xdata;
    let changes: Vec<(&str, Option<&[cadcraft_doc::RawTag]>)> = changes.into_iter().collect();
    if !changes.iter().any(|(app, _)| app.trim().eq_ignore_ascii_case(cadcraft_doc::IMAGE_LOCK_APP)) {
        return false;
    }
    let mut after = xdata.to_vec();
    for (app, groups) in changes {
        cadcraft_doc::set_xdata_app(&mut after, app, groups);
    }
    cadcraft_doc::xdata_locks_position(&after) != cadcraft_doc::xdata_locks_position(xdata)
}

/// Keep an image's stored placement without replacing its appearance or clip edits.
pub(crate) fn restore_placement(original: &Entity, saved: &mut Entity) {
    if let (EntityKind::Image(was), EntityKind::Image(now)) = (&original.kind, &mut saved.kind) {
        now.insert = was.insert;
        now.u = was.u;
        now.v = was.v;
        now.size = was.size;
    }
}

/// A locked image whose lock metadata a store rewrite dropped: `edited` is what the editor shows,
/// `saved` what it would write. Locking or unlocking there is a deliberate edit, so only an image
/// locked in the editor and unlocked in the saved store is reported (a writer that rebuilt the
/// object instead of keeping it).
pub fn lost_lock(edited: &EntityStore, saved: &EntityStore) -> Option<Handle> {
    for e in edited.iter() {
        if !is_locked(e) {
            continue;
        }
        let Some(now) = saved.get(e.handle) else { continue };
        if matches!(now.kind, EntityKind::Image(_)) && !now.common.image_position_locked() {
            return Some(e.handle);
        }
    }
    None
}

/// The work one clip call reserves before it runs: each segment can be cut at each boundary
/// edge, and its points are at most `points + 2 * points * edges`.
fn clip_op_cost(points: usize, edges: usize) -> usize {
    points.saturating_mul(edges).saturating_mul(2).saturating_add(points)
}

/// The largest number of block entities one leaf walk visits.
pub const MAX_LEAF_VISITS: usize = 4096;
/// The most image outlines one leaf walk returns.
pub const MAX_LEAF_EDGES: usize = 256;
/// The most outline points one leaf walk returns in total.
pub const MAX_LEAF_VERTICES: usize = 65_536;
/// The most entities and array cells the whole-window picture superset may visit. It is the
/// renderer's own block-expansion cap: a reference whose build needs more expansions comes back
/// truncated, and its proof already refuses. A proof that would visit more picture placements
/// than the renderer itself expands refuses rather than spending an unbounded walk.
pub const MAX_PROOF_VISITS: usize = cadcraft_render::MAX_BLOCK_EXPANSION;
/// The most XCLIP regions one leaf walk builds (one per clipped reference it enters).
pub const MAX_CLIP_REGIONS: usize = 128;
/// The most clip calls one leaf walk makes: one for each clip that cuts a picture, and one per
/// outline per clip where an own clip keeps its outline (see `leaf_outlines`).
pub const MAX_CLIP_OPS: usize = 512;
/// The most clip work one leaf walk may charge before doing it: call reservations, actual band
/// scans, scratch/sort/output work, and a region's squared vertices for its bands and triangle fill.
pub const MAX_CLIP_WORK: usize = 16_000_000;
/// The most exact image work one selection probe may spend on the references whose displayed
/// extent the index could not measure: their eligibility gate, painted-edge and hit walks, the
/// whole-window proof's edge walk and the text scans their exact tests run. It is the figure the
/// envelope build may spend measuring every container once (see the spatial index's
/// `MAX_CONTENT_WORK`), so one probe never spends more on the references it could not measure
/// than the build spent on all of them — and it is one counter for the whole probe, so a drawing
/// with many unmeasured references cannot restart a full per-reference allowance for each.
pub const MAX_EXACT_PROBE_WORK: usize = 64 * cadcraft_doc::MAX_ANNO_WORK;
/// The most annotation-scale copying one leaf walk may charge before it does it: the bytes of a
/// top-level annotative object's application data, strings, lists and attributes, which
/// `anno_scaled` clones whole. A draw or a pick walks this, so a hostile object cannot make it
/// allocate without bound. Reaching the cap stops the walk (an incomplete scan, never a false
/// edge). The estimate is [`cadcraft_doc::MAX_ANNO_WORK`], the same cap its measurement stops at.
pub const MAX_ANNO_WORK: usize = cadcraft_doc::MAX_ANNO_WORK;
/// The most bytes of block or owner names one image query copies into its result, charged before
/// each copy: a definition's name comes from the file, and a result list of them must not grow
/// past a bound. A name the drawing already holds is borrowed while the walk compares it, so this
/// only pays for the names a result keeps. Reaching the cap stops the query without a result, never
/// with a partial or renamed one.
pub const MAX_QUERY_BYTES: usize = 1 << 20;
/// The most rows or columns one reference can make, as the renderer expands a block array
/// (`render::blocks::insert` clamps both to this): a larger array is walked to the same bound,
/// and the visit budget stops it long before. The clamp lives with the renderer's own container
/// rule, so the walk and the build cannot disagree about how many copies there are.
pub const MAX_ARRAY_COPIES: u32 = cadcraft_render::MAX_BLOCK_COPIES;

/// One entity the walk meets, with the context the renderer would draw it in: the transform it is
/// drawn through, the layer a layer-0 object here inherits, the definition that directly holds it
/// (`None` for an object in the drawing's own store), and its block depth. The lifetimes are the
/// call's, not the drawing's: a top-level annotative object is walked as the locally scaled copy
/// `anno_scaled` makes.
#[derive(Clone, Copy)]
struct Node<'n> {
    e: &'n Entity,
    xf: Mat3,
    inherited: Option<&'n str>,
    owner: Option<&'n str>,
    /// The block whose contents this node is drawn in (`None` at the top level): a dimension in it
    /// whose own block leads back to it is drawn from its definition points.
    block: Option<&'n Block>,
    depth: usize,
}

/// The work one entity visit or array cell charges a shared view-wide allowance. It stands for
/// the layer, visibility and definition lookups the walk makes before it reads the entity; four
/// visits are about the one flat charge an envelope scan used to pay whatever it did.
pub(crate) const WORK_PER_VISIT: usize = 1024;

/// A walk's remaining work. A block graph that branches acyclically (one definition referenced
/// many times by many definitions) has exponentially many paths but only linearly many entities;
/// the budget keeps the walk linear in the entities it visits, and stops cleanly rather than
/// returning a cut-off (false) edge. Clip work is charged before it is done, so a hostile clip or
/// boundary cannot allocate or compute past the cap.
#[derive(Default)]
struct Budget {
    visits: usize,
    edges: usize,
    vertices: usize,
    clip_regions: usize,
    clip_ops: usize,
    clip_work: usize,
    anno_work: usize,
    names: usize,
    /// This walk's share of a view-wide allowance, in work units (`None`: only the fixed caps).
    /// Every visit, array cell, clip reservation and annotation copy charges it before it runs,
    /// whether or not the walk emits a point for the work.
    remaining: Option<usize>,
    /// Whole-block-graph loop searches this walk ran (a test-only work count: a later dimension
    /// on the same loop must read the answer the first one found).
    #[cfg(test)]
    full_searches: usize,
}

impl Budget {
    /// Charge `work` to the shared view-wide allowance before it is done. False when the
    /// allowance can no longer cover it, which stops the walk as an incomplete scan.
    fn spend(&mut self, work: usize) -> bool {
        match self.remaining {
            None => true,
            Some(left) if work > left => {
                self.remaining = Some(0);
                false
            }
            Some(left) => {
                self.remaining = Some(left - work);
                true
            }
        }
    }

    fn visit(&mut self, cap: usize) -> bool {
        if self.visits >= cap {
            false
        } else {
            self.visits += 1;
            self.spend(WORK_PER_VISIT)
        }
    }

    /// Charge `objects` a block-graph loop search looked at against the same visit budget; false
    /// once this walk's own allowance is spent, which stops the walk as an incomplete scan.
    fn work(&mut self, objects: usize, cap: usize) -> bool {
        let next = self.visits.saturating_add(objects);
        if next > cap {
            false
        } else {
            self.visits = next;
            self.spend(objects.saturating_mul(WORK_PER_VISIT))
        }
    }

    /// Take one complete outline of `vertices` points, if both limits allow it.
    fn edge(&mut self, vertices: usize) -> bool {
        if self.edges >= MAX_LEAF_EDGES || self.vertices.saturating_add(vertices) > MAX_LEAF_VERTICES {
            return false;
        }
        self.edges += 1;
        self.vertices += vertices;
        true
    }

    /// Charge one clip call on `points` points against a boundary of `edges` edges **before** it
    /// runs. Each segment can be cut at each boundary edge: the pieces are at most
    /// `points * edges + 1`, and their points at most `points + 2 * points * edges`. Charging
    /// that upper bound reserves basic traversal/output work. The renderer must additionally
    /// charge its actual band scans, crossing scratch, sorting and containment to the same
    /// remaining allowance. False means the walk stops, without an unclipped outline fallback.
    fn clip_op(&mut self, points: usize, edges: usize) -> bool {
        let work = clip_op_cost(points, edges);
        if self.clip_ops >= MAX_CLIP_OPS || !self.charge_clip(work) || !self.spend(work) {
            return false;
        }
        self.clip_ops += 1;
        true
    }

    /// Charge building a clip region of `points` vertices, before mapping it or building the
    /// region: its bands and triangle fill are quadratic in the outline in the worst case, so
    /// charge that bound. A boundary too dense for the budget stops the walk; it is never
    /// ignored, which would expose an unclipped edge.
    fn clip_region(&mut self, points: usize) -> bool {
        let work = points.saturating_mul(points);
        if self.clip_regions >= MAX_CLIP_REGIONS || !self.charge_clip(work) || !self.spend(work) {
            return false;
        }
        self.clip_regions += 1;
        true
    }

    fn charge_clip(&mut self, work: usize) -> bool {
        let next = self.clip_work.saturating_add(work);
        if next > MAX_CLIP_WORK {
            return false;
        }
        self.clip_work = next;
        true
    }

    /// The largest renderer allowance one clip operation may start with: the walk's own fixed
    /// clip cap and its share of the view-wide allowance, whichever is smaller. A renderer call
    /// never begins with more work than the walk can still cover, so its actual spending cannot
    /// outrun the caller's allowance.
    fn render_limit(&self) -> usize {
        let cap = MAX_CLIP_WORK.saturating_sub(self.clip_work);
        match self.remaining {
            Some(left) => cap.min(left),
            None => cap,
        }
    }

    /// Account one finished renderer operation, **once**. The fixed clip counter records the work
    /// the renderer really charged (`WorkBudget` also records a refused charge: the refused part
    /// stands for no work, so it is clamped to `limit`). The shared allowance pays only what a
    /// reservation charged before the call (`reserved`) did not already cover, so the same work is
    /// never paid twice. False means the work could not be covered and the walk must stop; the
    /// caller then never reads a partial result as a complete one.
    fn settle_clip(&mut self, initial: usize, limit: usize, work: &cadcraft_render::WorkBudget, reserved: usize) -> bool {
        let actual = work.spent().min(limit);
        #[cfg(test)]
        CLIP_WORK_CHARGED.with(|total| total.set(total.get().saturating_add(actual)));
        self.clip_work = initial.saturating_add(actual).min(MAX_CLIP_WORK);
        actual <= reserved || self.spend(actual - reserved)
    }

    /// Charge copying an entity for annotation scaling, **before** [`cadcraft_doc::anno_scaled`]
    /// clones it. False means the walk stops: a partial result must not stand in for a complete
    /// one.
    fn anno(&mut self, work: usize) -> bool {
        let next = self.anno_work.saturating_add(work);
        if next > MAX_ANNO_WORK || !self.spend(work) {
            return false;
        }
        self.anno_work = next;
        true
    }

    /// Charge the bytes of a block or owner name a result copies, **before** the copy. False means
    /// the query stops: a result it cannot report in full is never reported with a shorter list.
    fn name(&mut self, bytes: usize) -> bool {
        let next = self.names.saturating_add(bytes);
        if next > MAX_QUERY_BYTES {
            return false;
        }
        self.names = next;
        true
    }
}

/// A world-space region a reference's XCLIP keeps (or hides, when inverted) below it. The walk
/// builds only the normal ones: an inverted XCLIP removes nothing from a picture.
struct ClipRegion {
    region: cadcraft_render::clip::PolyClip,
    inverted: bool,
}

/// The layer an object inside a reference resolves to, as `render::props::resolve_common`
/// resolves it: an object on layer 0 takes the layer of the reference that shows it, and a
/// layer-0 reference passes its own inherited layer on, so the inheritance is transitive. A
/// layer-0 image on a visible TITLE reference is drawn — and reachable — even when layer 0
/// itself is off or frozen. `None` is the drawing's own layer "0".
fn effective_layer<'x>(inherited: Option<&'x str>, e: &'x Entity) -> Option<&'x str> {
    if e.common.layer == "0" { inherited } else { Some(e.common.layer.as_str()) }
}

/// The layer name [`effective_layer`] resolves, for the layer table and the viewport freeze list.
fn effective_layer_name<'x>(inherited: Option<&'x str>, e: &'x Entity) -> &'x str {
    effective_layer(inherited, e).unwrap_or("0")
}

/// The block definition a container draws its content from: an INSERT's, a multileader's block
/// content or a dimension's `*D` block, by the renderer's own container rule.
fn container_block(e: &Entity) -> Option<&str> {
    cadcraft_render::BlockContent::of(&e.kind).map(|c| c.block())
}

/// The graphics a kept record draws itself (`render::blocks::proxy`), or an empty slice for an
/// object that draws none.
fn saved_graphics(e: &Entity) -> &[Entity] {
    match &e.kind {
        EntityKind::Unknown(u) => &u.graphics,
        _ => &[],
    }
}

/// Visit graphics `e` draws until the visitor accepts one, nested saved graphics included, in draw order and bounded by
/// [`MAX_BLOCK_DEPTH`]. The renderer draws each graphic with no extra placement and one more level
/// of depth (`render::blocks::proxy`), so the walk passes the record's own effective layer on to
/// its graphics and stops at the same depth limit.
fn each_saved_graphic(e: &Entity, visit: &mut dyn FnMut(&Entity) -> bool) -> bool {
    fn walk<'a>(e: &'a Entity, depth: usize, visit: &mut dyn FnMut(&'a Entity) -> bool) -> bool {
        depth < MAX_BLOCK_DEPTH && saved_graphics(e).iter().any(|g| visit(g) || walk(g, depth + 1, visit))
    }
    walk(e, 0, visit)
}

/// Whether the saved graphics of `e` may contain an object the predicate accepts. A data-only
/// check: it reads no layer, visibility or view state.
fn saved_any(e: &Entity, accept: &mut dyn FnMut(&Entity) -> bool) -> bool {
    let mut remaining = MAX_LEAF_VISITS;
    each_saved_graphic(e, &mut |g| {
        // An unmeasured tail remains eligible for the exact walk.
        let Some(left) = remaining.checked_sub(1) else { return true };
        remaining = left;
        accept(g)
    })
}

/// The one definition the renderer uses: the exact map key, else the first in name order
/// with the same spelling without case. One reference contributes at most one graph edge.
fn resolved(exact: &std::collections::HashMap<String, usize>, folded: &std::collections::HashMap<String, usize>, name: &str) -> Option<usize> {
    exact.get(name).or_else(|| folded.get(&name.to_ascii_lowercase())).copied()
}

/// What the drawing's definitions say about pictures and displayed text, computed once per change
/// of the data it depends on: whether a block's content can show a picture, a locked picture
/// or displayed text, and — for every definition — the entities that can show a picture, in draw
/// order. It describes the definitions only: model and layout data are not read, and layer,
/// visibility, freeze, annotation scale and clip rules stay in the walk. A cycle and branching
/// graph is bounded by the definitions and their edges.
#[derive(Default)]
pub(crate) struct PictureFacts {
    /// The block map's content stamp when the answer was computed. The stamp changes on every
    /// change to the map (and only then), so a lookup compares one number instead of walking
    /// every definition. A clone of an unchanged drawing shares the stamp and the answer.
    stamp: u64,
    /// An exact block map key -> its definition's index.
    exact: std::collections::HashMap<String, usize>,
    /// A block map key without case -> the first matching definition's index in name order.
    folded: std::collections::HashMap<String, usize>,
    /// Per definition: may its content show a picture / a locked picture / displayed text / an
    /// image control its own clip keeps outside the placed rectangle.
    picture: Vec<bool>,
    locked: Vec<bool>,
    text: Vec<bool>,
    clip_control: Vec<bool>,
    /// Definition identity (`Arc` pointer) -> the entities that can show a picture, in draw order.
    relevant: std::collections::HashMap<usize, Vec<Arc<Entity>>>,
    /// The drawing's block-graph loops, shared by every walk of every query that uses these facts:
    /// the graph depends on the definitions only, so one search and one whole-graph estimate serve
    /// the whole query. See [`cadcraft_render::BlockLoops`].
    pub(crate) loops: Arc<cadcraft_render::BlockLoops>,
}

impl PictureFacts {
    /// Whether this answer still describes `d`. The map's content stamp changes on every change
    /// through its `DerefMut`, which every mutation goes through, so an unchanged stamp means an
    /// unchanged definition set. No work grows with the number of definitions here.
    fn matches(&self, d: &Drawing) -> bool {
        self.stamp == d.blocks.stamp()
    }

    fn may(&self, flags: &[bool], block: &str) -> bool {
        let node = resolved(&self.exact, &self.folded, block);
        #[cfg(test)]
        RESOLVE_NODES.with(|c| c.set(c.get().saturating_add(usize::from(node.is_some()))));
        node.and_then(|i| flags.get(i)).copied().unwrap_or(false)
    }

    fn may_show_picture(&self, block: &str) -> bool {
        self.may(&self.picture, block)
    }

    fn may_show_locked(&self, block: &str) -> bool {
        self.may(&self.locked, block)
    }

    fn may_show_text(&self, block: &str) -> bool {
        self.may(&self.text, block)
    }

    /// Whether the definition may keep an image's own-clip control outside the picture's placed
    /// rectangle. Only a clip that is on can do that; a picture without one draws its rectangle,
    /// which the drawing's stored bounds already enclose.
    fn may_show_clip_control(&self, block: &str) -> bool {
        self.may(&self.clip_control, block)
    }

    /// The picture-relevant entities of the definition `block`, in draw order.
    fn relevant(&self, block: &Arc<Block>) -> &[Arc<Entity>] {
        self.relevant.get(&(Arc::as_ptr(block) as usize)).map(Vec::as_slice).unwrap_or(&[])
    }
}

/// The picture facts of `d`, computed at most once per change of the definitions they depend on.
/// The cache holds the content stamp it measured; any later change to the definitions gives a new
/// stamp, so a stale answer is impossible and a changed definition set is measured again.
pub(crate) fn facts(d: &Drawing) -> Arc<PictureFacts> {
    #[cfg(test)]
    FACTS_LOOKUPS.with(|c| c.set(c.get().saturating_add(1)));
    let hit = FACTS.with(|c| {
        let mut cache = c.borrow_mut();
        let pos = cache.iter().position(|f| f.matches(d))?;
        let f = cache.remove(pos);
        cache.push(f.clone());
        Some(f)
    });
    if let Some(f) = hit {
        return f;
    }
    let f = Arc::new(build_facts(d));
    #[cfg(test)]
    FACTS_BUILDS.with(|c| c.set(c.get().saturating_add(1)));
    FACTS.with(|c| {
        let mut cache = c.borrow_mut();
        cache.push(f.clone());
        if cache.len() > FACTS_CACHE {
            cache.remove(0);
        }
    });
    f
}

// The cache of picture facts: a few recent drawings on this thread, by change identity. A
// per-thread cache keeps the once-per-change answer without a global lock on every query, and
// a miss only measures again; it can never return a stale answer.
std::thread_local! {
    static FACTS: std::cell::RefCell<Vec<Arc<PictureFacts>>> = const { std::cell::RefCell::new(Vec::new()) };
}
const FACTS_CACHE: usize = 4;

// How many times the facts were measured, and the visits the last picture walk spent: work
// counters, not clocks. Per thread, so one test's probes do not disturb another's.
#[cfg(test)]
std::thread_local! {
    static OLE_KEY_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FACTS_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FACTS_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static REACHABLE_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static WALK_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The renderer work the last leaf scan charged: its actual clip spending, not a reservation.
    static WALK_CLIP_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The renderer clip work charged across all walks and direct clip calls in this thread.
    static CLIP_WORK_CHARGED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Painted hit scans a probe measured that charged renderer clip work: the expensive scans,
    /// not the ones a spent allowance refused after a visit or two.
    static PROBE_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The graph nodes one facts query looked at: one per query, not one per case alias.
    static RESOLVE_NODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The graph edges one facts build stored: definitions plus references, never a cross product.
    static FACT_EDGES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The number of facts builds this thread made: a work counter for the once-per-change rule.
#[cfg(test)]
fn facts_builds() -> usize {
    FACTS_BUILDS.with(std::cell::Cell::get)
}

/// The number of times the cache was consulted this thread: one per query, not per object.
#[cfg(test)]
fn facts_lookups() -> usize {
    FACTS_LOOKUPS.with(std::cell::Cell::get)
}

/// The definition-graph edge visits the last reachability pass made.
#[cfg(test)]
fn reachable_scans() -> usize {
    REACHABLE_SCANS.with(std::cell::Cell::get)
}

/// The visits this thread's last picture walk spent: a work counter for the allowance rule.
#[cfg(test)]
fn walk_visits() -> usize {
    WALK_VISITS.with(std::cell::Cell::get)
}

/// The graph nodes one facts query examined this thread: a work counter for the query rule.
#[cfg(test)]
fn resolve_nodes() -> usize {
    RESOLVE_NODES.with(std::cell::Cell::get)
}

/// The renderer clip work the last leaf scan charged this thread: a work counter for the shared
/// allowance rule.
#[cfg(test)]
fn walk_clip_work() -> usize {
    WALK_CLIP_WORK.with(std::cell::Cell::get)
}

/// The clip work charged so far, including calls outside the painted hit walk.
#[cfg(test)]
pub(crate) fn clip_work_charged() -> usize {
    CLIP_WORK_CHARGED.with(std::cell::Cell::get)
}

/// Painted hit scans that charged renderer clip work this thread: a work counter for the
/// one-allowance rule. A scan a spent allowance refused costs no clip work and is not counted.
#[cfg(test)]
pub(crate) fn probe_scans() -> usize {
    PROBE_SCANS.with(std::cell::Cell::get)
}

/// The graph edges the last facts build stored this thread: a work counter for the build rule.
#[cfg(test)]
fn fact_edges() -> usize {
    FACT_EDGES.with(std::cell::Cell::get)
}

/// Whether the definitions `direct` reach through `edges`: a worklist over the reverse edges, so
/// each definition and reference is visited a bounded number of times (cycles included).
fn reachable(edges: &[Vec<usize>], direct: &[bool]) -> Vec<bool> {
    let n = direct.len();
    let mut reverse: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (from, children) in edges.iter().enumerate() {
        for &to in children {
            if let Some(slot) = reverse.get_mut(to) {
                slot.push(from);
            }
        }
    }
    let mut may = direct.to_vec();
    let mut work: Vec<usize> = (0..n).filter(|i| may.get(*i).copied().unwrap_or(false)).collect();
    while let Some(node) = work.pop() {
        let Some(parents) = reverse.get(node) else { continue };
        for &parent in parents {
            #[cfg(test)]
            REACHABLE_SCANS.with(|s| s.set(s.get().saturating_add(1)));
            if let Some(flag) = may.get_mut(parent)
                && !*flag
            {
                *flag = true;
                work.push(parent);
            }
        }
    }
    may
}

/// Measure what the drawing's definitions say about pictures, text and each definition's relevant
/// entities. One pass over the definitions and one over all their entities, at most once per change
/// of the definitions.
fn build_facts(d: &Drawing) -> PictureFacts {
    let blocks: Vec<(String, Arc<Block>)> = d.blocks.iter().map(|(name, b)| (name.clone(), b.clone())).collect();
    let mut exact = std::collections::HashMap::with_capacity(blocks.len());
    let mut folded = std::collections::HashMap::with_capacity(blocks.len());
    for (i, (name, _)) in blocks.iter().enumerate() {
        exact.insert(name.clone(), i);
        // The block map iterates in name order, as Drawing::block's fallback does.
        folded.entry(name.to_ascii_lowercase()).or_insert(i);
    }
    let nodes = blocks.len();
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); nodes];
    let mut direct_picture = vec![false; nodes];
    let mut direct_locked = vec![false; nodes];
    let mut direct_text = vec![false; nodes];
    let mut direct_clip = vec![false; nodes];
    for (block_index, (_, b)) in blocks.iter().enumerate() {
        for e in b.entities.iter() {
            let mut consider = |g: &Entity| {
                match &g.kind {
                    EntityKind::Image(i) => {
                        direct_picture[block_index] = true;
                        if is_locked(g) {
                            direct_locked[block_index] = true;
                        }
                        // Only a clip that is on can leave a control outside the placed rectangle.
                        if i.clipping && i.clip.len() >= 2 {
                            direct_clip[block_index] = true;
                        }
                    }
                    EntityKind::Text(_) | EntityKind::MText(_) | EntityKind::AttDef(_) | EntityKind::Table(_) | EntityKind::Tolerance(_) => {
                        direct_text[block_index] = true;
                    }
                    EntityKind::MLeader(m) if m.text.is_some() => {
                        direct_text[block_index] = true;
                    }
                    EntityKind::Dimension(_) => {
                        // A dimension draws a label even when no `*D` block exists.
                        direct_text[block_index] = true;
                    }
                    EntityKind::Insert(ins) if !ins.attribs.is_empty() => {
                        direct_text[block_index] = true;
                    }
                    _ => {}
                }
                if let Some(target) = container_block(g)
                    && let Some(node) = resolved(&exact, &folded, target)
                    && let Some(slot) = edges.get_mut(block_index)
                {
                    slot.push(node);
                }
            };
            consider(e);
            // The renderer draws a kept record's saved graphics as part of its containing block,
            // so every picture, label and nested container there belongs to that block too.
            each_saved_graphic(e, &mut |g| {
                consider(g);
                false
            });
        }
    }
    // Duplicates (one definition referenced many times) are one edge, so the walk is linear in
    // the definitions plus the distinct references.
    for e in &mut edges {
        e.sort_unstable();
        e.dedup();
    }
    #[cfg(test)]
    FACT_EDGES.with(|c| c.set(edges.iter().map(Vec::len).sum()));
    let picture = reachable(&edges, &direct_picture);
    let locked = reachable(&edges, &direct_locked);
    let text = reachable(&edges, &direct_text);
    let clip_control = reachable(&edges, &direct_clip);
    let mut reaches_picture = |g: &Entity| {
        matches!(g.kind, EntityKind::Image(_))
            || container_block(g).and_then(|name| resolved(&exact, &folded, name)).and_then(|i| picture.get(i)).copied().unwrap_or(false)
    };
    let mut relevant: std::collections::HashMap<usize, Vec<Arc<Entity>>> = std::collections::HashMap::new();
    for (_, b) in &blocks {
        let mut v = Vec::new();
        for e in b.entities.iter() {
            if reaches_picture(e) || saved_any(e, &mut reaches_picture) {
                v.push(e.clone());
            }
        }
        // Keyed by the definition itself, not its name: two definitions that differ only in case
        // or outer spaces keep separate lists. These facts answer only for a map with the stamp they
        // measured, which holds the same definitions, so each address still names its definition.
        relevant.insert(Arc::as_ptr(b) as usize, v);
    }
    PictureFacts {
        stamp: d.blocks.stamp(),
        exact,
        folded,
        picture,
        locked,
        text,
        clip_control,
        relevant,
        loops: Arc::new(cadcraft_render::BlockLoops::new()),
    }
}

/// Whether the container `e` draws displayed text itself, beyond its block content (a multileader's
/// own text, a dimension's generated label, a reference's saved values, a kept record's saved
/// graphics): a data-only check, so a text envelope is only measured for a reference that can draw
/// one.
pub(crate) fn may_show_text_with(facts: &PictureFacts, e: &Entity) -> bool {
    match &e.kind {
        EntityKind::MLeader(m) => m.text.is_some() || container_block(e).is_some_and(|b| facts.may_show_text(b)),
        EntityKind::Dimension(_) => true,
        EntityKind::Insert(i) => !i.attribs.is_empty() || container_block(e).is_some_and(|b| facts.may_show_text(b)),
        EntityKind::Unknown(_) => saved_any(e, &mut |g| {
            matches!(
                g.kind,
                EntityKind::Text(_)
                    | EntityKind::MText(_)
                    | EntityKind::AttDef(_)
                    | EntityKind::Table(_)
                    | EntityKind::Tolerance(_)
                    | EntityKind::Dimension(_)
                    | EntityKind::MLeader(_)
            ) || container_block(g).is_some_and(|b| facts.may_show_text(b))
        }),
        _ => false,
    }
}

/// Whether the container `e` can show a picture through its definition or its saved graphics (a
/// data-only check).
pub(crate) fn may_show_picture_with(facts: &PictureFacts, e: &Entity) -> bool {
    matches!(e.kind, EntityKind::Image(_))
        || container_block(e).is_some_and(|b| facts.may_show_picture(b))
        || saved_any(e, &mut |g| matches!(g.kind, EntityKind::Image(_)) || container_block(g).is_some_and(|b| facts.may_show_picture(b)))
}

/// Whether the lock's rules can apply to `e`: it is a locked picture itself, or a container whose
/// content, nested as the walks resolve it, may show a locked picture. This is the one gate every
/// selection route checks. Outside it the routes run the ordinary selection code, so a drawing with no
/// locked picture selects, hovers, snaps and reports extents exactly as an ordinary drawing does.
/// The container part comes from the definition facts, so a pointer probe answers it without
/// reading the block graph again.
pub(crate) fn may_hold_locked_picture_with(facts: &PictureFacts, e: &Entity) -> bool {
    is_locked(e)
        || container_block(e).is_some_and(|b| facts.may_show_locked(b))
        || saved_any(e, &mut |g| is_locked(g) || container_block(g).is_some_and(|b| facts.may_show_locked(b)))
}

/// Whether `e` can display a label beyond its stored bounds or draw at a different annotation
/// scale. Use the same text facts as the displayed envelope scan, including text and attributes
/// in nested references. The deliberate edge query also checks
/// [`may_control_outside_stored_bounds`].
pub(crate) fn may_display_outside_stored_bounds(facts: &PictureFacts, e: &Entity) -> bool {
    may_show_text_with(facts, e) || cadcraft_doc::is_annotative(e)
}

/// Whether `e` can keep an image's own-clip control outside the picture's placed rectangle, and so
/// outside the drawing's stored bounds: the picture's clip is on, or a definition below `e` holds
/// one. A picture without a clip draws its rectangle, so the stored box remains a sound search
/// range for its control. Computed from the definition facts, so it costs no block walk per probe.
pub(crate) fn may_control_outside_stored_bounds(facts: &PictureFacts, e: &Entity) -> bool {
    fn clipped(g: &Entity) -> bool {
        matches!(&g.kind, EntityKind::Image(i) if i.clipping && i.clip.len() >= 2)
    }
    clipped(e)
        || container_block(e).is_some_and(|b| facts.may_show_clip_control(b))
        || saved_any(e, &mut |g| clipped(g) || container_block(g).is_some_and(|b| facts.may_show_clip_control(b)))
}

/// Whether this view draws a locked picture through `e`: the one decision every selection route
/// makes before it takes the lock's restricted path. True when the view paints a locked leaf, and
/// also when a work limit stopped the scan before it could rule one out (the walk then stays on the
/// lock path and the container's own box is withdrawn, never exposing a locked interior). False for
/// an object whose locked pictures the view does not draw — its own visibility off, its layer off
/// or frozen, the viewport freeze, HIDEOBJECTS/ISOLATEOBJECTS, an annotation scale that hides it,
/// or an XCLIP that cuts it away — so every ordinary route then takes the drawing's own code.
///
/// The eligibility scan charges its visits, array cells, clips and annotation lookups to
/// `remaining` before it runs.
pub(crate) fn draws_locked_in_view_within(d: &Drawing, e: &Entity, view: PickView<'_>, facts: &Arc<PictureFacts>, remaining: &mut usize) -> bool {
    if !may_hold_locked_picture_with(facts, e) {
        return false;
    }
    let (hits, complete) = leaf_hit_scan_within(d, e, view, facts, remaining);
    !hits.is_empty() || !complete
}

/// Ordinary image-triangle targets outside every locked painted area. A raw clip can leave a
/// degenerate spur in ordinary block picking, but it cannot gain a painted-edge control. Use the
/// renderer's actual placement and bounded ordinary clipping, without rebuilding the container
/// or restoring its frame, diagonals, text box or unclipped rectangle.
pub(crate) fn ordinary_image_distance(
    d: &Drawing,
    e: &Entity,
    p: Vec2,
    view: PickView<'_>,
    facts: &Arc<PictureFacts>,
    remaining: &mut usize,
) -> Option<f64> {
    if !matches!(e.kind, EntityKind::Insert(_)) {
        return None;
    }
    let mut distance = f64::INFINITY;
    let mut outside = true;
    let mut walk = Walk::new(view, true, Arc::clone(facts));
    walk.budget.remaining = Some(*remaining);
    let complete =
        walk.collect(d, Node { e, xf: Mat3::IDENTITY, inherited: None, owner: None, block: None, depth: 0 }, &mut |leaf, _, xf, clips, budget| {
            if !is_locked(leaf) {
                return true;
            }
            let Some(image) = placement(leaf) else {
                return true;
            };
            let initial = budget.clip_work;
            let limit = budget.render_limit();
            let mut work = cadcraft_render::WorkBudget::new(limit, MAX_LEAF_VERTICES.saturating_sub(budget.vertices));
            let own = own_clip_bounded(image, xf, &mut work);
            let picture = PaintedPicture { image, xf, clips, own: &own };
            let result = (|| {
                if matches!(own, OwnClip::Unresolved) || picture.covers(p, &mut work)? {
                    return None;
                }
                let Some(raster) = d.rasters.get(&image.path).filter(|_| image.display & 1 != 0) else {
                    return Some(f64::INFINITY);
                };
                if !work.spend(image.clip.len().saturating_add(4)) {
                    return None;
                }
                let image = cadcraft_render::placed_image(image, &xf, raster);
                cadcraft_render::clip::image_hit_distance_bounded(&image, p, clips.iter().rev().filter(|c| !c.inverted).map(|c| &c.region), &mut work)
            })();
            // The distance work is renderer work too: it pays from the same shared allowance, so
            // it cannot outrun what the caller has left.
            if !budget.settle_clip(initial, limit, &work, 0) {
                outside = false;
                return false;
            }
            match result {
                Some(found) => {
                    distance = distance.min(found);
                    true
                }
                None => {
                    outside = false;
                    false
                }
            }
        });
    *remaining = walk.budget.remaining.unwrap_or(0);
    (outside && complete).then_some(distance)
}

/// Whether the renderer draws `e` where the leaf walk meets it: its own visibility flag, the
/// resolved layer's on/thawed state, HIDEOBJECTS/ISOLATEOBJECTS, and the layers frozen in the
/// active viewport. This is `render::props::resolve_common`'s visibility test on the *effective*
/// layer, so nested layer-0 contents are neither lost nor exposed.
fn drawn(d: &Drawing, e: &Entity, inherited: Option<&str>, frozen: &[String]) -> bool {
    let name = effective_layer_name(inherited, e);
    e.common.visible
        && d.layer(name).is_none_or(|l| l.visible())
        && !d.is_hidden_object(e.handle)
        && !frozen.iter().any(|f| f.eq_ignore_ascii_case(name))
}

/// The state one leaf walk carries: the XCLIP regions in force, the layers frozen in the active
/// viewport and the remaining budget. Recursion follows the renderer's depth limit, including
/// repeated definitions: another occurrence can draw at a different placement.
struct Walk<'a> {
    frozen: &'a [String],
    /// The annotation scale the view draws top-level annotative objects at
    /// ([`cadcraft_doc::AnnoView`]), applied as `render::draw::entity_parts` applies it.
    anno: cadcraft_doc::AnnoView,
    clips: Vec<ClipRegion>,
    budget: Budget,
    /// Build XCLIP regions: the edge walk needs them, a leaf-identity scan does not.
    build_clips: bool,
    /// The drawing's block-graph loops, shared by every walk of the query through the picture
    /// facts, so a dimension on a loop is decided once and the whole-graph estimate is counted
    /// once.
    loops: Arc<cadcraft_render::BlockLoops>,
    /// The most entities and array cells this walk may meet. The leaf queries use
    /// [`MAX_LEAF_VISITS`]; the whole-window picture superset uses [`MAX_PROOF_VISITS`].
    visit_cap: usize,
    /// What the definitions say about pictures: the walk spends its allowance only on the paths
    /// that can show one, and reads each block's relevant entities from here.
    facts: Arc<PictureFacts>,
    /// OLE objects already checked for a loaded picture in this walk, by object address and tag
    /// location, so an array's copies do not hash the same object data again.
    ole_pictures: std::collections::HashMap<(usize, usize, usize), bool>,
}

impl<'a> Walk<'a> {
    fn new(view: PickView<'a>, build_clips: bool, facts: Arc<PictureFacts>) -> Self {
        Walk {
            frozen: view.frozen,
            anno: view.anno,
            clips: Vec::new(),
            budget: Budget::default(),
            build_clips,
            loops: Arc::clone(&facts.loops),
            visit_cap: MAX_LEAF_VISITS,
            facts,
            ole_pictures: std::collections::HashMap::new(),
        }
    }

    /// Whether the OLE frame `u` draws a loaded picture in place of its proxy graphics, charged
    /// against the walk allowance before the object's tags are scanned to make its key. A refusal
    /// stops the walk (`None`) rather than treating the proxy graphics as paid or uncosted.
    fn ole_pictured(&mut self, d: &Drawing, u: &cadcraft_doc::Unknown) -> Option<bool> {
        if !d.rasters.has_ole() {
            return Some(false);
        }
        let key = (std::ptr::from_ref(u) as usize, u.tags.len(), u.tags.as_ptr() as usize);
        if let Some(&pictured) = self.ole_pictures.get(&key) {
            return Some(pictured);
        }
        // Charge the tag scan and the hex data bytes before `ole_key` walks and hashes them.
        if !self.budget.spend(u.tags.len().saturating_mul(16).max(1)) {
            return None;
        }
        let data = u.tags.iter().filter(|t| t.code == 310).fold(0usize, |n, t| n.saturating_add(t.value.len()));
        if !self.budget.spend(data) {
            return None;
        }
        #[cfg(test)]
        OLE_KEY_SCANS.with(|c| c.set(c.get().saturating_add(1)));
        let pictured = u.is_ole_frame() && cadcraft_doc::ole_frame(&u.tags).is_some() && cadcraft_doc::has_ole_picture(d, u);
        self.ole_pictures.insert(key, pictured);
        Some(pictured)
    }

    /// Whether the dimension's own block `to` leads back to the block `from` that holds it, as
    /// `draw_dimension` decides whether to draw that block. The short search has its own fixed
    /// limits. A whole-graph search is charged to the walk's visit budget; `None` when the budget
    /// refuses, which stops the walk rather than claiming a complete scan.
    fn dimension_leads_back(&mut self, d: &Drawing, from: &Block, to: &Block) -> Option<bool> {
        if std::ptr::eq(from, to) {
            return Some(true);
        }
        if self.loops.initialised() {
            return Some(self.loops.leads_back(d, from, to));
        }
        match cadcraft_render::BlockLoops::nearby(d, from, to) {
            Some(found) => Some(found),
            None => {
                // The estimate is one answer for the whole query (the facts share this cache), and
                // a refusal is remembered: a walk that cannot afford the search does not count the
                // graph again for every dimension it meets.
                let estimate = self.loops.whole_graph_estimate(d)?;
                if !self.budget.work(estimate, self.visit_cap) {
                    return None;
                }
                #[cfg(test)]
                {
                    self.budget.full_searches += 1;
                }
                Some(self.loops.leads_back(d, from, to))
            }
        }
    }

    /// Walk the image leaves `e` shows, calling `emit` for each until it returns false or the
    /// budget is spent. `owner` names the block definition that directly holds the leaf, and
    /// `inherited` is the layer a layer-0 object here takes from the references above it.
    ///
    /// Leaves come in draw order, topmost first: the renderer draws a definition's entities in
    /// store order and an array's copies row by row, so the last entity and the last cell are on
    /// top, and the walk visits them in reverse. An edge hit therefore finds the leaf a drafter
    /// sees on top, not a lower coincident one.
    ///
    /// The walk honours [`MAX_BLOCK_DEPTH`], the effective layer's visibility,
    /// HIDEOBJECTS, the layers frozen in the viewport, the renderer's row/column copies (each
    /// with its own transform and XCLIP region) and the clip limits. It charges a visit for the
    /// entity and for every array cell before looking at a definition, so an empty block cannot
    /// make a large array free. A container is whatever [`cadcraft_render::BlockContent`] says the
    /// build draws block content through — a reference, a multileader's block content or a
    /// dimension's `*D` block — so no route keeps its own list of container kinds.
    ///
    /// A top-level annotative object draws at the view's annotation scale: it is walked as
    /// `anno_scaled` makes it, or not at all when the view does not show it
    /// (`AnnoDraw::Hidden`). Nested objects are drawn as their definition stores them, as
    /// `entity_parts` leaves them alone below the top level.
    fn collect(
        &mut self,
        d: &Drawing,
        node: Node<'_>,
        emit: &mut dyn FnMut(&Entity, Option<&str>, Mat3, &[ClipRegion], &mut Budget) -> bool,
    ) -> bool {
        let Node { e, xf, inherited, owner, block, depth } = node;
        // Exhaustion stops the caller. Treating it as an invisible node would falsely mark a
        // partial identity scan complete and conceal a distinct image beyond the budget.
        if !self.budget.visit(self.visit_cap) {
            return false;
        }
        if !drawn(d, e, inherited, self.frozen) {
            return true;
        }
        if depth == 0 && cadcraft_doc::is_annotative(e) {
            // Resolving the view's scale reads the stored list, and `Hidden` returns before any
            // copy is charged. Charge the lookup first, so a long list cannot be scanned for free
            // on every probe; an unaffordable one is an incomplete scan, never a free answer.
            if !self.budget.anno(cadcraft_doc::anno_lookup_work(e)) {
                return false;
            }
            let Some(placement) = d.anno_draw_for_within(e, self.anno, |n| self.budget.anno(n)) else { return false };
            match placement {
                cadcraft_doc::AnnoDraw::Hidden => return true,
                cadcraft_doc::AnnoDraw::Scaled { factor, by } => {
                    // As `entity_parts`: scale once, then walk the scaled object as plain (its
                    // scale list cleared) so it cannot be scaled twice. The copy's own bytes are
                    // charged first: it clones the object's strings, attributes and application
                    // data whole, and a pick walks this.
                    if !self.budget.anno(cadcraft_doc::anno_work(e)) {
                        return false;
                    }
                    let mut scaled = d.anno_placed(e, factor, by);
                    scaled.common.anno_scales.clear();
                    let node = Node { e: &scaled, xf, inherited, owner, block, depth };
                    return self.collect(d, node, emit);
                }
                cadcraft_doc::AnnoDraw::Plain => {}
            }
        }
        match &e.kind {
            EntityKind::Image(_) => emit(e, owner, xf, self.clips.as_slice(), &mut self.budget),
            // A kept record draws its saved graphics as block contents (`render::blocks::proxy`):
            // no extra placement, one more depth level, and layer 0/ByBlock inherited from the
            // record. The containing block stays the dimension loop rule's block, as the renderer
            // keeps it through the proxy. Nested saved graphics are the same rule one level down.
            EntityKind::Unknown(u) if !u.graphics.is_empty() => self.expand_saved(d, node, u, emit),
            // Every container the build draws block content through, by the renderer's own rule:
            // an INSERT, a multileader's block content and a dimension's `*D` block.
            _ => match cadcraft_render::BlockContent::of(&e.kind) {
                Some(content) => self.expand(d, node, content, emit),
                None => true,
            },
        }
    }

    /// Walk the saved graphics of the kept record `e`, as `render::blocks::proxy` draws them: each
    /// graphic at the record's own placement, on the record's effective layer, through the same
    /// clips and with one more level of depth. Reverse draw order puts the last graphic on top, as
    /// the renderer draws it.
    fn expand_saved(
        &mut self,
        d: &Drawing,
        node: Node<'_>,
        u: &cadcraft_doc::Unknown,
        emit: &mut dyn FnMut(&Entity, Option<&str>, Mat3, &[ClipRegion], &mut Budget) -> bool,
    ) -> bool {
        let Node { e, xf, inherited, owner, block, depth } = node;
        if depth >= MAX_BLOCK_DEPTH {
            return true;
        }
        // A loaded OLE picture is drawn in place of the object's proxy graphics (as the renderer,
        // extents and snap resolve it), so the graphics' images are not drawn leaves here either.
        if u.is_ole_frame() {
            match self.ole_pictured(d, u) {
                None => return false,
                Some(true) => return true,
                Some(false) => {}
            }
        }
        let base_layer = effective_layer(inherited, e);
        for g in u.graphics.iter().rev() {
            let child = Node { e: g, xf, inherited: base_layer, owner, block, depth: depth + 1 };
            if !self.collect(d, child, emit) {
                return false;
            }
        }
        true
    }

    /// Walk the contents of the block container `content` on entity `e` drawn through `xf`, as the
    /// renderer draws them: every row/column copy with the container's own placement, rotated
    /// spacing offset and XCLIP region. A dimension's `*D` block has the one placement its group 12
    /// insertion point gives it (no base, no copies, no clip), exactly as `draw_dimension` draws it.
    fn expand(
        &mut self,
        d: &Drawing,
        node: Node<'_>,
        content: cadcraft_render::BlockContent<'_>,
        emit: &mut dyn FnMut(&Entity, Option<&str>, Mat3, &[ClipRegion], &mut Budget) -> bool,
    ) -> bool {
        let Node { e, xf, inherited, block, depth, .. } = node;
        if depth >= MAX_BLOCK_DEPTH {
            return true;
        }
        // The renderer looks the definition up by the name the entity stores (exact, then without
        // case), so the walk borrows it too rather than folding it into a new string.
        let Some(b) = d.block(content.block()) else { return true };
        // A dimension whose own block leads back to the block that holds it is drawn from its
        // definition points, as one whose block is missing is: its stored block draws nothing, so
        // neither its contents nor the images in them belong to the drawn object.
        if matches!(content, cadcraft_render::BlockContent::Dimension(_))
            && let Some(outer) = block
        {
            match self.dimension_leads_back(d, outer, b) {
                Some(true) => return true,
                Some(false) => {}
                None => return false,
            }
        }
        // A definition whose content cannot show a picture anywhere below it costs the picture
        // walk nothing: no visit per object and none per cell. Its own definition cannot
        // hide a picture, so skipping it cannot hide an edge or a locked leaf.
        let facts = Arc::clone(&self.facts);
        let relevant = facts.relevant(b);
        if relevant.is_empty() {
            return true;
        }
        // A repeated definition still draws another occurrence until MAX_BLOCK_DEPTH. Stopping
        // at its identity would omit visible copies yet claim a complete scan. The depth and
        // visit budgets bound cycles as well as branching graphs, before each occurrence's work.
        // A layer-0 object in the definition takes this reference's effective layer.
        let base_layer = effective_layer(inherited, e);
        let copies = content.copies();
        // The placement does not change between copies; only the spacing offset does.
        let placement = content.placement(b.base.xy());
        let mut go = true;
        // As the build: every row and column copy is drawn, with the spacing offset turned by the
        // container's rotation and its own full transform.
        'copies: for r in (0..copies.rows).rev() {
            for c in (0..copies.cols).rev() {
                // A copy is work even when the definition is empty.
                if !self.budget.visit(self.visit_cap) {
                    go = false;
                    break 'copies;
                }
                let off = Vec2::new(copies.col_spacing * f64::from(c), copies.row_spacing * f64::from(r)).rotate(copies.rotation);
                let here = xf.then_before(Mat3::translate(off).then_before(placement));
                // XCLIP cuts this copy on its own, as the renderer draws it. The identity scan
                // does not need the regions, only the leaves.
                let clipped = if !self.build_clips {
                    false
                } else {
                    match self.push_clip(content.clip(), &here) {
                        Ok(clipped) => clipped,
                        Err(()) => {
                            go = false;
                            break 'copies;
                        }
                    }
                };
                // Only the entities that can show a picture: every other object of the definition
                // costs this walk no visit and no per-probe time, so a picture behind
                // thousands of lines is still reached.
                for be in relevant.iter().rev() {
                    let child = Node { e: be, xf: here, inherited: base_layer, owner: Some(&b.name), block: Some(b), depth: depth + 1 };
                    if !self.collect(d, child, emit) {
                        go = false;
                        break 'copies;
                    }
                }
                if clipped {
                    self.clips.pop();
                }
            }
        }
        go
    }

    /// Push the XCLIP region `clip` puts on the copy drawn through `xf`, for its leaves: `Ok(true)`
    /// when one was pushed (the caller pops it), `Ok(false)` when the renderer draws no region
    /// there (no clip, an inverted one, or one `ClipBoundary::polygon` refuses as too dense or
    /// non-finite, which `render::blocks::xclip_region` also draws as no clip).
    /// `Err(())` when the budget refuses a region the renderer would draw, so the walk stops
    /// instead of falling back to an unclipped edge.
    fn push_clip(&mut self, clip: Option<&cadcraft_doc::ClipBoundary>, xf: &Mat3) -> std::result::Result<bool, ()> {
        let Some(c) = clip.filter(|c| c.enabled) else { return Ok(false) };
        // These regions cut pictures only. The renderer paints a picture whole under an inverted
        // XCLIP (`push_clipped_image` adds no outline for it), so that clip removes nothing here;
        // the other clips on the same path still apply. Every other kind of object keeps its own
        // inverted-clip handling, which does not come through this list.
        if c.inverted {
            return Ok(false);
        }
        // The renderer builds this region from `ClipBoundary::polygon`, which returns nothing for
        // a boundary above its vertex cap or with a non-finite point: it then draws no clip, and
        // the lock uses none either. The check runs before the points are read, so a hostile list
        // costs nothing.
        if !(2..=MAX_CLIP_VERTICES).contains(&c.points.len()) {
            return Ok(false);
        }
        // `ClipBoundary::polygon` accepts two points (a rectangle) and three or more (a polygon),
        // so a triangle is a valid clip. Charge the mapping and region before either allocation.
        let vertices = if c.points.len() == 2 { 4 } else { c.points.len() };
        if !self.budget.clip_region(vertices) {
            return Err(());
        }
        let local = c.polygon();
        if local.len() < 3 {
            return Ok(false);
        }
        let world: Vec<Vec2> = local.iter().map(|q| xf.apply(*q)).collect();
        match cadcraft_render::clip::PolyClip::new(&world) {
            Some(region) => {
                self.clips.push(ClipRegion { region, inverted: c.inverted });
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

/// `pts` closed back to its first point (empty and single points unchanged).
fn closed(mut pts: Vec<Vec2>) -> Vec<Vec2> {
    if let Some(first) = pts.first().copied() {
        pts.push(first);
    }
    pts
}

/// One point of the picture's pixel grid in its container's coordinates: `q` counts from the
/// top-left corner of the image (x right, y down).
fn placed(i: &Image, q: Vec2) -> Vec2 {
    i.insert.xy() + i.v.xy() * i.size.y + i.u.xy() * q.x - i.v.xy() * q.y
}

/// The placement quadrilateral in the image's container coordinates: its whole pixel area, with
/// no clip applied.
fn placement_quad(i: &Image) -> Vec<Vec2> {
    [Vec2::ZERO, Vec2::new(i.size.x, 0.0), i.size, Vec2::new(0.0, i.size.y)].into_iter().map(|q| placed(i, q)).collect()
}

/// The area a picture's own clip leaves, in the coordinates the renderer's mask decides "no
/// area" in: the picture's container, or the world after every containing transform.
enum OwnClip {
    /// The whole placed rectangle shows: clipping is off, or the boundary has fewer than two
    /// stored points, which `cadcraft_render`'s `image_clip_outline` draws as no clip at all.
    Whole,
    /// The closed outline the renderer's mask follows: every finite stored point, exactly, with
    /// repeated copies of a path reduced to the edges the even-odd fill actually paints.
    Outline(Vec<Vec2>),
    /// Clipping is on and the outline has no area left: the renderer paints nothing there.
    Nothing,
    /// The clip stores more points than the lock can follow within its work limit. The renderer
    /// may paint something, but the lock cannot say what: the scan is incomplete and the
    /// interior stays closed, never falling back to the larger placed rectangle.
    Unresolved,
}

/// Read the renderer's own raw clip, in the same coordinate space and with the same mapping
/// as the display list. Its bounded even-odd fill calculation identifies painted sides, rather
/// than interpreting the stored path itself as a boundary.
fn own_clip(i: &Image, xf: Mat3) -> OwnClip {
    let mut work = cadcraft_render::WorkBudget::new(MAX_CLIP_WORK, MAX_LEAF_VERTICES);
    own_clip_bounded(i, xf, &mut work)
}

fn own_clip_bounded(i: &Image, xf: Mat3, work: &mut cadcraft_render::WorkBudget) -> OwnClip {
    if !i.clipping || i.clip.len() < 2 {
        return OwnClip::Whole;
    }
    // Refuse before reading, mapping or allocating an input-sized list.
    if i.clip.len() > MAX_OWN_CLIP_POINTS || !work.spend(i.clip.len().saturating_add(4)) {
        return OwnClip::Unresolved;
    }
    let Some(raw) = cadcraft_render::image_clip_outline(i, &xf) else {
        return OwnClip::Whole;
    };
    match cadcraft_render::image_clip_boundary(&raw, work) {
        Some(outline) if outline.is_empty() => OwnClip::Nothing,
        Some(outline) => OwnClip::Outline(closed(outline)),
        None => OwnClip::Unresolved,
    }
}

/// A broad candidate box for deliberate image-edge queries only. Raw finite clip points bound
/// every resolved painted side, so index construction needs no fill calculation. A candidate is
/// still checked against the actual painted boundary before it can offer a control. These boxes
/// never replace ordinary extents or ordinary selection bounds.
pub(crate) fn edge_control_bounds(i: &Image) -> Option<cadcraft_geom::Bounds2> {
    if !i.clipping || !(2..=MAX_OWN_CLIP_POINTS).contains(&i.clip.len()) {
        return None;
    }
    let outline = cadcraft_render::image_clip_outline(i, &Mat3::IDENTITY)?;
    if !outline.iter().all(|p| p.is_finite()) {
        return None;
    }
    let quad = placement_quad(i);
    let b = cadcraft_geom::Bounds2::from_points(outline.iter().chain(quad.iter()).copied());
    (b.min.is_finite() && b.max.is_finite()).then_some(b)
}

/// The outline image `i` is cut to, in its container's coordinates: its own clip boundary when
/// clipping is active and the renderer draws one ([`own_clip`]), else the placed quadrilateral.
/// Closed outlines, empty when the clip paints nothing.
///
/// This is the outline before the placed rectangle and the clips above the image cut it. The
/// edges a drafter can reach are the boundary of the painted area ([`visible_edge_polylines`] for
/// an image in the drawing's own store, the leaf walk for one in a block); the two are the same
/// for an unclipped image and for a clip inside the rectangle. Clip and display state never
/// require pixels, and `IMAGEFRAME` is not consulted: a hidden frame keeps the same edges.
pub fn edge_polylines(i: &Image) -> Vec<Vec<Vec2>> {
    match own_clip(i, Mat3::IDENTITY) {
        OwnClip::Outline(outline) => vec![outline],
        OwnClip::Nothing | OwnClip::Unresolved => Vec::new(),
        OwnClip::Whole => {
            let quad = placement_quad(i);
            let area = cadcraft_geom::shoelace(&quad);
            if quad.iter().all(|q| q.is_finite()) && area.is_finite() && area != 0.0 { vec![closed(quad)] } else { Vec::new() }
        }
    }
}

/// The edges of an image in the drawing's own store, in its own coordinates, and whether that
/// list is whole: the boundary of the area its pixels are painted in, which is the placed
/// rectangle cut by the image's own clip. `false` means a work limit stopped the scan; the list
/// is then empty, never a partial or uncut outline.
pub fn visible_edge_polylines(i: &Image) -> (Vec<Vec<Vec2>>, bool) {
    let mut budget = Budget::default();
    match leaf_outlines(i, Mat3::IDENTITY, &[], None, Wanted::Painted, &mut budget) {
        Some(edges) => (edges, true),
        None => (Vec::new(), false),
    }
}

/// Cut `edges` by the references' XCLIP regions and the viewport region (all world-space). Each
/// call spends the same remaining work and storage allowance inside the renderer's bounded
/// polyline dataflow; `None` stops the whole result, never exposing partial or unclipped edges.
fn clip_edges(
    edges: Vec<Vec<Vec2>>,
    clips: &[ClipRegion],
    viewport: Option<&cadcraft_render::clip::PolyClip>,
    budget: &mut Budget,
) -> Option<Vec<Vec<Vec2>>> {
    let initial = budget.clip_work;
    // The renderer may spend what the walk still has, never a fresh clip cap of its own.
    let limit = budget.render_limit();
    let mut work = cadcraft_render::WorkBudget::new(limit, MAX_LEAF_VERTICES.saturating_sub(budget.vertices));
    // Reservations charged to the shared allowance before each call; the finished call pays only
    // the part its reservation did not already cover.
    let mut reserved = 0usize;
    let result = (|| {
        let mut edges = edges;
        for (region, inverted) in clips.iter().map(|c| (&c.region, c.inverted)).chain(viewport.map(|v| (v, false))) {
            for poly in &edges {
                // Keep the call/count reservation and actual renderer work in one allowance,
                // including cuts after an earlier ancestor or viewport has split the outline.
                let cost = clip_op_cost(poly.len(), region.polygon().len().max(1));
                if !budget.clip_op(poly.len(), region.polygon().len().max(1)) {
                    return None;
                }
                reserved = reserved.saturating_add(cost);
            }
            edges = region.clip_polylines_bounded(&edges, inverted, &mut work)?;
            if edges.is_empty() {
                break;
            }
        }
        Some(edges)
    })();
    // The renderer's real spending replaces the reservation in the fixed clip counter, and the
    // shared allowance keeps the part a reservation did not cover. A refused charge is clamped
    // to the allowance: the refused operation did no work, and the caller stops instead of
    // reusing partial output.
    if !budget.settle_clip(initial, limit, &work, reserved) {
        return None;
    }
    result
}

/// The outline of one [`Area`]: polylines whose consecutive points are its segments, or the
/// vertices of a clip region's ring (closed back to its first vertex).
#[derive(Clone)]
enum Outline<'a> {
    Lines(&'a [Vec<Vec2>]),
    Ring(std::borrow::Cow<'a, [Vec2]>),
}

/// One of the areas a picture's pixels are painted in the intersection of: the picture itself
/// (its placed rectangle and its own clip), a reference's XCLIP region or the viewport region.
#[derive(Clone)]
struct Area<'a> {
    outline: Outline<'a>,
    /// Closed outlines a point of this area lies inside, by the even-odd rule: the placed
    /// rectangle and the image's own clip.
    rings: &'a [&'a [Vec2]],
    /// The clip region a point of this area lies inside.
    region: Option<&'a cadcraft_render::clip::PolyClip>,
    /// Cutting a picture with this area is a clip call ([`MAX_CLIP_OPS`]): true for a
    /// reference's XCLIP and the viewport, false for the picture's own rectangle and clip.
    clip: bool,
}

impl<'a> Area<'a> {
    fn region(region: &'a cadcraft_render::clip::PolyClip) -> Self {
        Area { outline: Outline::Ring(region.polygon().into()), rings: &[], region: Some(region), clip: true }
    }

    /// The number of outline points: what one pass over the outline costs.
    fn points(&self) -> usize {
        match &self.outline {
            Outline::Lines(lines) => lines.iter().fold(0usize, |n, line| n.saturating_add(line.len())),
            Outline::Ring(ring) => ring.len(),
        }
    }

    fn bounds(&self) -> Bounds2 {
        match (self.region, &self.outline) {
            (Some(region), _) => region.bounds(),
            (None, Outline::Lines(lines)) => Bounds2::from_points(lines.iter().flatten().copied()),
            (None, Outline::Ring(ring)) => Bounds2::from_points(ring.iter().copied()),
        }
    }

    fn each_segment(&self, visit: &mut dyn FnMut(Vec2, Vec2)) {
        match &self.outline {
            Outline::Lines(lines) => {
                for line in *lines {
                    for w in line.windows(2) {
                        if let (Some(a), Some(b)) = (w.first(), w.get(1)) {
                            visit(*a, *b);
                        }
                    }
                }
            }
            Outline::Ring(ring) => {
                // From the first vertex back to it again, so the walk closes the ring.
                let mut previous: Option<Vec2> = None;
                for q in ring.iter().chain(ring.first()) {
                    if let Some(p) = previous {
                        visit(p, *q);
                    }
                    previous = Some(*q);
                }
            }
        }
    }

    /// Whether `p` is inside this area, charged to `work` before each scan. `None` when the work
    /// is refused.
    fn contains(&self, p: Vec2, work: &mut cadcraft_render::WorkBudget) -> Option<bool> {
        for ring in self.rings {
            if !work.spend(ring.len().saturating_add(1)) {
                return None;
            }
            if !cadcraft_geom::point_in_polygon(ring, p) {
                return Some(false);
            }
        }
        match self.region {
            Some(region) => region.contains_bounded(p, work),
            None => Some(true),
        }
    }

    /// The whole outline as closed or open polylines, charged to `sink` before it is copied.
    fn whole(&self, sink: &mut Pieces, work: &mut cadcraft_render::WorkBudget) -> Option<()> {
        let mut result = Some(());
        self.each_segment(&mut |a, b| {
            if result.is_some() {
                result = sink.push(a, b, work);
            }
        });
        result?;
        sink.end_outline(work)
    }
}

/// The boundary pieces a scan has kept, joined into polylines where one piece starts at the point
/// the one before it ended at. Every point is charged, and counted against the query's remaining
/// vertex allowance, before it is stored.
struct Pieces {
    out: Vec<Vec<Vec2>>,
    current: Vec<Vec2>,
    /// Where the current outline's polylines start in `out`.
    outline_start: usize,
    points: usize,
    cap: usize,
}

impl Pieces {
    fn new(cap: usize) -> Self {
        Pieces { out: Vec::new(), current: Vec::new(), outline_start: 0, points: 0, cap }
    }

    fn point(&mut self, p: Vec2, work: &mut cadcraft_render::WorkBudget) -> Option<()> {
        if self.points >= self.cap || !work.spend(1) {
            return None;
        }
        self.points += 1;
        self.current.push(p);
        Some(())
    }

    fn push(&mut self, a: Vec2, b: Vec2, work: &mut cadcraft_render::WorkBudget) -> Option<()> {
        if self.current.last() != Some(&a) {
            self.end_piece();
            self.point(a, work)?;
        }
        self.point(b, work)
    }

    /// The point the current polyline ends at.
    fn last(&self) -> Option<Vec2> {
        self.current.last().copied()
    }

    fn end_piece(&mut self) {
        if self.current.len() >= 2 {
            self.out.push(std::mem::take(&mut self.current));
        }
        self.current.clear();
    }

    /// End one area's outline. A closed outline whose walk began in the middle of a kept run
    /// has that run in two polylines: the last one ends where the first one starts, so join
    /// them into one.
    fn end_outline(&mut self, work: &mut cadcraft_render::WorkBudget) -> Option<()> {
        self.end_piece();
        let start = self.outline_start;
        if self.out.len() >= start.saturating_add(2) {
            let first_start = self.out.get(start).and_then(|line| line.first()).copied();
            let last_end = self.out.last().and_then(|line| line.last()).copied();
            if first_start.is_some() && first_start == last_end {
                let first = self.out.remove(start);
                if !work.spend(first.len()) {
                    return None;
                }
                if let Some(last) = self.out.last_mut() {
                    last.extend(first.into_iter().skip(1));
                }
            }
        }
        self.outline_start = self.out.len();
        Some(())
    }
}

/// How close two outlines must run to count as one line, and how far a point may be from an
/// outline and still count as on it, for a picture whose painted area lies in `b`. It follows the
/// picture's size and how far it is from the origin: a coordinate near 1e9 cannot resolve what
/// one near zero can, so a fixed tolerance would only work near the origin.
fn boundary_tolerance(b: &Bounds2) -> f64 {
    let size = b.width().max(b.height());
    let reach = b.min.x.abs().max(b.min.y.abs()).max(b.max.x.abs()).max(b.max.y.abs());
    (size * 1e-9).max(reach * 1e-13)
}

/// `p` along the line through `a` in direction `d` (of length `len`): its parameter on the
/// segment (0 at `a`, 1 at its end) and its distance from the line.
fn along(a: Vec2, d: Vec2, len: f64, p: Vec2) -> (f64, f64) {
    let r = p - a;
    (r.dot(d) / (len * len), (r.cross(d) / len).abs())
}

/// The boundary of the intersection of `areas`, charged against `budget`: every part of an
/// area's outline that has painted pixels (a point inside every area) on exactly one side.
/// `None` when a limit refuses the work, with no partial boundary.
///
/// * Outlines that run together (within `eps`) give their shared part once, from the earlier
///   area; parts that only touch, and areas that do not meet, give nothing.
/// * An outline that does not come near the frame all the areas share cuts nothing. One point
///   test tells whether the frame is inside that area (the area is then left out) or outside it
///   (nothing is painted). That is not a clip call, so clips that do not cut a picture cannot
///   use up [`MAX_CLIP_OPS`].
/// * Each other clip area is one clip call. Its segments near the frame are tested against the
///   earlier areas' segments there, both ways, and that pair count is charged before the tests
///   run. Point tests, split lists, sorting and every kept point are charged before they run or
///   are stored, from the walk's one remaining clip allowance.
fn painted_boundary(areas: &[Area<'_>], eps: f64, budget: &mut Budget) -> Option<Vec<Vec<Vec2>>> {
    let initial = budget.clip_work;
    // The area walk is renderer work like a clip call: it may spend only what the walk has left.
    let limit = budget.render_limit();
    let cap = MAX_LEAF_VERTICES.saturating_sub(budget.vertices);
    let mut work = cadcraft_render::WorkBudget::new(limit, cap);
    let result = boundary_within(areas, eps, &mut budget.clip_ops, cap, &mut work);
    // WorkBudget records a refused charge too. Clamp it to the allowance: the refused step did
    // no work, and the caller stops instead of using a partial boundary.
    if !budget.settle_clip(initial, limit, &work, 0) {
        return None;
    }
    result
}

/// An area that cuts the picture, with the segments of its outline near the shared frame.
type Active<'a> = (Area<'a>, Vec<(Vec2, Vec2)>);

fn boundary_within(areas: &[Area<'_>], eps: f64, clip_ops: &mut usize, cap: usize, work: &mut cadcraft_render::WorkBudget) -> Option<Vec<Vec<Vec2>>> {
    if !(eps.is_finite() && eps > 0.0) {
        return Some(Vec::new());
    }
    let mut eps = eps;
    let mut retried = false;
    let frame = loop {
        match shared_frame(areas, eps, work)? {
            Frame::Nothing => return Some(Vec::new()),
            Frame::Painted(f) => break f,
            // A positive intersection thinner than the pairing tolerance is not evidence of an
            // empty one: the outlines cannot be paired at this tolerance, so the walk retries
            // finer. Below what the coordinates can resolve the answer stays unresolved and the
            // scan stops, keeping the lock's interior closed, rather than claiming no paint.
            Frame::Thin(f) => {
                if retried {
                    return None;
                }
                retried = true;
                let finer = f.width().min(f.height()) / 4.0;
                if !(finer.is_finite() && finer > 0.0) || finer < boundary_resolution(areas) {
                    return None;
                }
                eps = finer;
            }
        }
    };
    let Some(active) = active_areas(areas, &frame, eps, cap, work)? else { return Some(Vec::new()) };
    reserve_cuts(&active, clip_ops, work)?;
    let mut pieces = Pieces::new(cap);
    // One area left: every other one contains the frame, so this outline is the boundary.
    if let [(only, _)] = active.as_slice() {
        only.whole(&mut pieces, work)?;
        return Some(pieces.out);
    }
    let clearance = frame.width().min(frame.height()) / 4.0;
    for (n, (own, segments)) in active.iter().enumerate() {
        for &(a, b) in segments {
            if !work.spend(1) {
                return None;
            }
            let d = b - a;
            let len = d.len();
            if !(len.is_finite() && len > eps) {
                // Too short to have a side of its own: it follows the piece before it.
                if pieces.last() == Some(a) {
                    pieces.push(a, b, work)?;
                }
                continue;
            }
            let (cuts, shared) = segment_cuts(&active, n, (a, d, len), eps, work)?;
            let normal = d.perp() * ((4.0 * eps).min(clearance) / len);
            let (mut from, mut start) = (0.0, a);
            for t in cuts.into_iter().chain(std::iter::once(1.0)) {
                let end = if t >= 1.0 { b } else { a + d * t };
                let middle = (from + t) / 2.0;
                if !work.spend(shared.len().saturating_add(1)) {
                    return None;
                }
                // A run an earlier outline shares is already in the result, from that outline.
                let repeated = shared.iter().any(|(lo, hi)| middle > *lo && middle < *hi);
                if !repeated && bounds_paint(&active, n, own, a + d * middle, normal, work)? {
                    pieces.push(start, end, work)?;
                }
                (from, start) = (t, end);
            }
        }
        pieces.end_outline(work)?;
    }
    Some(pieces.out)
}

/// What [`shared_frame`] found.
enum Frame {
    /// The box every area's bounds share, wider and taller than the pairing tolerance.
    Painted(Bounds2),
    /// The shared bounds have no positive width or height: the areas only touch or do not meet, so
    /// no point can be painted. This is proved from the areas' own bounds, not from a tolerance.
    Nothing,
    /// The shared bounds are positive but thinner than the pairing tolerance: the outlines cannot
    /// be paired at it. Never read as "nothing painted".
    Thin(Bounds2),
}

/// The frame every area's bounds share: nothing is painted outside it. The outer `None` is a
/// refused charge.
fn shared_frame(areas: &[Area<'_>], eps: f64, work: &mut cadcraft_render::WorkBudget) -> Option<Frame> {
    let mut frame: Option<Bounds2> = None;
    for area in areas {
        if !work.spend(area.points().saturating_add(1)) {
            return None;
        }
        let b = area.bounds();
        frame = Some(match frame {
            None => b,
            Some(f) => Bounds2 { min: f.min.max(b.min), max: f.max.min(b.max) },
        });
    }
    let f = frame?;
    let (w, h) = (f.width(), f.height());
    if !(w.is_finite() && h.is_finite()) {
        return Some(Frame::Thin(f));
    }
    if w <= 0.0 || h <= 0.0 {
        return Some(Frame::Nothing);
    }
    if w <= eps || h <= eps { Some(Frame::Thin(f)) } else { Some(Frame::Painted(f)) }
}

/// The finest tolerance that still separates two coordinates of `areas`: a few units in the last
/// place of their furthest coordinate. A retry below it cannot build a boundary that follows the
/// areas, so the walk stops and reports an incomplete scan instead.
fn boundary_resolution(areas: &[Area<'_>]) -> f64 {
    let mut reach = 0.0f64;
    for area in areas {
        let b = area.bounds();
        for v in [b.min.x, b.min.y, b.max.x, b.max.y] {
            reach = reach.max(v.abs());
        }
    }
    reach * f64::EPSILON * 8.0
}

/// The areas whose outline comes near `frame`, each with those outline segments. Only they can
/// bound painted pixels; the margin keeps every probe point inside the box the segments were
/// collected in. An area with no segment there has the frame wholly inside it (it is left out) or
/// wholly outside it (nothing is painted: the inner `None`). The outer `None` is a refused charge.
fn active_areas<'a>(
    areas: &[Area<'a>],
    frame: &Bounds2,
    eps: f64,
    cap: usize,
    work: &mut cadcraft_render::WorkBudget,
) -> Option<Option<Vec<Active<'a>>>> {
    let near = frame.expand(8.0 * eps);
    let mut active = Vec::new();
    let mut retained = 0usize;
    for original in areas {
        let mut segments = segments_near(original, &near, work)?;
        let mut area = original.clone();
        // A raw mask with no segment near the shared frame has constant parity there. Keep
        // that cheap proof for surrounding clips. A cutting mask must supply actual painted
        // sides: a stored spur or repeated ring is not an area boundary.
        if !segments.is_empty()
            && let Outline::Ring(raw) = &area.outline
        {
            let boundary = cadcraft_render::image_clip_boundary(raw, work)?;
            if boundary.is_empty() {
                return Some(None);
            }
            let next = retained.checked_add(boundary.len())?;
            if next > cap || !work.spend(boundary.len()) {
                return None;
            }
            retained = next;
            area.outline = Outline::Ring(boundary.into());
            segments = segments_near(&area, &near, work)?;
        }
        if !segments.is_empty() {
            active.push((area, segments));
        } else if !area.contains(frame.center(), work)? {
            return Some(None);
        }
    }
    Some(Some(active))
}

/// Gather the outline pieces that can touch the shared frame, charging the scan before it runs.
fn segments_near(area: &Area<'_>, near: &Bounds2, work: &mut cadcraft_render::WorkBudget) -> Option<Vec<(Vec2, Vec2)>> {
    if !work.spend(area.points().saturating_add(1)) {
        return None;
    }
    let mut segments = Vec::new();
    area.each_segment(&mut |a, b| {
        if !Bounds2::from_points([a, b]).intersects(near) {
            return;
        }
        let inside = (near.contains(a), near.contains(b));
        if inside == (true, true) {
            segments.push((a, b));
        } else if let Some((p, q)) = cadcraft_render::clip::clip_segment(a, b, near) {
            segments.push((if inside.0 { a } else { p }, if inside.1 { b } else { q }));
        }
    });
    Some(segments)
}

/// Count each clip that cuts the picture as one clip call, and charge the tests between its
/// segments and the earlier areas' segments, both ways, before any of them runs.
fn reserve_cuts(active: &[Active<'_>], clip_ops: &mut usize, work: &mut cadcraft_render::WorkBudget) -> Option<()> {
    let mut earlier = 0usize;
    for (n, (area, segments)) in active.iter().enumerate() {
        if area.clip {
            if *clip_ops >= MAX_CLIP_OPS {
                return None;
            }
            *clip_ops += 1;
        }
        if n > 0 && !work.spend(earlier.saturating_mul(segments.len()).saturating_mul(2).saturating_add(earlier)) {
            return None;
        }
        earlier = earlier.saturating_add(segments.len());
    }
    Some(())
}

/// How another outline's segment meets the one being cut.
enum Meeting {
    Apart,
    /// It crosses or touches at this parameter.
    At(f64),
    /// It runs along the segment between these parameters.
    Along(f64, f64),
}

/// How the segment `p`-`q` meets the segment from `a` along `d` (of length `len`).
fn meeting((a, d, len): (Vec2, Vec2, f64), p: Vec2, q: Vec2, eps: f64) -> Meeting {
    let ((tp, dp), (tq, dq)) = (along(a, d, len, p), along(a, d, len, q));
    let e = q - p;
    let other_len = e.len();
    // The other segment runs along this one: its ends are on this line, or (for a short piece
    // beside a long one) this segment's ends are on its line.
    let together = (dp <= eps && dq <= eps)
        || (other_len.is_finite() && other_len > eps && along(p, e, other_len, a).1 <= eps && along(p, e, other_len, a + d).1 <= eps);
    if together {
        return Meeting::Along(tp.min(tq).max(0.0), tp.max(tq).min(1.0));
    }
    if dp <= eps {
        return Meeting::At(tp);
    }
    if dq <= eps {
        return Meeting::At(tq);
    }
    let den = d.cross(e);
    if den == 0.0 {
        return Meeting::Apart;
    }
    let u = (p - a).cross(d) / den;
    if (0.0..=1.0).contains(&u) { Meeting::At((p - a).cross(e) / den) } else { Meeting::Apart }
}

/// Where the other active outlines cross or touch one segment of area `n` (sorted parameters
/// strictly inside it), and the runs an earlier outline shares with it. The pair tests were
/// charged by [`reserve_cuts`]; every stored value and the sort are charged here first.
///
/// Where another outline runs along the segment, [`bounds_paint`] asks area `n` which side of
/// its own outline is painted. A self-crossing outline changes that side where it crosses
/// itself, so such a segment is also cut where its own outline meets it. Only these segments
/// pay for that pass.
fn segment_cuts(
    active: &[Active<'_>],
    n: usize,
    segment: (Vec2, Vec2, f64),
    eps: f64,
    work: &mut cadcraft_render::WorkBudget,
) -> Option<(Vec<f64>, Vec<(f64, f64)>)> {
    let (a, d, len) = segment;
    let tol = eps / len;
    let inner = |t: f64| t.is_finite() && t > tol && t < 1.0 - tol;
    let reach = Bounds2::from_points([a, a + d]).expand(eps);
    let mut cuts: Vec<f64> = Vec::new();
    let mut shared: Vec<(f64, f64)> = Vec::new();
    let mut runs_along = false;
    for (m, (_, others)) in active.iter().enumerate() {
        if m == n {
            continue;
        }
        for &(p, q) in others {
            if !Bounds2::from_points([p, q]).intersects(&reach) {
                continue;
            }
            match meeting(segment, p, q, eps) {
                Meeting::Along(lo, hi) if hi - lo > tol => {
                    if !work.spend(3) {
                        return None;
                    }
                    cuts.extend([lo, hi]);
                    runs_along = true;
                    if m < n {
                        shared.push((lo, hi));
                    }
                }
                Meeting::At(t) if inner(t) => {
                    if !work.spend(1) {
                        return None;
                    }
                    cuts.push(t);
                }
                _ => {}
            }
        }
    }
    if runs_along && let Some((_, own)) = active.get(n) {
        if !work.spend(own.len()) {
            return None;
        }
        for &(p, q) in own {
            if !Bounds2::from_points([p, q]).intersects(&reach) {
                continue;
            }
            // The segment itself and its neighbours meet it only at its ends, which are no cuts.
            if let Meeting::At(t) = meeting(segment, p, q, eps)
                && inner(t)
            {
                if !work.spend(1) {
                    return None;
                }
                cuts.push(t);
            }
        }
    }
    let sorting = cuts.len().saturating_mul((usize::BITS - cuts.len().leading_zeros()) as usize);
    if !work.spend(sorting.saturating_add(cuts.len())) {
        return None;
    }
    cuts.retain(|t| inner(*t));
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|x, y| (*x - *y).abs() <= tol);
    Some((cuts, shared))
}

/// Whether the outline of area `n` bounds painted pixels at `at`: one of the two points just
/// beside it (`at` plus and minus `normal`) is inside every area and the other is not.
fn bounds_paint(active: &[Active<'_>], n: usize, own: &Area<'_>, at: Vec2, normal: Vec2, work: &mut cadcraft_render::WorkBudget) -> Option<bool> {
    let limit = normal.len();
    let resolution = at.x.abs().max(at.y.abs()).max(limit) * f64::EPSILON * 8.0;
    let mut step = limit;
    for (_, segments) in active {
        if !work.spend(segments.len()) {
            return None;
        }
        for &(a, b) in segments {
            let gap = cadcraft_geom::Line::new(a, b).dist(at);
            if gap > resolution && gap <= step {
                step = gap * 0.5;
            }
        }
    }
    if !(step.is_finite() && step > resolution) {
        return None;
    }
    let normal = normal * (step / limit);
    let mut in_others = |p: Vec2| -> Option<bool> {
        for (m, (area, _)) in active.iter().enumerate() {
            if m != n && !area.contains(p, work)? {
                return Some(false);
            }
        }
        Some(true)
    };
    let (left, right) = (in_others(at + normal)?, in_others(at - normal)?);
    match (left, right) {
        // An outline has its own area on one side only, so that side is painted and the other
        // is not. This needs no test of the area itself, which keeps an own clip of many
        // points affordable.
        (true, true) => Some(true),
        (false, false) => Some(false),
        // Another outline runs here too. The pixels are painted only if this area is on the
        // side the others are on.
        (true, false) => own.contains(at + normal, work),
        (false, true) => own.contains(at - normal, work),
    }
}

/// Which outlines a caller needs from [`leaf_outlines`]. They differ only for a picture whose own
/// clip shares no area with its placed rectangle: nothing of it is painted there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wanted {
    /// The boundary of the painted area, which selection and window proofs use: none then.
    Painted,
    /// The outlines the lock control is reached through: the clip's own outline then, so such a
    /// picture never loses the only way to unlock it.
    Control,
}

/// The world-space edges of one image leaf, charged against `budget`: the boundary of the area
/// its pixels are painted in. `None` when the walk must stop (a clip limit), an empty vector when
/// the leaf shows no edge (nothing is painted, or a hostile transform made the placement
/// unusable).
///
/// The painted area is the intersection, by the even-odd rule, of the placed rectangle, the
/// image's own clip, every clip region in `clips` and the viewport region — what the renderer
/// paints (`Builder::image` and `push_clipped_image` add the outlines, the raster mask
/// intersects them). `clips` holds the normal XCLIPs on the path to the leaf; an inverted one
/// paints a picture whole, so the walk leaves it out ([`Walk::push_clip`]).
///
/// An own clip that shares no area with the rectangle paints nothing, yet keeps the edges it had
/// (its outline, cut by the clips), so that a locked picture never loses its only
/// control.
fn leaf_outlines(
    i: &Image,
    xf: Mat3,
    clips: &[ClipRegion],
    viewport: Option<&cadcraft_render::clip::PolyClip>,
    wanted: Wanted,
    budget: &mut Budget,
) -> Option<Vec<Vec<Vec2>>> {
    let own = read_own_clip(i, xf, budget);
    leaf_outlines_from(i, xf, clips, viewport, wanted, budget, &own)
}

fn read_own_clip(i: &Image, xf: Mat3, budget: &mut Budget) -> OwnClip {
    let initial = budget.clip_work;
    // Reading and filling the own clip is renderer work: it may spend only what the walk has
    // left, so a visit that spent the balance also refuses the clip this leaf would draw.
    let limit = budget.render_limit();
    let mut work = cadcraft_render::WorkBudget::new(limit, MAX_LEAF_VERTICES.saturating_sub(budget.vertices));
    let own = own_clip_bounded(i, xf, &mut work);
    if !budget.settle_clip(initial, limit, &work, 0) {
        return OwnClip::Unresolved;
    }
    own
}

fn leaf_outlines_from(
    i: &Image,
    xf: Mat3,
    clips: &[ClipRegion],
    viewport: Option<&cadcraft_render::clip::PolyClip>,
    wanted: Wanted,
    budget: &mut Budget,
    own_clip: &OwnClip,
) -> Option<Vec<Vec<Vec2>>> {
    let map = |poly: Vec<Vec2>| -> Vec<Vec2> { poly.iter().map(|q| xf.apply(*q)).collect() };
    let finite = |poly: &[Vec2]| poly.iter().all(|q| q.is_finite());
    // A placed rectangle with no area (zero pixel dimensions, parallel basis vectors, or a
    // singular container transform) paints nothing, whatever own clip it carries.
    let quad_raw = map(placement_quad(i));
    let quad_area = cadcraft_geom::shoelace(&quad_raw);
    let quad_painted = finite(&quad_raw) && quad_area.is_finite() && quad_area != 0.0;
    let quad = closed(quad_raw);
    let own: Option<Vec<Vec2>> = match own_clip {
        OwnClip::Whole => None,
        // The renderer paints nothing under this clip; no edge, no interior.
        OwnClip::Nothing => return Some(Vec::new()),
        // The lock cannot follow this outline within its work limit: the scan is incomplete and
        // the interior stays closed, with no edge list invented from a sample.
        OwnClip::Unresolved => return None,
        OwnClip::Outline(own) => {
            if !budget.charge_clip(own.len()) || !budget.spend(own.len()) {
                return None;
            }
            Some(own.clone())
        }
    };
    if !quad_painted {
        return match wanted {
            Wanted::Painted => Some(Vec::new()),
            Wanted::Control => clip_edges(own.into_iter().collect(), clips, viewport, budget),
        };
    }
    let eps = boundary_tolerance(&Bounds2::from_points(quad.iter().copied()));
    // The picture's own part of the painted area: the rectangle, cut by its own clip.
    let base = match &own {
        None if finite(&quad) => Some(vec![quad.clone()]),
        None => return Some(Vec::new()),
        Some(own) if !finite(own) => return Some(Vec::new()),
        Some(_) if !finite(&quad) => None,
        Some(own) => {
            // The usual clip lies inside the rectangle and is the boundary as it is: one pass
            // over its points, charged first, instead of the general cut.
            let scan = own.len().saturating_mul(4);
            if !budget.charge_clip(scan) || !budget.spend(scan) {
                return None;
            }
            if own.iter().all(|p| in_convex(&quad, *p, eps)) {
                if !budget.spend(own.len()) {
                    return None;
                }
                Some(vec![own.clone()])
            } else {
                let both = [
                    Area { outline: Outline::Lines(std::slice::from_ref(own)), rings: &[own.as_slice()], region: None, clip: false },
                    Area { outline: Outline::Lines(std::slice::from_ref(&quad)), rings: &[quad.as_slice()], region: None, clip: false },
                ];
                Some(painted_boundary(&both, eps, budget)?).filter(|shared| !shared.is_empty())
            }
        }
    };
    let Some(base) = base else {
        // The own clip and the rectangle share no area, so nothing is painted. Only the lock
        // control keeps the clip's outline.
        return match wanted {
            Wanted::Painted => Some(Vec::new()),
            Wanted::Control => clip_edges(own.into_iter().collect(), clips, viewport, budget),
        };
    };
    let cutting = clips.iter().filter(|c| !c.inverted).map(|c| &c.region).chain(viewport);
    if cutting.clone().next().is_none() {
        return Some(base);
    }
    let rings: Vec<&[Vec2]> = own.iter().map(Vec::as_slice).chain(std::iter::once(quad.as_slice())).collect();
    let mut areas = vec![Area { outline: Outline::Lines(&base), rings: &rings, region: None, clip: false }];
    areas.extend(cutting.map(Area::region));
    painted_boundary(&areas, eps, budget)
}

/// One picture's painted area in world coordinates: the placed rectangle, the picture's own clip,
/// and every normal XCLIP region on the path — the same areas [`leaf_outlines`] paints, but kept
/// as predicates so the window hole rule never rebuilds parity from boundary pieces.
pub(crate) struct PaintedPicture<'a> {
    image: &'a Image,
    xf: Mat3,
    clips: &'a [ClipRegion],
    own: &'a OwnClip,
}

impl PaintedPicture<'_> {
    fn covers(&self, p: Vec2, work: &mut cadcraft_render::WorkBudget) -> Option<bool> {
        if !work.spend(4) {
            return None;
        }
        let quad: Vec<Vec2> = placement_quad(self.image).into_iter().map(|q| self.xf.apply(q)).collect();
        if !cadcraft_geom::point_in_polygon(&quad, p) {
            return Some(false);
        }
        match self.own {
            OwnClip::Whole => {}
            OwnClip::Nothing => return Some(false),
            OwnClip::Unresolved => return None,
            OwnClip::Outline(outline) => {
                if !work.spend(outline.len()) {
                    return None;
                }
                if !cadcraft_geom::point_in_polygon(outline, p) {
                    return Some(false);
                }
            }
        }
        for clip in self.clips.iter().filter(|c| !c.inverted) {
            if !clip.region.contains_bounded(p, work)? {
                return Some(false);
            }
        }
        Some(true)
    }

    /// The closed outlines whose union holds the painted area's boundary: the placed rectangle, the
    /// picture's own clip and every normal XCLIP region on the path. The window hole rule cuts a
    /// window edge at all their segments, so no piece of it can change its side of the paint or of
    /// the window without a cut; a segment that is not painted boundary is a harmless extra cut
    ///.
    pub(crate) fn boundary_rings(&self) -> Vec<Vec<Vec2>> {
        let mut rings: Vec<Vec<Vec2>> = vec![placement_quad(self.image).into_iter().map(|q| self.xf.apply(q)).collect()];
        match self.own {
            OwnClip::Whole => {}
            // Nothing is painted, so no window edge can change its side of the paint here.
            OwnClip::Nothing => return Vec::new(),
            // The walk that calls this cannot follow the clip either, so no ring is offered.
            OwnClip::Unresolved => return Vec::new(),
            OwnClip::Outline(own) => rings.push(own.clone()),
        }
        for clip in self.clips {
            if clip.inverted {
                continue;
            }
            rings.push(clip.region.polygon().to_vec());
        }
        rings
    }

    /// Whether `p` is strictly inside the painted area. `Some(false)` also covers a point on a
    /// rectangle, own-clip or XCLIP boundary, and a point in a part a clip cut away. `None` when
    /// the shared allowance is spent.
    pub(crate) fn strictly_contains(&self, p: Vec2, work: &mut usize, limit: usize) -> Option<bool> {
        if !p.is_finite() {
            return Some(false);
        }
        let quad: Vec<Vec2> = placement_quad(self.image).into_iter().map(|q| self.xf.apply(q)).collect();
        if !picture_strictly_inside(&closed(quad), p, work, limit)? {
            return Some(false);
        }
        match self.own {
            OwnClip::Whole => {}
            OwnClip::Nothing => return Some(false),
            // Undecided is never "inside": the caller refuses rather than claim a hole.
            OwnClip::Unresolved => return None,
            OwnClip::Outline(own) => {
                if !picture_strictly_inside(own, p, work, limit)? {
                    return Some(false);
                }
            }
        }
        for clip in self.clips {
            let outline = clip.region.polygon();
            *work = work.saturating_add(outline.len().saturating_add(1));
            if *work > limit {
                return None;
            }
            if !clip.region.contains(p) {
                return Some(false);
            }
            for i in 0..outline.len() {
                let (Some(a), Some(b)) = (outline.get(i), outline.get((i + 1) % outline.len())) else { return None };
                *work = work.saturating_add(1);
                if *work > limit {
                    return None;
                }
                let ab = *b - *a;
                let len2 = ab.x * ab.x + ab.y * ab.y;
                if len2.is_finite() && len2 > 0.0 {
                    let t = ((p - *a).dot(ab)) / len2;
                    if (0.0..=1.0).contains(&t) && (*a + ab * t).dist(p) <= 1e-9 {
                        return Some(false);
                    }
                }
            }
        }
        Some(true)
    }
}

/// Whether `p` is strictly inside the closed `ring`, charged to the shared allowance.
fn picture_strictly_inside(ring: &[Vec2], p: Vec2, work: &mut usize, limit: usize) -> Option<bool> {
    if ring.len() < 3 || !p.is_finite() {
        return Some(false);
    }
    *work = work.saturating_add(ring.len());
    if *work > limit {
        return None;
    }
    if !cadcraft_geom::point_in_polygon(ring, p) {
        return Some(false);
    }
    for i in 0..ring.len() {
        let (Some(a), Some(b)) = (ring.get(i), ring.get((i + 1) % ring.len())) else { return None };
        *work = work.saturating_add(1);
        if *work > limit {
            return None;
        }
        let ab = *b - *a;
        let len2 = ab.x * ab.x + ab.y * ab.y;
        if len2.is_finite() && len2 > 0.0 {
            let t = ((p - *a).dot(ab)) / len2;
            if (0.0..=1.0).contains(&t) && (*a + ab * t).dist(p) <= 1e-9 {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// Whether `p` is inside the closed convex outline `ring`, or within `eps` of its edge: on the
/// same side of every edge. The placed rectangle of a picture is convex under any transform.
fn in_convex(ring: &[Vec2], p: Vec2, eps: f64) -> bool {
    if !p.is_finite() || ring.len() < 4 {
        return false;
    }
    let area = cadcraft_geom::shoelace(ring);
    if !area.is_finite() || area == 0.0 {
        return false;
    }
    let turn = area.signum();
    ring.windows(2).all(|w| {
        let (Some(a), Some(b)) = (w.first(), w.get(1)) else { return false };
        let d = *b - *a;
        let len = d.len();
        len.is_finite() && len > 0.0 && turn * d.cross(p - *a) >= -eps * len
    })
}

/// The world-space, clipped edges of `e`'s image leaves, and whether that list is the whole one:
/// the walk finished, or a [`Budget`] limit stopped it before it covered the block graph or the
/// edges it shows. A caller that must prove a whole reference sits inside a window needs the flag:
/// a partial list cannot prove it, and the visible edges it did find stay useful as direct targets.
pub struct EdgeScan {
    pub edges: Vec<(Option<String>, Handle, Vec<Vec<Vec2>>)>,
    pub complete: bool,
    /// A supplied window proof refused a picture's painted area (a window edge passes through the
    /// paint with painted area on its outside side), so the whole-window proof is refused even when
    /// the boundary walk did not finish.
    pub window_refused: bool,
}

/// The world edges of every image leaf `e` shows, with the block definition that directly holds
/// each leaf (`None` for an image in the drawing's own store). The edges pass through each
/// rendered container's placement — a reference's transform and array copies, a multileader's
/// block content, a dimension's group 12 translation — bounded by [`MAX_BLOCK_DEPTH`] and the
/// [`Budget`], so a hostile definition cannot recurse, repeat itself or branch without bound.
/// `view` is the view the drawing is seen through ([`crate::PickView`]), so a
/// top-level annotative reference's edges are where it draws them.
pub fn leaf_edges<'a>(d: &Drawing, e: &Entity, xf: Mat3, view: impl Into<PickView<'a>>) -> Vec<(Option<String>, Handle, Vec<Vec<Vec2>>)> {
    leaf_edge_scan(d, e, xf, view).edges
}

/// [`leaf_edges`] with the completeness of its scan: every leaf outline it could return, and
/// whether a limit stopped the walk before it covered them all. A whole-object window proof must
/// refuse an incomplete list — an omitted leaf can sit outside the window — while a direct edge or
/// crossing target can still use the visible edges that were found.
pub fn leaf_edge_scan<'a>(d: &Drawing, e: &Entity, xf: Mat3, view: impl Into<PickView<'a>>) -> EdgeScan {
    let facts = facts(d);
    leaf_edge_scan_with(d, e, xf, view.into(), &facts)
}

/// [`leaf_edge_scan`] with the facts already measured once by the caller.
pub(crate) fn leaf_edge_scan_with(d: &Drawing, e: &Entity, xf: Mat3, view: PickView<'_>, facts: &Arc<PictureFacts>) -> EdgeScan {
    leaf_edge_scan_impl(d, e, xf, view, facts, EdgeKind::Control, None)
}

/// [`leaf_edge_scan_with`] drawing on one view-wide allowance with its query's other stages:
/// every visit, array cell, clip reservation and annotation copy is charged to `remaining`
/// **before** it runs, and the scan leaves the rest of it there. A scan the allowance stopped is
/// incomplete, whether or not it emitted a point.
pub(crate) fn leaf_edge_scan_within(
    d: &Drawing,
    e: &Entity,
    xf: Mat3,
    view: PickView<'_>,
    facts: &Arc<PictureFacts>,
    remaining: &mut usize,
) -> EdgeScan {
    leaf_edge_scan_impl(d, e, xf, view, facts, EdgeKind::Control, Some(remaining))
}

/// [`leaf_edge_scan_with`] with the painted boundaries only, for a window proof: a picture whose
/// own clip shares no area with it paints nothing a window must hold. Every visit, array cell, clip
/// reservation and annotation copy is charged to `remaining` **before** it runs, and the scan
/// leaves the rest of it there.
pub(crate) fn painted_edge_scan_within(
    d: &Drawing,
    e: &Entity,
    xf: Mat3,
    view: PickView<'_>,
    facts: &Arc<PictureFacts>,
    remaining: &mut usize,
) -> EdgeScan {
    leaf_edge_scan_impl(d, e, xf, view, facts, EdgeKind::Painted, Some(remaining))
}

/// [`painted_edge_scan_within`] that also runs the window hole rule on each picture's painted
/// area. The painted test uses the same walk, so a picture the edge cap omits is not silently
/// tested either; a refusal stops the walk and is reported in [`EdgeScan::window_refused`].
pub(crate) fn leaf_edge_scan_with_painted_within(
    d: &Drawing,
    e: &Entity,
    xf: Mat3,
    view: PickView<'_>,
    facts: &Arc<PictureFacts>,
    painted: &mut dyn FnMut(&PaintedPicture<'_>) -> bool,
    remaining: &mut usize,
) -> EdgeScan {
    leaf_edge_scan_impl(d, e, xf, view, facts, EdgeKind::PaintedWith(painted), Some(remaining))
}

/// What an edge scan returns, and the window rule a painted one may also run.
enum EdgeKind<'p> {
    /// Every visible control edge.
    Control,
    /// The painted boundaries only.
    Painted,
    /// The painted boundaries, with the window hole rule run on each picture's paint.
    PaintedWith(&'p mut dyn FnMut(&PaintedPicture<'_>) -> bool),
}

fn leaf_edge_scan_impl(
    d: &Drawing,
    e: &Entity,
    xf: Mat3,
    view: PickView<'_>,
    facts: &Arc<PictureFacts>,
    mut kind: EdgeKind<'_>,
    remaining: Option<&mut usize>,
) -> EdgeScan {
    let mut out = Vec::new();
    let mut window_refused = false;
    let wanted = match kind {
        EdgeKind::Control => Wanted::Control,
        EdgeKind::Painted | EdgeKind::PaintedWith(_) => Wanted::Painted,
    };
    let mut walk = Walk::new(view, true, Arc::clone(facts));
    walk.budget.remaining = remaining.as_deref().copied();
    let complete = walk.collect(d, Node { e, xf, inherited: None, owner: None, block: None, depth: 0 }, &mut |leaf, owner, xf_at, clips, budget| {
        if budget.edges >= MAX_LEAF_EDGES || budget.vertices >= MAX_LEAF_VERTICES {
            return false;
        }
        let Some(i) = placement(leaf) else { return true };
        let own = read_own_clip(i, xf_at, budget);
        let Some(world) = leaf_outlines_from(i, xf_at, clips, None, wanted, budget, &own) else { return false };
        if world.is_empty() {
            return true;
        }
        if let EdgeKind::PaintedWith(test) = &mut kind {
            let picture = PaintedPicture { image: i, xf: xf_at, clips, own: &own };
            if !test(&picture) {
                window_refused = true;
                return false;
            }
        }
        let vertices: usize = world.iter().map(Vec::len).sum();
        if !budget.edge(vertices) {
            return false;
        }
        // The owning definition's name is copied into the result: charge its bytes first, so a
        // hostile name cannot make the result list grow past the query's bound.
        let Some(owner) = owner_name(owner, budget) else { return false };
        out.push((owner, leaf.handle, world));
        true
    });
    #[cfg(test)]
    WALK_CLIP_WORK.with(|c| c.set(walk.budget.clip_work));
    if let Some(left) = remaining {
        *left = walk.budget.remaining.unwrap_or(0);
    }
    EdgeScan { edges: out, complete, window_refused }
}

/// The whole placed rectangle of every picture `e` shows, with no clip applied, through every
/// placement and array copy the renderer draws. It is the sound superset a whole-window proof
/// falls back to when the painted-boundary walk stops at a limit: the clipped
/// pixels and the frame both lie inside it, so a window that holds every rectangle holds every
/// picture. A picture is included whether or not its pixels are loaded and whatever IMAGEFRAME
/// says. `emit` receives each rectangle in draw order and may stop the walk by returning false;
/// the result says whether the walk finished before a limit stopped it.
pub(crate) fn each_picture_rect(
    d: &Drawing,
    e: &Entity,
    xf: Mat3,
    view: PickView<'_>,
    facts: &Arc<PictureFacts>,
    remaining: &mut usize,
    emit: &mut dyn FnMut(&[Vec2]) -> bool,
) -> bool {
    let mut walk = Walk::new(view, false, Arc::clone(facts));
    walk.visit_cap = MAX_PROOF_VISITS;
    walk.budget.remaining = Some(*remaining);
    let complete =
        walk.collect(d, Node { e, xf, inherited: None, owner: None, block: None, depth: 0 }, &mut |leaf, _owner, xf_at, _clips, _budget| {
            let Some(i) = placement(leaf) else { return true };
            let quad: Vec<Vec2> = placement_quad(i).into_iter().map(|q| xf_at.apply(q)).collect();
            emit(&quad)
        });
    *remaining = walk.budget.remaining.unwrap_or(0);
    complete
}

/// The leaf images a bounded scan found, and whether that answer is complete: the walk finished,
/// or it already found `max` distinct ones. An incomplete scan must not be read as "exactly
/// these".
pub struct LeafScan {
    /// The distinct image leaves, each with the definition that holds it. One leaf shown by
    /// several references (every copy of one title block, every cell of an array) is listed
    /// once: it is one image with one lock, not several.
    pub leaves: Vec<(Option<String>, Handle)>,
    pub complete: bool,
}

/// The distinct leaf images `e` shows with their owning definition, stopping after `max` of
/// them: enough to tell one image from an ambiguous reference without walking (or allocating
/// for) the rest. Repeated occurrences of one leaf are one image identity, not several. The scan
/// is incomplete when a walk limit stopped it before the graph was covered.
pub fn leaf_images_bounded<'a>(d: &Drawing, e: &Entity, max: usize, view: impl Into<PickView<'a>>) -> LeafScan {
    let facts = facts(d);
    leaf_images_bounded_with(d, e, max, view.into(), &facts)
}

/// [`leaf_images_bounded`] with the facts already measured once by the caller.
pub(crate) fn leaf_images_bounded_with(d: &Drawing, e: &Entity, max: usize, view: PickView<'_>, facts: &Arc<PictureFacts>) -> LeafScan {
    let mut leaves: Vec<(Option<String>, Handle)> = Vec::new();
    if max == 0 {
        return LeafScan { leaves, complete: true };
    }
    let mut walk = Walk::new(view, false, Arc::clone(facts));
    let node = Node { e, xf: Mat3::IDENTITY, inherited: None, owner: None, block: None, depth: 0 };
    let finished = walk.collect(d, node, &mut |leaf, owner, _xf, _clips, budget| {
        if !leaves.iter().any(|(_, h)| *h == leaf.handle) {
            // The definition's name is kept once per distinct leaf; charge its bytes first.
            let Some(owner) = owner_name(owner, budget) else { return false };
            leaves.push((owner, leaf.handle));
        }
        leaves.len() < max
    });
    let complete = finished || leaves.len() >= max;
    LeafScan { leaves, complete }
}

/// The topmost image leaf whose visible edge is within `aperture` of `p` on `e`, with the block
/// that owns the leaf. The walk visits leaves topmost first, so a coincident lower leaf does not
/// win. `view` is the view the drawing is seen through, and `viewport` the model region the
/// active viewport shows; edges outside it are not controls.
pub fn edge_hit<'a>(
    d: &Drawing,
    e: &Entity,
    p: Vec2,
    aperture: f64,
    view: impl Into<PickView<'a>>,
    viewport: Option<&cadcraft_render::clip::PolyClip>,
) -> Option<(Option<String>, Handle)> {
    let facts = facts(d);
    edge_hit_with(d, e, EdgeHit { p, aperture, view: view.into(), viewport }, &facts)
}

/// [`edge_hit`] with the facts already measured once by the caller.
pub(crate) fn edge_hit_with(d: &Drawing, e: &Entity, q: EdgeHit<'_>, facts: &Arc<PictureFacts>) -> Option<(Option<String>, Handle)> {
    edge_hit_impl(d, e, q, facts, None)
}

/// [`edge_hit_with`] drawing on one view-wide allowance with its query's other stages: the walk
/// charges every visit, array cell, clip reservation and annotation copy to `remaining` **before**
/// it runs, and the scan leaves the rest of it there.
pub(crate) fn edge_hit_within(
    d: &Drawing,
    e: &Entity,
    q: EdgeHit<'_>,
    facts: &Arc<PictureFacts>,
    remaining: &mut usize,
) -> Option<(Option<String>, Handle)> {
    edge_hit_impl(d, e, q, facts, Some(remaining))
}

fn edge_hit_impl(
    d: &Drawing,
    e: &Entity,
    EdgeHit { p, aperture, view, viewport }: EdgeHit<'_>,
    facts: &Arc<PictureFacts>,
    remaining: Option<&mut usize>,
) -> Option<(Option<String>, Handle)> {
    let mut hit = None;
    let mut walk = Walk::new(view, true, Arc::clone(facts));
    walk.budget.remaining = remaining.as_deref().copied();
    walk.collect(d, Node { e, xf: Mat3::IDENTITY, inherited: None, owner: None, block: None, depth: 0 }, &mut |leaf, owner, xf_at, clips, budget| {
        if budget.edges >= MAX_LEAF_EDGES || budget.vertices >= MAX_LEAF_VERTICES {
            return false;
        }
        let Some(i) = placement(leaf) else { return true };
        let Some(world) = leaf_outlines(i, xf_at, clips, viewport, Wanted::Control, budget) else { return false };
        if world.is_empty() {
            return true;
        }
        let vertices: usize = world.iter().map(Vec::len).sum();
        if !budget.edge(vertices) {
            return false;
        }
        if world.iter().any(|poly| poly_dist(poly, p) <= aperture) {
            let Some(owner) = owner_name(owner, budget) else { return false };
            hit = Some((owner, leaf.handle));
            return false;
        }
        true
    });
    if let Some(left) = remaining {
        *left = walk.budget.remaining.unwrap_or(0);
    }
    hit
}

/// Where one deliberate image-edge query looks: the point, the pick-box radius, the view it is
/// asked through and the viewport region it must be inside (the model region the active viewport
/// shows; an edge outside it is no control).
#[derive(Clone, Copy)]
pub(crate) struct EdgeHit<'a> {
    pub(crate) p: Vec2,
    pub(crate) aperture: f64,
    pub(crate) view: PickView<'a>,
    pub(crate) viewport: Option<&'a cadcraft_render::clip::PolyClip>,
}

/// One locked image leaf as a selection route sees it: the boundary of the area its pixels are
/// painted in. An unlocked picture is not in this list: the renderer's own list supplies its
/// frame and missing-pixel lines, and its displayed pixels' outline, exactly as ordinary
/// selection hits an image.
pub struct LeafHit {
    /// The leaf IMAGE entity.
    pub handle: Handle,
    /// A locked picture's targets: the boundary of its painted area, with no triangle diagonal.
    pub edges: Vec<Vec<Vec2>>,
}

/// The locked image leaves `e` shows, each with the painted boundary a selection in `view`
/// reaches it by, and whether the walk covered them all. A locked leaf is drawn where the view
/// shows it, through the same effective layer, entity visibility and viewport freeze as the edge
/// walk; an unlocked leaf is left to the renderer's display list, so a picture that is not locked
/// gains or loses no target the drawing gives it. The flag is false when a work limit stopped the
/// walk: a partial list is not the whole reference.
pub fn leaf_hit_scan<'a>(d: &Drawing, e: &Entity, view: impl Into<PickView<'a>>) -> (Vec<LeafHit>, bool) {
    let facts = facts(d);
    leaf_hit_scan_with(d, e, view.into(), &facts)
}

/// [`leaf_hit_scan`] with the facts already measured once by the caller.
pub(crate) fn leaf_hit_scan_with(d: &Drawing, e: &Entity, view: PickView<'_>, facts: &Arc<PictureFacts>) -> (Vec<LeafHit>, bool) {
    leaf_hit_scan_impl(d, e, view, facts, None)
}

/// [`leaf_hit_scan_with`] drawing on one view-wide allowance with its query's other stages: every
/// visit, array cell, clip reservation and annotation copy is charged to `remaining` before it
/// runs, and the scan leaves the rest of it there.
pub(crate) fn leaf_hit_scan_within(
    d: &Drawing,
    e: &Entity,
    view: PickView<'_>,
    facts: &Arc<PictureFacts>,
    remaining: &mut usize,
) -> (Vec<LeafHit>, bool) {
    leaf_hit_scan_impl(d, e, view, facts, Some(remaining))
}

fn leaf_hit_scan_impl(d: &Drawing, e: &Entity, view: PickView<'_>, facts: &Arc<PictureFacts>, remaining: Option<&mut usize>) -> (Vec<LeafHit>, bool) {
    let mut out = Vec::new();
    let mut walk = Walk::new(view, true, Arc::clone(facts));
    walk.budget.remaining = remaining.as_deref().copied();
    let node = Node { e, xf: Mat3::IDENTITY, inherited: None, owner: None, block: None, depth: 0 };
    let complete = walk.collect(d, node, &mut |leaf, _owner, xf_at, clips, budget| {
        if budget.edges >= MAX_LEAF_EDGES || budget.vertices >= MAX_LEAF_VERTICES {
            return false;
        }
        let Some(i) = placement(leaf) else { return true };
        if !is_locked(leaf) {
            return true;
        }
        let Some(edges) = leaf_outlines(i, xf_at, clips, None, Wanted::Painted, budget) else { return false };
        if edges.is_empty() {
            return true;
        }
        let vertices: usize = edges.iter().map(Vec::len).sum();
        if !budget.edge(vertices) {
            return false;
        }
        out.push(LeafHit { handle: leaf.handle, edges });
        true
    });
    #[cfg(test)]
    {
        WALK_VISITS.with(|c| c.set(walk.budget.visits));
        WALK_CLIP_WORK.with(|c| c.set(walk.budget.clip_work));
    }
    if let Some(left) = remaining {
        *left = walk.budget.remaining.unwrap_or(0);
    }
    (out, complete)
}

/// One selection probe's exact-image work: the single allowance it spends on the references whose
/// displayed extent the index could not measure, and the painted hit scans it already paid for.
/// Every route of one probe — the point pick, its cycling list, a window, a crossing window, a
/// fence, a window polygon and the deliberate image-edge query — makes one of these and hands it
/// to each candidate, so a drawing with many unmeasured references cannot restart a full
/// per-reference allowance for each of them. The answers are memoized by handle because the gate,
/// the width filter, the exact hit test and the text scan all ask the same question about the same
/// reference; it is paid for once.
#[derive(Default)]
pub struct ProbeWork {
    /// The shared allowance left, in the same work units as [`MAX_EXACT_PROBE_WORK`].
    remaining: std::cell::Cell<usize>,
    /// Painted hit scans already paid for, by handle: the leaves a top-level object shows and
    /// whether the walk covered them all.
    hits: std::cell::RefCell<std::collections::HashMap<u64, Arc<(Vec<LeafHit>, bool)>>>,
}

impl ProbeWork {
    /// A probe that may spend the whole [`MAX_EXACT_PROBE_WORK`].
    pub fn new() -> Self {
        ProbeWork { remaining: std::cell::Cell::new(MAX_EXACT_PROBE_WORK), ..Default::default() }
    }

    /// The work this probe has left: a work counter for the tests, not a clock.
    #[cfg(test)]
    pub(crate) fn remaining(&self) -> usize {
        self.remaining.get()
    }

    /// Run `f` on the probe's remaining allowance. The stage charges what it does before doing it
    /// and leaves the rest in the counter, so one probe's stages share one number.
    pub(crate) fn with_remaining<T>(&self, f: impl FnOnce(&mut usize) -> T) -> T {
        let mut left = self.remaining.get();
        let out = f(&mut left);
        self.remaining.set(left);
        out
    }

    /// The painted hit scan of `e`, measured at most once per probe for one handle.
    pub(crate) fn hits(&self, d: &Drawing, e: &Entity, view: PickView<'_>, facts: &Arc<PictureFacts>) -> Arc<(Vec<LeafHit>, bool)> {
        if let Some(found) = self.hits.borrow().get(&e.handle.0) {
            return Arc::clone(found);
        }
        let (leaves, complete) = self.with_remaining(|left| leaf_hit_scan_impl(d, e, view, facts, Some(left)));
        #[cfg(test)]
        if WALK_CLIP_WORK.with(std::cell::Cell::get) > 0 {
            PROBE_SCANS.with(|c| c.set(c.get().saturating_add(1)));
        }
        let answer = Arc::new((leaves, complete));
        self.hits.borrow_mut().insert(e.handle.0, Arc::clone(&answer));
        answer
    }

    /// Whether this view draws a locked picture through `e`
    /// ([`draws_locked_in_view_within`]), charged to the probe's one allowance. A scan the allowance
    /// stopped answers `true`, exactly as the fixed caps do: a spent scan is not proof that the
    /// view paints no locked picture.
    pub(crate) fn gate(&self, d: &Drawing, e: &Entity, view: PickView<'_>, facts: &Arc<PictureFacts>) -> bool {
        if !may_hold_locked_picture_with(facts, e) {
            return false;
        }
        let (leaves, complete) = &*self.hits(d, e, view, facts);
        !leaves.is_empty() || !complete
    }
}
/// Whether `e` draws block content the renderer expands, and so can show an image leaf: a block
/// reference (`render::blocks::insert`), a multileader's block content (`draw_mleader`) or a
/// dimension's `*D` block (`draw_dimension`). This is the one rule the image
/// walk, the edge target, the selection fallback, the menu action and the hidden-bound guard use —
/// the renderer's own [`cadcraft_render::BlockContent`] — so every route agrees on what a
/// container is.
pub fn is_image_container(e: &Entity) -> bool {
    cadcraft_render::BlockContent::of(&e.kind).is_some() || !saved_graphics(e).is_empty()
}

/// The owning definition's name a result keeps, copied after its bytes are charged. `None` when
/// the budget cannot cover the copy; the caller then stops without reporting the entry.
fn owner_name(owner: Option<&str>, budget: &mut Budget) -> Option<Option<String>> {
    match owner {
        Some(name) => budget.name(name.len()).then(|| Some(name.to_string())),
        None => Some(None),
    }
}

/// Whether a drawn locked image leaf of `e` makes `e`'s own bounding box an ineligible pick
/// target.
///
/// This is the one eligibility rule every selection route uses — a point with its aperture, a
/// window or crossing box, a fence's extent and a polygon's extent — so an image-only
/// parent-bounds hit cannot come back through a route that forgot the point-only test. `true`
/// means the container's box is not eligible:
///
/// * a locked leaf is drawn where the view shows it, through the same effective layer, entity
///   visibility and viewport freeze as the edge walk; or
/// * the walk stopped at a limit before that could be ruled out. A spent scan is not proof that
///   no protected image is there, so it removes the unsafe fallback. This is conservative only
///   for a container the walk could not cover (thousands of entities); its real geometry, its
///   eligible attributes and its images' visible edges are hit directly and stay reachable.
///
/// The probe does not decide this, so it is accepted and ignored: a container's box is the box of
/// its *content*, and an image placed inside it puts the box's own edges (and its whole interior)
/// around pixels no drafter can reach. Testing whether the probe overlaps the image's placed quadrilateral let the axis-aligned
/// box of a rotated image survive outside the quadrilateral, and let the box's far side come back
/// for a probe nowhere near the image. Only a *locked* leaf withdraws the box: an ordinary block,
/// an unlocked image and a hidden or viewport-frozen leaf keep the usual bounds behaviour, and a
/// container with no drawn locked image keeps it too. An entity with no rendered block content is
/// never blocked.
pub fn bounds_blocked<'a>(d: &Drawing, e: &Entity, probe: &Bounds2, view: impl Into<PickView<'a>>) -> bool {
    let facts = facts(d);
    bounds_blocked_with(d, e, probe, view.into(), &facts)
}

/// [`bounds_blocked`] with the facts already measured once by the caller. Every selection
/// route resolves the facts once per query and passes them here, so no candidate consults the
/// cache again.
pub(crate) fn bounds_blocked_with(d: &Drawing, e: &Entity, _probe: &Bounds2, view: PickView<'_>, facts: &Arc<PictureFacts>) -> bool {
    if !is_image_container(e) {
        return false;
    }
    // A reference whose content cannot reach a locked picture keeps the ordinary answer, whatever
    // a work limit would say about a scan that never needed to run. The definition graph answers
    // that once per change of the data, not per pointer probe.
    if !may_hold_locked_picture_with(facts, e) {
        #[cfg(test)]
        WALK_VISITS.with(|c| c.set(0));
        return false;
    }
    // The same painted-edge walk that supplies the lock's targets: a picture the view does not
    // paint (hidden, on an off or frozen layer, behind an XCLIP) withdraws no box, and a scan a
    // limit stopped withdraws it rather than leaving an interior reachable.
    let (hits, complete) = leaf_hit_scan_with(d, e, view, facts);
    !hits.is_empty() || !complete
}

/// Distance from `p` to the nearest segment of a polyline.
fn poly_dist(pts: &[Vec2], p: Vec2) -> f64 {
    if pts.len() == 1 {
        return pts.first().map(|q| q.dist(p)).unwrap_or(f64::INFINITY);
    }
    pts.windows(2).filter_map(|w| Some(cadcraft_geom::Line::new(*w.first()?, *w.get(1)?).dist(p))).fold(f64::INFINITY, f64::min)
}

/// The entity in `store`, for resolving a nested image by its owning block's name.
pub fn entity_in(d: &Drawing, store: &ImageStore, h: Handle) -> Option<Arc<Entity>> {
    let entities = match store {
        ImageStore::Model => &d.model,
        ImageStore::Paper(name) => d.layouts.iter().find(|l| l.name.eq_ignore_ascii_case(name)).map(|l| &l.entities)?,
        ImageStore::Block(name) => &d.block(name)?.entities,
    };
    entities.get(h).cloned()
}

/// Set the lock on the image in `store`, through copy-on-write, and report whether it changed.
/// `None` when the store or the image is gone.
pub fn set_locked(d: &mut Drawing, store: &ImageStore, h: Handle, locked: bool) -> Option<bool> {
    let entities = match store {
        ImageStore::Model => &mut d.model,
        ImageStore::Paper(name) => {
            let key = name.clone();
            &mut d.layouts.iter_mut().find(|l| l.name.eq_ignore_ascii_case(&key))?.entities
        }
        ImageStore::Block(name) => {
            let key = if d.blocks.contains_key(name) { name.clone() } else { d.blocks.keys().find(|k| k.eq_ignore_ascii_case(name))?.clone() };
            &mut Arc::make_mut(d.blocks.get_mut(&key)?).entities
        }
    };
    let entity = entities.get(h)?;
    if !matches!(entity.kind, EntityKind::Image(_)) {
        return None;
    }
    let before = entity.common.image_position_locked();
    if before == locked {
        return Some(false);
    }
    entities.modify(h, |e| e.common.set_image_position_locked(locked));
    Some(true)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use cadcraft_doc::{Common, Insert, Space};

    fn image(insert: Vec3, u: Vec3, v: Vec3, size: Vec2) -> Image {
        Image { insert, u, v, size, ..Image::default() }
    }

    #[test]
    fn a_placement_change_is_detected_and_display_edits_are_not() {
        let a = image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0));
        let mut b = a.clone();
        assert!(same_placement_exactly(&a, &b));
        b.brightness = 90;
        b.fade = 40;
        b.clipping = true;
        b.clip = vec![Vec2::ZERO, Vec2::new(1.0, 1.0)];
        assert!(same_placement_exactly(&a, &b), "deliberate non-placement edits are not a move");
        b.insert.x = 1.0;
        assert!(!same_placement_exactly(&a, &b));
        b = a.clone();
        b.u = Vec3::new(0.0, 1.0, 0.0);
        assert!(!same_placement_exactly(&a, &b));
        b = a.clone();
        b.size.y = 3.0;
        assert!(!same_placement_exactly(&a, &b));
        b = a.clone();
        b.insert.x += 1e-12;
        assert!(!same_placement_exactly(&a, &b), "a sub-roundoff direct change is still a change");
    }

    #[test]
    fn an_unclipped_image_is_picked_on_its_placed_quadrilateral() {
        let i = image(Vec3::new(10.0, 20.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), Vec2::new(4.0, 2.0));
        let edges = edge_polylines(&i);
        assert_eq!(edges.len(), 1);
        let q = &edges[0];
        assert_eq!(q.len(), 5);
        // The renderer's top-left is insert + v * height; u is one pixel right and -v one down.
        assert!(q[0].near(Vec2::new(8.0, 20.0), 1e-9), "{q:?}");
        assert!(q[2].near(Vec2::new(10.0, 24.0), 1e-9), "{q:?}");
        assert!(q[4].near(q[0], 1e-9));
    }

    #[test]
    fn active_clipping_defines_the_edge_with_pixel_centres() {
        let i = Image {
            clipping: true,
            clip: vec![Vec2::new(-0.5, -0.5), Vec2::new(1.5, 0.5)],
            ..image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))
        };
        let edges = edge_polylines(&i);
        let q = &edges[0];
        // Pixel-centre (-0.5,-0.5) is the image's top-left corner, (0, size.y), because `insert`
        // is the lower-left corner; (1.5, 0.5) is 2 pixels right and 1 down from it: (2, 1).
        assert!(q[0].near(Vec2::new(0.0, 2.0), 1e-9), "{q:?}");
        assert!(q[2].near(Vec2::new(2.0, 1.0), 1e-9), "{q:?}");
    }

    #[test]
    fn a_malformed_clip_falls_back_to_the_whole_image() {
        let i = Image {
            clipping: true,
            clip: vec![Vec2::ZERO],
            ..image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))
        };
        let edges = edge_polylines(&i);
        let q = &edges[0];
        // The whole placement: bottom-left (0,0), right to (4,0), top-left (0,2).
        assert!(q[2].near(Vec2::new(4.0, 0.0), 1e-9), "{q:?}");
    }

    #[test]
    fn a_small_edit_at_a_large_coordinate_still_counts_and_editor_roundoff_does_not() {
        let a = image(Vec3::new(1e9, 1e9, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0), Vec2::new(4.0, 2.0));
        let mut b = a.clone();
        b.insert.x += 0.5;
        assert!(!same_placement_exactly(&a, &b), "0.5 units at x = 1e9 is a move");
        assert!(!same_placement_rounded(&a, &b), "a deliberate move is far outside roundoff");
        b = a.clone();
        b.insert.x += 1e-6;
        assert!(same_placement_rounded(&a, &b), "a mapped-and-back placement may round off at 1e9");
        assert!(!same_placement_exactly(&a, &b), "a direct write sees every difference, however small");
    }

    /// A picture whose own clip is dense enough that its boundary fill costs far more than one
    /// visit charge, as the retained renderer witness measured (240..10,252 work units for
    /// outlines of 4..516 points).
    fn dense_clipped_picture(points: usize) -> Image {
        let mut clip = vec![Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 2.0)];
        for i in 0..points {
            clip.push(Vec2::new(4.0 - 4.0 * i as f64 / points as f64, if i % 2 == 0 { 1.9 } else { 1.0 }));
        }
        clip.push(Vec2::ZERO);
        Image {
            clipping: true,
            clip,
            insert: Vec3::ZERO,
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(8.0, 4.0),
            ..Image::default()
        }
    }

    /// One reference to a block holding one dense clipped locked picture, as the retained probes
    /// build it.
    fn dense_clipped_reference(points: usize) -> (Drawing, Handle) {
        let mut d = Drawing::new_metric();
        let mut b = Block::new("DENSE_CLIP_PICTURE");
        let mut common = Common::default();
        common.set_image_position_locked(true);
        b.entities.push(Entity { handle: Handle(0x9F_0020), common, kind: EntityKind::Image(dense_clipped_picture(points)) });
        d.blocks.insert("DENSE_CLIP_PICTURE".into(), Arc::new(b));
        let h =
            d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "DENSE_CLIP_PICTURE".into(), ..Default::default() })).unwrap();
        (d, h)
    }

    /// A probe pays for one reference's painted scan once: the gate, the width filter and the exact
    /// hit test all read the same answer, so the same work is never charged twice.
    #[test]
    fn a_probe_pays_for_a_reference_once() {
        let (d, h) = dense_clipped_reference(2_000);
        let e = d.entity(h).unwrap();
        let facts = facts(&d);
        let view = PickView::drawing();
        let work = ProbeWork::new();
        let full = work.remaining();
        let first = work.hits(&d, e, view, &facts);
        let after_first = work.remaining();
        assert!(after_first < full, "the scan spent the probe's allowance");
        let again = work.hits(&d, e, view, &facts);
        assert!(Arc::ptr_eq(&first, &again), "the answer is reused");
        assert_eq!(work.remaining(), after_first, "a reused answer is not paid for twice");
        assert!(work.gate(&d, e, view, &facts), "the gate reads the same painted scan");
        assert_eq!(work.remaining(), after_first, "the gate pays nothing more");
        assert!(first.1 && !first.0.is_empty(), "the control: the scan covered the reference");
    }

    #[test]
    fn the_placed_picture_proof_spends_the_callers_allowance() {
        let (d, h) = dense_clipped_reference(2_000);
        let e = d.entity(h).unwrap();
        let facts = facts(&d);
        let view = PickView::drawing();
        let mut remaining = 2 * WORK_PER_VISIT;
        let mut seen = 0;
        let mut visit = |_: &[Vec2]| {
            seen += 1;
            true
        };
        assert!(!each_picture_rect(&d, e, Mat3::IDENTITY, view, &facts, &mut remaining, &mut visit));
        assert_eq!(remaining, 0);
        let mut remaining = 4 * WORK_PER_VISIT;
        assert!(each_picture_rect(&d, e, Mat3::IDENTITY, view, &facts, &mut remaining, &mut visit));
        assert_eq!(seen, 1, "only the funded walk visits the picture");
    }

    #[test]
    fn the_image_distance_fallback_spends_the_callers_allowance() {
        let (d, h) = dense_clipped_reference(2_000);
        let e = d.entity(h).unwrap();
        let facts = facts(&d);
        let view = PickView::drawing();
        let away = Vec2::new(100.0, 100.0);
        let mut remaining = 3 * WORK_PER_VISIT;
        assert!(ordinary_image_distance(&d, e, away, view, &facts, &mut remaining).is_none());
        assert_eq!(remaining, 0);
        let full = MAX_EXACT_PROBE_WORK;
        let mut remaining = full;
        assert_eq!(ordinary_image_distance(&d, e, away, view, &facts, &mut remaining), Some(f64::INFINITY));
        assert!(remaining < full - 3 * WORK_PER_VISIT, "the funded path pays for both the visits and the clip");
    }

    /// A visit that spends the shared allowance also refuses the clip it would have drawn, so one
    /// visit and its own clip cannot overshoot the allowance: the renderer never starts with more
    /// work than the caller has left. The counters here are the renderer's actual charges, not
    /// reservations, and the control proves the same walk measures the boundary when it can pay.
    #[test]
    fn a_visit_and_its_own_clip_cannot_overshoot_the_shared_allowance() {
        let (d, h) = dense_clipped_reference(2_000);
        let e = d.entity(h).unwrap();
        let facts = facts(&d);
        let view = PickView::drawing();
        // The reference and its one copy spend the allowance, so the leaf's own clip is refused
        // before it is read: no renderer work starts outside the allowance.
        let mut spent = 2 * WORK_PER_VISIT;
        let (hits, complete) = leaf_hit_scan_within(&d, e, view, &facts, &mut spent);
        assert!(hits.is_empty() && !complete, "the spent allowance stops the scan");
        assert_eq!(spent, 0, "the visits spent the shared allowance");
        assert_eq!(walk_clip_work(), 0, "the refused clip did no renderer work");
        // One more visit covers the leaf too, but not its 2,004-point clip: the clip's whole renderer
        // allowance is what is left, not a fresh clip cap.
        let mut tight = 3 * WORK_PER_VISIT + 64;
        let (hits, complete) = leaf_hit_scan_within(&d, e, view, &facts, &mut tight);
        assert!(hits.is_empty() && !complete, "the unaffordable clip leaves the scan incomplete");
        assert_eq!(tight, 0);
        assert!(walk_clip_work() <= 64, "the clip spends at most what the allowance left it");
        // The control: the whole allowance pays for the visits and the real boundary work.
        let mut full = MAX_EXACT_PROBE_WORK;
        let (hits, complete) = leaf_hit_scan_within(&d, e, view, &facts, &mut full);
        assert!(complete && !hits.is_empty(), "the painted boundary is measured");
        assert!(full < MAX_EXACT_PROBE_WORK, "the shared allowance paid for the work");
        assert!(walk_clip_work() > WORK_PER_VISIT, "the control charged the renderer's actual boundary work");
    }

    #[test]
    fn a_branching_block_graph_stops_at_the_budget_without_a_false_edge() {
        // C holds the image; B holds 100 references to C; A holds 100 references to B. The paths
        // are 10,000, the entities 201, so a walk without a budget allocates for every path.
        let mut d = Drawing::new_metric();
        let leaf = Handle(0x700);
        let mut common = Common::default();
        common.set_image_position_locked(true);
        let mut c = cadcraft_doc::Block::new("C");
        c.entities.push(Entity {
            handle: leaf,
            common,
            kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(1.0, 1.0))),
        });
        d.blocks.insert("C".into(), Arc::new(c));
        let mut b = cadcraft_doc::Block::new("B");
        for i in 0..100u64 {
            b.entities.push(Entity {
                handle: Handle(0x1000 + i),
                common: Common::default(),
                kind: EntityKind::Insert(cadcraft_doc::Insert { block: "C".into(), ..cadcraft_doc::Insert::default() }),
            });
        }
        d.blocks.insert("B".into(), Arc::new(b));
        let mut a = cadcraft_doc::Block::new("A");
        for i in 0..100u64 {
            a.entities.push(Entity {
                handle: Handle(0x2000 + i),
                common: Common::default(),
                kind: EntityKind::Insert(cadcraft_doc::Insert { block: "B".into(), ..cadcraft_doc::Insert::default() }),
            });
        }
        d.blocks.insert("A".into(), Arc::new(a));
        let top = d
            .add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "A".into(), ..cadcraft_doc::Insert::default() }))
            .unwrap();
        let e = d.entity(top).unwrap();
        let edges = leaf_edges(&d, e, Mat3::IDENTITY, &[]);
        assert!(edges.len() <= MAX_LEAF_EDGES, "{} outlines exceed {MAX_LEAF_EDGES}", edges.len());
        let vertices: usize = edges.iter().flat_map(|(_, _, edges)| edges).map(Vec::len).sum();
        assert!(vertices <= MAX_LEAF_VERTICES, "{vertices} points exceed {MAX_LEAF_VERTICES}");
        // Stopping is clean: every returned outline is a real placed image.
        assert!(edges.iter().all(|(_, h, edges)| *h == leaf && edges.iter().all(|p| p.len() == 5)));
        let scan = leaf_images_bounded(&d, e, 2, &[]);
        // 10,000 paths of one leaf are one image identity, not 10,000. The visit budget stops the
        // scan before it covers them all, so it is not proof of exactly one image either: a caller
        // must not read `complete` as "only this leaf exists".
        assert_eq!((scan.leaves.len(), scan.complete), (1, false), "one repeated leaf, and an incomplete scan");
    }

    /// A block of `lines` vertical lines with one picture first in draw order, and one reference.
    fn picture_block(lines: u64, locked: bool) -> (Drawing, Handle, Handle) {
        let mut d = Drawing::new_metric();
        let leaf = Handle(0x9_0000);
        let mut common = Common::default();
        common.set_image_position_locked(locked);
        let mut b = cadcraft_doc::Block::new("TW");
        b.entities.push(Entity {
            handle: leaf,
            common,
            kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))),
        });
        for i in 0..lines {
            let x = 10.0 + i as f64;
            b.entities.push(Entity::new(
                Handle(0x10_0000 + i),
                EntityKind::Line(cadcraft_doc::Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 2.0, 0.0) }),
            ));
        }
        d.blocks.insert("TW".into(), Arc::new(b));
        let h =
            d.add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "TW".into(), ..Default::default() })).unwrap();
        (d, h, leaf)
    }

    fn blocked_for(d: &Drawing, h: Handle) -> bool {
        bounds_blocked(d, d.entity(h).unwrap(), &Bounds2::new(Vec2::ZERO, Vec2::ZERO), &[])
    }

    /// The view's annotation scale lives in a stored list, and `Hidden` is an answer that already
    /// read it. The lookup is charged before that scan, so an unaffordable list is an incomplete
    /// scan rather than a free one, and the affordable lists keep their ordinary answers.
    #[test]
    fn an_annotation_scale_lookup_is_charged_before_a_hidden_answer() {
        fn walk_scales(scales: Vec<cadcraft_doc::AnnoScale>, factor: f64) -> (bool, usize, usize, usize) {
            let mut d = Drawing::new_metric();
            d.header.set_i64("ANNOALLVISIBLE", 0);
            let mut b = cadcraft_doc::Block::new("ANNO");
            b.entities.push(Entity::new(Handle(0x700), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
            d.blocks.insert("ANNO".into(), Arc::new(b));
            let h = d
                .add(
                    &Space::Model,
                    Common { anno_scales: scales, ..Common::default() },
                    EntityKind::Insert(cadcraft_doc::Insert { block: "ANNO".into(), ..Default::default() }),
                )
                .unwrap();
            let e = d.entity(h).unwrap();
            let lookup = cadcraft_doc::anno_lookup_work(e);
            let mut walk = Walk::new(PickView::in_viewport(&[], cadcraft_doc::AnnoView::Viewport(factor)), false, facts(&d));
            let complete =
                walk.collect(&d, Node { e, xf: Mat3::IDENTITY, inherited: None, owner: None, block: None, depth: 0 }, &mut |_, _, _, _, _| true);
            (complete, walk.budget.anno_work, lookup, walk.budget.visits)
        }
        // One stored 1:1 scale, viewed at 2:1 with ANNOALLVISIBLE 0: hidden, and the lookup is
        // charged before that answer. A hidden object within the allowance stays hidden.
        let (complete, charged, lookup, visits) = walk_scales(vec![cadcraft_doc::AnnoScale::unit()], 2.0);
        assert!(complete, "an affordable scale list is a complete scan");
        assert_eq!(visits, 1, "the hidden reference is visited once");
        assert_eq!(charged, lookup, "the lookup is charged even though nothing is copied");
        assert_eq!(lookup, std::mem::size_of::<cadcraft_doc::AnnoScale>(), "one stored entry");
        // The viewport's own scale still draws, and pays for the lookup and the copy.
        let (complete, charged, lookup, _) = walk_scales(vec![cadcraft_doc::AnnoScale::new("1:2", 1.0, 2.0)], 2.0);
        assert!(complete, "a supported scale is a complete scan");
        assert!(charged > lookup, "a drawn copy is charged on top of the lookup: {charged} <= {lookup}");
        // A list past the per-object cap is refused before it is scanned: the walk is incomplete,
        // never a free `Hidden`.
        let huge = vec![cadcraft_doc::AnnoScale::unit(); MAX_ANNO_WORK / std::mem::size_of::<cadcraft_doc::AnnoScale>() + 1];
        let (complete, _, lookup, _) = walk_scales(huge, 2.0);
        assert!(lookup > MAX_ANNO_WORK, "the fixture's list is past the cap: {lookup}");
        assert!(!complete, "an unaffordable lookup stops the walk");
    }

    /// Model-space annotation resolution scans the drawing's scale table for `CANNOSCALE` and
    /// clones the matching entry. That lookup is charged too, even when it returns Hidden, while
    /// the viewport path uses its supplied factor without searching the table.
    #[test]
    fn a_drawing_scale_table_scan_is_charged_before_the_answer() {
        fn walk(scales: Vec<cadcraft_doc::AnnoScale>, view: PickView<'_>) -> (bool, usize, usize) {
            let mut d = Drawing::new_metric();
            d.header.set_str("CANNOSCALE", "1:2");
            d.header.set_i64("ANNOALLVISIBLE", 0);
            d.scales = scales;
            let mut b = cadcraft_doc::Block::new("ANNO");
            b.entities.push(Entity::new(Handle(0x700), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
            d.blocks.insert("ANNO".into(), Arc::new(b));
            let h = d
                .add(
                    &Space::Model,
                    Common { anno_scales: vec![cadcraft_doc::AnnoScale::unit()], ..Common::default() },
                    EntityKind::Insert(cadcraft_doc::Insert { block: "ANNO".into(), ..Default::default() }),
                )
                .unwrap();
            let e = d.entity(h).unwrap();
            let lookup = cadcraft_doc::anno_lookup_work(e);
            let mut walk = Walk::new(view, false, facts(&d));
            let complete =
                walk.collect(&d, Node { e, xf: Mat3::IDENTITY, inherited: None, owner: None, block: None, depth: 0 }, &mut |_, _, _, _, _| true);
            (complete, walk.budget.anno_work, lookup)
        }
        let table = |entries: usize| {
            let mut scales: Vec<_> =
                (0..entries).map(|i| cadcraft_doc::AnnoScale::new(&format!("SCALE{i:04}"), 1.0, 1.0 + i as f64 / 10_000.0)).collect();
            scales.push(cadcraft_doc::AnnoScale::new("1:2", 1.0, 2.0));
            scales
        };
        let (complete, small_charged, lookup) = walk(table(1), PickView::drawing());
        assert!(complete, "an affordable answer is complete");
        assert!(small_charged > lookup, "resolving the drawing's scale is charged even for Hidden");
        let (complete, large_charged, lookup) = walk(table(500), PickView::drawing());
        assert!(complete, "an affordable table scan still returns the Hidden answer");
        assert!(
            large_charged >= small_charged + 400 * std::mem::size_of::<cadcraft_doc::AnnoScale>(),
            "the scan pays for the entries it reads: {large_charged} vs {small_charged}"
        );
        let _ = lookup;
        let (complete, charged, lookup) = walk(table(500), PickView::in_viewport(&[], cadcraft_doc::AnnoView::Viewport(2.0)));
        assert!(complete, "the viewport's own factor is affordable");
        assert_eq!(charged, lookup, "the viewport path uses its factor without scanning the drawing's scales");
    }

    #[test]
    fn the_picture_walk_spends_nothing_on_objects_that_cannot_show_a_picture() {
        // Same picture content behind a hundred and behind a hundred thousand objects: the
        // picture walk must do the same work, because only picture paths are charged.
        let mut costs = Vec::new();
        for lines in [100u64, 100_000] {
            for locked in [false, true] {
                let (d, h, _) = picture_block(lines, locked);
                let first = blocked_for(&d, h);
                let visits = walk_visits();
                let builds = facts_builds();
                // A pointer probe repeats the same work; the facts are not measured again.
                for _ in 0..20 {
                    assert_eq!(blocked_for(&d, h), first);
                }
                assert_eq!(facts_builds(), builds, "no facts build per probe");
                costs.push((locked, first, visits));
            }
        }
        assert_eq!(&costs[..2], &costs[2..], "the cost is independent of the number of non-picture objects");
        assert_eq!(costs[0], (false, false, 0), "an unlocked picture costs the bounds walk no visit at all");
        assert_eq!(costs[1], (true, true, 3), "a locked one costs the container, the cell and the picture");
    }

    #[test]
    fn block_picture_facts_follow_lock_unlock_undo_redo_edit_and_rename() {
        let mut d = Drawing::new_metric();
        let leaf = Handle(0x9_0000);
        let mut b = cadcraft_doc::Block::new("TF");
        b.entities.push(Entity {
            handle: leaf,
            common: Common::default(),
            kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))),
        });
        d.blocks.insert("TF".into(), Arc::new(b));
        let h =
            d.add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "TF".into(), ..Default::default() })).unwrap();
        let start = facts_builds();
        assert!(!blocked_for(&d, h), "an unlocked picture keeps the bounds");
        assert_eq!(facts_builds(), start + 1, "one build for the first probe");
        assert!(!blocked_for(&d, h));
        assert_eq!(facts_builds(), start + 1, "and none for the next");
        // Lock, then unlock: a new answer each time.
        set_locked(&mut d, &ImageStore::Block("TF".into()), leaf, true).unwrap();
        assert!(blocked_for(&d, h), "the lock changed the answer");
        assert_eq!(facts_builds(), start + 2);
        set_locked(&mut d, &ImageStore::Block("TF".into()), leaf, false).unwrap();
        assert!(!blocked_for(&d, h), "the unlock changed it back");
        assert_eq!(facts_builds(), start + 3);
        // Undo and redo: the restored drawing is measured again, never a stale answer.
        let unlocked = d.clone();
        set_locked(&mut d, &ImageStore::Block("TF".into()), leaf, true).unwrap();
        assert!(blocked_for(&d, h));
        let locked_drawing = d.clone();
        d = unlocked;
        assert!(!blocked_for(&d, h), "undo restores the unlocked answer");
        d = locked_drawing;
        assert!(blocked_for(&d, h), "redo restores the locked answer");
        // A block edit (a definition the answer was learned from).
        let edited_from = d.clone();
        if let Some(b) = d.blocks.get_mut("TF") {
            Arc::make_mut(b).entities.modify(leaf, |e| e.common.set_image_position_locked(false));
        }
        assert!(!blocked_for(&d, h), "an edited definition is learned again");
        d = edited_from;
        assert!(blocked_for(&d, h), "and the restored definition too");
        // A block rename: the definition under its new name is learned again.
        let mut renamed = d.clone();
        let b = renamed.blocks.remove("TF").unwrap();
        let mut b = (*b).clone();
        b.name = "TG".into();
        renamed.blocks.insert("TG".into(), Arc::new(b));
        renamed.model.modify(h, |e| {
            if let EntityKind::Insert(i) = &mut e.kind {
                i.block = "TG".into();
            }
        });
        assert!(blocked_for(&renamed, h), "a renamed definition keeps the lock the facts follow");
    }

    #[test]
    fn facts_are_checked_once_per_query() {
        // 2,000 definitions with a picture and 2,000 references: one window query must consult the
        // cache once and measure nothing again, not once per candidate.
        let mut d = Drawing::new_metric();
        let defs = 2_000u64;
        for i in 0..defs {
            let mut b = cadcraft_doc::Block::new(&format!("TB{i}"));
            b.entities.push(Entity {
                handle: Handle(0x9_0000),
                common: Common::default(),
                kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))),
            });
            d.blocks.insert(format!("TB{i}"), Arc::new(b));
        }
        for i in 0..defs {
            d.add(
                &Space::Model,
                Common::default(),
                EntityKind::Insert(cadcraft_doc::Insert {
                    block: format!("TB{i}"),
                    insert: Vec3::new(i as f64 * 10.0, 0.0, 0.0),
                    ..Default::default()
                }),
            )
            .unwrap();
        }
        let window = Bounds2::new(Vec2::new(-1.0, -1.0), Vec2::new(defs as f64 * 10.0 + 10.0, 5.0));
        // Warm the cache so this drawing's entry is the most recent one.
        let first = d.model.iter().next().map(|e| e.handle).unwrap();
        let _ = blocked_for(&d, first);
        let lookups = facts_lookups();
        let builds = facts_builds();
        let out = crate::select::select_window(&d, &Space::Model, window, false);
        assert_eq!(out.len(), defs as usize, "every reference is selected");
        assert_eq!(facts_lookups() - lookups, 1, "one cache consultation for the whole query");
        assert_eq!(facts_builds(), builds, "a warm query does not measure the definitions again");
    }

    #[test]
    fn facts_depend_on_definitions_only() {
        // A model-only or layout-only edit must not measure the definitions again; a definition
        // edit must.
        let (mut d, h, leaf) = picture_block(0, false);
        let start = facts_builds();
        assert!(!blocked_for(&d, h));
        assert_eq!(facts_builds(), start + 1, "the first probe measures the definitions");
        d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })).unwrap();
        assert!(!blocked_for(&d, h));
        assert_eq!(facts_builds(), start + 1, "a model-only edit reuses the facts");
        let mut layout = cadcraft_doc::Layout::new("Sheet", 1);
        layout.entities.push(Entity::new(Handle(0x77_0000), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
        d.layouts.push(layout);
        assert!(!blocked_for(&d, h));
        assert_eq!(facts_builds(), start + 1, "a layout-only edit reuses the facts");
        set_locked(&mut d, &ImageStore::Block("TW".into()), leaf, true).unwrap();
        assert!(blocked_for(&d, h));
        assert_eq!(facts_builds(), start + 2, "a lock inside a definition is measured again");
        set_locked(&mut d, &ImageStore::Block("TW".into()), leaf, false).unwrap();
        assert!(!blocked_for(&d, h));
        assert_eq!(facts_builds(), start + 3, "and so is an unlock");
    }

    #[test]
    fn the_definition_graph_is_walked_in_linear_work() {
        // A chain of 20,000 definitions and one definition with 100,000 references to one child:
        // the worklist visits each edge a bounded number of times, not one whole pass per level
        //.
        let mut d = Drawing::new_metric();
        let chain = 20_000u64;
        for i in 0..chain {
            let mut b = cadcraft_doc::Block::new(&format!("CHAIN{i}"));
            let kind = if i + 1 < chain {
                EntityKind::Insert(cadcraft_doc::Insert { block: format!("CHAIN{}", i + 1), ..Default::default() })
            } else {
                EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0)))
            };
            b.entities.push(Entity::new(Handle(0x1_0000 + i), kind));
            d.blocks.insert(format!("CHAIN{i}"), Arc::new(b));
        }
        let mut fan = cadcraft_doc::Block::new("FAN");
        let last = format!("CHAIN{}", chain - 1);
        for i in 0..100_000u64 {
            fan.entities
                .push(Entity::new(Handle(0x2_000_000 + i), EntityKind::Insert(cadcraft_doc::Insert { block: last.clone(), ..Default::default() })));
        }
        d.blocks.insert("FAN".into(), Arc::new(fan));
        let before = reachable_scans();
        let f = facts(&d);
        let scans = reachable_scans() - before;
        assert!(f.may_show_picture(&last), "the chain reaches the picture");
        assert!(scans <= 4 * (chain as usize + 100_000), "linear work: {scans} edge visits for {} definitions and references", chain + 100_000);
    }

    #[test]
    fn two_definitions_that_differ_only_in_case_or_spaces_keep_their_own_pictures() {
        // Folding names would merge these two definitions and let the walk read the wrong list
        //. Each reference keeps the answer of the definition it resolves to.
        let mut d = Drawing::new_metric();
        let mut plain = cadcraft_doc::Block::new("TE");
        plain.entities.push(Entity::new(Handle(0x11_0000), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })));
        let mut locked = cadcraft_doc::Block::new("TE ");
        let mut common = Common::default();
        common.set_image_position_locked(true);
        locked.entities.push(Entity {
            handle: Handle(0x9_0000),
            common,
            kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))),
        });
        d.blocks.insert("TE".into(), Arc::new(plain));
        d.blocks.insert("TE ".into(), Arc::new(locked));
        let a =
            d.add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "TE".into(), ..Default::default() })).unwrap();
        let b =
            d.add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "TE ".into(), ..Default::default() })).unwrap();
        assert!(!blocked_for(&d, a), "the plain definition has no locked picture");
        assert!(blocked_for(&d, b), "the locked definition keeps its own picture");
        // A spelling with no exact key resolves without case, while still distinguishing spaces.
        let c =
            d.add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "te ".into(), ..Default::default() })).unwrap();
        assert!(blocked_for(&d, c), "the name with a space still resolves to the locked definition");
    }

    #[test]
    fn clip_work_is_charged_before_it_is_done() {
        let mut b = Budget::default();
        // A call whose worst case exceeds the cap is refused before it is counted or run.
        assert!(!b.clip_op(MAX_CLIP_VERTICES + 1, MAX_CLIP_VERTICES + 1));
        assert_eq!((b.clip_ops, b.clip_work), (0, 0));
        assert!(b.clip_op(5, 4));
        assert_eq!((b.clip_ops, b.clip_work), (1, 45), "5 + 2 * 5 * 4, charged up front");
        // A region is charged before it is mapped and built, including its quadratic fill cost.
        let mut b = Budget::default();
        assert!(!b.clip_region(MAX_CLIP_WORK + 1));
        assert_eq!(b.clip_regions, 0);
        assert!(!b.clip_region(MAX_CLIP_VERTICES), "a dense boundary is refused before it is triangulated");
        assert_eq!(b.clip_regions, 0);
        for _ in 0..MAX_CLIP_REGIONS {
            assert!(b.clip_region(3));
        }
        assert!(!b.clip_region(3), "the region cap refuses before the next build");
        assert_eq!(b.clip_regions, MAX_CLIP_REGIONS);
    }

    #[test]
    fn a_dense_image_clip_follows_every_stored_point() {
        let clip: Vec<Vec2> = (0..=MAX_CLIP_VERTICES)
            .map(|i| {
                // One turn: every stored vertex is on the painted boundary.
                let a = std::f64::consts::TAU * i as f64 / (MAX_CLIP_VERTICES + 1) as f64;
                Vec2::new(a.cos() * 10.0, a.sin() * 10.0)
            })
            .collect();
        assert_eq!(clip.len(), MAX_CLIP_VERTICES + 1);
        let i = Image { clipping: true, clip, ..image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0)) };
        let edges = edge_polylines(&i);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].len(), MAX_CLIP_VERTICES + 2, "every stored point of the dense outline, closed");
        let b = Bounds2::from_points(edges[0].iter().copied());
        assert!(b.min.x < -9.0 && b.max.x > 10.0 && b.min.y < -8.0 && b.max.y > 11.0, "the clip outline, never the smaller picture rectangle: {b:?}");
        assert!(!edges[0].iter().any(|q| q.near(Vec2::new(4.0, 0.0), 1e-9)), "the picture corner is not on the clip");
    }

    #[test]
    fn an_image_clip_without_area_paints_nothing_but_a_short_one_draws_no_clip() {
        // Three collinear points: the renderer's mask has no area, so no pixels show.
        let degenerate = Image {
            clipping: true,
            clip: vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0)],
            ..image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))
        };
        assert!(edge_polylines(&degenerate).is_empty(), "no area, no outline");
        assert_eq!(visible_edge_polylines(&degenerate), (Vec::new(), true), "nothing is painted, and the scan is whole");
        // A clip with one point is no clip to `render::image_clip`: the whole picture shows.
        let short = Image { clip: vec![Vec2::ZERO], ..degenerate };
        assert_eq!(visible_edge_polylines(&short), (edge_polylines(&short), true));
        assert_eq!(edge_polylines(&short).len(), 1);
        assert_eq!(edge_polylines(&short)[0].len(), 5, "the placed quadrilateral");
    }

    #[test]
    fn a_collapsed_placement_paints_no_outline_even_with_its_own_clip() {
        let collapsed = Image {
            insert: Vec3::ZERO,
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::ZERO,
            clipping: true,
            clip: vec![Vec2::new(-0.5, -0.5), Vec2::new(1.5, 1.5)],
            ..Default::default()
        };
        let unclipped = Image { clipping: false, clip: Vec::new(), ..collapsed.clone() };
        assert!(edge_polylines(&unclipped).is_empty(), "no area, no unclipped outline");
        assert_eq!(visible_edge_polylines(&collapsed), (Vec::new(), true), "the scan is complete and paints nothing");
        let mut budget = Budget::default();
        let control = leaf_outlines(&collapsed, Mat3::IDENTITY, &[], None, Wanted::Control, &mut budget);
        assert!(control.is_some(), "a clipped collapsed placement does not lose its unlock control");
    }

    #[test]
    fn ole_picture_lookup_is_charged_and_cached_across_array_copies() {
        fn fixture(data_hex: &str) -> (Drawing, Entity) {
            let tag = |code: i32, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
            let mut proxy_common = Common::default();
            proxy_common.set_image_position_locked(true);
            let proxy = Entity {
                handle: Handle(0xC00),
                common: proxy_common,
                kind: EntityKind::Image(Image {
                    insert: Vec3::ZERO,
                    u: Vec3::new(1.0, 0.0, 0.0),
                    v: Vec3::new(0.0, 1.0, 0.0),
                    size: Vec2::new(8.0, 4.0),
                    ..Default::default()
                }),
            };
            let ole = cadcraft_doc::Unknown {
                dxf_type: "OLE2FRAME".into(),
                tags: vec![tag(100, "AcDbOle2Frame"), tag(10, "0"), tag(20, "10"), tag(11, "20"), tag(21, "0"), tag(310, data_hex)],
                graphics: vec![proxy],
            };
            let mut block = Block::new("OLE_ARRAY");
            block.entities.push(Entity::new(Handle(0xC01), EntityKind::Unknown(ole.clone())));
            let mut d = Drawing::new_metric();
            d.blocks.insert("OLE_ARRAY".into(), std::sync::Arc::new(block));
            let top = d
                .add(
                    &Space::Model,
                    Common::default(),
                    EntityKind::Insert(Insert { block: "OLE_ARRAY".into(), cols: 8, rows: 1, col_spacing: 30.0, ..Default::default() }),
                )
                .unwrap();
            let key = cadcraft_doc::ole_key(&ole.tags).expect("OLE key");
            d.rasters.insert_ole(key, std::sync::Arc::new(cadcraft_doc::Raster::new(1, 1, vec![0; 4]).unwrap()));
            let top_entity = d.entity(top).unwrap().as_ref().clone();
            (d, top_entity)
        }

        let big = "01".repeat(65_536);
        let (d, top) = fixture(&big);
        let facts = super::facts(&d);
        let mut remaining = 20_000;
        let (hits, complete) = leaf_hit_scan_within(&d, &top, PickView::drawing(), &facts, &mut remaining);
        assert!(hits.is_empty() && !complete, "the OLE tag hash beyond the allowance stops the walk as incomplete");
        assert_eq!(remaining, 0, "the refused OLE lookup spent the remainder");

        OLE_KEY_SCANS.with(|c| c.set(0));
        let (d, top) = fixture("0102");
        let facts = super::facts(&d);
        let mut remaining = 1_000_000;
        let (hits, complete) = leaf_hit_scan_within(&d, &top, PickView::drawing(), &facts, &mut remaining);
        assert!(hits.is_empty() && complete, "the loaded picture hides the proxy graphics in all copies");
        assert_eq!(OLE_KEY_SCANS.with(std::cell::Cell::get), 1, "the eight array copies reuse one OLE lookup");
    }

    #[test]
    fn clip_regions_are_capped_across_a_wide_block() {
        // 200 clipped sibling references to a block with one image: the 129th region is refused,
        // the walk stops, and no unclipped outline is returned in its place.
        let mut d = Drawing::new_metric();
        let mut c = cadcraft_doc::Block::new("C");
        c.entities.push(Entity {
            handle: Handle(0x700),
            common: Common::default(),
            kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(100.0, 100.0))),
        });
        d.blocks.insert("C".into(), Arc::new(c));
        let mut b = cadcraft_doc::Block::new("B");
        for i in 0..200u64 {
            let mut ins = cadcraft_doc::Insert { block: "C".into(), ..cadcraft_doc::Insert::default() };
            ins.clip = Some(cadcraft_doc::ClipBoundary::new(vec![Vec2::new(-5.0, -5.0), Vec2::new(5.0, 5.0)]));
            b.entities.push(Entity { handle: Handle(0x1000 + i), common: Common::default(), kind: EntityKind::Insert(ins) });
        }
        d.blocks.insert("B".into(), Arc::new(b));
        let top = d
            .add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "B".into(), ..cadcraft_doc::Insert::default() }))
            .unwrap();
        let e = d.entity(top).unwrap();
        let edges = leaf_edges(&d, e, Mat3::IDENTITY, &[]);
        assert_eq!(edges.len(), MAX_CLIP_REGIONS, "the region cap stops the walk");
        // Every returned outline is a real clipped piece, inside the XCLIP boundary.
        assert!(
            edges.iter().flat_map(|(_, _, edges)| edges).flatten().all(|q| q.x <= 5.0 + 1e-9 && q.y <= 5.0 + 1e-9),
            "no unclipped placement outline is exposed"
        );
        // The identity scan does not build clip regions, so it still covers the whole graph: one
        // leaf, however many clipped references show it.
        let scan = leaf_images_bounded(&d, e, 2, &[]);
        assert_eq!((scan.leaves.len(), scan.complete), (1, true));
    }

    #[test]
    fn a_cycle_ends_and_a_locked_image_interior_is_found() {
        let mut d = Drawing::new_metric();
        let leaf = Handle(0x700);
        let mut common = Common::default();
        common.set_image_position_locked(true);
        let mut c = cadcraft_doc::Block::new("C");
        c.entities.push(Entity {
            handle: leaf,
            common,
            kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))),
        });
        // C refers to itself: the renderer and the walk both stop at the depth limit.
        c.entities.push(Entity {
            handle: Handle(0x701),
            common: Common::default(),
            kind: EntityKind::Insert(cadcraft_doc::Insert { block: "C".into(), ..cadcraft_doc::Insert::default() }),
        });
        d.blocks.insert("C".into(), Arc::new(c));
        let top = d
            .add(&Space::Model, Common::default(), EntityKind::Insert(cadcraft_doc::Insert { block: "C".into(), ..cadcraft_doc::Insert::default() }))
            .unwrap();
        let e = d.entity(top).unwrap();
        let edges = leaf_edge_scan(&d, e, Mat3::IDENTITY, &[]);
        assert!(edges.complete);
        assert_eq!(edges.edges.len(), MAX_BLOCK_DEPTH, "each rendered occurrence is represented before the depth limit");
        let identities = leaf_images_bounded(&d, e, 2, &[]);
        assert!(identities.complete);
        assert_eq!(identities.leaves.len(), 1, "the rendered occurrences still share one image identity");
        // A 4 x 2 locked image is drawn inside the reference, so the reference's own box is never a
        // pick target: not over the pixels, not beside them, and not at its far corner either. The
        // box is the box of the content, so its edges are around pixels nobody can reach.
        assert!(bounds_blocked(&d, e, &Bounds2::new(Vec2::new(2.0, 1.0), Vec2::new(2.0, 1.0)), &[]));
        assert!(bounds_blocked(&d, e, &Bounds2::new(Vec2::new(3.8, 0.5), Vec2::new(4.3, 1.5)), &[]));
        assert!(
            bounds_blocked(&d, e, &Bounds2::new(Vec2::new(8.8, 8.8), Vec2::new(9.2, 9.2)), &[]),
            "the whole container box is withdrawn, wherever the probe is"
        );
        assert!(
            bounds_blocked(&d, e, &Bounds2::new(Vec2::new(-40.0, -40.0), Vec2::new(-39.0, -39.0)), &[]),
            "and the rule does not depend on the probe"
        );
    }

    #[test]
    fn an_incomplete_walk_cannot_clear_a_container_of_a_protected_image() {
        let mut d = Drawing::new_metric();
        // A reachable locked picture the walk cannot reach before its budget ends: the invisible
        // picture-bearing references above it each cost a visit and show no leaf.
        let mut filler = cadcraft_doc::Block::new("FILLER_BLOCK");
        filler.entities.push(Entity {
            handle: Handle(0x900),
            common: Common::default(),
            kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))),
        });
        d.blocks.insert("FILLER_BLOCK".into(), Arc::new(filler));
        let mut block = cadcraft_doc::Block::new("WIDE");
        let mut lock = Common::default();
        lock.set_image_position_locked(true);
        block.entities.push(Entity {
            handle: Handle(0x901),
            common: lock,
            kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))),
        });
        for n in 0..MAX_LEAF_VISITS {
            block.entities.push(Entity {
                handle: Handle(0x1000 + n as u64),
                common: Common { visible: false, ..Common::default() },
                kind: EntityKind::Insert(cadcraft_doc::Insert { block: "FILLER_BLOCK".into(), ..cadcraft_doc::Insert::default() }),
            });
        }
        d.blocks.insert("WIDE".into(), Arc::new(block));
        let top = d
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Insert(cadcraft_doc::Insert { block: "WIDE".into(), ..cadcraft_doc::Insert::default() }),
            )
            .unwrap();
        let e = d.entity(top).unwrap();
        // No image is reachable before the budget runs out. That is not proof there is none, so the
        // bounds fallback is removed; a completed scan of an image-free block keeps it.
        let point = Bounds2::new(Vec2::ZERO, Vec2::ZERO);
        assert!(bounds_blocked(&d, e, &point, &[]));
        d.blocks.insert("WIDE".into(), Arc::new(cadcraft_doc::Block::new("WIDE")));
        assert!(!bounds_blocked(&d, d.entity(top).unwrap(), &point, &[]), "an empty definition is a complete scan");
    }

    #[test]
    fn only_a_locked_visible_leaf_blocks_the_container_bounds() {
        let build = |locked: bool, layer: &str| {
            let mut common = Common { layer: layer.into(), ..Common::default() };
            common.set_image_position_locked(locked);
            let mut block = cadcraft_doc::Block::new("PIC");
            block.entities.push(Entity {
                handle: Handle(0x700),
                common,
                kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))),
            });
            Arc::new(block)
        };
        let mut d = Drawing::new_metric();
        d.blocks.insert("PIC".into(), build(false, "0"));
        let top = d
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Insert(cadcraft_doc::Insert { block: "PIC".into(), ..cadcraft_doc::Insert::default() }),
            )
            .unwrap();
        let inside = Bounds2::new(Vec2::new(1.0, 0.5), Vec2::new(2.0, 1.5));
        assert!(!bounds_blocked(&d, d.entity(top).unwrap(), &inside, &[]), "an unlocked image keeps the ordinary bounds behaviour");
        d.blocks.insert("PIC".into(), build(true, "0"));
        assert!(bounds_blocked(&d, d.entity(top).unwrap(), &inside, &[]), "the same area of a locked image is not a parent pick");
        // A viewport-frozen leaf is not drawn there, so its interior does not suppress the parent.
        let frozen = ["PIC".to_string()];
        d.ensure_layer("PIC");
        d.blocks.insert("PIC".into(), build(true, "PIC"));
        assert!(!bounds_blocked(&d, d.entity(top).unwrap(), &inside, &frozen));
    }

    #[test]
    fn an_owner_name_past_the_query_bound_stops_the_result_whole() {
        let build = |name: &str| {
            let mut d = Drawing::new_metric();
            let mut lock = Common::default();
            lock.set_image_position_locked(true);
            let mut block = cadcraft_doc::Block::new(name);
            block.entities.push(Entity {
                handle: Handle(0x700),
                common: lock,
                kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))),
            });
            d.blocks.insert(name.into(), Arc::new(block));
            let top = d
                .add(
                    &Space::Model,
                    Common::default(),
                    EntityKind::Insert(cadcraft_doc::Insert { block: name.into(), ..cadcraft_doc::Insert::default() }),
                )
                .unwrap();
            (d, top)
        };
        // A short name is copied into the result: the ordinary reference keeps its control.
        let (d, top) = build("PIC");
        let e = d.entity(top).unwrap();
        let edges = leaf_edges(&d, e, Mat3::IDENTITY, &[]);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges.first().and_then(|(owner, _, _)| owner.as_deref()), Some("PIC"));
        assert_eq!(leaf_images_bounded(&d, e, 2, &[]).leaves.first().and_then(|(owner, _)| owner.as_deref()), Some("PIC"));
        // A name larger than the query may copy is not copied: neither result reports a leaf it
        // cannot name, and the identity scan is incomplete rather than empty proof.
        let huge = "N".repeat(MAX_QUERY_BYTES.saturating_add(1));
        let (d, top) = build(&huge);
        let e = d.entity(top).unwrap();
        assert!(leaf_edges(&d, e, Mat3::IDENTITY, &[]).is_empty(), "an unaffordable owner name stops the edge list whole");
        let scan = leaf_images_bounded(&d, e, 2, &[]);
        assert!(scan.leaves.is_empty(), "and the identity list");
        assert!(!scan.complete, "the scan did not cover the graph, so it is not proof there is no image");
    }

    #[test]
    fn image_edge_clips_refuse_work_beyond_the_remaining_query_budget() {
        let mut poly = vec![Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 10.0)];
        for x in (1..20).rev() {
            let x = f64::from(x);
            poly.extend([Vec2::new(x, 10.0), Vec2::new(x, 0.1), Vec2::new(x - 0.5, 0.1), Vec2::new(x - 0.5, 10.0)]);
        }
        poly.push(Vec2::new(0.0, 10.0));
        let (a, b) = (Vec2::new(-1.0, -1.0), Vec2::new(21.0, 11.0));
        let edge = vec![a, b, b + Vec2::new(0.0, 0.2), a + Vec2::new(0.0, 0.2), a];
        let run = |mode: usize, remaining: usize| {
            let region = cadcraft_render::clip::PolyClip::new(&poly).unwrap();
            let mut budget = Budget::default();
            assert!(budget.charge_clip(MAX_CLIP_WORK - remaining));
            let before = budget.clip_work;
            let result = if mode == 2 {
                clip_edges(vec![edge.clone()], &[], Some(&region), &mut budget)
            } else {
                clip_edges(vec![edge.clone()], &[ClipRegion { region, inverted: mode == 1 }], None, &mut budget)
            };
            (result, budget.clip_work - before)
        };
        let mut refused = Vec::new();
        for mode in 0..3 {
            let (ordinary, _) = run(mode, MAX_CLIP_WORK);
            assert!(ordinary.as_ref().is_some_and(|pieces| !pieces.is_empty()), "ordinary clipping is a passing geometry control for route{mode}");
            let (limited, charged) = run(mode, 1000);
            eprintln!("route{mode}, remaining=1000, charged={charged}, returned pieces={:?}", limited.as_ref().map(Vec::len));
            refused.push(limited.is_none());
        }
        assert_eq!(refused, vec![true; 3], "ancestor, inverted and viewport image clips must refuse before exceeding the remaining work");
    }

    #[test]
    fn image_clipping_shares_remaining_work_across_ancestors_and_viewport() {
        let region = cadcraft_render::clip::PolyClip::new(&[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0)]).unwrap();
        let edge = vec![Vec2::new(-1.0, -1.0), Vec2::new(8.0, -1.0), Vec2::new(8.0, 8.0), Vec2::new(-1.0, 8.0), Vec2::new(-1.0, -1.0)];
        for inverted in [false, true] {
            let ancestor = ClipRegion { region: region.clone(), inverted };
            let expected = if inverted { region.clip_polyline_outside(&edge) } else { region.clip_polyline(&edge) };
            let mut once = Budget::default();
            assert_eq!(clip_edges(vec![edge.clone()], std::slice::from_ref(&ancestor), None, &mut once).unwrap(), expected);
            let first_cost = once.clip_work;
            let mut full = Budget::default();
            let combined = clip_edges(vec![edge.clone()], std::slice::from_ref(&ancestor), Some(&region), &mut full).unwrap();
            let expected: Vec<_> = expected.iter().flat_map(|line| region.clip_polyline(line)).collect();
            assert_eq!(combined, expected, "the viewport cuts every already-clipped piece in order");
            assert!(full.clip_work > first_cost);
            let mut limited = Budget::default();
            assert!(limited.charge_clip(MAX_CLIP_WORK - first_cost));
            assert!(
                clip_edges(vec![edge.clone()], std::slice::from_ref(&ancestor), Some(&region), &mut limited).is_none(),
                "the viewport cannot reset spent ancestor work"
            );
        }
        let mut capped = Budget { vertices: MAX_LEAF_VERTICES - 3, ..Budget::default() };
        let large = cadcraft_render::clip::PolyClip::new(&[Vec2::new(-2.0, -2.0), Vec2::new(20.0, -2.0), Vec2::new(-2.0, 20.0)]).unwrap();
        assert!(clip_edges(vec![edge.clone()], &[], Some(&large), &mut capped).is_none(), "temporary output must fit the remaining query vertex cap");
        let mut capped = Budget { clip_ops: MAX_CLIP_OPS - 1, ..Budget::default() };
        assert!(
            clip_edges(vec![edge], &[ClipRegion { region: region.clone(), inverted: false }], Some(&region), &mut capped).is_none(),
            "the existing clip-call cap still applies across regions"
        );
    }

    #[test]
    fn clips_that_do_not_meet_a_picture_cost_no_clip_calls() {
        // Eight clips around a picture, none of which cuts it, over as many pictures as
        // the clip-call cap: 4096 picture and clip pairs. None of them is a clip call.
        let i = image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0));
        let square = [Vec2::new(-10.0, -10.0), Vec2::new(10.0, -10.0), Vec2::new(10.0, 10.0), Vec2::new(-10.0, 10.0)];
        let clips: Vec<ClipRegion> =
            (0..8).map(|_| ClipRegion { region: cadcraft_render::clip::PolyClip::new(&square).unwrap(), inverted: false }).collect();
        let mut budget = Budget::default();
        for n in 0..MAX_CLIP_OPS {
            let edges = leaf_outlines(&i, Mat3::IDENTITY, &clips, None, Wanted::Painted, &mut budget);
            assert_eq!(edges, Some(edge_polylines(&i)), "picture {n} keeps today's outline under clips that do not cut it");
        }
        assert_eq!(budget.clip_ops, 0, "a clip that does not meet a picture is not a clip call");
        let pairs = MAX_CLIP_OPS * clips.len();
        assert!(budget.clip_work <= pairs * 16, "{} work for {pairs} pairs is a small charge for each", budget.clip_work);
        // A clip away from the picture is no clip call either, and the picture shows no edge.
        let away = [Vec2::new(20.0, 20.0), Vec2::new(30.0, 20.0), Vec2::new(30.0, 30.0), Vec2::new(20.0, 30.0)];
        let apart = [ClipRegion { region: cadcraft_render::clip::PolyClip::new(&away).unwrap(), inverted: false }];
        let mut budget = Budget::default();
        for _ in 0..=MAX_CLIP_OPS {
            assert_eq!(leaf_outlines(&i, Mat3::IDENTITY, &apart, None, Wanted::Painted, &mut budget), Some(Vec::new()));
        }
        assert_eq!(budget.clip_ops, 0);
        // A clip that does cut is one clip call for each picture.
        let cut = [Vec2::new(2.0, -10.0), Vec2::new(10.0, -10.0), Vec2::new(10.0, 10.0), Vec2::new(2.0, 10.0)];
        let cutting = [ClipRegion { region: cadcraft_render::clip::PolyClip::new(&cut).unwrap(), inverted: false }];
        let mut budget = Budget::default();
        for n in 0..MAX_CLIP_OPS {
            assert!(leaf_outlines(&i, Mat3::IDENTITY, &cutting, None, Wanted::Painted, &mut budget).is_some_and(|e| !e.is_empty()), "picture {n}");
        }
        assert_eq!(budget.clip_ops, MAX_CLIP_OPS);
        assert!(leaf_outlines(&i, Mat3::IDENTITY, &cutting, None, Wanted::Painted, &mut budget).is_none(), "the clip-call cap still stops the scan");
    }

    #[test]
    fn the_painted_boundary_refuses_work_before_the_allowance_is_exceeded() {
        // A comb clip and a viewport that both cross the picture.
        let mut comb = vec![Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 10.0)];
        for x in (1..20).rev() {
            let x = f64::from(x);
            comb.extend([Vec2::new(x, 10.0), Vec2::new(x, 0.1), Vec2::new(x - 0.5, 0.1), Vec2::new(x - 0.5, 10.0)]);
        }
        comb.push(Vec2::new(0.0, 10.0));
        let i = image(Vec3::new(5.0, -5.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(20.0, 10.0));
        let viewport =
            cadcraft_render::clip::PolyClip::new(&[Vec2::new(8.0, -8.0), Vec2::new(40.0, -8.0), Vec2::new(40.0, 3.0), Vec2::new(8.0, 3.0)]).unwrap();
        let run = |remaining: usize| {
            let clips = [ClipRegion { region: cadcraft_render::clip::PolyClip::new(&comb).unwrap(), inverted: false }];
            let mut budget = Budget::default();
            assert!(budget.charge_clip(MAX_CLIP_WORK - remaining));
            let before = budget.clip_work;
            let edges = leaf_outlines(&i, Mat3::IDENTITY, &clips, Some(&viewport), Wanted::Painted, &mut budget);
            assert!(budget.clip_work <= MAX_CLIP_WORK, "the charge never passes the allowance");
            (edges, budget.clip_work - before)
        };
        let (full, cost) = run(MAX_CLIP_WORK);
        let full = full.expect("the ordinary scan completes");
        assert!(!full.is_empty() && cost > 0, "the comb and the viewport cut the picture: {} pieces for {cost} work", full.len());
        assert!(full.iter().flatten().all(|q| q.x >= 8.0 - 1e-9 && q.x <= 20.0 + 1e-9 && q.y >= -1e-9 && q.y <= 3.0 + 1e-9), "{full:?}");
        let (exact, exact_cost) = run(cost);
        assert_eq!((exact.as_ref(), exact_cost), (Some(&full), cost), "the same work gives the identical boundary");
        for remaining in [0, 1, cost / 4, cost / 2, cost - 1] {
            let (limited, charged) = run(remaining);
            eprintln!("remaining={remaining} of cost={cost}: charged={charged}, returned={:?}", limited.as_ref().map(Vec::len));
            assert!(limited.is_none(), "{remaining} work of {cost} returns no partial boundary");
            assert!(charged <= remaining, "and charges no more than was left");
        }
    }

    /// Copying a resolved own clip and testing every outline point against the placement
    /// rectangle spend the shared allowance too, not only the fixed clip counter. A balance that
    /// funds the fixed counter but not the shared work refuses the outline whole.
    #[test]
    fn own_clip_copies_and_containment_scans_spend_the_shared_allowance() {
        let base = image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0));
        let i = Image { clipping: true, clip: vec![Vec2::new(0.5, -0.5), Vec2::new(2.5, 0.5)], ..base };
        let own = own_clip(&i, Mat3::IDENTITY);
        let OwnClip::Outline(points) = &own else { panic!("the fixture's clip is an inside outline") };
        let mut none = Budget { remaining: Some(0), ..Budget::default() };
        assert!(
            leaf_outlines_from(&i, Mat3::IDENTITY, &[], None, Wanted::Painted, &mut none, &own).is_none(),
            "no shared allowance means no outline copy or containment scan"
        );
        let mut full = Budget { remaining: Some(MAX_CLIP_WORK), ..Budget::default() };
        let edges = leaf_outlines_from(&i, Mat3::IDENTITY, &[], None, Wanted::Painted, &mut full, &own).expect("the fast path completes");
        let cost = MAX_CLIP_WORK - full.remaining.unwrap_or(0);
        assert!(cost >= points.len() * 5, "the copies and the containment pass are charged: {cost} for {} points", points.len());
        let mut exact = Budget { remaining: Some(cost), ..Budget::default() };
        assert_eq!(
            leaf_outlines_from(&i, Mat3::IDENTITY, &[], None, Wanted::Painted, &mut exact, &own),
            Some(edges),
            "a balance covering both budgets keeps the whole outline"
        );
        let mut short = Budget { remaining: Some(cost - 1), ..Budget::default() };
        assert!(
            leaf_outlines_from(&i, Mat3::IDENTITY, &[], None, Wanted::Painted, &mut short, &own).is_none(),
            "one unit short refuses instead of certifying a partial outline"
        );
    }

    #[test]
    fn an_own_clip_and_the_rectangle_bound_their_shared_area() {
        let base = image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0));
        // A clip inside the rectangle, and one equal to it, give the outline they gave before.
        for clip in [vec![Vec2::new(0.5, -0.5), Vec2::new(2.5, 0.5)], vec![Vec2::new(-0.5, -0.5), Vec2::new(3.5, 1.5)]] {
            let i = Image { clipping: true, clip, ..base.clone() };
            assert_eq!(visible_edge_polylines(&i), (edge_polylines(&i), true));
        }
        // A clip that reaches past the right and bottom sides paints only inside the rectangle:
        // x 2..4 and y 0..1 of a clip that covers x 2..6 and y -1..1.
        let past = Image { clipping: true, clip: vec![Vec2::new(1.5, 0.5), Vec2::new(5.5, 2.5)], ..base.clone() };
        let (edges, complete) = visible_edge_polylines(&past);
        assert!(complete);
        let shown = Bounds2::from_points(edges.iter().flatten().copied());
        assert!(shown.min.near(Vec2::new(2.0, 0.0), 1e-9) && shown.max.near(Vec2::new(4.0, 1.0), 1e-9), "{edges:?}");
        let on = |p: Vec2| edges.iter().any(|line| poly_dist(line, p) < 1e-9);
        assert!([Vec2::new(2.0, 0.5), Vec2::new(3.0, 1.0), Vec2::new(4.0, 0.5), Vec2::new(3.0, 0.0)].into_iter().all(on), "{edges:?}");
        assert!(![Vec2::new(5.0, 1.0), Vec2::new(4.0, 1.5), Vec2::new(1.0, 0.0), Vec2::new(6.0, 0.0)].into_iter().any(on), "{edges:?}");
        // A clip that shares no area with the rectangle paints nothing, so it gives selection no
        // edge. Only the lock control keeps its outline, so a locked picture never loses its only
        // way to unlock it.
        for clip in [vec![Vec2::new(9.5, 9.5), Vec2::new(11.5, 11.5)], vec![Vec2::new(3.5, -0.5), Vec2::new(5.5, 1.5)]] {
            let i = Image { clipping: true, clip, ..base.clone() };
            assert_eq!(visible_edge_polylines(&i), (Vec::new(), true));
            let mut budget = Budget::default();
            assert_eq!(leaf_outlines(&i, Mat3::IDENTITY, &[], None, Wanted::Control, &mut budget), Some(edge_polylines(&i)));
        }
    }

    #[test]
    fn two_dimensions_on_one_loop_share_the_whole_graph_search() {
        let mut start = Block::new("LOOP_START");
        for i in 0..2 {
            start.entities.push(Entity::new(
                Handle(0x900 + i),
                EntityKind::Dimension(cadcraft_doc::Dimension {
                    kind: cadcraft_doc::DimKind::Aligned,
                    defpt: Vec3::new(8.0, 6.0, 0.0),
                    text_mid: Vec3::new(4.0, 20.0, 0.0),
                    p13: Vec3::ZERO,
                    p14: Vec3::new(8.0, 0.0, 0.0),
                    p15: Vec3::ZERO,
                    p16: Vec3::ZERO,
                    text: "A".into(),
                    style: "Standard".into(),
                    measurement: 8.0,
                    text_rotation: 0.0,
                    user_text_pos: true,
                    block: Some("LOOP_1".into()),
                    insertion_point: Vec3::ZERO,
                    overrides: Default::default(),
                    assoc: Vec::new(),
                    marks: Default::default(),
                }),
            ));
        }
        // One picture of its own, so the walk has a picture path and descends into the
        // dimensions' blocks at all: a definition that cannot show a picture is skipped whole.
        start.entities.push(Entity::new(
            Handle(0x910),
            EntityKind::Image(Image {
                insert: Vec3::ZERO,
                u: Vec3::new(1.0, 0.0, 0.0),
                v: Vec3::new(0.0, 1.0, 0.0),
                size: Vec2::new(4.0, 2.0),
                ..Image::default()
            }),
        ));
        let mut d = Drawing::default();
        d.blocks.insert(start.name.clone(), Arc::new(start));
        // LOOP_1 .. LOOP_21 refer to the next block, and LOOP_21 back to LOOP_START: a loop longer
        // than the short search, so each dimension needs the whole-graph answer.
        for i in 1..=21 {
            let mut b = Block::new(&format!("LOOP_{i}"));
            let next = if i == 21 { "LOOP_START".to_string() } else { format!("LOOP_{}", i + 1) };
            b.entities.push(Entity::new(Handle(0x1000 + i as u64), EntityKind::Insert(Insert { block: next, ..Insert::default() })));
            d.blocks.insert(b.name.clone(), Arc::new(b));
        }
        let top = Entity::new(Handle(0xA00), EntityKind::Insert(Insert { block: "LOOP_START".into(), ..Insert::default() }));
        let facts = crate::image_lock::facts(&d);
        let mut walk = Walk::new(PickView::drawing(), false, facts);
        let finished =
            walk.collect(&d, Node { e: &top, xf: Mat3::IDENTITY, inherited: None, owner: None, block: None, depth: 0 }, &mut |_, _, _, _, _| true);
        assert!(finished, "the walk finishes within its budget");
        assert_eq!(walk.budget.full_searches, 1, "two dimensions on the loop share one whole-graph search");
        assert!(
            walk.budget.visits >= cadcraft_render::BlockLoops::whole_graph_work(&d),
            "the whole-graph search is charged to the walk's existing budget"
        );
    }
    /// Each differently cased reference points to one definition, so graph work stays linear.
    #[test]
    fn case_aliases_are_one_shared_node_for_build_and_query() {
        let mut d = Drawing::new_metric();
        let count = 512usize;
        for mask in 1..=count {
            let name: String =
                "abcdefghij".chars().enumerate().map(|(i, c)| if mask & (1usize << i) != 0 { c.to_ascii_uppercase() } else { c }).collect();
            let mut b = Block::new(&name);
            b.entities
                .push(Entity::new(Handle(0x1000 + mask as u64), EntityKind::Insert(Insert { block: "abcdefghij".into(), ..Default::default() })));
            if mask & 1 != 0 {
                let mut common = Common::default();
                common.set_image_position_locked(true);
                b.entities.push(Entity {
                    handle: Handle(0x900000 + mask as u64),
                    common,
                    kind: EntityKind::Image(image(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec2::new(4.0, 2.0))),
                });
            }
            d.blocks.insert(name, Arc::new(b));
        }
        let scans_before = reachable_scans();
        let facts = build_facts(&d);
        assert!(facts.may_show_picture("abcdefghij"));
        assert!(facts.may_show_locked("abcdefghij"));
        let scans = reachable_scans().saturating_sub(scans_before);
        assert!(fact_edges() <= 2 * count + 1, "edges grow with definitions plus references, not their product: {}", fact_edges());
        assert!(scans <= 4 * (count + count), "no quadratic cross product in the reachability walk: {scans}");
        let queries = resolve_nodes();
        for _ in 0..1000 {
            assert!(facts.may_show_locked("abcdefghij"));
        }
        assert_eq!(resolve_nodes() - queries, 1000, "one definition per query whatever the aliases");
    }

    #[test]
    fn warm_routes_reuse_the_measured_definitions() {
        // One line and 20,000 unused definitions: every warm route must reuse the measured facts.
        // The cache answers by the block map's content stamp, so every change must measure again.
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })).unwrap();
        for i in 0..20_000u64 {
            let name = format!("UNUSED_{i:05}");
            d.blocks.insert(name.clone(), Arc::new(Block::new(&name)));
        }
        let far = Vec2::new(1e9, 1e9);
        assert_eq!(crate::select::pick(&d, &Space::Model, far, 0.01), None, "the warm-up answers");
        let builds = facts_builds();
        let stamp = d.blocks.stamp();
        let lookups = facts_lookups();
        let box_ = Bounds2::new(far, far + Vec2::new(1.0, 1.0));
        let poly = [far, far + Vec2::new(1.0, 0.0), far + Vec2::new(1.0, 1.0), far + Vec2::new(0.0, 1.0)];
        let fence = [far, far + Vec2::new(1.0, 0.0)];
        for _ in 0..20 {
            assert_eq!(crate::select::pick(&d, &Space::Model, far, 0.01), None);
            assert!(crate::select::pick_all(&d, &Space::Model, far, 0.01).is_empty());
            assert!(crate::select::select_window(&d, &Space::Model, box_, true).is_empty());
            assert!(crate::select::select_window(&d, &Space::Model, box_, false).is_empty());
            assert!(crate::select::select_fence(&d, &Space::Model, &fence).is_empty());
            assert!(crate::select::select_polygon(&d, &Space::Model, &poly, true).is_empty());
            assert!(crate::snap::osnap(&d, &Space::Model, Vec2::new(0.5, 0.0), 0.01, 0xFFFF, None, false).is_none());
        }
        assert_eq!(facts_builds(), builds, "a warm route never measures the definitions again");
        assert_eq!(d.blocks.stamp(), stamp, "no route changes the block map");
        assert!(facts_lookups() > lookups, "the routes do consult the facts");

        // A changed block map has a new stamp, so the next query measures again. Added, removed and
        // renamed definitions are checked here; `block_picture_facts_follow_lock_unlock_undo_redo_
        // edit_and_rename` covers lock, unlock, undo, redo, content edit and rename.
        let mut changed = d.clone();
        changed.blocks.insert("ADDED".into(), Arc::new(Block::new("ADDED")));
        assert!(!blocked_for(&changed, changed.model.iter().next().map(|e| e.handle).unwrap_or(Handle(1))));
        assert!(facts_builds() > builds, "an added definition is measured again");
        let after_add = facts_builds();
        changed.blocks.remove("ADDED");
        let _ = blocked_for(&changed, changed.model.iter().next().map(|e| e.handle).unwrap_or(Handle(1)));
        assert!(facts_builds() > after_add, "a removed definition is measured again");
        let after_remove = facts_builds();
        let mut renamed = changed.clone();
        let b = renamed.blocks.remove("UNUSED_00000").unwrap();
        let mut b = (*b).clone();
        b.name = "RENAMED".into();
        renamed.blocks.insert("RENAMED".into(), Arc::new(b));
        let _ = blocked_for(&renamed, renamed.model.iter().next().map(|e| e.handle).unwrap_or(Handle(1)));
        assert!(facts_builds() > after_remove, "a renamed definition is measured again");
    }
    #[test]
    fn ancestor_and_viewport_masks_supply_only_their_painted_sides() {
        let i = image(Vec3::ZERO, Vec3::new(1., 0., 0.), Vec3::new(0., 1., 0.), Vec2::new(8., 4.));
        let rings = [
            vec![(1., 1.), (7., 1.), (1., 3.), (1., 1.), (7., 1.), (1., 3.)],
            vec![(1., 1.), (3., 1.), (1., 3.), (1., 1.), (7., 3.), (4., 2.), (1., 1.)],
        ];
        for (n, points) in rings.into_iter().enumerate() {
            let raw: Vec<Vec2> = points.into_iter().map(|(x, y)| Vec2::new(x, y)).collect();
            let region = cadcraft_render::clip::PolyClip::new(&raw).expect("the raw mask is accepted");
            for viewport in [false, true] {
                let clips = if viewport { Vec::new() } else { vec![ClipRegion { region: region.clone(), inverted: false }] };
                let mut budget = Budget::default();
                let edges = leaf_outlines(&i, Mat3::IDENTITY, &clips, viewport.then_some(&region), Wanted::Painted, &mut budget)
                    .expect("these small masks resolve");
                if n == 0 {
                    assert!(edges.is_empty(), "a cancelled mask has no area or edge");
                } else {
                    let distance = |p| {
                        edges
                            .iter()
                            .flat_map(|e| e.windows(2))
                            .filter_map(|w| Some(cadcraft_geom::Line::new(*w.first()?, *w.get(1)?).dist(p)))
                            .fold(f64::INFINITY, f64::min)
                    };
                    assert!(distance(Vec2::new(2., 1.)) < 1e-9, "the real triangle edge remains");
                    assert!(distance(Vec2::new(5.5, 2.5)) > 1., "the retraced spur is not a boundary");
                }
                assert!(budget.clip_work <= MAX_CLIP_WORK);
            }
        }
    }
}
