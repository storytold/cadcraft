//! R-tree spatial index over entity bounds, used by picking, window/crossing/fence selection and
//! object snaps so they look only at entities near the query instead of scanning the space.
//!
//! The index is cached per drawing space and keyed by *content identity*, not by a revision
//! number: the cache holds a clone of the space's [`EntityStore`] (a cheap copy of chunk
//! pointers) and of the block table, and an entry is reused only while the live store still
//! shares every chunk with it ([`EntityStore::same_as`]). Because the cache holds a reference,
//! any edit copies the touched chunk, so a stale index can never be returned — whether the edit
//! came from a command, an interactive prompt mid-command, undo/redo or a script. Undoing back to
//! a cached state reuses its index.
//!
//! Queries return candidates in draw order; callers then run exactly the same tests as the
//! brute-force scan, so results are identical (see the parity tests).

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};

use cadcraft_doc::{Block, BlockBoundsCache, DimStyle, Drawing, Entity, EntityKind, EntityStore, Space, TextStyle, entity_bounds_cached};
use cadcraft_geom::Bounds2;
use cadcraft_render::{DimensionRoom, Relayered};
use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, Envelope, RTree, RTreeObject};

/// Spaces with fewer entities than this, and fewer inside their block references, are scanned
/// directly (building an index costs more).
pub const MIN_INDEXED: usize = 256;
/// Indexes kept alive (open drawings × spaces, plus a few undo states).
const CACHE_SIZE: usize = 4;

/// How many items a tree is bulk-loaded with in the time one takes to be removed or inserted.
const PATCH_COST: usize = 32;

/// Tree items carry (chunk serial, index within the chunk); draw indices are derived at query
/// time so inserting or removing entities never invalidates other chunks' items.
type Item = GeomWithData<Rectangle<[f64; 2]>, (u32, u32)>;

static NEXT_SERIAL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

/// One store chunk's entities and bounds, shared between successive indexes while unchanged.
struct ChunkIx {
    serial: u32,
    key: usize,
    ents: Vec<Arc<Entity>>,
    bounds: Vec<Bounds2>,
    /// Local indices of xlines and rays (unbounded; always candidates for pick and crossing).
    infinite: Vec<u32>,
    /// The union of the chunk's tree items (`None` when none is bounded): [`TopDown`] skips a
    /// chunk whose union misses the query.
    envelope: Option<AABB<[f64; 2]>>,
}

/// The tree envelope of an entity's bounds, as [`ChunkIx::items`] stores it (`None` when empty).
fn rect(b: &Bounds2) -> Option<AABB<[f64; 2]>> {
    (!b.is_empty()).then(|| Rectangle::from_corners([b.min.x, b.min.y], [b.max.x, b.max.y]).envelope())
}

/// Whether the tree item for bounds `b` touches `env`, by the tree's own (closed) intersection
/// test, without building the item.
fn touches(b: &Bounds2, env: &AABB<[f64; 2]>) -> bool {
    let (lo, hi) = (env.lower(), env.upper());
    !b.is_empty() && b.min.x <= hi[0] && b.max.x >= lo[0] && b.min.y <= hi[1] && b.max.y >= lo[1]
}

/// The box a pick finds `e` by.
fn measured<'a>(d: &'a Drawing, e: &Entity, cache: &mut BlockBoundsCache<'a>, room: &mut DimensionRoom) -> Bounds2 {
    let b = entity_bounds_cached(d, e, 0, cache);
    crate::select::pick_bounds_with(d, e, b, |ins, paper| cadcraft_render::dimension_room(d, ins, paper, room))
}

impl ChunkIx {
    /// The chunk `key` of `items`; `room` keeps what the dimensions in blocks take past their
    /// boxes, measured for the chunks built before it from the same drawing.
    fn build(d: &Drawing, key: usize, items: &[Arc<Entity>], room: &mut DimensionRoom) -> ChunkIx {
        let mut infinite = Vec::new();
        // One block-bounds cache for the chunk: references to the same block measure it once.
        let mut cache = BlockBoundsCache::default();
        let bounds = items
            .iter()
            .enumerate()
            .map(|(i, e)| {
                if matches!(e.kind, EntityKind::XLine(_) | EntityKind::Ray(_)) {
                    infinite.push(u32::try_from(i).unwrap_or(u32::MAX));
                }
                measured(d, e, &mut cache, room)
            })
            .collect::<Vec<_>>();
        let envelope = bounds.iter().filter_map(rect).reduce(|a, b| a.merged(&b));
        let serial = NEXT_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ChunkIx { serial, key, ents: items.to_vec(), bounds, infinite, envelope }
    }
    /// This chunk in `d`, which differs from the drawing it was measured in only by the layers of
    /// `relayered`: only the objects these may resize are measured again. The tree items of those
    /// that took another box go to `removed`, and those they have now to `inserted`.
    fn remeasured(
        self: &Arc<Self>,
        d: &Drawing,
        relayered: &Relayered<'_>,
        room: &mut DimensionRoom,
        removed: &mut Vec<Item>,
        inserted: &mut Vec<Item>,
    ) -> Arc<ChunkIx> {
        let mut cache = BlockBoundsCache::default();
        let mut bounds: Option<Vec<Bounds2>> = None;
        for (i, e) in self.ents.iter().enumerate().filter(|(_, e)| relayered.resizes(e)) {
            let b = measured(d, e, &mut cache, room);
            let Some(was) = self.bounds.get(i).filter(|was| **was != b) else { continue };
            removed.extend(self.item(i, was));
            inserted.extend(self.item(i, &b));
            if let Some(at) = bounds.get_or_insert_with(|| self.bounds.clone()).get_mut(i) {
                *at = b;
            }
        }
        let Some(bounds) = bounds else { return self.clone() };
        let envelope = bounds.iter().filter_map(rect).reduce(|a, b| a.merged(&b));
        // The same serial: the items of the other objects stay in the tree as they are.
        Arc::new(ChunkIx { serial: self.serial, key: self.key, ents: self.ents.clone(), bounds, infinite: self.infinite.clone(), envelope })
    }
    /// The tree item of the object at `i` with bounds `b`; none when they are empty.
    fn item(&self, i: usize, b: &Bounds2) -> Option<Item> {
        (!b.is_empty()).then(|| {
            GeomWithData::new(Rectangle::from_corners([b.min.x, b.min.y], [b.max.x, b.max.y]), (self.serial, u32::try_from(i).unwrap_or(u32::MAX)))
        })
    }
    fn items(&self) -> impl Iterator<Item = Item> + '_ {
        self.bounds.iter().enumerate().filter_map(|(i, b)| self.item(i, b))
    }
}

/// How a layer is hidden: whether it is on, and whether it is frozen.
type Hidden = (bool, bool);

/// What objects' bounds depend on besides the objects themselves: an index is used only for a
/// drawing where all of it is the same.
#[derive(Clone)]
struct Context {
    blocks: BTreeMap<String, Arc<Block>>,
    dim_styles: Vec<DimStyle>,
    dimscale: f64,
    /// ATTMODE: a block reference takes room for the constant attribute values it shows.
    attmode: i64,
    /// Annotation scale factor and ANNOALLVISIBLE: annotative objects measure at that scale.
    anno: (u64, bool),
    /// Layers turned off or frozen, and which of the two: block contents on them take no room in
    /// their inserts, nor what is on layer 0 in an insert on one that is off, and an insert in a
    /// block on one that is frozen hides all of its contents.
    hidden_layers: Vec<(String, Hidden)>,
    /// TEXTSIZE: with the text styles' fixed heights, what a text stored without a height measures
    /// at ([`Drawing::text_height`]).
    textsize: u64,
    text_styles: Vec<TextStyle>,
    /// The fonts found ([`cadcraft_fonts::ttf::revision`]): a dimension drawn from its definition
    /// whose text can stand past its box (also inside a block reference), and a tolerance frame,
    /// measure as drawn ([`crate::select::pick_bounds`]).
    fonts: [u64; 3],
    /// The OLE objects whose pictures were loaded ([`cadcraft_doc::Rasters::ole_keys`]): an OLE
    /// frame is measured by its frame once its picture is loaded, by its proxy graphics before.
    /// A drawing's pictures load just after it opens, while its index may be building ([`warm`]).
    ole: Vec<cadcraft_doc::OleKey>,
}

