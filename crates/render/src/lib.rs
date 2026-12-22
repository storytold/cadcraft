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
mod image_region;
mod linetype;
mod linetype_text;
mod loops;
mod mline;
mod outline;
pub mod paper;
pub mod pen;
mod plotstyle;
mod point;
pub mod raster;
mod text;
mod tolerance;
pub mod units;
mod wide;
mod work;

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::{Drawing, Entity, EntityKind, Handle, Lineweight, Prim, Space};
use cadcraft_geom::{Bounds2, Mat3, Polyline, Vec2};
use pen::Pen;

pub use dim::{
    ArrowGeom, Arrowhead, DimGeometry, DimText, LineRole, arrow, arrowhead, dimension_geometry, dimension_geometry_in, dimension_geometry_with,
    format_linear_value,
};
pub use fill::triangulate_evenodd;
pub use hatch::{fill_loop_indices as hatch_fill_loop_indices, fill_loops as hatch_fill_loops, pattern_swatch, probe as hatch_loop_probe};
pub use image_region::image_clip_boundary;
pub use paper::{PAPER_SIZES, PaperSize, Sheet, paper_size, sheet};
pub use tolerance::{gdt_points, tolerance_in};
pub use work::WorkBudget;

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
    /// The window block contents are culled to (model space seen through a layout viewport): an
    /// object of a block that cannot reach it is not built (#1719). `None`: nothing is culled.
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
    /// The exact-selection allowance this build draws on (`None` for an ordinary build). Every
    /// block copy, primitive write, clipped append, XCLIP region and text placement charges it
    /// before the work it stands for; a refused charge truncates the list.
    work: Option<&'a work::ExactWork>,
    /// Transparency (percent) of the entity being drawn, with its locked-layer or REFEDIT fade.
    transparency: u8,
    /// Its own transparency, without the fade: what its masks draw with (see [`Builder::mask`]).
    own_transparency: u8,
    /// Points (polyline vertices and triangle corners) the whole build has charged so far, shared
    /// by every part of it: the parts built in parallel, XCLIP parts and viewport contents.
    points: &'a std::sync::atomic::AtomicUsize,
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
    loops: &'a loops::BlockLoops,
    /// While a reference is edited in place: what is drawn faded ([`Fade::of`]).
    fade: Option<&'a Fade>,
    /// The picture key of each OLE object met so far by this builder, by the address of its tags: a key hashes the whole
    /// object, and the entities of a block are the same ones in every copy of it.
    ole_keys: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<(usize, usize, usize), Option<cadcraft_doc::OleKey>>>>,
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

