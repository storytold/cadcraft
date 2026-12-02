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
use std::sync::{Arc, Mutex};

use cadcraft_doc::{Block, BlockBoundsCache, DimStyle, Drawing, Entity, EntityKind, EntityStore, Space, entity_bounds_cached};
use cadcraft_geom::{Bounds2, Mat3};
use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, Envelope, RTree, RTreeObject};

use crate::PickView;

/// Spaces with fewer entities than this are scanned directly (building an index costs more).
pub const MIN_INDEXED: usize = 256;
/// Indexes kept alive (open drawings × spaces, plus a few undo states).
const CACHE_SIZE: usize = 4;
/// Annotation-scale views whose displayed bounds one index keeps at once: the viewport factors a
/// drafter selects through, cached per index so a pointer probe never remeasures the annotations.
const ANNO_CACHE_SIZE: usize = 4;
/// View contexts whose displayed container content one index keeps at once: a view's annotation
/// context and frozen layers, cached per index like the annotation boxes above.
const CONTENT_CACHE_SIZE: usize = 4;
/// The most clip-outline points one chunk maps for the image-edge control boxes. Past it the extra
/// controls are left out of the index; the selected-object edge query still walks them, and the
/// image is still found wherever its stored box is.
const MAX_EDGE_CONTROL_POINTS: usize = 1 << 20;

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
    /// Local indices of clipped images and the box their edge control can lie in: an image whose
    /// own clip shares no area with its placed rectangle keeps an edge away from that rectangle, so
    /// the deliberate edge query must find it from a probe near the clip.
    edge_controls: Vec<(u32, Bounds2)>,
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

impl ChunkIx {
    fn build(d: &Drawing, key: usize, items: &[Arc<Entity>]) -> ChunkIx {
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
                let b = entity_bounds_cached(d, e, 0, &mut cache);
                crate::select::pick_bounds(d, e, b)
            })
            .collect::<Vec<_>>();
        let envelope = bounds.iter().filter_map(rect).reduce(|a, b| a.merged(&b));
        // Only the deliberate image-edge query uses these boxes. The mapping is bounded by a
        // per-chunk clip-point allowance, so a hostile clip table cannot make an index build spend
        // without bound; beyond it the picture keeps every target its stored box gives it.
        let mut edge_controls = Vec::new();
        let mut clip_points = 0usize;
        for (i, e) in items.iter().enumerate() {
            let EntityKind::Image(img) = &e.kind else { continue };
            if !img.clipping {
                continue;
            }
            clip_points = clip_points.saturating_add(img.clip.len().min(crate::image_lock::MAX_CLIP_VERTICES));
            if clip_points > MAX_EDGE_CONTROL_POINTS {
                break;
            }
            let Some(b) = crate::image_lock::edge_control_bounds(img) else { continue };
            let Ok(i) = u32::try_from(i) else { continue };
            edge_controls.push((i, b));
        }
        let serial = NEXT_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ChunkIx { serial, key, ents: items.to_vec(), bounds, infinite, edge_controls, envelope }
    }
    fn items(&self) -> impl Iterator<Item = Item> + '_ {
        self.bounds.iter().enumerate().filter(|(_, b)| !b.is_empty()).map(|(i, b)| {
            GeomWithData::new(Rectangle::from_corners([b.min.x, b.min.y], [b.max.x, b.max.y]), (self.serial, u32::try_from(i).unwrap_or(u32::MAX)))
        })
    }
}

/// An R-tree over one space's entity bounds. Built incrementally from the previous index: only
/// store chunks that changed are re-measured and patched into the tree.
pub struct SpatialIndex {
    store: EntityStore,
    blocks: BTreeMap<String, Arc<Block>>,
    dim_styles: Vec<DimStyle>,
    dimscale: f64,
    /// ATTMODE: a block reference takes room for the constant attribute values it shows.
    attmode: i64,
    /// Annotation scale factor and ANNOALLVISIBLE: annotative objects measure at that scale.
    anno: (u64, bool),
    /// Layers turned off or frozen: block contents on them take no room in their inserts.
    hidden_layers: Vec<String>,
    /// (draw index of the chunk's first entity, chunk), in draw order.
    chunks: Vec<(u32, Arc<ChunkIx>)>,
    /// Chunk serial → draw offset.
    offsets: std::collections::HashMap<u32, u32>,
    tree: RTree<Item>,
    /// Clipped images' edge-control boxes, from every chunk: an edge query near a clip that shares
    /// no area with the picture's stored box finds it here. Ordinary queries never read this tree.
    edge_tree: RTree<Item>,
    /// Draw indices of xlines and rays.
    infinite: Vec<u32>,
    len: usize,
    /// Draw indices of the top-level annotative entities, in draw order: the only objects whose
    /// box a viewport's annotation scale moves, so the only ones a view-specific query must
    /// measure again ([`SpatialIndex::query_annotative`]).
    annotative: Vec<u32>,
    /// Those entities' boxes at a viewport's annotation scale, by (factor bits,
    /// `ANNOALLVISIBLE`). The index's own lifetime is its cache key: the store's chunk identity,
    /// the blocks, the dimension styles, `DIMSCALE`, the drawing's own annotation scale and the
    /// hidden layers are all part of [`SpatialIndex::same_context`], so a cached view box can
    /// never stand for changed content.
    anno_bounds: Mutex<Vec<((u64, bool), Arc<AnnoBoxes>)>>,
    /// Draw indices of the entities that draw block content ([`cadcraft_render::BlockContent`]):
    /// a reference, a multileader's or a dimension's block. Their drawn text is placed by the
    /// renderer, and it can lie outside the document's approximation of the object's box, so a
    /// probe must reach them through their displayed content too ([`SpatialIndex::envelopes`]).
    containers: Vec<u32>,
    /// Those entities' displayed-content envelopes by view context, measured once per context and
    /// cached with the index (see [`ContentKey`]), so a pointer probe tests the boxes it meets
    /// rather than measuring every container's text.
    content: Mutex<Vec<(ContentKey, Arc<DisplayedEnvelopes>)>>,
    /// Containers measured for the last [`SpatialIndex::envelopes`] build (a test-only work count:
    /// a warm probe must not measure them again).
    #[cfg(test)]
    content_measured: std::sync::atomic::AtomicUsize,
    /// Displayed annotation boxes the last view-specific query examined (a test-only work count:
    /// an annotation-heavy drawing must not be walked per pointer probe).
    #[cfg(test)]
    annotative_examined: std::sync::atomic::AtomicUsize,
    /// Identifies this index build. A cached displayed envelope from another build is reused per
    /// unchanged entity, never returned as if it measured this one.
    version: u64,
}