impl Context {
    fn of(d: &Drawing) -> Context {
        Context {
            blocks: (*d.blocks).clone(),
            dim_styles: d.dim_styles.to_vec(),
            dimscale: d.header.f64("DIMSCALE", 1.0),
            attmode: d.header.i64("ATTMODE", 1),
            anno: anno_key(d),
            hidden_layers: hidden_layers(d).map(|(name, how)| (name.to_owned(), how)).collect(),
            textsize: textsize(d),
            text_styles: d.text_styles.to_vec(),
            fonts: cadcraft_fonts::ttf::revision(),
            ole: d.rasters.ole_keys().collect(),
        }
    }

    /// Whether `d` has this context.
    fn is_of(&self, d: &Drawing) -> bool {
        self.hidden_layers.iter().map(|(name, how)| (name.as_str(), *how)).eq(hidden_layers(d)) && self.is_of_but_layers(d)
    }

    /// The layers hidden in only one of this context and `d`, or otherwise in each.
    fn relayered<'d>(&self, d: &'d Drawing) -> Relayered<'d> {
        let was: std::collections::BTreeSet<(&str, Hidden)> = self.hidden_layers.iter().map(|(name, how)| (name.as_str(), *how)).collect();
        let is: std::collections::BTreeSet<(&str, Hidden)> = hidden_layers(d).collect();
        Relayered::of(d, was.symmetric_difference(&is).map(|(name, _)| (*name).to_owned()))
    }

    /// Whether `d` has this context, whatever layers are hidden in it.
    fn is_of_but_layers(&self, d: &Drawing) -> bool {
        self.blocks.len() == d.blocks.len()
            && self.blocks.iter().zip(&d.blocks).all(|((ka, a), (kb, b))| ka == kb && Arc::ptr_eq(a, b))
            && self.dimscale.to_bits() == d.header.f64("DIMSCALE", 1.0).to_bits()
            && self.attmode == d.header.i64("ATTMODE", 1)
            && self.dim_styles == *d.dim_styles
            && self.anno == anno_key(d)
            && self.textsize == textsize(d)
            && self.text_styles == *d.text_styles
            && self.fonts == cadcraft_fonts::ttf::revision()
            && self.ole.iter().copied().eq(d.rasters.ole_keys())
    }
}

/// An R-tree over one space's entity bounds. Built incrementally from the previous index: only
/// store chunks that changed are re-measured and patched into the tree.
pub struct SpatialIndex {
    store: EntityStore,
    context: Context,
    /// (draw index of the chunk's first entity, chunk), in draw order.
    chunks: Vec<(u32, Arc<ChunkIx>)>,
    /// Chunk serial → draw offset.
    offsets: std::collections::HashMap<u32, u32>,
    tree: RTree<Item>,
    /// Draw indices of xlines and rays.
    infinite: Vec<u32>,
    len: usize,
}

fn textsize(d: &Drawing) -> u64 {
    d.header.f64("TEXTSIZE", 2.5).to_bits()
}

/// What annotative objects' bounds depend on besides the objects themselves.
fn anno_key(d: &Drawing) -> (u64, bool) {
    (d.current_anno_scale().factor().to_bits(), d.anno_all_visible())
}

fn hidden_layers(d: &Drawing) -> impl Iterator<Item = (&str, Hidden)> {
    d.layers.iter().filter(|l| !l.visible()).map(|l| (l.name.as_str(), (l.on, l.frozen)))
}

/// A copy of `tree` with `removed` taken out and `inserted` added, or `None` when the caller must
/// bulk-load instead. rstar 0.13 can panic ("This is a bug in rstar.") when inserting after removals
/// in a bulk-loaded tree (#2468), and picking is outside the command guard, so that panic would end
/// the app. The web build can't catch a panic, so it always bulk-loads.
fn patch_tree(tree: &RTree<Item>, removed: impl Iterator<Item = Item>, inserted: impl Iterator<Item = Item>) -> Option<RTree<Item>> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut tree = tree.clone();
        for it in removed {
            tree.remove(&it);
        }
        for it in inserted {
            tree.insert(it);
        }
        tree
    }))
    .map_err(|_| log::warn!("spatial index: rstar failed to patch the tree; rebuilding it"))
    .ok()
}

impl SpatialIndex {
    /// Build an index over a store (no caching).
    pub fn build(d: &Drawing, store: &EntityStore) -> SpatialIndex {
        Self::build_from(d, store, None)
    }

    /// Build, reusing `prev` for chunks the two stores share (only when the bounds context —
    /// blocks, dimension styles, DIMSCALE, ATTMODE, text styles, fonts — is the same). With other
    /// layers hidden, only the objects these may resize are measured again.
    fn build_from(d: &Drawing, store: &EntityStore, prev: Option<&SpatialIndex>) -> SpatialIndex {
        // Taken before measuring: a font found meanwhile makes the index stale.
        let context = Context::of(d);
        let prev = prev.filter(|p| p.context.is_of_but_layers(d));
        let relayered = prev.map(|p| p.context.relayered(d)).filter(|r| !r.is_empty());
        let old: std::collections::HashMap<usize, Arc<ChunkIx>> =
            prev.map(|p| p.chunks.iter().map(|(_, c)| (c.key, c.clone())).collect()).unwrap_or_default();
        let mut chunks = Vec::new();
        let (mut removed, mut inserted) = (Vec::new(), Vec::new());
        let mut kept = std::collections::HashSet::new();
        let mut offset = 0u32;
        let mut room = DimensionRoom::default();
        for (key, items) in store.chunk_slices() {
            let c = match old.get(&key) {
                Some(c) if c.ents.len() == items.len() => {
                    kept.insert(c.serial);
                    relayered.as_ref().map_or_else(|| c.clone(), |r| c.remeasured(d, r, &mut room, &mut removed, &mut inserted))
                }
                _ => {
                    let c = Arc::new(ChunkIx::build(d, key, items, &mut room));
                    inserted.extend(c.items());
                    c
                }
            };
            let n = u32::try_from(c.ents.len()).unwrap_or(u32::MAX);
            chunks.push((offset, c));
            offset = offset.saturating_add(n);
        }
        // Patch the previous tree when nearly all of it survives; otherwise bulk-load.
        let patched = prev.and_then(|p| {
            removed.extend(p.chunks.iter().filter(|(_, c)| !kept.contains(&c.serial)).flat_map(|(_, c)| c.items()));
            let few = (removed.len() + inserted.len()) * PATCH_COST <= p.tree.size();
            few.then(|| patch_tree(&p.tree, removed.into_iter(), inserted.into_iter())).flatten()
        });
        let tree = patched.unwrap_or_else(|| RTree::bulk_load(chunks.iter().flat_map(|(_, c)| c.items()).collect()));
        let offsets = chunks.iter().map(|(off, c)| (c.serial, *off)).collect();
        let infinite = chunks.iter().flat_map(|(off, c)| c.infinite.iter().map(move |i| off + i)).collect();
        SpatialIndex { store: store.clone(), context, chunks, offsets, tree, infinite, len: offset as usize }
    }

    fn matches(&self, d: &Drawing, store: &EntityStore) -> bool {
        self.store.same_as(store) && self.context.is_of(d)
    }

    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    fn locate(&self, i: u32) -> Option<(&ChunkIx, usize)> {
        let pos = self.chunks.partition_point(|(off, _)| *off <= i).checked_sub(1)?;
        let (off, c) = self.chunks.get(pos)?;
        Some((c, (i - off) as usize))
    }
    /// The entity at draw index `i`.
    pub fn entity(&self, i: u32) -> Option<&Arc<Entity>> {
        let (c, l) = self.locate(i)?;
        c.ents.get(l)
    }
    /// The bounds of the entity at draw index `i` (as [`cadcraft_doc::entity_bounds`] computes them).
    pub fn bounds(&self, i: u32) -> Bounds2 {
        self.locate(i).and_then(|(c, l)| c.bounds.get(l).copied()).unwrap_or(Bounds2::EMPTY)
    }

