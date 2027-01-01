//! CADCraft rendering.
//!
//! [`build`] turns a drawing space into a [`DisplayList`]: world-space polylines, filled
//! triangles and points, each tagged with its top-level entity handle and resolved colour.
//! Linetypes, hatches, text, block references and dimensions are expanded here. The UI uploads
//! the list to the GPU; [`raster`] draws it on the CPU (PNG export, plot preview, tests).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod clip;
mod dim;
pub mod emf;
mod fill;
mod hatch;
mod linetype;
mod linetype_text;

/// A normalized sample of a linetype, including dots, text outlines and shape strokes,
/// using the same dash placement and glyph shaping as the drawing renderer.
/// The returned coordinates are in sample units, not the drawing's global scale.
pub fn linetype_preview(d: &cadcraft_doc::Drawing, lt: &cadcraft_doc::Linetype) -> Vec<Vec<cadcraft_geom::Vec2>> {
    use cadcraft_geom::Vec2;
    if lt.pattern.len() > 128 || lt.pattern.iter().any(|e| e.text.as_ref().is_some_and(|t| t.len() > 128)) {
        return Vec::new();
    }
    let period = lt.pattern_length();
    if lt.pattern.is_empty() {
        return vec![vec![Vec2::ZERO, Vec2::new(120.0, 0.0)]];
    }
    if !period.is_finite() || period <= 1e-12 {
        return Vec::new();
    }
    let scale = 40.0 / period;
    let pts = [Vec2::ZERO, Vec2::new(120.0, 0.0)];
    struct PreviewBudget(usize);
    impl linetype::Budget for PreviewBudget {
        fn take(&mut self, visits: usize) -> bool {
            if let Some(left) = self.0.checked_sub(visits) {
                self.0 = left;
                true
            } else {
                false
            }
        }
        fn refused(&mut self) {}
    }
    let mut strokes = linetype::apply(&pts, lt, scale, 0.0, &mut PreviewBudget(1024));
    for glyph in linetype_text::texts(d, &pts, lt, scale, 0.0, linetype::Layout::Open) {
        strokes.extend(glyph.strokes);
        strokes.extend(glyph.glyphs.into_iter().flatten());
    }
    strokes
}

mod loops;
mod mline;
mod outline;
pub mod paper;
pub mod pen;
mod plotstyle;
mod point;
pub mod raster;
mod reach;
mod text;
mod tolerance;
pub mod units;
mod wide;

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, Lineweight, Prim, Space};
use cadcraft_geom::{Bounds2, Mat3, Polyline, Vec2};
use pen::Pen;

pub use dim::{
    ArrowGeom, Arrowhead, DimGeometry, DimText, LineRole, TextColorRun, arrow, arrowhead, dimension_geometry, dimension_geometry_in,
    dimension_geometry_with, format_linear_value,
};
pub use fill::{FlatFill, flat_fill, triangulate_evenodd};
pub use hatch::{
    fill_loop_indices as hatch_fill_loop_indices, fill_loops as hatch_fill_loops, nesting_depths as hatch_nesting_depths, pattern_swatch,
    styled_loops as hatch_styled_loops, styled_loops_preserving_arcs as hatch_styled_loops_preserving_arcs,
    styled_loops_with_budget as hatch_styled_loops_with_budget,
};
pub use paper::{PAPER_SIZES, PaperSize, Sheet, paper_size, sheet};
pub use tolerance::{gdt_points, tolerance_in};

/// A resolved colour: its RGB, whether it is colour 7, and its index colour (0 = a true
/// colour), which picks the style of a colour-dependent plot style table.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ink {
    rgb: Rgb,
    aci7: bool,
    aci: u8,
}

/// Resolve `c` like [`Color::resolve`], noting whether it comes out as colour 7.
fn ink(c: Color, layer: Color, block: Color) -> Ink {
    // ByLayer / ByBlock left unresolved (layer or block colour itself logical) mean colour 7.
    let is7 = |c: Color| matches!(c, Color::ByLayer | Color::ByBlock | Color::Index(7));
    let aci7 = match c {
        Color::ByLayer => is7(layer),
        Color::ByBlock => is7(block),
        c => c == Color::Index(7),
    };
    let aci = match c {
        Color::ByLayer => layer,
        Color::ByBlock => block,
        c => c,
    };
    let aci = match aci {
        Color::Index(i) => i,
        Color::True(_) => 0,
        Color::ByLayer | Color::ByBlock => 7,
    };
    Ink { rgb: c.resolve(layer, block), aci7, aci }
}

/// The largest axis scale of a transform's linear part (its largest singular value): a length
/// `l` in the transform's own units measures at most `l * max_scale` after it, in any direction.
/// A uniform scale gives its factor, where [`Mat3::scale_factor`] gives the mean of the axes.
fn max_scale(m: &Mat3) -> f64 {
    let (a, b, c, d) = (m.a, m.b, m.c, m.d);
    let e = (a * a + b * b + c * c + d * d) / 2.0;
    let f = (((a * a + b * b - c * c - d * d) / 2.0).powi(2) + (a * c + b * d).powi(2)).sqrt();
    let s = (e + f).max(0.0).sqrt();
    if s.is_finite() { s } else { 0.0 }
}

/// Graphics state inherited through block references.
#[derive(Clone)]
struct Ctx<'a> {
    d: &'a Drawing,
    xf: Mat3,
    block_color: Color,
    block_layer: Option<String>,
    block_lw: Lineweight,
    block_ltype: String,
    depth: usize,
    top: Handle,
    /// Layers frozen in the viewport being drawn.
    frozen: &'a [String],
    /// Built as loose entities ([`build_entities_in_viewport`]: for a selection, a highlight or a
    /// preview) and not to draw a viewport: a point on the layer Defpoints that is a part of a
    /// block is then kept whatever layers are given as frozen
    /// ([`cadcraft_doc::point_on_defpoints`]).
    selecting: bool,
    /// Per-viewport layer colour overrides of the viewport being drawn.
    vp_colors: &'a [(String, Color)],
    /// Extra linetype scale for model space seen through a viewport: 1 / viewport scale when
    /// `PSLTSCALE` is on (dashes keep their paper-space length at any viewport scale), else 1.
    lt_factor: f64,
    /// The window block contents are culled to (model space seen through a layout viewport or
    /// plotted over a window, a pick near a point): an object of a block that cannot reach it is
    /// not built (#1719). `None`: nothing is culled.
    cull: Option<&'a Cull<'a>>,
    /// Named plot style (table index) of the block reference being expanded, for `ByBlock`.
    block_pstyle: Option<usize>,
    /// Transparency (percent) of the block reference being expanded, for `ByBlock`.
    block_transparency: u8,
    /// The block whose contents are being drawn (`None` at the top level): a dimension in it whose
    /// own block leads back to it is drawn from its definition points (see [`loops`]).
    block: Option<&'a cadcraft_doc::Block>,
    /// The entities drawn are a dimension's block: its POINT objects are the dimension's
    /// definition points, drawn as dots whatever the point style (`PDMODE`).
    dim_block: bool,
    /// The entities drawn are proxy graphics: a text in them may lean further than ordinary text, as the matrices
    /// of the picture turn and stretch it.
    proxy: bool,
}