static NEXT_BUILD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// What annotative objects' bounds depend on besides the objects themselves.
fn anno_key(d: &Drawing) -> (u64, bool) {
    (d.current_anno_scale().factor().to_bits(), d.anno_all_visible())
}

fn hidden_layers(d: &Drawing) -> impl Iterator<Item = &str> {
    d.layers.iter().filter(|l| !l.visible()).map(|l| l.name.as_str())
}

/// The top-level annotative entities' displayed boxes for one view context, as an R-tree: a
/// pointer probe tests the few boxes it meets rather than every annotation in the drawing (a
/// drawing whose objects are all annotative would otherwise make each probe a model walk).
type AnnoItem = GeomWithData<Rectangle<[f64; 2]>, u32>;

struct AnnoBoxes {
    tree: RTree<AnnoItem>,
}

/// The view context a container's displayed content is measured in: the annotation context the
/// renderer places its values in, the viewport's frozen layers, and the drawing's text and table
/// styles (a cell's margins, attachment or text style can move a label beyond its stored grid).
/// Resolved-font generations also matter: a newly found font can change the same style's glyphs.
/// A value is placed with its style's font, width factor, height and generation flags. Everything
/// else is the index's own [`SpatialIndex::same_context`]: the store's chunk identity, the blocks,
/// the dimension styles, `DIMSCALE`, the drawing's own annotation scale and the hidden layers.
#[derive(Clone)]
struct ContentKey {
    /// The viewport's annotation factor; `None` for the drawing's own annotation scale.
    anno: Option<u64>,
    all_visible: bool,
    frozen: Vec<String>,
    styles: cadcraft_doc::NamedList<cadcraft_doc::TextStyle>,
    table_styles: cadcraft_doc::NamedList<cadcraft_doc::TableStyle>,
    /// Keep the two counters separate: combining them arithmetically can alias different font sets.
    font_generations: (u64, u64),
    attmode: i64,
    hidden: std::collections::BTreeSet<cadcraft_doc::Handle>,
    /// The deliberate image-edge query also measures a container whose picture is not locked, so
    /// its clip control can lie far outside the stored box. Ordinary candidates keep only the
    /// containers a locked picture makes relevant; the two answers never share a cache entry.
    edge_controls: bool,
}

/// The annotation context a view stands for: a viewport's factor, or `None` for the drawing's own
/// scale.
fn anno_bits(anno: cadcraft_doc::AnnoView) -> Option<u64> {
    match anno {
        cadcraft_doc::AnnoView::Drawing => None,
        cadcraft_doc::AnnoView::Viewport(factor) => Some(factor.to_bits()),
    }
}

impl ContentKey {
    #[cfg(test)]
    fn of(d: &Drawing, view: PickView<'_>) -> Option<ContentKey> {
        ContentKey::of_mode(d, view, false)
    }

    fn of_mode(d: &Drawing, view: PickView<'_>, edge_controls: bool) -> Option<ContentKey> {
        // A short label can name a huge drawing-owned font. The key copies that payload too:
        // bound list storage first, then string bytes, before any key allocation or clone.
        let mut bytes = d
            .text_styles
            .len()
            .saturating_mul(std::mem::size_of::<cadcraft_doc::TextStyle>())
            .saturating_add(d.table_styles.len().saturating_mul(std::mem::size_of::<cadcraft_doc::TableStyle>()))
            .saturating_add(view.frozen.len().saturating_mul(std::mem::size_of::<String>()))
            .saturating_add(d.hidden_objects.len().saturating_mul(32));
        if bytes > cadcraft_doc::MAX_ANNO_WORK {
            return None;
        }
        for ts in &d.text_styles {
            bytes = bytes.saturating_add(ts.name.len()).saturating_add(ts.font.len()).saturating_add(ts.big_font.len());
            if bytes > cadcraft_doc::MAX_ANNO_WORK {
                return None;
            }
        }
        for st in &d.table_styles {
            bytes = bytes
                .saturating_add(st.name.len())
                .saturating_add(st.cell_styles.len().saturating_mul(std::mem::size_of::<cadcraft_doc::CellStyle>()));
            if bytes > cadcraft_doc::MAX_ANNO_WORK {
                return None;
            }
            for cs in &st.cell_styles {
                bytes = bytes.saturating_add(cs.name.len()).saturating_add(cs.text_style.len());
                if bytes > cadcraft_doc::MAX_ANNO_WORK {
                    return None;
                }
            }
        }
        for name in view.frozen {
            bytes = bytes.saturating_add(name.len());
            if bytes > cadcraft_doc::MAX_ANNO_WORK {
                return None;
            }
        }
        Some(ContentKey {
            anno: anno_bits(view.anno),
            all_visible: d.anno_all_visible(),
            frozen: view.frozen.to_vec(),
            styles: d.text_styles.clone(),
            table_styles: d.table_styles.clone(),
            font_generations: (cadcraft_fonts::ttf::generation(), cadcraft_fonts::shx::generation()),
            attmode: d.header.i64("ATTMODE", 1),
            hidden: d.hidden_objects.clone(),
            edge_controls,
        })
    }