    /// Draw indices (ascending) of entities whose bounds touch `b`, optionally with the infinite
    /// lines. Returns `None` for a non-finite query box (callers fall back to a full scan).
    pub fn query(&self, b: &Bounds2, with_infinite: bool) -> Option<Vec<u32>> {
        self.query_at_most(b, with_infinite, usize::MAX).map(Option::unwrap_or_default)
    }

    /// [`Self::query`], giving up (`Some(None)`) as soon as more than `cap` tree items touch `b`,
    /// so a caller can choose another way to read a large result.
    pub fn query_at_most(&self, b: &Bounds2, with_infinite: bool, cap: usize) -> Option<Option<Vec<u32>>> {
        if b.is_empty() {
            return Some(Some(if with_infinite { self.infinite.clone() } else { Vec::new() }));
        }
        let env = query_envelope(b)?;
        let mut out: Vec<u32> = Vec::new();
        for it in self.tree.locate_in_envelope_intersecting(env) {
            if out.len() >= cap {
                return Some(None);
            }
            if let Some(off) = self.offsets.get(&it.data.0) {
                out.push(off + it.data.1);
            }
        }
        if with_infinite {
            out.extend_from_slice(&self.infinite);
        }
        out.sort_unstable();
        out.dedup();
        Some(Some(out))
    }

    /// The entities [`Self::query`] finds for `b`, topmost (highest draw index) first, read from
    /// the chunks from the last one down instead of collected from the tree and sorted, examining
    /// at most `budget` entities. A pick wants only the topmost hit: when the drawing is shown
    /// small, its aperture covers most of it and the tree returns nearly every entity on each
    /// pointer move, while the topmost hit is usually among the first few examined here. `None`
    /// for an empty or non-finite box (callers use `query`'s own handling of those).
    pub fn top_down(&self, b: &Bounds2, with_infinite: bool, budget: usize) -> Option<TopDown<'_>> {
        if b.is_empty() {
            return None;
        }
        let env = query_envelope(b)?;
        let len = u32::try_from(self.len).unwrap_or(u32::MAX);
        Some(TopDown { ix: self, env, infinite: with_infinite, next_chunk: self.chunks.len(), cur: None, floor: len, budget })
    }
}

/// The padded tree envelope [`SpatialIndex::query`] searches for `b`; `None` when `b` isn't finite.
fn query_envelope(b: &Bounds2) -> Option<AABB<[f64; 2]>> {
    if !(b.min.is_finite() && b.max.is_finite()) {
        return None;
    }
    // Pad a little so rounding in the callers' own predicates never loses a candidate.
    let pad = (b.width() + b.height()) * 1e-9 + (b.min.x.abs() + b.min.y.abs() + b.max.x.abs() + b.max.y.abs()) * 1e-12 + 1e-300;
    Some(AABB::from_corners([b.min.x - pad, b.min.y - pad], [b.max.x + pad, b.max.y + pad]))
}

/// Candidates of a query box, topmost first, with their draw index and bounds (see
/// [`SpatialIndex::top_down`]). It stops when every entity is examined or the budget runs out;
/// [`TopDown::floor`] then says where the rest of the candidates begin.
pub struct TopDown<'a> {
    ix: &'a SpatialIndex,
    env: AABB<[f64; 2]>,
    infinite: bool,
    /// Chunks not entered yet: `chunks[..next_chunk]`.
    next_chunk: usize,
    /// The chunk being read and how many of its entities are left to examine.
    cur: Option<(usize, usize)>,
    /// Every entity at or above this draw index has been examined.
    floor: u32,
    budget: usize,
}

impl TopDown<'_> {
    /// The draw index below which nothing has been examined: candidates still to test are the
    /// ones [`SpatialIndex::query`] returns below it. 0 once every entity has been examined.
    pub fn floor(&self) -> u32 {
        self.floor
    }
}

impl<'a> Iterator for TopDown<'a> {
    type Item = (u32, &'a Arc<Entity>, Bounds2);

    fn next(&mut self) -> Option<Self::Item> {
        let ix = self.ix;
        loop {
            if let Some((c, left)) = self.cur
                && left > 0
            {
                if self.budget == 0 {
                    return None;
                }
                self.budget -= 1;
                let local = left - 1;
                self.cur = Some((c, local));
                let (off, chunk) = ix.chunks.get(c)?;
                let i = off.saturating_add(u32::try_from(local).unwrap_or(u32::MAX));
                self.floor = i;
                let e = chunk.ents.get(local)?;
                let b = chunk.bounds.get(local).copied().unwrap_or(Bounds2::EMPTY);
                let touches = touches(&b, &self.env);
                if touches || (self.infinite && matches!(e.kind, EntityKind::XLine(_) | EntityKind::Ray(_))) {
                    return Some((i, e, b));
                }
                continue;
            }
            let c = self.next_chunk.checked_sub(1)?;
            self.next_chunk = c;
            let (off, chunk) = ix.chunks.get(c)?;
            let touches = chunk.envelope.is_some_and(|r| r.intersects(&self.env)) || (self.infinite && !chunk.infinite.is_empty());
            if touches {
                self.cur = Some((c, chunk.ents.len()));
            } else {
                self.cur = None;
                self.floor = *off;
            }
        }
    }
}

/// Whether `store` holds [`MIN_INDEXED`] entities or more, itself or inside its block references.
/// A scan measures a reference by the objects of its block, nested ones too, so a sheet of a few
/// objects with a large XREF attached is no small space. The count stops at the limit: it stays
/// cheap, and ends for blocks that refer to each other in a circle.
fn worth_indexing(d: &Drawing, store: &EntityStore) -> bool {
    /// `n` and the entities inside the block references of `store`, up to [`MIN_INDEXED`].
    fn inside(d: &Drawing, store: &EntityStore, mut n: usize) -> usize {
        for e in store.iter() {
            if n >= MIN_INDEXED {
                break;
            }
            if let EntityKind::Insert(i) = &e.kind
                && let Some(b) = d.block(&i.block)
            {
                n = inside(d, &b.entities, n.saturating_add(b.entities.len().max(1)));
            }
        }
        n
    }
    store.len() >= MIN_INDEXED || inside(d, store, 0) >= MIN_INDEXED
}

static CACHE: Mutex<Vec<Arc<SpatialIndex>>> = Mutex::new(Vec::new());

/// The cached index for a space, building it when the space changed. `None` when the space
/// doesn't exist or is small enough to scan directly.
pub fn index(d: &Drawing, space: &Space) -> Option<Arc<SpatialIndex>> {
    let store = d.space(space)?;
    if !worth_indexing(d, store) {
        return None;
    }
    Some(index_store(d, store))
}

/// The cached index for a store regardless of its size.
pub fn index_store(d: &Drawing, store: &EntityStore) -> Arc<SpatialIndex> {
    if let Some(ix) = cached(d, store) {
        return ix;
    }
    // Being built in the background since the drawing was opened ([`warm`]): wait for that build
    // rather than run a second one beside it. Looked up again even when none is under way: one may
    // have ended since the first look.
    wait_for_build(d, store);
    if let Some(ix) = cached(d, store) {
        return ix;
    }
    let ix = Arc::new(build(d, store));
    keep(ix.clone());
    ix
}

/// The index of a space if one is cached, without building it: `None` also for a space too small
/// to index.
pub fn cached_index(d: &Drawing, space: &Space) -> Option<Arc<SpatialIndex>> {
    let store = d.space(space)?;
    worth_indexing(d, store).then(|| cached(d, store)).flatten()
}

/// The cached index of `store` in `d`, made the most recent.
fn cached(d: &Drawing, store: &EntityStore) -> Option<Arc<SpatialIndex>> {
    let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let pos = cache.iter().position(|ix| ix.matches(d, store))?;
    let ix = cache.remove(pos);
    cache.push(ix.clone());
    Some(ix)
}

/// An index of `store` built afresh. The most recent index that measures as `d` does is the
/// likeliest ancestor of this store (one edit ago): its unchanged chunks are reused. With none, one
/// that does but for the layers hidden serves (a layer was just turned off). The very last
/// one may measure at another annotation scale ([`crate::DocState::pick_doc`]). Built outside the lock so other
/// threads aren't blocked.
fn build(d: &Drawing, store: &EntityStore) -> SpatialIndex {
    let prev = {
        let cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let latest = |like: fn(&Context, &Drawing) -> bool| cache.iter().rev().find(|ix| like(&ix.context, d)).cloned();
        latest(Context::is_of).or_else(|| latest(Context::is_of_but_layers))
    };
    SpatialIndex::build_from(d, store, prev.as_deref())
}

/// Keeps `ix` as the most recent index, dropping the oldest past [`CACHE_SIZE`].
fn keep(ix: Arc<SpatialIndex>) {
    push(&mut CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner), ix);
}