impl Ctx<'_> {
    /// A layer's colour, honouring the viewport's override.
    fn layer_color(&self, name: &str) -> Option<Color> {
        if let Some((_, c)) = self.vp_colors.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Some(*c);
        }
        self.d.layer(name).map(|l| l.color)
    }
}

struct Builder<'a> {
    list: DisplayList,
    opts: &'a Options,
    /// Plotting: skip layers marked "do not plot".
    plotting: bool,
    /// Selection-only: keep what an object draws straight and leave curves out, rather than
    /// drawing their chords (see [`build_straight_entities_in_viewport`]).
    straight: bool,
    /// The plot style table drawn with.
    styles: Option<&'a plotstyle::Styler>,
    /// Named plot style (table index) of the entity being drawn.
    named: Option<usize>,
    /// The block-expansion budget shared by the parts of a list built in parallel.
    shared_budget: Option<&'a std::sync::atomic::AtomicUsize>,
    /// Transparency (percent) of the entity being drawn, with its locked-layer or REFEDIT fade.
    transparency: u8,
    /// Its own transparency, without the fade: what its masks draw with (see [`Builder::mask`]).
    own_transparency: u8,
    /// Points (polyline vertices and triangle corners) the whole build has charged so far, shared
    /// by every part of it: the parts built in parallel, XCLIP parts and viewport contents.
    points: &'a std::sync::atomic::AtomicUsize,
    /// Points of plotted text strokes the whole build has read to choose the ones it keeps, shared
    /// like `points`, which counts only those kept (see [`THINNED_PER_POINT`]).
    thinned: &'a std::sync::atomic::AtomicUsize,
    /// The most points the build may hold: [`MAX_DISPLAY_POINTS`] (less in tests).
    max_points: usize,
    /// Primitives the whole build has charged so far, shared like `points`.
    prims: &'a std::sync::atomic::AtomicUsize,
    /// The most primitives the build may hold: [`MAX_DISPLAY_PRIMS`] (less in tests).
    max_prims: usize,
    /// Dash pattern elements the whole build has laid out so far, shared like `points`.
    dashes: &'a std::sync::atomic::AtomicUsize,
    /// The most dash pattern elements the build may lay out: [`MAX_DASH_ELEMENTS`] (less in tests).
    max_dashes: usize,
    /// The loops of the drawing's block graph, worked out once for the whole build when a search
    /// near a dimension's block does not settle whether it leads back (see [`loops`]).
    loops: &'a std::sync::OnceLock<loops::BlockLoops>,
    /// While a reference is edited in place: what is drawn faded ([`Fade::of`]).
    fade: Option<&'a Fade>,
    /// The picture key of each OLE object met so far by this builder, by the address of its tags: a key hashes the whole
    /// object, and the entities of a block are the same ones in every copy of it.
    ole_keys: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<(usize, usize, usize), Option<cadcraft_doc::OleKey>>>>,
    /// `pipeline::bounds_context` of the drawing, worked out once for a windowed screen build.
    bounds_context: Option<u64>,
}

/// While a reference is edited in place (REFEDIT), everything outside the working set is drawn
/// faded by XFADECTL percent on screen. Built once per display list: a lookup per object drawn
/// would scan the working set each time.
struct Fade {
    working: std::collections::HashSet<Handle>,
    percent: u8,
}

impl Fade {
    fn of(d: &Drawing) -> Option<Fade> {
        let r = d.refedit.as_ref()?;
        let percent = u8::try_from(d.header.i64("XFADECTL", 50).clamp(0, 90)).unwrap_or(50);
        Some(Fade { working: r.items.iter().map(|i| i.copy).collect(), percent })
    }
}

/// The window a build culls block contents to, and a model-space plot its top-level objects too, in
/// the space a context's `xf` maps to (paper units for model space seen through a viewport), with
/// the block bounds it has measured: a plain shape ([`Cull::boxed`]) whose box, through the
/// transform it is drawn with, misses the window is not built, where it used to be built whole and
/// clipped away (#1719), unless it draws past its box (text or shapes of its linetype, wide ends
/// from a plot style: `draws_past_box` in `blocks.rs`). A spline with a conservative sample box
/// ([`spline_cull_box`]) is also culled. Anything else is drawn as before, a block reference
/// having its own shapes culled in turn, except that the attributes of an arrayed reference are
/// left out of the copies where they miss the window; an object it can't measure is built.
struct Cull<'a> {
    /// Called with each object [`Cull::reaches`] is asked about: a test cancels the build from it.
    #[cfg(test)]
    reach_hook: Option<Box<dyn Fn(&Entity)>>,
    d: &'a Drawing,
    /// `None` culls nothing: an empty window, or one whose corners overflow in the target space.
    win: Option<Bounds2>,
    /// The block bounds measured so far, for the drawing `d` (unchanged while it is built).
    blocks: std::cell::RefCell<cadcraft_doc::BlockBoundsCache<'a>>,
    /// The room the dimensions in blocks take past the block bounds ([`dimension_room`]), measured
    /// so far for `d`.
    room: std::cell::RefCell<DimensionRoom>,
    /// Whether some linetype of `d` has text or shapes: without one (and without a plot style
    /// that may draw past a box) no object needs a check for its decorations.
    decorated_linetypes: bool,
    /// The boxes of block objects measured by earlier builds ([`BlockBoxes`]), when the caller
    /// keeps them.
    kept: Option<std::cell::RefCell<&'a mut BlockBoxes>>,
}

/// The boxes [`Cull`] measures of the objects in block definitions, kept from one build to the
/// next by a caller that builds the same block references again and again ([`build_entities_near`]
/// for a pick near the cursor), with an R-tree of them per block: measuring every polyline of a
/// block of a hundred thousand vertices, or even reading the box of each of the 180,000 objects
/// of another, on each build was most of what such a pick cost. Keyed by the block definition
/// (its address), checked against its contents ([`cadcraft_doc::EntityStore::content_token`]), so
/// a set holds only while those definitions are alive: the caller keeps one no longer than that.
/// It holds no object, only places and boxes: some 70 bytes an object of the blocks drawn.
#[derive(Default)]
pub struct BlockBoxes {
    blocks: std::collections::HashMap<usize, BlockIndex>,
    /// How many builds have used the set: the number of the last one ([`BlockIndex::used`]).
    builds: u64,
    /// `builds` when the current pick began, and when the one before it did
    /// ([`BlockBoxes::begin_pick`]), for [`BlockBoxes::trim`].
    pick_from: u64,
    previous_from: u64,
}

impl BlockBoxes {
    /// About how many bytes the boxes and their trees hold: a caller that keeps them counts them,
    /// as they grow with each block first met.
    pub fn bytes(&self) -> usize {
        self.blocks.values().map(BlockIndex::bytes).sum()
    }

    /// Marks the start of a pick: the builds that follow, up to the next call, are one pick's,
    /// however many references it tests ([`BlockBoxes::trim`] spares the blocks of this pick and
    /// the one before it while the set is within its `max`). A caller that builds near a point and
    /// keeps the set calls it once per pick; without it the set takes everything built to be one
    /// pick.
    pub fn begin_pick(&mut self) {
        self.previous_from = self.pick_from;
        self.pick_from = self.builds;
    }