    /// Whether this context still describes the drawing and the view. Compared against the live
    /// drawing, so an unchanged context reuses its envelopes on every probe without copying a
    /// style list it already holds.
    #[cfg(test)]
    fn matches(&self, d: &Drawing, view: PickView<'_>) -> bool {
        self.matches_mode(d, view, false)
    }

    fn matches_mode(&self, d: &Drawing, view: PickView<'_>, edge_controls: bool) -> bool {
        self.edge_controls == edge_controls
            && self.all_visible == d.anno_all_visible()
            && self.anno == anno_bits(view.anno)
            && self.attmode == d.header.i64("ATTMODE", 1)
            && self.hidden == d.hidden_objects
            && self.frozen.iter().map(String::as_str).eq(view.frozen.iter().map(String::as_str))
            && self.styles == d.text_styles
            && self.table_styles == d.table_styles
            && self.font_generations == (cadcraft_fonts::ttf::generation(), cadcraft_fonts::shx::generation())
    }
}

/// The box every container's displayed text occupies in one view context, as an R-tree over the
/// envelopes and the same envelopes by draw index: a probe finds the containers whose content it
/// meets, and a candidate reads its own envelope back as a lookup.
pub(crate) struct DisplayedEnvelopes {
    tree: RTree<AnnoItem>,
    by_index: std::collections::HashMap<u32, Bounds2>,
    /// Entity identity (`Arc` pointer) -> the entity (kept alive, so a pointer cannot be reused by
    /// another object) and its measured envelope in this build (`None`: measured and draws no
    /// content). A later index build reuses the boxes of unchanged entities by this key, so an
    /// edit measures only the containers it changed.
    by_key: std::collections::HashMap<usize, (Arc<Entity>, Option<Bounds2>)>,
    /// The index build this answer belongs to. A warm probe returns it directly; an answer carried
    /// to a rebuilt index is reused per entity and never returned whole.
    build: u64,
}

impl DisplayedEnvelopes {
    /// The envelope of the container at draw index `i`, or `None` when it draws no text beyond its
    /// own box.
    fn envelope(&self, i: u32) -> Option<Bounds2> {
        self.by_index.get(&i).copied()
    }

    /// Add to `out` the containers whose displayed content touches `query`.
    pub(crate) fn query(&self, query: &Bounds2, out: &mut Vec<u32>) {
        if self.by_index.is_empty() || query.is_empty() || !(query.min.is_finite() && query.max.is_finite()) {
            return;
        }
        let pad = envelope_pad(query);
        let env = AABB::from_corners([query.min.x - pad, query.min.y - pad], [query.max.x + pad, query.max.y + pad]);
        out.extend(self.tree.locate_in_envelope_intersecting(env).map(|it| it.data));
    }
}

/// The box the renderer draws `e`'s text in: its attribute values and the labels its block content
/// draws, from the renderer's own value walk
/// ([`cadcraft_render::drawn_content_boxes_scan`]). Each box is the value's own placed rectangle,
/// which holds every part of it the clips keep, so the union covers every point the exact test can
/// hit. `None` for an object that draws no such text.
///
/// A scan a limit stopped early reports the boxes it measured before it stopped — which are the
/// same ones the exact test then has, because one walk decides both — so the envelope cannot lose
/// a target by being measured first. The caller passes the facts it already measured once.
pub(crate) fn displayed_content_with_facts(
    d: &Drawing,
    e: &Entity,
    anno: cadcraft_doc::AnnoView,
    frozen: &[String],
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
) -> Option<Bounds2> {
    displayed_content_measured(d, e, anno, frozen, facts, &facts.loops).0
}

/// [`displayed_content_with_facts`] sharing the block-graph loops `loops` already holds: an
/// envelope build measures many containers with one search, not one search per container. It also
/// reports the work its measurement charged, so the build can add it to a total budget; one
/// drawing then cannot make a probe measure without bound.
pub(crate) fn displayed_content_measured(
    d: &Drawing,
    e: &Entity,
    anno: cadcraft_doc::AnnoView,
    frozen: &[String],
    facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    loops: &cadcraft_render::BlockLoops,
) -> (Option<Bounds2>, usize) {
    let mut b = Bounds2::EMPTY;
    let mut work = 0usize;
    // A container that cannot draw displayed text needs no text scan: the picture geometry below
    // is measured on its own, and the data-only check is cached.
    if crate::image_lock::may_show_text_with(facts, e) {
        let scan = cadcraft_render::drawn_content_boxes_scan_with(d, e, anno, frozen, loops);
        work = work.saturating_add(scan.work);
        for t in &scan.boxes {
            b = b.union(&t.boxed);
        }
    }
    // A picture's control can lie outside every stored box: a leaf edge supplied by its own clip
    // that shares no area with the picture. The edge walk charges its own budget, so
    // this only adds its output to the envelope.
    if crate::image_lock::may_show_picture_with(facts, e) {
        let view = crate::PickView::in_viewport(frozen, anno);
        let scan = crate::image_lock::leaf_edge_scan_with(d, e, Mat3::IDENTITY, view, facts);
        let points: usize = scan.edges.iter().flat_map(|(_, _, edges)| edges.iter()).map(Vec::len).sum();
        work = work.saturating_add(4096usize.saturating_add(points.saturating_mul(8)));
        for (_, _, edges) in &scan.edges {
            for poly in edges {
                b = b.union(&Bounds2::from_points(poly.iter().copied()));
            }
        }
    }
    let b = (!b.is_empty() && b.min.is_finite() && b.max.is_finite()).then_some(b);
    (b, work)
}