fn push(cache: &mut Vec<Arc<SpatialIndex>>, ix: Arc<SpatialIndex>) {
    while cache.len() >= CACHE_SIZE {
        cache.remove(0);
    }
    cache.push(ix);
}

/// A build of the index of a store under way on a background thread ([`warm`]).
struct Building {
    store: EntityStore,
    /// The context it measures in: a query in another one (block definitions replaced by loading
    /// XREFs, say) can't use its index, so it doesn't wait for it.
    context: Context,
    ended: Arc<Ended>,
}

/// Whether a background build has ended, with an index or not. It is all of the build that its
/// thread still holds when it wakes whoever waits, so nothing of the drawing outlives it there.
#[derive(Default)]
struct Ended(Mutex<bool>, Condvar);

/// The background builds under way ([`warm`]). Where both are locked, [`CACHE`] is locked first.
static BUILDING: Mutex<Vec<Building>> = Mutex::new(Vec::new());

/// Waits for the background build of the index of `store` in `d`, when one is under way: its
/// index is then in the cache, unless it failed.
fn wait_for_build(d: &Drawing, store: &EntityStore) {
    let ended = {
        let building = BUILDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        building.iter().find(|b| b.store.same_as(store) && b.context.is_of(d)).map(|b| b.ended.clone())
    };
    if let Some(ended) = ended {
        let mut done = ended.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while !*done {
            done = ended.1.wait(done).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

/// Starts building the index of the model space of `d`, just opened, on a background thread, so
/// the first pick, selection or object snap doesn't wait for it: on a drawing of a million
/// objects that froze the window for a second or more, wherever the cursor first went (#1087).
/// A query that comes before the build ends waits for it rather than building another
/// ([`index_store`]); one that comes after finds it in the cache. Nothing is started for a space
/// too small to index ([`MIN_INDEXED`]), or one already indexed or being indexed. Closing the
/// drawing meanwhile ([`forget_closed`]) forgets the build, and its index isn't kept; so does a
/// build of the same store in another context (the drawing changed since it started), which this
/// one supersedes. Returns the thread, which gives the index it kept (tests wait for it).
#[cfg(not(target_arch = "wasm32"))]
pub fn warm(d: &Arc<Drawing>) -> Option<std::thread::JoinHandle<std::sync::Weak<SpatialIndex>>> {
    /// Ends the build however its thread does (a panic included): forgets it, then wakes whoever
    /// waits, who builds the index when there is none.
    struct Finish(Arc<Ended>);
    impl Drop for Finish {
        fn drop(&mut self) {
            BUILDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|b| !Arc::ptr_eq(&b.ended, &self.0));
            *self.0.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
            self.0.1.notify_all();
        }
    }
    let store = &d.model;
    if !worth_indexing(d, store) {
        return None;
    }
    let ended = Arc::new(Ended::default());
    {
        let cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut building = BUILDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.iter().any(|ix| ix.matches(d, store)) || building.iter().any(|b| b.store.same_as(store) && b.context.is_of(d)) {
            return None;
        }
        // A build of this store in another context is out of date: the drawing changed since it
        // started (XREFs or pictures loaded), so no drawing can use its index. Forgotten, its
        // thread drops the index instead of keeping it in a cache slot.
        building.retain(|b| !b.store.same_as(store));
        building.push(Building { store: store.clone(), context: Context::of(d), ended: ended.clone() });
    }
    // Dropped with the closure when no thread starts: the first query then builds, as before.
    let finish = Finish(ended);
    let d = d.clone();
    let run = move || {
        let finish = finish;
        let ix = Arc::new(build(&d, &d.model));
        drop(d);
        let kept = Arc::downgrade(&ix);
        {
            // Both locked, as closing locks them ([`forget_closed`]): a build it has forgotten
            // isn't kept, and an index kept here is there for it to drop.
            let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let building = BUILDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if building.iter().any(|b| Arc::ptr_eq(&b.ended, &finish.0)) {
                push(&mut cache, ix);
            }
        }
        drop(finish);
        kept
    };
    std::thread::Builder::new().name("spatial index".into()).spawn(run).ok()
}

/// Forgets the builds under way of the index of `store`, a model space the drawing no longer has
/// (opening changed it): their indexes aren't kept ([`warm`]).
#[cfg(not(target_arch = "wasm32"))]
pub fn forget_builds_of(store: &EntityStore) {
    BUILDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|b| !b.store.same_as(store));
}

/// Drop the cached indexes that none of the `open` drawings' spaces can use: those of a drawing
/// that was closed. An index holds its space's whole store and the drawing's block definitions,
/// so without this a closed drawing of [`MIN_INDEXED`] objects or more stayed in memory until
/// newer indexes pushed it out. The open drawings' indexes are kept, so they aren't rebuilt.
pub fn forget_closed<'a>(open: impl IntoIterator<Item = &'a Drawing>) {
    let stores: Vec<&EntityStore> = open.into_iter().flat_map(|d| std::iter::once(&d.model).chain(d.layouts.iter().map(|l| &l.entities))).collect();
    let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.retain(|ix| stores.iter().any(|s| ix.store.same_as(s)));
    // Nor is an index still being built for one kept ([`warm`]).
    BUILDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|b| stores.iter().any(|s| b.store.same_as(s)));
}