    /// Lets go of whole blocks, the longest unused first, while the set takes more than `idle`
    /// bytes: those that neither the current pick nor the one before it
    /// ([`BlockBoxes::begin_pick`]) used, and, while it takes more than `max` bytes in all, those
    /// they used too. The blocks under a resting or slowly moving cursor are used by every pick
    /// there, however many of them a pick tests: letting go of one of them for another would
    /// measure each of them again on every move.
    pub fn trim(&mut self, idle: usize, max: usize) {
        let mut bytes = self.bytes();
        // Within `max` with every block in use none goes, so there is nothing to sort.
        if bytes <= idle || (bytes <= max && self.blocks.values().all(|ix| ix.used > self.previous_from)) {
            return;
        }
        // Sorted once, longest unused first: removing a block leaves the order of the others.
        let mut order: Vec<(u64, usize, usize)> = self.blocks.iter().map(|(&key, ix)| (ix.used, key, ix.bytes())).collect();
        order.sort_unstable();
        let mut dropped = false;
        for (used, key, size) in order {
            if bytes <= idle || (bytes <= max && used > self.previous_from) {
                break;
            }
            bytes -= size;
            self.blocks.remove(&key);
            dropped = true;
        }
        if dropped {
            // The table keeps its room for the most blocks it held, which `bytes` doesn't count.
            self.blocks.shrink_to_fit();
        }
    }
}

/// [`BlockBoxes`] of one block definition: the box [`Cull`] tests of each of its objects by place
/// (`None`: it may draw past any box known of it), those with a box in an R-tree, and the places
/// of the others, which every build visits.
struct BlockIndex {
    token: u64,
    boxes: Vec<Option<Bounds2>>,
    tree: rstar::RTree<PlacedBox>,
    unboxed: Vec<usize>,
    /// The number of the last build that looked here ([`BlockBoxes::builds`]).
    used: u64,
}

/// A box in a [`BlockIndex`]'s tree with the place of its object.
type PlacedBox = rstar::primitives::GeomWithData<rstar::primitives::Rectangle<[f64; 2]>, usize>;

impl BlockIndex {
    fn bytes(&self) -> usize {
        use std::mem::{size_of, size_of_val};
        // The tree has a node for each box and, six to a node, at most about a third as many above.
        let nodes = self.tree.size() + self.tree.size() / 3 + 1;
        size_of::<(usize, BlockIndex)>() + size_of_val(&*self.boxes) + size_of_val(&*self.unboxed) + nodes * size_of::<rstar::RTreeNode<PlacedBox>>()
    }
}

/// `win` mapped back through `xf`: a box that holds every point `xf` maps into `win` as it is
/// computed, rounding included. At coordinates of 1e15 a point's image is off by a tenth of a
/// unit and more, so the exact inverse can miss a point that is drawn in `win`; the box is widened
/// by a bound on that error and on the inverse's own. `None` when `xf` can't be undone, or only
/// with an error of the size of the result (scales far apart or a near-singular shear).
fn window_before(xf: &Mat3, win: &Bounds2) -> Option<Bounds2> {
    let inv = xf.inverse()?;
    // How far the determinant's terms cancel, and so how many digits the inverse has lost.
    let terms = (xf.a * xf.d).abs() + (xf.b * xf.c).abs();
    let lost = terms / xf.det().abs();
    if !lost.is_finite() || lost > 1e6 {
        return None;
    }
    let local = Bounds2::from_points(win.corners().map(|c| inv.apply(c)));
    let largest = |b: &Bounds2| (b.min.x.abs().max(b.max.x.abs()), b.min.y.abs().max(b.max.y.abs()));
    let ((wx, wy), (lx, ly)) = (largest(win), largest(&local));
    // The size of what is added up to map a point of `local` forward, on each axis of `win`, then
    // back: each sum is off by a few units in the last place of its largest term.
    let ex = (xf.a * lx).abs() + (xf.c * ly).abs() + xf.e.abs() + wx;
    let ey = (xf.b * lx).abs() + (xf.d * ly).abs() + xf.f.abs() + wy;
    let off = 16.0 * f64::EPSILON * lost;
    let pad = Vec2::new(
        off * ((inv.a * ex).abs() + (inv.c * ey).abs() + inv.e.abs() + lx),
        off * ((inv.b * ex).abs() + (inv.d * ey).abs() + inv.f.abs() + ly),
    );
    let wide = Bounds2::new(local.min - pad, local.max + pad);
    (wide.min.is_finite() && wide.max.is_finite()).then_some(wide)
}

/// Whether linetype `lt` has text or shape elements, drawn outside the line they decorate.
pub(crate) fn decorated(lt: &cadcraft_doc::Linetype) -> bool {
    lt.pattern.iter().any(|el| el.text.is_some() || el.shape.is_some())
}

/// Whether the basis functions of the valid spline `s` add up to 1 wherever it is evaluated, so
/// that each sample is a convex combination of its control points. The evaluator divides by sums
/// of knot differences, each about the width of the span being evaluated, and by the sum of the
/// basis functions, and takes a sum of at most 1e-300 as zero, or one that overflows to infinity,
/// as the differences of a knot vector spanning more than `f64::MAX` do: a sample is then the
/// unnormalised sum, a point such as the origin that the control box does not hold. So the span
/// at the end of the domain and each span of the domain of positive width must be wider than `MIN_SPAN`, well
/// above 1e-300 because the evaluator's differences are rounded and can come out a few ulps under
/// the span's width, and the knots' range finite with room to spare. A spline that is not valid is
/// drawn as its control polygon, which the box holds. Only a spline without weights is culled by
/// its box (weights can overflow or underflow the weighted sum the same way); see
/// [`Cull::reaches`].
fn knots_normalise(s: &cadcraft_geom::Spline) -> bool {
    const MIN_SPAN: f64 = 1e-200;
    if !s.is_valid() {
        return true;
    }
    let range = s.knots.last().copied().unwrap_or(0.0) - s.knots.first().copied().unwrap_or(0.0);
    if !(range.is_finite() && range <= f64::MAX / 2.0) {
        return false;
    }
    let Some(domain) = s.knots.get(s.degree..=s.control.len()) else { return false };
    let wide = |w: &[f64]| matches!(w, [a, b] if b - a > MIN_SPAN);
    let positive = |w: &[f64]| matches!(w, [a, b] if b - a > 0.0);
    domain.windows(2).last().is_some_and(wide) && domain.windows(2).filter(|w| positive(w)).all(wide)
}

/// A conservative box for the rounded samples of a spline, not just its exact curve.
fn spline_cull_box(s: &cadcraft_geom::Spline) -> Option<Bounds2> {
    // Limit the error bound to a small, unweighted sum. The knot guard keeps the
    // evaluator on its normalized path; other splines are built and clipped.
    if !s.weights.is_empty() || s.degree > 16 || !knots_normalise(s) {
        return None;
    }
    let mut bounds = Bounds2::EMPTY;
    for &point in &s.control {
        // Leave headroom for the numerator and for expanding the bounds.
        if !point.is_finite() || point.x.abs().max(point.y.abs()) > 1e100 {
            return None;
        }
        bounds.add(point);
    }
    if bounds.is_empty() {
        return None;
    }
    // Both sums use the same nonnegative weights. Budget rounding in at most 17
    // products and additions, the weight sum and division. The unit floor also
    // covers underflow in a product before division by the weight sum.
    let pad = |low: f64, high: f64| 128.0 * f64::EPSILON * low.abs().max(high.abs()).max(1.0);
    let x = pad(bounds.min.x, bounds.max.x);
    let y = pad(bounds.min.y, bounds.max.y);
    // Expand before transforming: translating a large block origin away can make
    // a few local ULPs large compared with the paper viewport.
    Some(Bounds2 {
        min: Vec2::new((bounds.min.x - x).next_down(), (bounds.min.y - y).next_down()),
        max: Vec2::new((bounds.max.x + x).next_up(), (bounds.max.y + y).next_up()),
    })
}