/// The window a build culls block contents to, in the space a context's `xf` maps to (paper
/// units for model space seen through a viewport), with the block bounds it has measured: a plain
/// shape in a block ([`Cull::boxed`]) whose box, through the transform it is drawn with, misses the
/// window is not built, where it used to be built whole and clipped away (#1719), unless it draws
/// past its box (text or shapes of its linetype, wide ends from a plot style: `draws_past_box` in
/// `blocks.rs`). A spline with a conservative sample box ([`spline_cull_box`]) is also culled.
/// Anything else in a block is
/// drawn as before, a nested reference having its own shapes culled in turn; an object it can't
/// measure is built.
struct Cull<'a> {
    /// Called with each object [`Cull::reaches`] is asked about: a test cancels the build from it.
    #[cfg(test)]
    reach_hook: Option<Box<dyn Fn(&Entity)>>,
    d: &'a Drawing,
    /// `None` culls nothing: an empty window, or one whose corners overflow in the target space.
    win: Option<Bounds2>,
    /// The block bounds measured so far, for the drawing `d` (unchanged while it is built).
    blocks: std::cell::RefCell<cadcraft_doc::BlockBoundsCache<'a>>,
    /// Whether some linetype of `d` has text or shapes: without one (and without a plot style
    /// that may draw past a box) no object needs a check for its decorations.
    decorated_linetypes: bool,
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
            decorated_linetypes,
        }
    }

    /// The box of what `e` draws at nesting depth `depth` ([`cadcraft_doc::entity_bounds`]).
    fn bounds(&self, e: &Entity, depth: usize) -> Bounds2 {
        cadcraft_doc::entity_bounds_cached(self.d, e, depth, &mut self.blocks.borrow_mut())
    }

    /// Whether `e`, drawn at nesting depth `depth` through `xf`, may reach the window: false only
    /// for a plain shape (or a spline, by its control points) whose box is known and, mapped whole
    /// through `xf`, misses it.
    fn reaches(&self, e: &Entity, xf: &Mat3, depth: usize) -> bool {
        #[cfg(test)]
        if let Some(hook) = &self.reach_hook {
            hook(e);
        }
        let Some(win) = self.win else { return true };
        let eb = match &e.kind {
            // The sampled entity box can miss a bulge. Use a conservative
            // control-point box or retain the spline for ordinary clipping.
            EntityKind::Spline(s) => match spline_cull_box(s) {
                Some(bounds) => bounds,
                None => return true,
            },
            _ if Self::boxed(e) => self.bounds(e, depth),
            _ => return true,
        };
        if eb.is_empty() {
            return true;
        }
        let corners = eb.corners().map(|c| xf.apply(c));
        corners.iter().any(|c| !c.is_finite()) || Bounds2::from_points(corners).intersects(&win)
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

/// Work one top-level object of an exact-selection build charges its allowance before it is
/// drawn: the layer, visibility and definition lookups the build makes for it.
pub(crate) const WORK_PER_OBJECT: usize = 64;

/// Work one block-copy or block-entity visit charges, through the same [`Builder::expand`] call
/// site the fixed [`MAX_BLOCK_EXPANSION`] cap counts.
pub(crate) const WORK_PER_EXPANSION: usize = 64;

/// Work one text placement charges besides one unit per input byte read or copied, before the
/// text is looked up or shaped.
pub(crate) const WORK_PER_TEXT: usize = 64;

/// Upper bound on the points (polyline vertices plus triangle corners) one display list holds.
/// [`MAX_BLOCK_EXPANSION`] counts objects, not their size: two million copies of one finely
/// tessellated circle, or of a block of hatches and filled text, would otherwise build billions
/// of points and end the process when memory runs out. Past the limit the remaining objects are
/// not drawn and [`DisplayList::truncated`] is set. At 16 bytes a point this is 1 GiB, sixteen
/// times the [`cadcraft_geom::MAX_TESSELLATED_POINTS`] one polyline may sample; a large real
/// drawing (a million objects with tens of thousands of texts, drawn at screen detail or in full
/// for a plot) is expected to hold a few tens of millions.
pub const MAX_DISPLAY_POINTS: usize = 64_000_000;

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
        if pts.len() < 2 || !self.spend_work(pts.len()) || !self.charge(pts.len()) {
            return;
        }
        self.note_pen(color);
        let (color, lw) = self.styled(color, lw);
        self.push_polyline(ctx, color, lw, pts);
    }
    /// A one-pixel line in `color` as the plot style prints it, without the style's lineweight
    /// or pen: the centre line drawn on screen over a thin wide polyline.
    fn hairline(&mut self, ctx: &Ctx, color: Ink, pts: &[Vec2]) {
        if pts.len() < 2 || !self.spend_work(pts.len()) || !self.charge(pts.len()) {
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
    fn image(&mut self, ctx: &Ctx, color: Ink, i: &cadcraft_doc::Image, raster: &std::sync::Arc<cadcraft_doc::Raster>) {
        // Pay for the placement and the mapped outline before placed_image copies the clip.
        let outline_points = if i.clipping {
            match i.clip.len() {
                0 | 1 => 0,
                2 => 4,
                n => n,
            }
        } else {
            0
        };
        if !self.spend_work(outline_points.saturating_add(4)) {
            return;
        }
        let img = placed_image(i, &ctx.xf, raster);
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
        if !self.spend_work(tris.len()) || !self.charge(tris.len()) {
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
        if let Some(work) = self.work {
            return match fill::triangulate_evenodd_bounded(loops, &mut work.budget.borrow_mut()) {
                Some(tris) => tris,
                None => {
                    self.list.truncated = true;
                    Vec::new()
                }
            };
        }
        let (tris, whole) = fill::triangulate_evenodd_whole(loops);
        self.list.truncated |= !whole;
        tris
    }
    /// Shaped text: strokes as polylines; TrueType glyphs filled (TEXTFILL) or outlined.
    fn shaped(&mut self, ctx: &Ctx, color: Ink, lw: f32, sh: &cadcraft_fonts::Shaped) {
        for s in &sh.strokes {
            self.polyline(ctx, color, lw, s);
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
                    self.list.texts.push(PlotText { prim, verts, bounds, glyph });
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
        if !self.spend_work(1) || !self.charge(1) {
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
        if !self.spend_work(2) || !self.charge(2) {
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
    /// block-expansion count and the exact-selection allowance carried over.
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
            work: self.work,
            transparency: self.transparency,
            own_transparency: self.own_transparency,
            points: self.points,
            max_points: self.max_points,
            prims: self.prims,
            max_prims: self.max_prims,
            dashes: self.dashes,
            max_dashes: self.max_dashes,
            loops: self.loops,
            fade: self.fade,
            ole_keys: self.ole_keys.clone(),
        }
    }
    /// Charge `units` to the exact-selection allowance before the work they stand for; false (and
    /// the list marked truncated) once it is spent. An ordinary build charges nothing.
    fn spend_work(&mut self, units: usize) -> bool {
        match self.work {
            None => true,
            Some(work) => {
                let ok = work.spend(units);
                if !ok {
                    self.list.truncated = true;
                }
                ok
            }
        }
    }
    /// Charge the drawing-owned text-style search and the copy a placement makes of the found
    /// style, before either runs. The existing bounded text scan's accounting (its lazy name
    /// index build and later per-name payload) is reused, so both agree on the cost.
    fn text_style_work(&mut self, d: &Drawing, name: &str) -> bool {
        if self.work.is_none() {
            return true;
        }
        let Some(work) = self.work else { return true };
        let mut paid = work.text_styles_paid.get();
        let ok = text_entity::charge_text_style(d, name, &mut paid, |n| self.spend_work(n));
        work.text_styles_paid.set(paid);
        ok
    }
    /// Charge a dimension's drawing-owned work before the DIMTFILL measurement, the stored block
    /// or `dim_draw::dimension` copies or resolves it: the entity's own payload and a placement
    /// (as the bounded text scan charges them), the dimension style its overrides can replace, the
    /// generated label and the text style the label draws with. The ordinary build charges nothing
    /// and evaluates none of these estimates.
    fn dimension_work(&mut self, d: &Drawing, e: &Entity, dm: &cadcraft_doc::Dimension) -> bool {
        let Some(work) = self.work else { return true };
        let Some(payload) = self.entity_layout_payload(e) else {
            return false;
        };
        let mut paid = work.dim_styles_paid.get();
        let Some(text_style) = blocks::charge_dimension_style(d, dm, payload.saturating_add(512), &mut paid, |n| self.spend_work(n)) else {
            return false;
        };
        work.dim_styles_paid.set(paid);
        // The generated label's text style. With overrides, the style work above already covers
        // every text style an override could name, as the bounded scan assumes.
        !dm.overrides.is_empty() || self.text_style_work(d, text_style)
    }
    /// Pay for the entity's payload before layout copies it. An estimate above the annotation cap
    /// can omit part of the payload and cannot authorize a copy even under a larger allowance.
    fn entity_layout_payload(&mut self, e: &Entity) -> Option<usize> {
        if self.work.is_none() {
            return Some(0);
        }
        if !self.spend_work(WORK_PER_TEXT) {
            return None;
        }
        let bytes = cadcraft_doc::anno_work(e);
        if !self.spend_work(bytes.saturating_add(512)) || bytes > cadcraft_doc::MAX_ANNO_WORK {
            self.list.truncated = true;
            return None;
        }
        Some(bytes)
    }
    /// Charge one text placement, before its style is looked up or its value shaped; false once
    /// the allowance is spent, so no text is laid out for free. `style` is the text style name the
    /// placement resolves, when it has one.
    fn text_place(&mut self, d: &Drawing, style: Option<&str>, bytes: impl FnOnce() -> usize) -> bool {
        if self.work.is_none() {
            return true;
        }
        if !self.spend_work(WORK_PER_TEXT) || !self.spend_work(bytes()) {
            return false;
        }
        match style {
            Some(name) => self.text_style_work(d, name),
            None => true,
        }
    }
    /// Build a clip region from the world-space outline `world`, charged before the copy, bands
    /// and triangulation. `None` is a refused operation; `Some(None)` is the degenerate outline
    /// the ordinary selector already discards. An ordinary build uses the existing constructor.
    fn clip_region(&mut self, world: &[Vec2]) -> Option<Option<clip::PolyClip>> {
        let Some(work) = self.work else { return Some(clip::PolyClip::new(world)) };
        let mut budget = work.budget.borrow_mut();
        let region = clip::PolyClip::new_bounded(world, &mut budget);
        if region.is_none() {
            self.list.truncated = true;
        }
        region
    }
    /// Whether block `to` leads back to block `from` in `d`. For an exact build, the short
    /// search and cached answers have their own bounds. Pay for a new whole-graph search
    /// before running it. A refused search truncates the build instead of answering no.
    fn leads_back(&mut self, d: &Drawing, from: &cadcraft_doc::Block, to: &cadcraft_doc::Block) -> Option<bool> {
        if self.work.is_some() && !self.loops.initialised() {
            if let Some(found) = loops::BlockLoops::nearby(d, from, to) {
                return Some(found);
            }
            let Some(estimate) = self.loops.whole_graph_estimate(d) else {
                self.list.truncated = true;
                return None;
            };
            if !self.spend_work(estimate) {
                return None;
            }
        }
        Some(self.loops.leads_back(d, from, to))
    }
    /// Take one unit of the block-expansion budget; false once it is spent, or once the build
    /// holds all the points ([`MAX_DISPLAY_POINTS`]) or primitives ([`MAX_DISPLAY_PRIMS`]) it may,
    /// so block copies stop being visited.
    fn expand(&mut self) -> bool {
        self.list.expanded = self.list.expanded.saturating_add(1);
        let ok = self.spend_work(WORK_PER_EXPANSION)
            && !self.spent()
            && match self.shared_budget {
                Some(spent) => spent.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < MAX_BLOCK_EXPANSION,
                None => self.list.expanded <= MAX_BLOCK_EXPANSION,
            };
        if !ok {
            self.list.truncated = true;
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
    }
    /// Charge one primitive of `n` points to the build's budgets ([`MAX_DISPLAY_POINTS`] and
    /// [`MAX_DISPLAY_PRIMS`]) before it is pushed; false (and the list marked truncated) when it
    /// doesn't fit, and nothing is pushed. Once a budget is spent nothing more is added to the
    /// counts, so they stay within their limits plus one primitive per thread building in parallel.
    /// The list itself must have room too: clipped copies appended to it are not in the counts. A
    /// list without room spends the build.
    fn charge(&mut self, n: usize) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        // One work unit per emitted point, charged before the write, from the same allowance the
        // input points and visits draw on. A refused charge stops the primitive whole.
        if !self.spend_work(n) {
            return false;
        }
        if !self.spent() && !self.limits().room(&mut self.list, n) {
            self.spend();
        }
        let ok = !self.spent()
            && self.points.fetch_add(n, Relaxed).saturating_add(n) <= self.max_points
            && (!self.counts_prims() || self.prims.fetch_add(1, Relaxed) < self.max_prims);
        if !ok {
            self.list.truncated = true;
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

/// The renderer's image placement and raw own clip. The stored pixel size can differ from the
/// raster file's dimensions; selection queries must use this same scaling and arithmetic.
pub fn placed_image(i: &cadcraft_doc::Image, xf: &Mat3, raster: &std::sync::Arc<cadcraft_doc::Raster>) -> DImage {
    // Where the entity puts its picture: the top-left corner, and one of its pixels to the
    // right and down.
    let top_left = xf.apply(i.insert.xy() + i.v.xy() * i.size.y);
    let right = xf.apply_vec(i.u.xy());
    let down = xf.apply_vec(i.v.xy() * -1.0);
    let clip = image_clip_outline(i, xf);
    // The file found can have another pixel count than the entity records: its pixels are
    // stretched over the same rectangle.
    DImage {
        raster: raster.clone(),
        origin: top_left,
        right: right * (i.size.x / f64::from(raster.width())),
        down: down * (i.size.y / f64::from(raster.height())),
        clips: clip.into_iter().collect(),
        fade: i.fade.min(100),
    }
}

#[cfg(test)]
std::thread_local! {
    static IMAGE_CLIP_POINTS_MAPPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The clip boundary of image `i` as a closed outline, or `None` when the whole image shows.
/// `xf` maps the entity to drawing coordinates. Keep raw vertices: the CPU mask rejects a
/// non-finite path as a whole and fills finite paths with even-odd parity.
pub fn image_clip_outline(i: &cadcraft_doc::Image, xf: &Mat3) -> Option<Vec<Vec2>> {
    let top_left = xf.apply(i.insert.xy() + i.v.xy() * i.size.y);
    let right = xf.apply_vec(i.u.xy());
    let down = xf.apply_vec(i.v.xy() * -1.0);
    let place = |q: Vec2| top_left + right * q.x + down * q.y;
    if !i.clipping {
        return None;
    }
    // Boundaries count from pixel centres: the top-left corner of the image is (-0.5, -0.5).
    let at = |q: Vec2| {
        #[cfg(test)]
        IMAGE_CLIP_POINTS_MAPPED.with(|mapped| mapped.set(mapped.get().saturating_add(1)));
        place(Vec2::new(q.x + 0.5, q.y + 0.5))
    };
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

mod blocks;
pub use blocks::attribute_shown;
mod dim_block;
mod dim_draw;
mod display;
mod draw;
mod pipeline;
mod props;
mod text_entity;
mod viewports;

pub use blocks::{
    AttributeBoxScan, BlockContent, BlockCopies, MAX_ATTRIBUTE_BOXES, MAX_ATTRIBUTE_WORK, MAX_BLOCK_COPIES, TextBox, WindowProof,
    drawn_attribute_boxes, drawn_attribute_boxes_scan, drawn_content_boxes_scan, drawn_content_boxes_scan_with, drawn_content_boxes_scan_within,
};
pub use dim_block::dim_block_entities;
pub use dim_draw::{dim_text, dimension_in, dimension_in_space};
pub use display::{DImage, DPrim, DisplayList, Kind, MAX_TRANSPARENCY, NO_LAYER, PlotText, VIEWPORT_CONTENT, alpha};
pub use loops::BlockLoops;
pub use pipeline::{
    Options, build, build_entities, build_entities_in_viewport, build_entities_in_viewport_within, build_plot, build_straight_entities_in_viewport,
    build_straight_entities_in_viewport_within,
};
use props::{default_lineweight, resolve_common};
use text_entity::text_style;
pub use text_entity::{charge_text_style, fitted_text_entity, layout_mtext_entity, place_text_entity, style_font, text_align};
use viewports::{Clip, Limits, append_clipped_keep};
pub use viewports::{clip_list, viewport_clip, viewport_content};

#[cfg(test)]
mod tests;

/// Raw clip validation shared by mask paths and bounded painted-boundary queries. Removing a
/// non-finite point would join its neighbours and describe a different mask.
pub(crate) fn clip_outline_is_finite(outline: &[Vec2]) -> bool {
    outline.iter().all(|p| p.is_finite())
}