/// Drop every cached index (frees memory held by closed drawings).
pub fn clear_cache() {
    CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::{select, snap};
    use cadcraft_doc::{Common, Insert, Text};
    use cadcraft_geom::{PolyVertex, Vec2, Vec3};

    struct Rng(u64);
    impl Rng {
        fn f(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        fn r(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.f()
        }
    }

    fn v3(x: f64, y: f64) -> Vec3 {
        Vec3::new(x, y, 0.0)
    }

    /// A random drawing mixing every kind the selection code special-cases, overlapping heavily.
    fn drawing(seed: u64, n: usize) -> Drawing {
        let mut d = Drawing::new_imperial();
        let mut blk = Block {
            xref_overlay: false,
            xref_status: Default::default(),
            name: "B".into(),
            annotative: false,
            base: Vec3::default(),
            entities: EntityStore::new(),
            description: String::new(),
            anonymous: false,
            xref_path: None,
            explodable: true,
            units: 0,
            scale_uniformly: false,
            array: None,
            xref_stamp: None,
        };
        blk.entities
            .push(Entity::new(cadcraft_doc::Handle(1_000_000), EntityKind::Circle(cadcraft_doc::Circle { center: v3(0.0, 0.0), radius: 1.0 })));
        d.blocks.insert("B".into(), Arc::new(blk));
        d.ensure_layer("OFF");
        if let Some(l) = d.layer_mut("OFF") {
            l.on = false;
        }
        let mut r = Rng(seed.max(1));
        for i in 0..n {
            let (x, y) = (r.r(0.0, 100.0), r.r(0.0, 100.0));
            let s = r.r(0.2, 6.0);
            let kind = match i % 10 {
                0 | 1 => EntityKind::Line(cadcraft_doc::Line { a: v3(x, y), b: v3(x + r.r(-s, s), y + r.r(-s, s)) }),
                2 => EntityKind::Circle(cadcraft_doc::Circle { center: v3(x, y), radius: s * 0.5 }),
                3 => EntityKind::Arc(cadcraft_doc::Arc { center: v3(x, y), radius: s * 0.5, start: r.r(0.0, 3.0), end: r.r(3.2, 6.2) }),
                4 => EntityKind::LwPolyline(cadcraft_doc::LwPolyline {
                    vertices: (0..5)
                        .map(|k| PolyVertex {
                            p: Vec2::new(x + f64::from(k) * s * 0.3, y + r.r(-s, s) * 0.3),
                            bulge: if k == 1 { 0.5 } else { 0.0 },
                            start_width: 0.0,
                            end_width: 0.0,
                        })
                        .collect(),
                    closed: i % 3 == 0,
                    const_width: 0.0,
                    elevation: 0.0,
                    plinegen: false,
                }),
                5 => EntityKind::Text(Text {
                    insert: v3(x, y),
                    align_pt: None,
                    height: s * 0.3,
                    value: format!("T{i}"),
                    rotation: r.r(0.0, 1.0),
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: Default::default(),
                    valign: Default::default(),
                    backwards: false,
                    upside_down: false,
                }),
                6 => EntityKind::Point(cadcraft_doc::Point { p: v3(x, y), angle: 0.0 }),
                7 => EntityKind::Insert(Insert {
                    block: "B".into(),
                    insert: v3(x, y),
                    scale: Vec3::new(s * 0.3, s * 0.3, 1.0),
                    rotation: 0.0,
                    attribs: Vec::new(),
                    cols: 1,
                    rows: 1,
                    col_spacing: 0.0,
                    row_spacing: 0.0,
                    clip: None,
                }),
                8 if i % 40 == 8 => EntityKind::XLine(cadcraft_doc::RayLine { base: v3(x, y), dir: v3(r.r(-1.0, 1.0), 1.0) }),
                8 if i % 40 == 18 => EntityKind::Ray(cadcraft_doc::RayLine { base: v3(x, y), dir: v3(1.0, r.r(-1.0, 1.0)) }),
                _ => EntityKind::Circle(cadcraft_doc::Circle { center: v3(x, y), radius: s * 0.1 }),
            };
            let common = if i % 17 == 0 { Common { layer: "OFF".into(), ..Common::default() } } else { Common::default() };
            d.add(&Space::Model, common, kind).unwrap();
        }
        d
    }

    fn forced(d: &Drawing) -> Option<Arc<SpatialIndex>> {
        Some(Arc::new(SpatialIndex::build(d, &d.model)))
    }

    /// The edits of #2468, on rstar alone: its insert panics for seed 8. A failed patch falls back
    /// to a bulk load, and every tree holds exactly the live items.
    #[test]
    fn rstar_patch_failures_fall_back_to_a_rebuild() {
        fn item(r: &mut Rng, s: u32, i: u32) -> Item {
            let (x, y, w, h) = (r.f() * 1000.0, r.f() * 1000.0, r.f() * 50.0, r.f() * 50.0);
            GeomWithData::new(Rectangle::from_corners([x, y], [x + w, y + h]), (s, i))
        }
        for seed in 1..=10u64 {
            let mut r = Rng(seed * 7919);
            let n_chunks = 4 + (r.f() * 20.0) as u32;
            let mut chunks: Vec<Vec<Item>> = (0..n_chunks)
                .map(|s| {
                    let n = 1 + (r.f() * 60.0) as u32;
                    (0..n).map(|i| item(&mut r, s, i)).collect()
                })
                .collect();
            let mut tree = RTree::bulk_load(chunks.iter().flatten().cloned().collect());
            for serial in (n_chunks..).take(300) {
                let c = (r.f() * chunks.len() as f64) as usize;
                let n = (chunks[c].len() as i64 + if r.f() < 0.5 { -1 } else { 1 }).max(0) as u32;
                let fresh: Vec<Item> = (0..n).map(|i| item(&mut r, serial, i)).collect();
                let patched = patch_tree(&tree, chunks[c].iter().cloned(), fresh.iter().cloned());
                chunks[c] = fresh;
                tree = patched.unwrap_or_else(|| RTree::bulk_load(chunks.iter().flatten().cloned().collect()));
                let mut held: Vec<(u32, u32)> = tree.iter().map(|it| it.data).collect();
                let mut live: Vec<(u32, u32)> = chunks.iter().flatten().map(|it| it.data).collect();
                held.sort_unstable();
                live.sort_unstable();
                assert_eq!(held, live, "seed {seed}, serial {serial}");
            }
        }
    }

    #[test]
    fn pick_parity_with_scan() {
        for seed in [3, 11, 97] {
            let d = drawing(seed, 600);
            let ix = forced(&d);
            let mut r = Rng(seed * 7 + 1);
            let mut hits = 0;
            for k in 0..400 {
                let p = Vec2::new(r.r(-5.0, 105.0), r.r(-5.0, 105.0));
                let ap = [0.05, 0.3, 1.5][k % 3];
                let a = select::pick_with(&d, &Space::Model, &ix, &[], p, ap);
                let b = select::pick_with(&d, &Space::Model, &None, &[], p, ap);
                assert_eq!(a, b, "seed {seed} p {p:?} ap {ap}");
                hits += usize::from(a.is_some());
            }
            assert!(hits > 20, "test should exercise hits ({hits})");
        }
    }

    /// A drawing added in spatial order (rows of short lines), so most chunks cover a small area.
    fn rows(n: usize) -> Drawing {
        let mut d = Drawing::new_imperial();
        for i in 0..n {
            let (x, y) = ((i % 100) as f64, (i / 100) as f64);
            d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: v3(x, y), b: v3(x + 0.6, y + 0.3) })).unwrap();
        }
        d
    }

    /// Reading candidates topmost first from the chunks finds exactly what the tree finds, in
    /// reverse draw order, and `floor` marks where an interrupted read stopped.
    #[test]
    fn top_down_matches_query_in_reverse() {
        for d in [drawing(13, 3000), rows(5000)] {
            let ix = SpatialIndex::build(&d, &d.model);
            assert!(ix.chunks.len() > 2, "test needs several chunks ({})", ix.chunks.len());
            let mut r = Rng(77);
            for k in 0..60 {
                let c = Vec2::new(r.r(-10.0, 110.0), r.r(-10.0, 110.0));
                let half = [0.2, 3.0, 40.0, 500.0][k % 4];
                let b = Bounds2::new(c, c).expand(half);
                let all: Vec<u32> = ix.query(&b, true).unwrap().into_iter().rev().collect();
                let got: Vec<u32> = ix.top_down(&b, true, usize::MAX).unwrap().map(|(i, _, _)| i).collect();
                assert_eq!(got, all, "box {b:?}");
                for budget in [0, 1, 37, 1500] {
                    let mut top = ix.top_down(&b, true, budget).unwrap();
                    let seen: Vec<u32> = top.by_ref().map(|(i, _, _)| i).collect();
                    let floor = top.floor();
                    let mut joined = seen;
                    joined.extend(all.iter().copied().filter(|i| *i < floor));
                    assert_eq!(joined, all, "box {b:?} budget {budget}");
                }
            }
        }
    }

    /// Picks with any sorting limit and top-down budget, including apertures covering most of the drawing (a
    /// drawing shown small), match the scan without an index.
    #[test]
    fn pick_parity_with_scan_at_every_budget() {
        for d in [drawing(29, 3000), rows(5000)] {
            let ix = forced(&d);
            let mut r = Rng(31);
            let mut hits = 0;
            for k in 0..240 {
                let p = Vec2::new(r.r(-5.0, 105.0), r.r(-5.0, 105.0));
                let ap = [0.05, 0.3, 1.5, 30.0][k % 4];
                let want = select::pick_with(&d, &Space::Model, &None, &[], p, ap);
                for (sorted_max, budget) in [(0, 0), (0, 1), (0, 50), (0, usize::MAX), (3, 7), (1024, 4096), (usize::MAX, 0)] {
                    let got = select::pick_scanning(&d, &Space::Model, &ix, &[], p, ap, sorted_max, budget);
                    assert_eq!(got, want, "p {p:?} ap {ap} sorted_max {sorted_max} budget {budget}");
                }
                hits += usize::from(want.is_some());
            }
            assert!(hits > 40, "test should exercise hits ({hits})");
        }
    }

    /// Past 1,024 candidates a pick through a viewport skips the layers frozen there, both where
    /// it reads the index topmost first and where it sorts the candidates below those it read.
    #[test]
    fn a_frozen_layer_is_skipped_on_the_topmost_first_path() {
        let mut d = Drawing::new_imperial();
        d.ensure_layer("FROZEN");
        let mut handles = Vec::new();
        for i in 0..2000 {
            let common = if i >= 1990 { Common { layer: "FROZEN".into(), ..Common::default() } } else { Common::default() };
            let y = f64::from(i) * 1e-4;
            handles.push(d.add(&Space::Model, common, EntityKind::Line(cadcraft_doc::Line { a: v3(0.0, y), b: v3(10.0, y) })).unwrap());
        }
        let (topmost, shown) = (handles[1999], handles[1989]);
        let ix = forced(&d);
        let (p, ap) = (Vec2::new(5.0, 0.1), 0.5);
        let query = Bounds2::new(p, p).expand(2.0 * ap);
        assert!(matches!(ix.as_ref().unwrap().query_at_most(&query, true, 1024), Some(None)), "test needs more than 1024 candidates");
        let frozen = ["frozen".to_string()];
        assert_eq!(select::pick_with(&d, &Space::Model, &ix, &[], p, ap), Some(topmost));
        assert_eq!(select::pick_with(&d, &Space::Model, &ix, &frozen, p, ap), Some(shown), "topmost-first read");
        assert_eq!(select::pick_with(&d, &Space::Model, &None, &frozen, p, ap), Some(shown), "no index");
        for budget in [0, 1, 3, 9] {
            assert_eq!(select::pick_scanning(&d, &Space::Model, &ix, &frozen, p, ap, 1024, budget), Some(shown), "below the floor, budget {budget}");
        }
    }

    #[test]
    fn window_and_fence_parity_with_scan() {
        for seed in [5, 23] {
            let d = drawing(seed, 500);
            let ix = forced(&d);
            let mut r = Rng(seed + 100);
            for k in 0..60 {
                let a = Vec2::new(r.r(-10.0, 110.0), r.r(-10.0, 110.0));
                let b = a + Vec2::new(r.r(-40.0, 40.0), r.r(-40.0, 40.0));
                let bx = Bounds2::new(a, b);
                for crossing in [false, true] {
                    let x = select::select_window_with(&d, &Space::Model, &ix, &[], bx, crossing);
                    let y = select::select_window_with(&d, &Space::Model, &None, &[], bx, crossing);
                    assert_eq!(x, y, "seed {seed} box {bx:?} crossing {crossing}");
                }
                let fence: Vec<Vec2> = (0..(2 + k % 3)).map(|_| Vec2::new(r.r(0.0, 100.0), r.r(0.0, 100.0))).collect();
                assert_eq!(
                    select::select_fence_with(&d, &Space::Model, &ix, &[], &fence),
                    select::select_fence_with(&d, &Space::Model, &None, &[], &fence)
                );
            }
        }
    }

    #[test]
    fn osnap_parity_with_scan() {
        let d = drawing(41, 500);
        let ix = forced(&d);
        let mut r = Rng(9);
        let modes = [
            snap::mode::END | snap::mode::MID | snap::mode::CEN | snap::mode::INT,
            snap::mode::QUA | snap::mode::NEA | snap::mode::INS | snap::mode::NOD,
            0x3fff,
        ];
        let mut hits = 0;
        for k in 0..300 {
            let p = Vec2::new(r.r(0.0, 100.0), r.r(0.0, 100.0));
            let base = if k % 2 == 0 { Some(Vec2::new(r.r(0.0, 100.0), r.r(0.0, 100.0))) } else { None };
            let m = modes[k % 3];
            let a = snap::osnap_with(&d, &Space::Model, &ix, p, 1.0, m, base, false);
            let b = snap::osnap_with(&d, &Space::Model, &None, p, 1.0, m, base, false);
            assert_eq!(a, b, "p {p:?} mode {m}");
            hits += usize::from(a.is_some());
        }
        assert!(hits > 20);
    }

    #[test]
    fn hostile_queries_match_scan() {
        let d = drawing(77, 300);
        let ix = forced(&d);
        for (p, ap) in
            [(Vec2::new(f64::NAN, 1.0), 1.0), (Vec2::new(1.0, 1.0), f64::NAN), (Vec2::new(f64::INFINITY, 0.0), 1.0), (Vec2::new(50.0, 50.0), 1e300)]
        {
            assert_eq!(select::pick_with(&d, &Space::Model, &ix, &[], p, ap), select::pick_with(&d, &Space::Model, &None, &[], p, ap));
        }
        let bx = Bounds2 { min: Vec2::new(f64::NEG_INFINITY, 0.0), max: Vec2::new(f64::INFINITY, 50.0) };
        assert_eq!(
            select::select_window_with(&d, &Space::Model, &ix, &[], bx, true),
            select::select_window_with(&d, &Space::Model, &None, &[], bx, true)
        );
    }

    #[test]
    fn cached_index_follows_edits() {
        let mut d = drawing(13, 400);
        let first = index(&d, &Space::Model).unwrap();
        assert!(Arc::ptr_eq(&first, &index(&d, &Space::Model).unwrap()), "unchanged drawing reuses its index");
        // Move a line far away: the cached index must not be reused.
        let h = d.model.iter().find(|e| matches!(e.kind, EntityKind::Line(_)) && d.is_visible(e)).unwrap().handle;
        d.modify_entity(h, |e| {
            if let EntityKind::Line(l) = &mut e.kind {
                l.a = v3(500.0, 500.0);
                l.b = v3(501.0, 500.0);
            }
        })
        .unwrap();
        let second = index(&d, &Space::Model).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(select::pick(&d, &Space::Model, Vec2::new(500.5, 500.0), 0.1), Some(h));
        // A new entity is found too.
        let nh = d.add(&Space::Model, Common::default(), EntityKind::Circle(cadcraft_doc::Circle { center: v3(-300.0, 0.0), radius: 1.0 })).unwrap();
        assert_eq!(select::pick(&d, &Space::Model, Vec2::new(-299.0, 0.0), 0.1), Some(nh));
        // Redefining the block changes insert bounds: the index is rebuilt.
        let before = index(&d, &Space::Model).unwrap();
        let mut blk = (**d.blocks.get("B").unwrap()).clone();
        blk.entities
            .push(Entity::new(cadcraft_doc::Handle(2_000_000), EntityKind::Circle(cadcraft_doc::Circle { center: v3(0.0, 0.0), radius: 50.0 })));
        d.blocks.insert("B".into(), Arc::new(blk));
        assert!(!Arc::ptr_eq(&before, &index(&d, &Space::Model).unwrap()));
    }

    /// Hiding a layer used inside a block shrinks its inserts' bounds without touching the
    /// space or the block table: the index must not be reused (issue #716).
    #[test]
    fn index_follows_layer_visibility_inside_blocks() {
        let mut d = Drawing::new_imperial();
        let mut blk = (**drawing(1, 0).blocks.get("B").unwrap()).clone();
        let big = Common { layer: "HID".into(), ..Common::default() };
        blk.entities.push(Entity {
            handle: cadcraft_doc::Handle(2_000_000),
            common: big,
            kind: EntityKind::Circle(cadcraft_doc::Circle { center: v3(0.0, 0.0), radius: 50.0 }),
        });
        d.blocks.insert("B".into(), Arc::new(blk));
        d.ensure_layer("HID");
        for i in 0..MIN_INDEXED {
            let x = 1000.0 + i as f64;
            d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: v3(x, 0.0), b: v3(x, 1.0) })).unwrap();
        }
        let insert = Insert {
            block: "B".into(),
            insert: v3(0.0, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        let h = d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
        let small = Bounds2::new(Vec2::new(-2.0, -2.0), Vec2::new(2.0, 2.0));
        let shown = SpatialIndex::build(&d, &d.model);
        assert!(select::select_window(&d, &Space::Model, small, false).is_empty());

        d.layer_mut("HID").unwrap().on = false;
        assert!(!shown.matches(&d, &d.model));
        let reused = SpatialIndex::build_from(&d, &d.model, Some(&shown));
        let fresh = SpatialIndex::build(&d, &d.model);
        let last = u32::try_from(MIN_INDEXED).unwrap();
        assert_eq!(reused.bounds(last), fresh.bounds(last));
        assert_eq!(select::select_window(&d, &Space::Model, small, false), vec![h]);
    }

    /// Layers shown and hidden in turn, with things on them in blocks at every depth, on layer 0 in
    /// blocks, on attributes and in the blocks of dimensions: the index made from the last one,
    /// which measures only some objects again, is the one made afresh.
    #[test]
    fn an_index_reused_over_layer_changes_matches_a_fresh_one() {
        let mut d = drawing(5, 1500);
        let on = |layer: &str| Common { layer: layer.into(), ..Common::default() };
        let layers = ["0", "in", "mid", "tag", "ref", "dim", "plain"];
        layers.iter().for_each(|l| _ = d.ensure_layer(l));
        let circle = |x: f64, radius: f64| EntityKind::Circle(cadcraft_doc::Circle { center: v3(x, 0.0), radius });
        let reference = |block: &str, x: f64, tag: Option<&str>| {
            let mut i = Insert { block: block.into(), insert: v3(x, x * 0.3), ..Insert::default() };
            i.attribs.extend(tag.map(|layer| cadcraft_doc::Attrib {
                tag: "T".into(),
                text: Text {
                    insert: v3(x + 9.0, x),
                    align_pt: None,
                    height: 2.0,
                    value: "a long value".into(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: Default::default(),
                    valign: Default::default(),
                    backwards: false,
                    upside_down: false,
                },
                props: cadcraft_doc::AttribProps { layer: Some(layer.into()), ..Default::default() },
                invisible: false,
                constant: false,
                prompt: String::new(),
                multiline: None,
                modes: Default::default(),
            }));
            i
        };
        let insert = |block: &str, x: f64, tag: Option<&str>| EntityKind::Insert(reference(block, x, tag));
        let clipped = |name: &str, x: f64, inverted: bool| {
            let mut i = reference(name, x, None);
            let corners = vec![Vec2::new(-20.0, -3.0), Vec2::new(4.0, 15.0)];
            i.clip = Some(cadcraft_doc::ClipBoundary { inverted, ..cadcraft_doc::ClipBoundary::new(corners) });
            i
        };
        let mut handle = 5_000_000;
        // TAGGED and SHOWN have nothing on layer 0 themselves; TAGGED has an attribute on it.
        let blocks = [
            ("SHOWN", vec![("plain", circle(0.0, 1.5))]),
            ("TAGGED", vec![("mid", insert("SHOWN", 2.0, Some("0"))), ("plain", circle(1.0, 1.0))]),
            ("IN", vec![("in", circle(1.0, 6.0)), ("0", circle(-2.0, 4.0)), ("plain", circle(0.0, 1.0))]),
            ("MID", vec![("mid", insert("IN", 3.0, None)), ("0", insert("IN", -9.0, None)), ("plain", circle(0.0, 2.0))]),
        ];
        for (name, parts) in blocks {
            let mut b = Block::new(name);
            for (layer, kind) in parts {
                handle += 1;
                b.entities.push(Entity { handle: cadcraft_doc::Handle(handle), common: on(layer), kind });
            }
            d.blocks.insert(name.into(), Arc::new(b));
        }
        for i in 0..200 {
            let x = f64::from(i) * 0.7;
            let (layer, kind) = match i % 9 {
                0 => ("0", insert("IN", x, None)),
                1 => ("ref", insert("MID", x, None)),
                2 => ("plain", insert("B", x, Some("tag"))),
                3 => {
                    let dim = cadcraft_doc::Dimension {
                        kind: cadcraft_doc::DimKind::Aligned,
                        defpt: v3(x, 1.0),
                        text_mid: Vec3::ZERO,
                        p13: v3(x, 0.0),
                        p14: v3(x + 1.0, 0.0),
                        p15: Vec3::ZERO,
                        p16: Vec3::ZERO,
                        text: String::new(),
                        style: "Standard".into(),
                        measurement: 1.0,
                        text_rotation: 0.0,
                        user_text_pos: false,
                        block: Some("MID".into()),
                        insertion_point: v3(x, 0.0),
                        overrides: Default::default(),
                        assoc: Vec::new(),
                        marks: Default::default(),
                    };
                    ("dim", EntityKind::Dimension(dim))
                }
                4 => ("ref", insert("TAGGED", x, None)),
                5 => ("ref", EntityKind::Insert(clipped("SHOWN", x, i % 2 == 0))),
                6 => ("ref", EntityKind::Insert(clipped("MID", x, i % 2 == 0))),
                7 => {
                    let block = Some(clipped("SHOWN", x, i % 2 == 0));
                    let leader = cadcraft_doc::MLeader {
                        leaders: vec![vec![v3(x, -1.0), v3(x, 0.0)]],
                        landing: v3(x, 0.0),
                        dogleg: 1.0,
                        text: None,
                        style: "Standard".into(),
                        arrow_size: 1.0,
                        spline: false,
                        block,
                    };
                    ("ref", EntityKind::MLeader(leader))
                }
                _ => ("in", circle(x, 1.0)),
            };
            d.add(&Space::Model, on(layer), kind).unwrap();
        }
        let mut r = Rng(17);
        let mut prev = SpatialIndex::build(&d, &d.model);
        let mut resized = 0;
        for step in 0..200 {
            for _ in 0..=step % 3 {
                let l = d.layer_mut(layers[(r.f() * layers.len() as f64) as usize % layers.len()]).unwrap();
                if r.f() < 0.7 { l.on = !l.on } else { l.frozen = !l.frozen }
            }
            let (reused, fresh) = (SpatialIndex::build_from(&d, &d.model, Some(&prev)), SpatialIndex::build(&d, &d.model));
            let len = u32::try_from(fresh.len()).unwrap();
            for i in 0..len {
                assert_eq!(reused.bounds(i), fresh.bounds(i), "step {step}, object {i}");
                resized += usize::from(prev.bounds(i) != fresh.bounds(i));
            }
            for _ in 0..20 {
                let c = Vec2::new(r.r(-50.0, 150.0), r.r(-50.0, 150.0));
                let b = Bounds2::new(c, c + Vec2::new(r.r(0.1, 30.0), r.r(0.1, 30.0)));
                assert_eq!(reused.query(&b, true), fresh.query(&b, true), "step {step}");
            }
            prev = reused;
        }
        assert!(resized > 1000, "{resized}");
    }

    /// A layer with nothing on it in a block takes no measuring: every chunk is the old index's.
    #[test]
    fn a_layer_no_block_draws_on_measures_nothing_again() {
        let mut d = drawing(5, 1500);
        d.ensure_layer("plain");
        let was = SpatialIndex::build(&d, &d.model);
        d.layer_mut("plain").unwrap().on = false;
        assert!(!was.matches(&d, &d.model));
        let is = SpatialIndex::build_from(&d, &d.model, Some(&was));
        assert!(is.matches(&d, &d.model));
        let relayered = was.context.relayered(&d);
        assert!(!relayered.is_empty() && !d.model.iter().any(|e| relayered.resizes(e)), "none is measured again");
        assert!(was.chunks.iter().zip(&is.chunks).all(|((_, a), (_, b))| Arc::ptr_eq(a, b)));
    }

    /// A text stored without a height measures at TEXTSIZE (or its style's fixed height), so a
    /// change of either, which touches neither the space nor the block table, must not reuse the
    /// index.
    #[test]
    fn index_follows_textsize_for_text_stored_without_a_height() {
        let mut d = Drawing::new_imperial();
        for i in 0..MIN_INDEXED {
            let x = 1000.0 + i as f64;
            d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: v3(x, 0.0), b: v3(x, 1.0) })).unwrap();
        }
        let text = cadcraft_doc::Text {
            insert: v3(0.0, 0.0),
            align_pt: None,
            height: 0.0,
            value: "ABC".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        };
        d.add(&Space::Model, Common::default(), EntityKind::Text(text)).unwrap();
        d.header.set_f64("TEXTSIZE", 1.0);
        let small = SpatialIndex::build(&d, &d.model);
        d.header.set_f64("TEXTSIZE", 10.0);
        assert!(!small.matches(&d, &d.model));
        let reused = SpatialIndex::build_from(&d, &d.model, Some(&small));
        let fresh = SpatialIndex::build(&d, &d.model);
        let last = u32::try_from(MIN_INDEXED).unwrap();
        assert_eq!(reused.bounds(last), fresh.bounds(last));
        assert!(fresh.bounds(last).height() > small.bounds(last).height() * 5.0, "the text grows with TEXTSIZE");
    }

    /// ATTMODE decides whether a reference shows its block's constant attribute values, and so
    /// whether they take room in its bounds, without touching the space or the block table: the
    /// index must not be reused across a change of it.
    #[test]
    fn index_follows_attmode_for_constant_attribute_values() {
        let mut d = Drawing::new_imperial();
        let mut blk = (**drawing(1, 0).blocks.get("B").unwrap()).clone();
        let text = cadcraft_doc::Text {
            insert: v3(0.0, 500.0),
            align_pt: None,
            height: 1.0,
            value: "C4".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        };
        let def = cadcraft_doc::Attrib {
            tag: "C".into(),
            text,
            invisible: false,
            constant: true,
            prompt: String::new(),
            props: Default::default(),
            multiline: None,
            modes: Default::default(),
        };
        blk.entities.push(Entity { handle: cadcraft_doc::Handle(2_000_000), common: Common::default(), kind: EntityKind::AttDef(def) });
        d.blocks.insert("B".into(), Arc::new(blk));
        for i in 0..MIN_INDEXED {
            let x = 1000.0 + i as f64;
            d.add(&Space::Model, Common::default(), EntityKind::Line(cadcraft_doc::Line { a: v3(x, 0.0), b: v3(x, 1.0) })).unwrap();
        }
        let insert = Insert {
            block: "B".into(),
            insert: v3(0.0, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: Vec::new(),
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        d.add(&Space::Model, Common::default(), EntityKind::Insert(insert)).unwrap();
        d.header.set_i64("ATTMODE", 0);
        let hidden = SpatialIndex::build(&d, &d.model);

        d.header.set_i64("ATTMODE", 1);
        assert!(!hidden.matches(&d, &d.model));
        let reused = SpatialIndex::build_from(&d, &d.model, Some(&hidden));
        let fresh = SpatialIndex::build(&d, &d.model);
        let last = u32::try_from(MIN_INDEXED).unwrap();
        assert_eq!(reused.bounds(last), fresh.bounds(last));
        assert_ne!(fresh.bounds(last), hidden.bounds(last), "the value shown at ATTMODE 1 takes room");

        // The top-down picker skips a chunk whose cached envelope misses the query: a box at the
        // value, far above everything else, must reach the reference through the reused index.
        let at_value = Bounds2::new(Vec2::new(-1.0, 499.0), Vec2::new(3.0, 502.0));
        let top = |ix: &SpatialIndex| ix.top_down(&at_value, false, usize::MAX).unwrap().map(|(i, _, _)| i).collect::<Vec<u32>>();
        assert_eq!(top(&reused), vec![last], "the reference is found at its value");
        assert_eq!(top(&reused), top(&fresh));
        assert_eq!(Some(top(&reused)), reused.query(&at_value, false), "as the tree finds it");
        assert!(top(&hidden).is_empty(), "nothing is there while the value is hidden");
    }
    #[test]
    fn small_spaces_are_scanned() {
        let d = drawing(1, MIN_INDEXED - 1);
        assert!(index(&d, &Space::Model).is_none());
        assert!(index(&d, &Space::Paper("nope".into())).is_none());
    }

    /// A sheet with one XREF attached: the space holds a single reference, but each scan measures
    /// everything inside it, nested blocks too.
    #[test]
    fn a_few_references_to_large_blocks_are_indexed() {
        let refer = |name: &str| {
            EntityKind::Insert(Insert {
                block: name.into(),
                insert: Vec3::default(),
                scale: Vec3::new(1.0, 1.0, 1.0),
                rotation: 0.0,
                attribs: Vec::new(),
                cols: 1,
                rows: 1,
                col_spacing: 0.0,
                row_spacing: 0.0,
                clip: None,
            })
        };
        let sheet = |lines: usize| {
            let mut d = Drawing::new_metric();
            let mut plan = Block::new("PLAN");
            for i in 0..lines {
                let x = i as f64;
                let line = cadcraft_doc::Line { a: v3(x, 0.0), b: v3(x, 1.0) };
                plan.entities.push(Entity::new(cadcraft_doc::Handle(1_000_000 + i as u64), EntityKind::Line(line)));
            }
            let mut xref = Block::new("XREF");
            xref.entities.push(Entity::new(cadcraft_doc::Handle(2_000_000), refer("PLAN")));
            d.blocks.insert("PLAN".into(), Arc::new(plan));
            d.blocks.insert("XREF".into(), Arc::new(xref));
            d.add(&Space::Model, Common::default(), refer("XREF")).unwrap();
            d
        };
        assert!(index(&sheet(MIN_INDEXED), &Space::Model).is_some());
        assert!(index(&sheet(3), &Space::Model).is_none(), "small blocks are scanned");
        // Blocks that refer to each other end the count too.
        let mut circle = sheet(3);
        let mut plan = Block::new("PLAN");
        plan.entities.push(Entity::new(cadcraft_doc::Handle(3_000_000), refer("XREF")));
        circle.blocks.insert("PLAN".into(), Arc::new(plan));
        assert!(index(&circle, &Space::Model).is_some());
    }

    #[test]
    fn incremental_index_matches_fresh_build() {
        let mut d = drawing(7, 3000);
        let mut r = Rng(99);
        let mut prev = SpatialIndex::build(&d, &d.model);
        for step in 0..60 {
            let hs = d.model.handles();
            let h = hs[(r.f() * hs.len() as f64) as usize % hs.len()];
            match step % 4 {
                0 => {
                    d.model.remove(h);
                }
                1 => {
                    let c = v3(r.r(-50.0, 150.0), r.r(-50.0, 150.0));
                    d.add(&Space::Model, Common::default(), EntityKind::Circle(cadcraft_doc::Circle { center: c, radius: r.r(0.1, 5.0) })).unwrap();
                }
                2 => {
                    d.model.send_to_back(h);
                }
                _ => {
                    let (dx, dy) = (r.r(-20.0, 20.0), r.r(-20.0, 20.0));
                    d.modify_entity(h, |e| e.kind.transform(&cadcraft_geom::Mat3::translate(Vec2::new(dx, dy)))).unwrap();
                }
            }
            let inc = SpatialIndex::build_from(&d, &d.model, Some(&prev));
            let fresh = SpatialIndex::build(&d, &d.model);
            assert_eq!(inc.len(), fresh.len());
            for _ in 0..20 {
                let c = Vec2::new(r.r(-50.0, 150.0), r.r(-50.0, 150.0));
                let w = r.r(0.1, 30.0);
                let b = Bounds2::new(c, c + Vec2::new(w, w));
                let (a, f) = (inc.query(&b, true).unwrap(), fresh.query(&b, true).unwrap());
                assert_eq!(a, f, "step {step}");
                for i in a {
                    assert_eq!(inc.entity(i).map(|e| e.handle), fresh.entity(i).map(|e| e.handle));
                }
            }
            prev = inc;
        }
    }

    /// A query waits only for a background build it can use: one in another context (block
    /// definitions replaced by loading XREFs, say) is no reason to wait. The build is held under
    /// way by hand here, so the query is made while it surely is.
    #[test]
    fn a_query_does_not_wait_for_a_build_in_another_context() {
        let bare = drawing(5, 20);
        let mut loaded = bare.clone();
        loaded.blocks.insert("XREF".into(), Arc::new(Block::new("XREF")));
        assert!(Context::of(&bare).is_of(&bare) && !Context::of(&bare).is_of(&loaded));
        let ended = Arc::new(Ended::default());
        BUILDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(Building {
            store: bare.model.clone(),
            context: Context::of(&bare),
            ended: ended.clone(),
        });
        let (done, returned) = std::sync::mpsc::channel();
        let query = std::thread::spawn(move || {
            wait_for_build(&loaded, &loaded.model);
            let _ = done.send(());
        });
        let waited_for_it = returned.recv_timeout(std::time::Duration::from_secs(10)).is_err();
        // Release the held build either way, so a query that did wait ends and the test fails
        // instead of hanging.
        BUILDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|b| !Arc::ptr_eq(&b.ended, &ended));
        *ended.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        ended.1.notify_all();
        query.join().unwrap();
        assert!(!waited_for_it, "the query waited for a build whose index it couldn't use");
    }
}