impl<'a> Cull<'a> {
    /// Culling drawing `d` to model window `win` drawn through `xf`. A window whose corners don't
    /// all stay finite through `xf` culls nothing: the box of those that do covers only part of it.
    #[cfg(test)]
    fn new(d: &'a Drawing, win: Bounds2, xf: &Mat3) -> Self {
        Self::with(d, win, xf, d.linetypes.iter().any(decorated))
    }

    /// [`Cull::new`] with `decorated_linetypes` (whether some linetype of `d` is decorated) worked
    /// out once by the caller, which makes many of them for one drawing.
    fn with(d: &'a Drawing, win: Bounds2, xf: &Mat3, decorated_linetypes: bool) -> Self {
        let corners = win.corners().map(|c| xf.apply(c));
        let win = (!win.is_empty() && corners.iter().all(|c| c.is_finite())).then(|| Bounds2::from_points(corners));
        Cull {
            #[cfg(test)]
            reach_hook: None,
            d,
            win,
            blocks: std::cell::RefCell::new(Default::default()),
            room: std::cell::RefCell::new(Default::default()),
            decorated_linetypes,
            kept: None,
        }
    }

    /// The box of what `e` draws at nesting depth `depth` ([`cadcraft_doc::entity_bounds`]).
    fn bounds(&self, e: &Entity, depth: usize) -> Bounds2 {
        cadcraft_doc::entity_bounds_cached(self.d, e, depth, &mut self.blocks.borrow_mut())
    }

    /// Whether `e`, drawn at nesting depth `depth` through `xf`, may reach the window: false only
    /// for a plain shape (a spline by its control points, a polyline with width by its box grown by
    /// its mitred corners) whose box is known and, mapped whole through `xf`, misses it.
    fn reaches(&self, e: &Entity, xf: &Mat3, depth: usize) -> bool {
        #[cfg(test)]
        if let Some(hook) = &self.reach_hook {
            hook(e);
        }
        let Some(win) = self.win else { return true };
        Self::box_reaches(self.cull_box(e, depth), xf, &win)
    }

    /// [`Cull::reaches`] of the object at `at` in block `blk`, its box taken from the caller's
    /// [`BlockBoxes`] when there are some ([`Cull::near_objects`] measured it).
    fn reaches_in(&self, blk: &cadcraft_doc::Block, at: usize, e: &Entity, xf: &Mat3, depth: usize) -> bool {
        let Some(kept) = &self.kept else { return self.reaches(e, xf, depth) };
        #[cfg(test)]
        if let Some(hook) = &self.reach_hook {
            hook(e);
        }
        let Some(win) = self.win else { return true };
        let known = kept
            .borrow()
            .blocks
            .get(&(std::ptr::from_ref(blk) as usize))
            .filter(|ix| ix.token == blk.entities.content_token())
            .and_then(|ix| ix.boxes.get(at).copied());
        let eb = known.unwrap_or_else(|| self.cull_box(e, depth));
        Self::box_reaches(eb, xf, &win)
    }

    /// The objects of block `blk`, drawn through `xf` at depth `depth`, that may reach the window,
    /// with their places, in draw order: those whose box ([`Cull::cull_box`]) meets the window
    /// mapped back into the block, found in its R-tree ([`BlockBoxes`], made on first use), and
    /// those with no box. An object drawn inside the window meets it there, so none is left out
    /// that draws there; [`Cull::reaches_in`] still tests each as before. `None` without kept
    /// boxes or a window, or through a transform that can't be undone: then each is tested. So too
    /// when `cancelled`, asked before each object read to make the tree: then no tree is kept.
    /// Making it is the only time all the objects are read, and happens once for a block however
    /// many references and copies draw it, so it isn't charged to [`MAX_BLOCK_EXPANSION`]: charged,
    /// a block of about that many objects would leave nothing to draw what is near with.
    fn near_objects<'b>(
        &self,
        blk: &'b cadcraft_doc::Block,
        xf: &Mat3,
        depth: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<Vec<(usize, &'b std::sync::Arc<Entity>)>> {
        let kept = self.kept.as_ref()?;
        let win = self.win?;
        let local = window_before(xf, &win)?;
        let key = std::ptr::from_ref(blk) as usize;
        let token = blk.entities.content_token();
        let mut kept = kept.borrow_mut();
        if kept.blocks.get(&key).is_none_or(|ix| ix.token != token) {
            let mut boxes: Vec<Option<Bounds2>> = Vec::with_capacity(blk.entities.len());
            for e in blk.entities.iter() {
                if cancelled() {
                    return None;
                }
                boxes.push(
                    self.cull_box(e, depth)
                        .or_else(|| Self::drawn_text_box(self.d, e))
                        .filter(|b| !b.is_empty() && b.min.is_finite() && b.max.is_finite()),
                );
            }
            let unboxed = boxes.iter().enumerate().filter(|(_, b)| b.is_none()).map(|(i, _)| i).collect();
            let tree = rstar::RTree::bulk_load(
                boxes
                    .iter()
                    .enumerate()
                    .filter_map(|(i, b)| {
                        b.map(|b| PlacedBox::new(rstar::primitives::Rectangle::from_corners([b.min.x, b.min.y], [b.max.x, b.max.y]), i))
                    })
                    .collect(),
            );
            kept.blocks.insert(key, BlockIndex { token, boxes, tree, unboxed, used: 0 });
        }
        let build = kept.builds;
        let ix = kept.blocks.get_mut(&key)?;
        ix.used = build;
        let found = ix.tree.locate_in_envelope_intersecting(rstar::AABB::from_corners([local.min.x, local.min.y], [local.max.x, local.max.y]));
        let mut places: Vec<usize> = found.map(|g| g.data).chain(ix.unboxed.iter().copied()).collect();
        places.sort_unstable();
        objects_at(&blk.entities, places)
    }

    /// Whether box `eb` (`None`: not known, so it may reach anywhere) mapped through `xf` reaches
    /// `win`.
    fn box_reaches(eb: Option<Bounds2>, xf: &Mat3, win: &Bounds2) -> bool {
        let Some(eb) = eb else { return true };
        if eb.is_empty() {
            return true;
        }
        let corners = eb.corners().map(|c| xf.apply(c));
        corners.iter().any(|c| !c.is_finite()) || Bounds2::from_points(corners).intersects(win)
    }

    /// For [`BlockBoxes`], the box of what the text `e` in a block draws, measured once by drawing
    /// it (its box is otherwise only estimated, so every build drew and laid it out again: 30 ms
    /// for one MTEXT on each move of the cursor). In a block a text draws the same wherever the
    /// block is placed (an annotative one is scaled only at the top level), so not one that is
    /// annotative.
    fn drawn_text_box(d: &Drawing, e: &Entity) -> Option<Bounds2> {
        if !matches!(e.kind, EntityKind::Text(_) | EntityKind::MText(_)) || cadcraft_doc::is_annotative(e) {
            return None;
        }
        Self::drawn_box(d, e)
    }