/// The most containers whose displayed content one index keeps, and the most measurement work
/// one build spends. Both sit far above the renderer's per-scan caps, so a drawing with more than
/// [`cadcraft_render::MAX_ATTRIBUTE_BOXES`] containers keeps its displayed-text targets, while a
/// hostile drawing still cannot make one probe measure without bound.
const MAX_CONTENT_ENVELOPES: usize = 16 * cadcraft_render::MAX_ATTRIBUTE_BOXES;
const MAX_CONTENT_WORK: usize = 64 * cadcraft_doc::MAX_ANNO_WORK;

/// Pad a query box a little so rounding in the callers' own predicates never loses a candidate.
fn envelope_pad(b: &Bounds2) -> f64 {
    (b.width() + b.height()) * 1e-9 + (b.min.x.abs() + b.min.y.abs() + b.max.x.abs() + b.max.y.abs()) * 1e-12 + 1e-300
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
    /// blocks, dimension styles, DIMSCALE, ATTMODE, hidden layers — is the same).
    fn build_from(d: &Drawing, store: &EntityStore, prev: Option<&SpatialIndex>) -> SpatialIndex {
        let prev = prev.filter(|p| p.same_context(d));
        let old: std::collections::HashMap<usize, Arc<ChunkIx>> =
            prev.map(|p| p.chunks.iter().map(|(_, c)| (c.key, c.clone())).collect()).unwrap_or_default();
        let mut chunks = Vec::new();
        let mut fresh = Vec::new();
        let mut kept = std::collections::HashSet::new();
        let mut offset = 0u32;
        for (key, items) in store.chunk_slices() {
            let c = match old.get(&key) {
                Some(c) if c.ents.len() == items.len() => {
                    kept.insert(c.serial);
                    c.clone()
                }
                _ => {
                    let c = Arc::new(ChunkIx::build(d, key, items));
                    fresh.push(c.clone());
                    c
                }
            };
            let n = u32::try_from(c.ents.len()).unwrap_or(u32::MAX);
            chunks.push((offset, c));
            offset = offset.saturating_add(n);
        }
        // Patch the previous tree when most of it survives; otherwise bulk-load.
        let patched = prev.filter(|_| kept.len() * 2 >= chunks.len().max(1)).and_then(|p| {
            let removed = p.chunks.iter().filter(|(_, c)| !kept.contains(&c.serial)).flat_map(|(_, c)| c.items());
            patch_tree(&p.tree, removed, fresh.iter().flat_map(|c| c.items()))
        });
        let tree = patched.unwrap_or_else(|| RTree::bulk_load(chunks.iter().flat_map(|(_, c)| c.items()).collect()));
        let edge_tree = RTree::bulk_load(
            chunks
                .iter()
                .flat_map(|(_, c)| {
                    c.edge_controls
                        .iter()
                        .filter(|(_, b)| !b.is_empty())
                        .map(|(i, b)| GeomWithData::new(Rectangle::from_corners([b.min.x, b.min.y], [b.max.x, b.max.y]), (c.serial, *i)))
                })
                .collect(),
        );
        let offsets = chunks.iter().map(|(off, c)| (c.serial, *off)).collect();
        let infinite = chunks.iter().flat_map(|(off, c)| c.infinite.iter().map(move |i| off + i)).collect();
        // The top-level annotative objects, whose box a viewport draws at its own scale: measured
        // at the drawing's scale here, so a view-specific query keeps only those that can differ.
        let annotative = chunks
            .iter()
            .flat_map(|(off, c)| {
                c.ents.iter().enumerate().filter(|(_, e)| cadcraft_doc::is_annotative(e)).filter_map(move |(i, _)| {
                    let i = u32::try_from(i).ok()?;
                    Some(off.saturating_add(i))
                })
            })
            .collect();
        // The containers: the objects the renderer draws block content for. A query keeps only
        // those the lock can reach when it measures their displayed regions, so an index build
        // never reads the drawing's definitions and a container with no locked picture keeps
        // its stored box.
        let containers = chunks
            .iter()
            .flat_map(|(off, c)| {
                c.ents.iter().enumerate().filter(|(_, e)| crate::image_lock::is_image_container(e)).filter_map(move |(i, _)| {
                    let i = u32::try_from(i).ok()?;
                    Some(off.saturating_add(i))
                })
            })
            .collect();
        // Keep the displayed envelopes measured for the last index: the next build reuses the
        // boxes of unchanged entities and measures only the containers an edit touched. The
        // entries carry their build identity, so one can never be returned as this build's answer.
        let content = prev
            .map(|p| {
                let cache = p.content.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                (*cache).clone()
            })
            .unwrap_or_default();
        SpatialIndex {
            store: store.clone(),
            blocks: (*d.blocks).clone(),
            dim_styles: d.dim_styles.to_vec(),
            dimscale: d.header.f64("DIMSCALE", 1.0),
            attmode: d.header.i64("ATTMODE", 1),
            anno: anno_key(d),
            hidden_layers: hidden_layers(d).map(str::to_owned).collect(),
            chunks,
            offsets,
            tree,
            edge_tree,
            infinite,
            len: offset as usize,
            annotative,
            anno_bounds: Mutex::new(Vec::new()),
            containers,
            content: Mutex::new(content),
            #[cfg(test)]
            content_measured: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            annotative_examined: std::sync::atomic::AtomicUsize::new(0),
            version: NEXT_BUILD.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }

    fn same_context(&self, d: &Drawing) -> bool {
        self.blocks.len() == d.blocks.len()
            && self.blocks.iter().zip(&d.blocks).all(|((ka, a), (kb, b))| ka == kb && Arc::ptr_eq(a, b))
            && self.dimscale.to_bits() == d.header.f64("DIMSCALE", 1.0).to_bits()
            && self.attmode == d.header.i64("ATTMODE", 1)
            && self.dim_styles == *d.dim_styles
            && self.anno == anno_key(d)
            && self.hidden_layers.iter().map(String::as_str).eq(hidden_layers(d))
    }

    fn matches(&self, d: &Drawing, store: &EntityStore) -> bool {
        self.store.same_as(store) && self.same_context(d)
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

    /// Draw indices (ascending) of clipped images whose edge control can lie outside the image's
    /// stored box and whose control box touches `b`. Only the deliberate image-edge query asks for
    /// these; every ordinary query keeps the stored-box answers.
    pub(crate) fn edge_controls_in(&self, b: &Bounds2) -> Vec<u32> {
        let Some(env) = query_envelope(b) else { return Vec::new() };
        let mut out: Vec<u32> =
            self.edge_tree.locate_in_envelope_intersecting(env).filter_map(|it| self.offsets.get(&it.data.0).map(|off| off + it.data.1)).collect();
        out.sort_unstable();
        out.dedup();
        out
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
    /// Add to `out` the top-level annotative entities whose box a view at `factor` draws through
    /// `query`: objects the index's own (drawing-scale) query can miss because the view moves
    /// their box. Their boxes are measured once per view context and cached as a tree, so a
    /// pointer probe tests only the boxes near it — a drawing whose objects are all annotative is
    /// not walked per hover. Hidden objects (an unsupported scale with `ANNOALLVISIBLE` 0) have
    /// no box, so the query leaves them out as the view does.
    pub(crate) fn query_annotative(
        &self,
        d: &Drawing,
        factor: f64,
        all_visible: bool,
        query: &Bounds2,
        facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
        out: &mut Vec<u32>,
    ) {
        if self.annotative.is_empty() || query.is_empty() || !(query.min.is_finite() && query.max.is_finite()) {
            return;
        }
        let boxes = self.view_annotation_bounds(d, factor, all_visible, facts);
        let pad = envelope_pad(query);
        let env = AABB::from_corners([query.min.x - pad, query.min.y - pad], [query.max.x + pad, query.max.y + pad]);
        #[cfg(test)]
        let mut examined = 0usize;
        for it in boxes.tree.locate_in_envelope_intersecting(env) {
            #[cfg(test)]
            {
                examined += 1;
            }
            out.push(it.data);
        }
        #[cfg(test)]
        self.annotative_examined.store(examined, std::sync::atomic::Ordering::Relaxed);
    }

    /// The displayed annotation boxes the last [`SpatialIndex::query_annotative`] examined.
    #[cfg(test)]
    pub(crate) fn annotative_examined(&self) -> usize {
        self.annotative_examined.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The containers the last [`SpatialIndex::envelopes`] call measured: the count of a fresh
    /// build, and 0 when it read the cached boxes back instead.
    #[cfg(test)]
    pub(crate) fn content_measured(&self) -> usize {
        self.content_measured.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The containers' displayed-content envelopes for `view` ([`displayed_content`]), measured
    /// once per view context and kept with this index: a pointer probe tests the few boxes it meets
    /// instead of measuring every container's text, and a new context — another annotation scale,
    /// other frozen layers or another text style — never reuses stale bounds.
    ///
    /// After a drawing edit the index is rebuilt, but an unchanged entity keeps the same `Arc`, so
    /// its measured envelope is reused from the last build and only the changed containers are
    /// measured again in the same view context. A change of definitions, styles, fonts, header
    /// values or view context has no reusable envelope and measures all again.
    #[cfg(test)]
    pub(crate) fn envelopes(&self, d: &Drawing, view: PickView<'_>) -> Arc<DisplayedEnvelopes> {
        let facts = crate::image_lock::facts(d);
        self.envelopes_with(d, view, &facts)
    }

    /// [`SpatialIndex::envelopes`] with the facts already measured once by the caller.
    pub(crate) fn envelopes_with(
        &self,
        d: &Drawing,
        view: PickView<'_>,
        facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    ) -> Arc<DisplayedEnvelopes> {
        self.envelopes_mode(d, view, facts, false)
    }

    /// The deliberate image-edge query's envelopes: the same displayed content, also measured
    /// for a container whose picture is not locked, because its own clip control can lie outside
    /// the stored box. Ordinary selection never asks for these.
    pub(crate) fn edge_envelopes_with(
        &self,
        d: &Drawing,
        view: PickView<'_>,
        facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    ) -> Arc<DisplayedEnvelopes> {
        self.envelopes_mode(d, view, facts, true)
    }

    fn envelopes_mode(
        &self,
        d: &Drawing,
        view: PickView<'_>,
        facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
        edge_controls: bool,
    ) -> Arc<DisplayedEnvelopes> {
        // No container can hold a locked picture: no displayed region is measured, and every
        // candidate keeps its stored box.
        if self.containers.is_empty() {
            #[cfg(test)]
            self.content_measured.store(0, std::sync::atomic::Ordering::Relaxed);
            return Arc::new(DisplayedEnvelopes {
                tree: RTree::new(),
                by_index: std::collections::HashMap::new(),
                by_key: std::collections::HashMap::new(),
                build: self.version,
            });
        }
        if let Some(v) = self.content_cache_find(d, view, edge_controls) {
            #[cfg(test)]
            self.content_measured.store(0, std::sync::atomic::Ordering::Relaxed);
            return v;
        }
        // Cache population is a geometry query too. Refuse oversized context before copying it;
        // ordinary stored-bound candidates stay available.
        let Some(key) = ContentKey::of_mode(d, view, edge_controls) else {
            #[cfg(test)]
            self.content_measured.store(0, std::sync::atomic::Ordering::Relaxed);
            return Arc::new(DisplayedEnvelopes {
                tree: RTree::new(),
                by_index: std::collections::HashMap::new(),
                by_key: std::collections::HashMap::new(),
                build: self.version,
            });
        };
        // The newest entry for the same view context, from an earlier index of this family:
        // its per-entity boxes are reused. It is never returned whole because its build differs.
        let reuse = {
            let cache = self.content.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            cache.iter().rev().find(|(k, _)| k.matches_mode(d, view, edge_controls)).map(|(_, v)| v.clone())
        };
        // Every container is measured, not only the first MAX_ATTRIBUTE_BOXES: a display-list cap
        // on the *number* of containers removed every displayed-text target in a larger drawing
        //. The build stays bounded by its per-container scans and by a total work
        // and item allowance, measured once per view context and kept with this index.
        let mut items = Vec::new();
        let mut by_index = std::collections::HashMap::new();
        let mut by_key = std::collections::HashMap::new();
        let mut spent = 0usize;
        #[cfg(test)]
        let mut measured = 0usize;
        for i in &self.containers {
            if items.len() >= MAX_CONTENT_ENVELOPES || spent > MAX_CONTENT_WORK {
                break;
            }
            let Some(e) = self.entity(*i) else { continue };
            // A container whose locked pictures this view does not draw keeps its stored box for
            // every ordinary query. The deliberate edge query still measures one whose picture is
            // merely unlocked, because its control can lie outside the box.
            let wanted = crate::image_lock::draws_locked_in_view(d, e.as_ref(), view, facts)
                || (edge_controls && crate::image_lock::may_show_picture_with(facts, e));
            if !wanted {
                continue;
            }
            let key = std::sync::Arc::as_ptr(e) as usize;
            let cached = reuse.as_ref().and_then(|r| r.by_key.get(&key)).map(|(_, b)| *b);
            let b = match cached {
                Some(b) => b,
                None => {
                    #[cfg(test)]
                    {
                        measured += 1;
                    }
                    let (b, work) = displayed_content_measured(d, e.as_ref(), view.anno, view.frozen, facts, &facts.loops);
                    spent = spent.saturating_add(work);
                    b
                }
            };
            // The retained per-entity map is storage too: an entry with no envelope costs no R-tree
            // item and no charge, so the item limit alone let it grow without bound. Past the
            // limit an entity is still measured and still returned through `by_index`/the tree; it
            // is only no longer kept for the next build's reuse.
            if by_key.len() < MAX_CONTENT_ENVELOPES {
                by_key.insert(key, (Arc::clone(e), b));
            }
            let Some(b) = b else { continue };
            by_index.insert(*i, b);
            items.push(GeomWithData::new(Rectangle::from_corners([b.min.x, b.min.y], [b.max.x, b.max.y]), *i));
        }
        #[cfg(test)]
        self.content_measured.store(measured, std::sync::atomic::Ordering::Relaxed);
        let v = Arc::new(DisplayedEnvelopes { tree: RTree::bulk_load(items), by_index, by_key, build: self.version });
        let mut cache = self.content.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // One entry per live view context: replacing the old one bounds the cache and never leaves
        // two answers for the same context.
        cache.retain(|(k, _)| !k.matches_mode(d, view, edge_controls));
        if cache.len() >= CONTENT_CACHE_SIZE {
            cache.remove(0);
        }
        cache.push((key, v.clone()));
        v
    }

    /// The cached envelopes for `view`, if this build already measured them. An entry carried from
    /// an earlier index is not returned here: it is only a source of per-entity boxes.
    fn content_cache_find(&self, d: &Drawing, view: PickView<'_>, edge_controls: bool) -> Option<Arc<DisplayedEnvelopes>> {
        let cache = self.content.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.iter().find(|(k, v)| v.build == self.version && k.matches_mode(d, view, edge_controls)).map(|(_, v)| v.clone())
    }

    /// The bounds a candidate filter probes for the entity at `i` in `view`: the box its stored data
    /// gives, widened by the displayed content [`SpatialIndex::envelopes`] holds for it. A container's
    /// stored box is the document's approximation, and the renderer places its values and labels
    /// itself, so a filter that trusted the approximation alone would lose a target the exact test
    /// would hit.
    pub(crate) fn probe_bounds(
        &self,
        d: &Drawing,
        view: PickView<'_>,
        i: u32,
        envelopes: &DisplayedEnvelopes,
        facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    ) -> Bounds2 {
        let Some(e) = self.entity(i) else { return Bounds2::EMPTY };
        // The ordinary answer for an object the lock cannot touch: the stored box the index
        // measured, with no displayed region and no viewport annotation box added.
        if !crate::image_lock::draws_locked_in_view(d, e.as_ref(), view, facts) {
            return self.bounds(i);
        }
        // An annotative container draws at the view's scale, so its own box is not the index's
        // drawing-scale one ([`crate::select::own_bounds`]).
        let own = crate::select::own_bounds(d, e.as_ref(), Some(self.bounds(i)), view);
        match envelopes.envelope(i) {
            Some(c) => own.union(&c),
            None => own,
        }
    }

    /// The top-level annotative entities' boxes as a view at `factor` draws them, measured once
    /// for `(factor, ANNOALLVISIBLE)` and kept with this index. Only an object the lock can reach is
    /// measured: a viewport's annotation scale changes nothing for the rest, which are
    /// reached through the stored box.
    fn view_annotation_bounds(
        &self,
        d: &Drawing,
        factor: f64,
        all_visible: bool,
        facts: &std::sync::Arc<crate::image_lock::PictureFacts>,
    ) -> Arc<AnnoBoxes> {
        let key = (factor.to_bits(), all_visible);
        {
            let cache = self.anno_bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((_, v)) = cache.iter().find(|(k, _)| *k == key) {
                return v.clone();
            }
        }
        let view = cadcraft_doc::AnnoView::Viewport(factor);
        let pick = crate::PickView { frozen: &[], anno: view };
        let mut items = Vec::with_capacity(self.annotative.len());
        for i in &self.annotative {
            let Some(e) = self.entity(*i) else { continue };
            if !crate::image_lock::draws_locked_in_view(d, e.as_ref(), pick, facts) {
                continue;
            }
            let b = cadcraft_doc::entity_bounds_bounded(d, e.as_ref(), 0, view);
            if b.is_empty() || !(b.min.is_finite() && b.max.is_finite()) {
                continue;
            }
            items.push(GeomWithData::new(Rectangle::from_corners([b.min.x, b.min.y], [b.max.x, b.max.y]), *i));
        }
        let v = Arc::new(AnnoBoxes { tree: RTree::bulk_load(items) });
        let mut cache = self.anno_bounds.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.len() >= ANNO_CACHE_SIZE {
            cache.remove(0);
        }
        cache.push((key, v.clone()));
        v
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

static CACHE: Mutex<Vec<Arc<SpatialIndex>>> = Mutex::new(Vec::new());

/// The cached index for a space, building it when the space changed. `None` when the space
/// doesn't exist or is small enough to scan directly.
pub fn index(d: &Drawing, space: &Space) -> Option<Arc<SpatialIndex>> {
    let store = d.space(space)?;
    if store.len() < MIN_INDEXED {
        return None;
    }
    Some(index_store(d, store))
}

/// The cached index for a store regardless of its size.
pub fn index_store(d: &Drawing, store: &EntityStore) -> Arc<SpatialIndex> {
    {
        let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(pos) = cache.iter().position(|ix| ix.matches(d, store)) {
            let ix = cache.remove(pos);
            cache.push(ix.clone());
            return ix;
        }
    }
    // The most recent index is the likeliest ancestor of this store (one edit ago): reuse its
    // unchanged chunks. Build outside the lock so other threads aren't blocked.
    let prev = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).last().cloned();
    let ix = Arc::new(SpatialIndex::build_from(d, store, prev.as_deref()));
    let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // Drop entries whose store this one supersedes cheaply: keep the most recent ones.
    while cache.len() >= CACHE_SIZE {
        cache.remove(0);
    }
    cache.push(ix.clone());
    ix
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

    /// A small locked picture: enough for the lock gate, too small to move a test's stored box.
    fn locked_picture(handle: u64) -> Entity {
        let mut common = Common::default();
        common.set_image_position_locked(true);
        Entity {
            handle: cadcraft_doc::Handle(handle),
            common,
            kind: EntityKind::Image(cadcraft_doc::Image {
                insert: Vec3::ZERO,
                u: Vec3::new(0.2, 0.0, 0.0),
                v: Vec3::new(0.0, 0.2, 0.0),
                size: Vec2::new(0.4, 0.4),
                ..Default::default()
            }),
        }
    }

    #[test]
    fn cache_context_payload_is_bounded_before_copying() {
        let mut d = Drawing::new_metric();
        d.text_styles.push(cadcraft_doc::TextStyle {
            name: "SAMPLE_HEAVY_CACHE".into(),
            big_font: "X".repeat(cadcraft_doc::MAX_ANNO_WORK + 1),
            ..Default::default()
        });
        let mut block = Block::new("HEAVY_CACHE");
        block.entities.push(locked_picture(0x9F_0001));
        d.blocks.insert("HEAVY_CACHE".into(), Arc::new(block));
        d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "HEAVY_CACHE".into(), ..Default::default() })).unwrap();
        let ix = SpatialIndex::build(&d, &d.model);
        ix.envelopes(&d, PickView::drawing());
        assert!(ix.content.lock().unwrap().is_empty(), "an oversized key must be refused before its owned payload is copied");
        d.text_styles.last_mut().unwrap().big_font.clear();
        ix.envelopes(&d, PickView::drawing());
        assert_eq!(ix.content.lock().unwrap().len(), 1, "an affordable context is still cached");
    }

    #[test]
    fn table_style_cache_payload_is_bounded_before_nested_copies() {
        let mut d = Drawing::new_metric();
        d.table_styles.push(cadcraft_doc::TableStyle {
            name: "SAMPLE_HEAVY_TABLE".into(),
            cell_styles: vec![cadcraft_doc::CellStyle { text_style: "X".repeat(cadcraft_doc::MAX_ANNO_WORK + 1), ..Default::default() }],
            ..Default::default()
        });
        assert!(ContentKey::of(&d, PickView::drawing()).is_none(), "a nested table-style string cannot be copied past the shared key allowance");
        d.table_styles.last_mut().unwrap().cell_styles[0].text_style = "Standard".into();
        let key = ContentKey::of(&d, PickView::drawing()).unwrap();
        assert!(key.matches(&d, PickView::drawing()));
        d.table_styles.last_mut().unwrap().cell_styles[0].margin_h = 20.0;
        assert!(!key.matches(&d, PickView::drawing()), "a style-only layout change invalidates the displayed envelopes");
        let count = cadcraft_doc::MAX_ANNO_WORK / std::mem::size_of::<cadcraft_doc::CellStyle>() + 1;
        d.table_styles.last_mut().unwrap().cell_styles = vec![cadcraft_doc::CellStyle::default(); count];
        assert!(ContentKey::of(&d, PickView::drawing()).is_none(), "nested list storage is checked before walking its payloads");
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
    #[test]
    fn an_edit_measures_only_the_changed_containers() {
        // After a model-only edit the index is rebuilt, but an unchanged entity's envelope is
        // reused by identity: only the container the edit touched is measured again.
        // Another test in the same process can load a font between the builds; that is a real
        // context change and correctly invalidates every envelope, so the attempt is repeated
        // until no font generation moves.
        let fonts = || (cadcraft_fonts::ttf::generation(), cadcraft_fonts::shx::generation());
        for _ in 0..20 {
            let before = fonts();
            let mut d = Drawing::new_metric();
            let mut block = Block::new("CONTAINER_BLOCK");
            block.entities.push(Entity::new(
                cadcraft_doc::Handle(0x9000),
                EntityKind::Text(cadcraft_doc::Text {
                    insert: v3(0.0, 0.0),
                    align_pt: None,
                    height: 1.0,
                    value: "V".into(),
                    rotation: 0.0,
                    width_factor: 1.0,
                    oblique: 0.0,
                    style: "Standard".into(),
                    halign: Default::default(),
                    valign: Default::default(),
                    backwards: false,
                    upside_down: false,
                }),
            ));
            block.entities.push(locked_picture(0x9F_0012));
            d.blocks.insert("CONTAINER_BLOCK".into(), Arc::new(block));
            for i in 0..5_000u64 {
                d.add(
                    &Space::Model,
                    Common::default(),
                    EntityKind::Insert(Insert { block: "CONTAINER_BLOCK".into(), insert: v3(i as f64 * 10.0, 0.0), ..Default::default() }),
                )
                .unwrap();
            }
            let view = PickView::drawing();
            let first = SpatialIndex::build(&d, &d.model);
            first.envelopes(&d, view);
            assert_eq!(first.content_measured(), 5_000, "the first build measures every container");
            let h = d.model.iter().next().unwrap().handle;
            d.modify_entity(h, |e| {
                if let EntityKind::Insert(i) = &mut e.kind {
                    i.insert.x += 1.0;
                }
            })
            .unwrap();
            let second = SpatialIndex::build_from(&d, &d.model, Some(&first));
            second.envelopes(&d, view);
            if before != fonts() {
                continue;
            }
            assert!(second.content_measured() <= 4, "only the changed container is measured again: {}", second.content_measured());
            return;
        }
        panic!("a font generation changed on every attempt");
    }

    #[test]
    fn an_empty_reference_keeps_its_stored_bounds_and_later_text_stays_findable() {
        // A reference that can reach no locked picture keeps its stored box: it is never
        // measured for displayed content and retains no envelope. A gated reference after a large
        // number of such references is still measured and found through its displayed text.
        let mut d = Drawing::new_metric();
        d.blocks.insert("SAMPLE_EMPTY_REFERENCE".into(), Arc::new(Block::new("SAMPLE_EMPTY_REFERENCE")));
        for _ in 0..MAX_CONTENT_ENVELOPES {
            d.add(&Space::Model, Common::default(), EntityKind::Insert(Insert { block: "SAMPLE_EMPTY_REFERENCE".into(), ..Default::default() }))
                .unwrap();
        }
        // A container that draws text, after the empty ones: its box must still be measured and
        // returned.
        let mut text_block = Block::new("SAMPLE_TEXT_REFERENCE");
        text_block.entities.push(Entity::new(
            cadcraft_doc::Handle(0x9A0000),
            EntityKind::Text(cadcraft_doc::Text {
                insert: Vec3::ZERO,
                align_pt: None,
                height: 2.0,
                value: "AFTER".into(),
                rotation: 0.0,
                width_factor: 1.0,
                oblique: 0.0,
                style: "Standard".into(),
                halign: Default::default(),
                valign: Default::default(),
                backwards: false,
                upside_down: false,
            }),
        ));
        text_block.entities.push(locked_picture(0x9F_0014));
        d.blocks.insert("SAMPLE_TEXT_REFERENCE".into(), Arc::new(text_block));
        let text_ref = d
            .add(
                &Space::Model,
                Common::default(),
                EntityKind::Insert(Insert { block: "SAMPLE_TEXT_REFERENCE".into(), insert: v3(50.0, 50.0), ..Default::default() }),
            )
            .unwrap();
        let text_index = d.model.iter().position(|e| e.handle == text_ref).expect("the text reference is in model space");
        let ix = SpatialIndex::build(&d, &d.model);
        let envelopes = ix.envelopes(&d, PickView::drawing());
        assert_eq!(envelopes.by_key.len(), 1, "only the gated reference retains a measured envelope");
        assert_eq!(ix.content_measured(), 1, "the empty references are not measured");
        let shown = envelopes.envelope(u32::try_from(text_index).unwrap()).expect("a later text reference is still measured and returned");
        assert!(shown.contains(Vec2::new(50.0, 50.0)), "the text reference's displayed box is where it draws: {shown:?}");
    }
}