    /// The box of what `e` draws on its own, without the text and shapes of its linetype, measured
    /// by drawing it and widened by a fiftieth of its size for the detail it is drawn at. `None`
    /// for one that draws nothing here (on a layer turned off), which may draw where its block is.
    fn drawn_box(d: &Drawing, e: &Entity) -> Option<Bounds2> {
        let list = pipeline::build_entities_in_viewport(d, std::iter::once(e), &Options { linetypes: false, ..Default::default() }, &[]);
        // Every primitive's points: strokes (SHX letters, underlines) and fills (TrueType letters).
        let b = Bounds2::from_points(list.prims.iter().flat_map(|p| list.points(p).iter().copied()));
        (!b.is_empty()).then(|| b.expand((b.max - b.min).len() / 50.0))
    }

    /// The box [`Cull::reaches`] tests of `e` at nesting depth `depth`, in the coordinates it is
    /// drawn in: `None` for an object that may draw past any box known of it.
    fn cull_box(&self, e: &Entity, depth: usize) -> Option<Bounds2> {
        Self::shape_box(e, || self.bounds(e, depth))
    }

    /// The box of what the shape `e` draws, `bounds` being the document's box of it; `None` for an
    /// object that may draw past any box known of it.
    fn shape_box(e: &Entity, bounds: impl FnOnce() -> Bounds2) -> Option<Bounds2> {
        Some(match &e.kind {
            // The sampled entity box can miss a bulge. Use a conservative
            // control-point box or retain the spline for ordinary clipping.
            EntityKind::Spline(s) => spline_cull_box(s)?,
            _ if Self::boxed(e) => bounds(),
            // A polyline with width draws its band, which its box holds, and mitred corners,
            // each at most `MITER_LIMIT` half widths from its vertex (`fill::corner`).
            EntityKind::LwPolyline(p) => {
                let half = std::iter::once(p.const_width)
                    .chain(p.vertices.iter().flat_map(|v| [v.start_width, v.end_width]))
                    .map(|w| if w.is_finite() && w > 0.0 { w / 2.0 } else { 0.0 })
                    .fold(0.0, f64::max);
                let reach = half * pen::MITER_LIMIT;
                if !reach.is_finite() {
                    return None;
                }
                bounds().expand(reach)
            }
            _ => return None,
        })
    }

    /// Whether `e` draws inside its box ([`cadcraft_doc::entity_bounds`]): a plain shape, its box
    /// taken from its own geometry (a hatch from its boundary). Not a polyline with a width, whose
    /// mitred corners reach past the box of its segments; not a nested reference or anything else
    /// drawn from a block (a block's box leaves out the rays, lines without end and references
    /// scaled past `f64::MAX` it holds); not text, whose box is estimated (wrapped MTEXT runs below
    /// it); not a point, whose symbol is larger; not a spline, whose box is sampled (see
    /// [`Cull::reaches`]).
    fn boxed(e: &Entity) -> bool {
        matches!(
            e.kind,
            EntityKind::Line(_)
                | EntityKind::Circle(_)
                | EntityKind::Arc(_)
                | EntityKind::Ellipse(_)
                | EntityKind::Hatch(_)
                | EntityKind::Solid(_)
                | EntityKind::Trace(_)
                | EntityKind::Face3d(_)
                | EntityKind::PolyfaceMesh(_)
                | EntityKind::Region(_)
        ) || matches!(&e.kind, EntityKind::LwPolyline(p) if p.const_width == 0.0 && p.vertices.iter().all(|v| v.start_width == 0.0 && v.end_width == 0.0))
    }
}

/// Upper bound on the block contents drawn per display list (each block reference, MINSERT copy
/// and entity drawn inside a block counts one). Nested, self-referencing or arrayed block
/// references in a hostile file would otherwise expand exponentially (`MAX_BLOCK_DEPTH` only
/// bounds the depth); past the limit the remaining block contents are not drawn.
pub const MAX_BLOCK_EXPANSION: usize = 2_000_000;

/// Upper bound on the points (polyline vertices plus triangle corners) one display list holds.
/// [`MAX_BLOCK_EXPANSION`] counts objects, not their size: two million copies of one finely
/// tessellated circle, or of a block of hatches and filled text, would otherwise build billions
/// of points and end the process when memory runs out. Past the limit the remaining objects are
/// not drawn and [`DisplayList::truncated`] is set. At 16 bytes a point this is 1 GiB, sixteen
/// times the [`cadcraft_geom::MAX_TESSELLATED_POINTS`] one polyline may sample; a large real
/// drawing (a million objects with tens of thousands of texts, drawn at screen detail or in full
/// for a plot) is expected to hold a few tens of millions.
pub const MAX_DISPLAY_POINTS: usize = 64_000_000;

/// How many points of stroke-font text a plot may read for each point its list may hold. Thinned
/// text ([`Options::thin_text`]) holds fewer points than it reads, so [`MAX_DISPLAY_POINTS`] alone
/// would bound the list but not the work. A stroke of the built-in font's letters and digits has
/// under six points on average and keeps two or more, so ordinary text fills the list long before
/// it gets here.
const THINNED_PER_POINT: usize = 8;

/// Upper bound on the primitives one display list holds. Each primitive is charged at least one
/// point, so on a 64-bit target [`MAX_DISPLAY_POINTS`] bounds them already and this is the same
/// number. A 32-bit target (the web build) has 2 GiB per allocation and 4 GiB in all: at 40 bytes
/// a primitive, a list of more than 2^25 one-point primitives (a dotted linetype) needed more than
/// 2 GiB when its primitive vector grew, and the build panicked with "capacity overflow" (#1603).
/// There a list holds at most 2^24 primitives (640 MiB of them), below that limit to leave room
/// for the canvas's vertex data and for the next list, built while this one is still shown. Past
/// the limit nothing more is drawn and [`DisplayList::truncated`] is set.
pub const MAX_DISPLAY_PRIMS: usize = if usize::BITS >= 64 { MAX_DISPLAY_POINTS } else { 1 << 24 };

// A vector holding the most primitives (or points) a list may hold can still double without
// passing `isize::MAX` bytes, the most one allocation can take; the wasm build checks this for
// 32-bit memory.
const _: () = assert!(MAX_DISPLAY_PRIMS <= isize::MAX as usize / 2 / std::mem::size_of::<DPrim>());
const _: () = assert!(MAX_DISPLAY_POINTS <= isize::MAX as usize / 2 / std::mem::size_of::<Vec2>());
const _: () = assert!(MAX_DISPLAY_PRIMS <= isize::MAX as usize / 2 / std::mem::size_of::<Pen>());
// Plotted text and images hold at most one entry per primitive and grow one push at a time, so by
// doubling from a power of two: the most they reach is the power of two at or above the limit.
const _: () = assert!(MAX_DISPLAY_PRIMS.next_power_of_two() <= isize::MAX as usize / std::mem::size_of::<PlotText>());
const _: () = assert!(MAX_DISPLAY_PRIMS.next_power_of_two() <= isize::MAX as usize / std::mem::size_of::<DImage>());

/// Upper bound on the dash pattern elements one dashed run (a line, an arc, a polyline segment or
/// a PLINEGEN polyline) is laid out over: a longer pattern repeated more often is drawn
/// continuous, and [`DisplayList::undashed`] counts it. A plot keeps the dashes of a run of any
/// number of periods up to this (#1069).
pub const MAX_RUN_DASH_ELEMENTS: usize = 2_000_000;

/// Upper bound on the dash pattern elements one display list lays out over all its dashed runs.
/// Each run may visit up to [`MAX_RUN_DASH_ELEMENTS`], and a pattern of mostly gaps visits many
/// elements for each point it draws, so a small file of many long lines walked millions of
/// elements per line with nothing to stop it, [`MAX_DISPLAY_POINTS`] included (#1923). The limit is
/// as many elements as the list may hold points: a dash and its gap make about one point per
/// element, so a drawing whose dashes fit the point budget keeps them. Past it later dashed runs
/// are drawn continuous, and [`DisplayList::undashed`] counts them.
pub const MAX_DASH_ELEMENTS: usize = 64_000_000;

impl<'a> Builder<'a> {
    /// `color` and `lw` as the plot style table prints them.
    fn styled(&self, color: Ink, lw: f32) -> (Ink, f32) {
        match self.styles {
            Some(s) => s.apply(color, self.named, lw, self.opts.lineweights),
            None => (color, lw),
        }
    }
    /// Record the end, join and fill style `color` prints with for the primitive pushed next.
    fn note_pen(&mut self, color: Ink) {
        let Some(s) = self.styles else { return };
        let pen = s.pen(color, self.named);
        if !pen.is_object() {
            let i = self.list.prims.len();
            self.list.pens.resize(i, Pen::default());
            self.list.pens.push(pen);
        }
    }
    fn polyline(&mut self, ctx: &Ctx, color: Ink, lw: f32, pts: &[Vec2]) {
        if pts.len() < 2 || !self.charge(pts.len()) {
            return;
        }
        self.note_pen(color);
        let (color, lw) = self.styled(color, lw);
        self.push_polyline(ctx, color, lw, pts);
    }
    /// A one-pixel line in `color` as the plot style prints it, without the style's lineweight
    /// or pen: the centre line drawn on screen over a thin wide polyline.
    fn hairline(&mut self, ctx: &Ctx, color: Ink, pts: &[Vec2]) {
        if pts.len() < 2 || !self.charge(pts.len()) {
            return;
        }
        let (color, _) = self.styled(color, 0.0);
        self.push_polyline(ctx, color, 0.0, pts);
    }
    /// Push a polyline already charged to the point budget by the caller.
    fn push_polyline(&mut self, ctx: &Ctx, color: Ink, lw: f32, pts: &[Vec2]) {
        let (Ok(start), Ok(len)) = (u32::try_from(self.list.verts.len()), u32::try_from(pts.len())) else { return };
        for p in pts {
            let q = ctx.xf.apply(*p);
            self.list.bounds.add(q);
            self.list.verts.push(q);
        }
        self.list.prims.push(DPrim {
            handle: ctx.top,
            color: color.rgb,
            aci7: color.aci7,
            lw,
            transparency: self.transparency,
            kind: Kind::Polyline,
            start,
            len,
        });
    }
    /// The pixels of image `i` over its rectangle, cut to its clip boundary.
    fn image(&mut self, ctx: &Ctx, color: Ink, object: Handle, i: &cadcraft_doc::Image, raster: &std::sync::Arc<cadcraft_doc::Raster>) {
        // Where the entity puts its picture: the top-left corner, and one of its pixels to the
        // right and down.
        let top_left = ctx.xf.apply(i.insert.xy() + i.v.xy() * i.size.y);
        let right = ctx.xf.apply_vec(i.u.xy());
        let down = ctx.xf.apply_vec(i.v.xy() * -1.0);
        let clip = image_clip(i, |q| top_left + right * q.x + down * q.y);
        // The file found can have another pixel count than the entity records: its pixels are
        // stretched over the same rectangle.
        let img = DImage {
            raster: raster.clone(),
            origin: top_left,
            right: right * (i.size.x / f64::from(raster.width())),
            down: down * (i.size.y / f64::from(raster.height())),
            clips: clip.into_iter().collect(),
            fade: i.fade.min(100),
            tone: display::Tone { brightness: i.brightness.min(100), contrast: i.contrast.min(100) },
            object,
        };
        let corners = img.corners();
        if !corners.iter().all(|q| q.x.is_finite() && q.y.is_finite()) {
            return;
        }
        let (Ok(index), Ok(start)) = (u32::try_from(self.list.images.len()), u32::try_from(self.list.verts.len())) else { return };
        if !self.charge(corners.len()) {
            return;
        }
        for q in corners {
            self.list.bounds.add(q);
            self.list.verts.push(q);
        }
        self.list.images.push(img);
        self.list.prims.push(DPrim {
            handle: ctx.top,
            color: color.rgb,
            aci7: color.aci7,
            lw: 0.0,
            transparency: self.transparency,
            kind: Kind::Image { index },
            start,
            len: 4,
        });
    }
    /// Make primitive `n`, just drawn, a mask (if it was drawn). A mask draws with the object's
    /// own transparency, never with a locked-layer or REFEDIT fade: a faded mask still hides what
    /// is under it.
    fn mask(&mut self, n: usize) {
        let own = self.own_transparency;
        if let Some(p) = self.list.prims.get_mut(n) {
            p.kind = Kind::Mask;
            p.transparency = own;
        }
    }
    fn tris(&mut self, ctx: &Ctx, color: Ink, tris: &[Vec2]) {
        self.tris_at(ctx, color, tris, ctx.xf);
    }
    fn tris_at(&mut self, ctx: &Ctx, color: Ink, tris: &[Vec2], xf: Mat3) {
        if tris.len() < 3 {
            return;
        }
        let (Ok(start), Ok(len)) = (u32::try_from(self.list.tris.len()), u32::try_from(tris.len())) else { return };
        if !self.charge(tris.len()) {
            return;
        }
        self.note_pen(color);
        let (color, _) = self.styled(color, 0.0);
        for p in tris {
            let q = xf.apply(*p);
            self.list.bounds.add(q);
            self.list.tris.push(q);
        }
        self.list.prims.push(DPrim {
            handle: ctx.top,
            color: color.rgb,
            aci7: color.aci7,
            lw: 0.0,
            transparency: self.transparency,
            kind: Kind::Tris,
            start,
            len,
        });
    }
    /// The triangles of the even-odd region bounded by `loops` ([`fill::triangulate_evenodd`]),
    /// marking the list truncated when a cap left part of the region out of them (#3636).
    fn region_tris(&mut self, loops: &[Vec<Vec2>]) -> Vec<Vec2> {
        let (tris, whole) = fill::triangulate_evenodd_whole(loops);
        self.list.truncated |= !whole;
        self.list.left_out |= !whole;
        tris
    }
    /// A stroke of a stroke font as plotted: without the points `tolerance` has no use for.
    /// Reading the whole stroke is work the points it keeps don't show, with a limit of its own
    /// ([`THINNED_PER_POINT`]): past it the build is spent.
    fn plotted_stroke(&mut self, ctx: &Ctx, color: Ink, lw: f32, stroke: &[Vec2], tolerance: f64) {
        let read = self.thinned.fetch_add(stroke.len(), std::sync::atomic::Ordering::Relaxed).saturating_add(stroke.len());
        if self.spent() || read > self.max_points.saturating_mul(THINNED_PER_POINT) {
            self.spend();
            return;
        }
        let placed: Vec<Vec2> = stroke.iter().map(|p| ctx.xf.apply(*p)).collect();
        let prims = self.list.prims.len();
        match crate::text::plotted_stroke(stroke, &placed, tolerance, self.opts.view_twist) {
            Some(kept) => self.polyline(ctx, color, lw, &kept),
            None => self.polyline(ctx, color, lw, stroke),
        }
        // A plot is fitted to these bounds, so they stay those of the whole stroke.
        if self.list.prims.len() > prims {
            for q in placed {
                self.list.bounds.add(q);
            }
        }
    }
    /// Shaped text: strokes as polylines; TrueType glyphs filled (TEXTFILL) or outlined.
    fn shaped(&mut self, ctx: &Ctx, color: Ink, lw: f32, sh: &cadcraft_fonts::Shaped) {
        for s in &sh.strokes {
            match self.opts.thin_text.filter(|_| self.plotting) {
                Some(tolerance) => self.plotted_stroke(ctx, color, lw, s, tolerance),
                None => self.polyline(ctx, color, lw, s),
            }
        }
        if sh.glyphs.is_empty() {
            return;
        }
        let fill = self.opts.fill && ctx.d.header.i64("TEXTFILL", 1) != 0;
        // Plots note which filled outlines are font glyphs (see `DisplayList::texts`).
        let mut text = sh.text.iter().peekable();
        let pixel = if self.plotting { 0.0 } else { self.opts.min_dash * 0.5 };
        // On screen, glyphs outside the area being looked at are left out, as hatch patterns
        // are: a text-heavy drawing zoomed in otherwise filled every glyph of every text at the
        // detail of that zoom (tens of millions of triangles, drawn every frame), and the canvas
        // builds again when the view leaves the area (#666).
        let view = if self.plotting { None } else { self.opts.view };
        for (i, g) in sh.glyphs.iter().enumerate() {
            if fill {
                while text.next_if(|t| t.outline < i).is_some() {}
                let glyph = text.next_if(|t| t.outline == i);
                // A glyph that shows several characters has an entry for each.
                let joined = std::iter::from_fn(|| text.next_if(|t| t.outline == i)).map(|t| t.ch).take(PlotText::MAX_JOINED).collect::<String>();
                if let (Some(t), Some(v)) = (glyph, view)
                    && !crate::text::may_show(crate::text::placement(t, ctx.xf), cadcraft_fonts::ttf::glyph_bounds(&t.face, t.gid), &v)
                {
                    continue;
                }
                let at = self.list.prims.len();
                let len = if let Some(t) = glyph {
                    let xf = crate::text::placement(t, ctx.xf);
                    let mesh = crate::text::mesh(t, xf, pixel);
                    self.tris_at(ctx, color, &mesh.triangles, xf);
                    mesh.triangles.len()
                } else {
                    let tris = crate::text::triangulate_placed(g);
                    self.tris(ctx, color, &tris);
                    tris.len()
                };
                if let Some(t) = glyph.filter(|_| self.plotting)
                    && self.list.prims.len() > at
                    && let (Ok(prim), Ok(verts)) = (u32::try_from(at), u32::try_from(len))
                {
                    let xf = &ctx.xf;
                    let glyph = cadcraft_fonts::TextGlyph { origin: xf.apply(t.origin), x: xf.apply_vec(t.x), y: xf.apply_vec(t.y), ..t.clone() };
                    let bounds = self.list.prims.get(at).map(|p| Bounds2::from_points(self.list.points(p).iter().copied())).unwrap_or(Bounds2::EMPTY);
                    self.list.texts.push(PlotText { prim, verts, bounds, glyph, joined: joined.into() });
                }
            } else {
                for c in g {
                    self.polyline(ctx, color, lw, c);
                }
            }
        }
    }
    fn point(&mut self, ctx: &Ctx, color: Ink, p: Vec2) {
        let Ok(start) = u32::try_from(self.list.verts.len()) else { return };
        if !self.charge(1) {
            return;
        }
        let (color, _) = self.styled(color, 0.0);
        let q = ctx.xf.apply(p);
        self.list.bounds.add(q);
        self.list.verts.push(q);
        self.list.prims.push(DPrim {
            handle: ctx.top,
            color: color.rgb,
            aci7: color.aci7,
            lw: 0.0,
            transparency: self.transparency,
            kind: Kind::Point,
            start,
            len: 1,
        });
    }
    fn infinite(&mut self, ctx: &Ctx, color: Ink, base: Vec2, dir: Vec2, ray: bool) {
        let Ok(start) = u32::try_from(self.list.verts.len()) else { return };
        if !self.charge(2) {
            return;
        }
        let (color, _) = self.styled(color, 0.0);
        self.list.verts.push(ctx.xf.apply(base));
        self.list.verts.push(ctx.xf.apply_vec(dir).normalized());
        self.list.prims.push(DPrim {
            handle: ctx.top,
            color: color.rgb,
            aci7: color.aci7,
            lw: 0.0,
            transparency: self.transparency,
            kind: Kind::Infinite { ray },
            start,
            len: 2,
        });
    }
    /// An empty builder drawing like this one (for contents cut afterwards, an XCLIP), with the
    /// block-expansion count carried over.
    fn part(&self) -> Builder<'a> {
        let mut list = DisplayList::default();
        list.expanded = self.list.expanded;
        Builder {
            list,
            opts: self.opts,
            plotting: self.plotting,
            straight: self.straight,
            styles: self.styles,
            named: self.named,
            shared_budget: self.shared_budget,
            transparency: self.transparency,
            own_transparency: self.own_transparency,
            points: self.points,
            thinned: self.thinned,
            max_points: self.max_points,
            prims: self.prims,
            max_prims: self.max_prims,
            dashes: self.dashes,
            max_dashes: self.max_dashes,
            loops: self.loops,
            fade: self.fade,
            ole_keys: self.ole_keys.clone(),
            bounds_context: self.bounds_context,
        }
    }
    /// Whether block `to` leads back to block `from` in `d`, the drawing being built (see
    /// [`loops`]).
    fn leads_back(&self, d: &Drawing, from: &cadcraft_doc::Block, to: &cadcraft_doc::Block) -> bool {
        loops::leads_back(d, self.loops, from, to)
    }
    /// Take one unit of the block-expansion budget; false once it is spent, or once the build
    /// holds all the points ([`MAX_DISPLAY_POINTS`]) or primitives ([`MAX_DISPLAY_PRIMS`]) it may
    /// and has left something out, so block copies stop being visited. (In a list filled exactly,
    /// a copy that draws nothing leaves it whole; one that draws is refused when it is charged.)
    fn expand(&mut self) -> bool {
        self.list.expanded = self.list.expanded.saturating_add(1);
        let ok = !(self.spent() && self.list.truncated)
            && match self.shared_budget {
                Some(spent) => spent.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < MAX_BLOCK_EXPANSION,
                None => self.list.expanded <= MAX_BLOCK_EXPANSION,
            };
        if !ok {
            self.list.truncated = true;
            self.list.left_out = true;
        }
        ok
    }
    /// Whether the build holds all the points or all the primitives it may: nothing more is drawn.
    fn spent(&self) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.points.load(Relaxed) >= self.max_points || (self.counts_prims() && self.prims.load(Relaxed) >= self.max_prims)
    }
    /// Whether the primitive budget can bind. Every primitive is charged at least one point, so a
    /// primitive limit at or above the point limit (64-bit targets) never does and isn't counted.
    fn counts_prims(&self) -> bool {
        self.max_prims < self.max_points
    }
    /// Spend the build: nothing more is drawn, as when a budget runs out. For a list without room
    /// for what is appended to it (see [`Limits`]), so the objects left are not worked out only to
    /// be refused.
    fn spend(&mut self) {
        self.points.fetch_max(self.max_points, std::sync::atomic::Ordering::Relaxed);
        self.list.truncated = true;
        self.list.left_out = true;
    }
    /// Charge one primitive of `n` points to the build's budgets ([`MAX_DISPLAY_POINTS`] and
    /// [`MAX_DISPLAY_PRIMS`]) before it is pushed; false (and the list marked truncated) when it
    /// doesn't fit, and nothing is pushed. Once a budget is spent nothing more is added to the
    /// counts, so they stay within their limits plus one primitive per thread building in parallel.
    /// The list itself must have room too: clipped copies appended to it are not in the counts. A
    /// list without room spends the build.
    fn charge(&mut self, n: usize) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        if !self.spent() && !self.limits().room(&mut self.list, n) {
            self.spend();
        }
        let ok = !self.spent()
            && self.points.fetch_add(n, Relaxed).saturating_add(n) <= self.max_points
            && (!self.counts_prims() || self.prims.fetch_add(1, Relaxed) < self.max_prims);
        if !ok {
            self.list.truncated = true;
            self.list.left_out = true;
        }
        ok
    }
    /// What one list of this build may hold, for the clipped copies appended to it.
    fn limits(&self) -> Limits {
        Limits { points: self.max_points, prims: self.max_prims }
    }
    /// Join the parts of a list built on all cores to this builder's list, in drawing order and
    /// within its limits ([`Limits`]): the clipped copies a part holds are in no count, so the
    /// parts can hold more together than one list may. At the first part that doesn't fit the build
    /// is spent and the parts left are not joined.
    #[cfg(not(target_arch = "wasm32"))]
    fn join(&mut self, parts: Vec<DisplayList>) {
        let points = |l: &DisplayList| l.verts.len().saturating_add(l.tris.len());
        for part in parts {
            if self.list.prims.len().saturating_add(part.prims.len()) > self.max_prims
                || points(&self.list).saturating_add(points(&part)) > self.max_points
            {
                self.spend();
                return;
            }
            display::append(&mut self.list, part);
        }
    }
}

/// The build's dash budget ([`MAX_DASH_ELEMENTS`]), charged as [`Builder::charge`] charges
/// points: once a run does not fit, the count is past the limit and every later run is drawn
/// continuous. The runs laid out never pass the limit; the count itself passes it by at most one
/// run per thread building in parallel.
impl linetype::Budget for Builder<'_> {
    fn take(&mut self, visits: usize) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.dashes.load(Relaxed) < self.max_dashes && self.dashes.fetch_add(visits, Relaxed).saturating_add(visits) <= self.max_dashes
    }
    fn refused(&mut self) {
        self.list.undashed = self.list.undashed.saturating_add(1);
        self.list.truncated = true;
    }
}

/// The clip boundary of image `i` as a closed outline, or `None` when the whole image shows.
/// `place` gives the position of a point of the entity's pixel grid (x right, y down from the
/// top-left corner of the image).
fn image_clip(i: &cadcraft_doc::Image, place: impl Fn(Vec2) -> Vec2) -> Option<Vec<Vec2>> {
    if !i.clipping {
        return None;
    }
    // Boundaries count from pixel centres: the top-left corner of the image is (-0.5, -0.5).
    let at = |q: Vec2| place(Vec2::new(q.x + 0.5, q.y + 0.5));
    match i.clip.as_slice() {
        // Two opposite corners of a rectangle.
        [a, b] => Some(vec![at(*a), at(Vec2::new(b.x, a.y)), at(*b), at(Vec2::new(a.x, b.y))]),
        polygon if polygon.len() >= 3 => Some(polygon.iter().map(|q| at(*q)).collect()),
        _ => None,
    }
}

mod table;
pub use table::{
    MAX_LAYOUT_CELLS, TableFill, TableGeom, TableLine, TableText, layout_table_text, table_covered, table_geometry, table_style_of,
    table_text_mtext_params,
};

/// The objects of `store` at `places` (ascending) with their places, reading only the chunks they
/// are in. `None` when a place is past the end.
fn objects_at(store: &cadcraft_doc::EntityStore, places: Vec<usize>) -> Option<Vec<(usize, &std::sync::Arc<Entity>)>> {
    let mut objects = Vec::with_capacity(places.len());
    let mut chunks = store.chunk_slices();
    let (mut start, mut chunk): (usize, &[std::sync::Arc<Entity>]) = (0, &[]);
    for at in places {
        while at - start >= chunk.len() {
            start += chunk.len();
            chunk = chunks.next()?.1;
        }
        objects.extend(chunk.get(at - start).map(|e| (at, e)));
    }
    Some(objects)
}

mod blocks;
pub use blocks::{BlockGrid, attribute_shown, block_grid};
mod dim_block;
mod dim_draw;
mod display;
mod draw;
mod pipeline;
mod plotted_blocks;
mod props;
mod relayered;
mod text_entity;
mod update;
mod viewports;

pub use dim_block::dim_block_entities;
pub use dim_draw::{DimensionRoom, dim_text, dimension_in, dimension_in_space, dimension_past_its_box, dimension_room};
pub use display::{DImage, DPrim, DisplayList, Kind, MAX_TRANSPARENCY, NO_LAYER, PlotText, Tone, VIEWPORT_CONTENT, alpha};
pub use pipeline::{
    KnownBounds, Options, build, build_entities, build_entities_in_viewport, build_entities_near, build_plot, build_straight_entities_in_viewport,
    known_bounds, known_bounds_of,
};
pub use plotted_blocks::plotted_blocks;
use props::{default_lineweight, resolve_common};
use text_entity::text_style;
pub use text_entity::{
    fitted_text_entity, layout_mtext_entity, layout_mtext_rows_entity, mtext_background, place_text_entity, style_font, text_align,
};
pub use update::{Updated, rebuild_changed};
use viewports::{Clip, Limits, append_clipped_keep};
pub use viewports::{MAX_VIEWPORTS, clip_list, viewport_clip, viewport_content};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod linetype_preview_tests {
    use super::*;

    #[test]
    fn linetype_preview_uses_dash_gaps_dots_and_complex_elements() {
        let d = cadcraft_doc::Drawing::new_imperial();
        let plain = cadcraft_doc::Linetype::simple("PLAIN", "", &[10.0, -5.0]);
        let dotted = cadcraft_doc::Linetype::simple("DOTTED", "", &[10.0, -5.0, 0.0, -5.0]);
        let sample = linetype_preview(&d, &plain);
        assert!(sample.len() > 1);
        assert!(sample.windows(2).any(|w| w[0].last().unwrap().x < w[1][0].x));
        assert!(linetype_preview(&d, &dotted).iter().any(|s| s.len() == 1));
        let fence = cadcraft_doc::library::standard_linetypes().into_iter().find(|lt| lt.name == "FENCELINE1").unwrap();
        let complex = linetype_preview(&d, &fence);
        assert!(complex.iter().flatten().any(|p| p.y.abs() > 1e-6));
    }
}
