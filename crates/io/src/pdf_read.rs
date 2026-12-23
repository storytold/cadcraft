//! PDF → Drawing (PDFIMPORT): the vector content of one page as editable objects.
//!
//! Stroked paths become `LINE`s and `LWPOLYLINE`s (a curve that is a circular arc becomes a bulge
//! vertex, any other curve is flattened into short segments), filled paths become solid `HATCH`es
//! and text becomes `TEXT`: the glyphs of one baseline are joined into a single string and fitted
//! to the width the PDF gave them. Each kind goes to its own layer (`PDF_Geometry`,
//! `PDF_Solid Fills`, `PDF_Text`) with the colour and line width the PDF used, in millimetres with
//! the page's lower-left corner at the origin.
//!
//! Any PDF is read; a drawing plotted from a CAD program imports best, since that is what the
//! mapping above is made for.
//!
//! Not imported (each is named in a read note, so it is never left out silently): raster images,
//! Type 3 glyphs and glyphs without a Unicode value, gradient and pattern fills, and white or
//! near-white fills (they only hide what lies under them on paper). A rectangular clip (the usual
//! page, viewport and frame clip) cuts the lines and filled shapes it crosses and drops what lies
//! outside it, and text whose glyphs' middles lie outside it; other clip shapes, transparency and
//! dash patterns are not applied, and a read note says how often.
//!
//! Adapted from CADCraft PR #2787, commit ec17f63f189d1dccf91357701f9bba243ca88dd5
//! (MIT OR Apache-2.0). PDF interpretation stays in craft-pdf; this module maps it to CAD entities.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::{Common, Drawing, EntityKind, HAlign, Hatch, HatchLoop, Line, Lineweight, LwPolyline, Space, Text};
use cadcraft_geom::{PolyVertex, Polyline, Vec2, Vec3};
use craft_pdf::interpret::hayro_cmap::BfString;
use craft_pdf::interpret::{
    BlendMode, ClipPath, Context, Device, FillRule, GlyphDrawMode, Image, InterpreterCache, InterpreterSettings, InterpreterWarning, Paint,
    PathDrawMode, RectExt, SoftMask, TransformExt, font::Glyph,
};
use kurbo::{Affine, BezPath, PathEl, Point, Rect};

use crate::{IoError, Result};

mod fill;

/// Objects one import creates.
const MAX_ENTITIES: usize = 1_000_000;
/// Vertices kept across the whole import, so a page of curves cannot grow without bound.
const MAX_TOTAL_VERTS: usize = 8_000_000;
/// Vertices in one polyline.
const MAX_POLY_VERTS: usize = 100_001;
/// Glyphs read from one page.
const MAX_GLYPHS: usize = 2_000_000;
/// Characters one glyph may stand for (a ToUnicode entry may map a code to a string of any length).
const MAX_GLYPH_CHARS: usize = 32;
/// Fills remembered as backgrounds for white ink; past this, white ink is the automatic colour.
const MAX_BACKDROPS: usize = 1_000;
/// The margin, in drawing units, for comparing the box of white ink with the box of a fill. Cut
/// points are interpolated and land a rounding step off an edge, so a box that is this thin or
/// less has no area, and ink on an edge counts as on the fill.
const BOX_EPS: f64 = 1e-9;
/// Characters of text read from one page.
const MAX_TEXT_CHARS: usize = 4_000_000;
/// A page is refused when its sides, in points, are not between these.
const MAX_PAGE_PT: f64 = 200_000.0;
/// Bound the input before the parser copies it and the page tree before interpretation.
const MAX_INPUT_BYTES: usize = 64 << 20;
const MAX_PAGES: usize = 1000;
/// Millimetres in a PDF point (1/72 inch).
pub const MM_PER_PT: f64 = 25.4 / 72.0;
/// How far a flattened curve may leave the real one, in points.
const FLATTEN_TOL_PT: f64 = 0.02;
/// Cap height of a typical text face, as a fraction of its em square.
const CAP_HEIGHT: f64 = 0.72;
/// A path with a point further than this from the origin, in drawing units, is left out: no real
/// page reaches it, and the numbers past it overflow into infinity.
const MAX_COORD: f64 = 1.0e9;
/// A curve is flattened to no finer than its size over this, so one huge curve cannot grow into
/// millions of segments (about 500 at most).
const CURVE_RESOLUTION: f64 = 250_000.0;

const LAYER_GEOMETRY: &str = "PDF_Geometry";
const LAYER_FILLS: &str = "PDF_Solid Fills";
const LAYER_TEXT: &str = "PDF_Text";

/// What PDFIMPORT reads and how it places it.
#[derive(Clone, Debug)]
pub struct PdfImportOptions {
    /// The page to import, counted from 1.
    pub page: usize,
    /// The password of an encrypted file.
    pub password: Option<String>,
    /// Drawing units per PDF point (millimetres by default).
    pub unit: f64,
    /// Import text as `TEXT` (else it is left out).
    pub text: bool,
    /// Import filled shapes as solid hatches.
    pub fills: bool,
    /// Give strokes the line width the PDF drew them with.
    pub lineweights: bool,
}

impl Default for PdfImportOptions {
    fn default() -> Self {
        PdfImportOptions { page: 1, password: None, unit: MM_PER_PT, text: true, fills: true, lineweights: true }
    }
}

/// Read one page of a PDF. Returns the drawing and the number of pages in the file.
pub fn read(bytes: &[u8], o: &PdfImportOptions) -> Result<(Drawing, usize)> {
    read_within(bytes, o, MAX_TOTAL_VERTS)
}

/// [`read`] with the page's vertex budget given (the tests use a small one).
fn read_within(bytes: &[u8], o: &PdfImportOptions, verts: usize) -> Result<(Drawing, usize)> {
    if !o.unit.is_finite() || o.unit <= 0.0 {
        return Err(IoError::Format("PDF: the unit must be a positive number".into()));
    }
    let options = craft_pdf::OpenOptions { max_input_bytes: MAX_INPUT_BYTES, ..Default::default() };
    let pdf = craft_pdf::open_slice_with_options(bytes, o.password.as_deref(), &options).map_err(|e| IoError::Format(format!("PDF: {e}")))?;
    let pages = pdf.pages();
    let count = pages.len();
    if count > MAX_PAGES {
        return Err(IoError::Format(format!("PDF: more than {MAX_PAGES} pages")));
    }
    let page = o.page.checked_sub(1).and_then(|i| pages.get(i)).ok_or_else(|| {
        IoError::Format(format!("PDF: page {} doesn't exist; the file has {count} page{}", o.page, if count == 1 { "" } else { "s" }))
    })?;
    let (w, h) = page.render_dimensions();
    let (w, h) = (f64::from(w), f64::from(h));
    if !(w.is_finite() && h.is_finite() && (1.0..=MAX_PAGE_PT).contains(&w) && (1.0..=MAX_PAGE_PT).contains(&h)) {
        return Err(IoError::Format(format!("PDF: page size {w} × {h} points is not usable")));
    }
    let cache = InterpreterCache::new();
    let warnings = Arc::new(AtomicU8::new(0));
    let sink = warnings.clone();
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |warning| {
            let flag = match warning {
                InterpreterWarning::UnsupportedFont => 1,
                InterpreterWarning::ImageDecodeFailure => 2,
                InterpreterWarning::ContentTruncated => 4,
            };
            sink.fetch_or(flag, Ordering::Relaxed);
        }),
        ..Default::default()
    };
    let mut context = Context::new(page.initial_transform(false).to_kurbo(), page.intersected_crop_box().to_kurbo(), &cache, page.xref(), settings);
    let mut dev = Collector::new(o);
    // The page boundary clips content even if its stream has no explicit clipping operator.
    dev.clips.push(Some(Rect::new(0.0, 0.0, w, h)));
    dev.verts_left = verts;
    craft_pdf::interpret_page(page, &mut context, &mut dev).map_err(|e| IoError::Format(format!("PDF: {e}")))?;
    dev.flush_text();
    if let Some(e) = dev.failure.take() {
        return Err(IoError::Format(e));
    }
    let warnings = warnings.load(Ordering::Relaxed);
    if warnings & 4 != 0 {
        return Err(IoError::Format("PDF: page content exceeds the interpreter limits; import cancelled".into()));
    }
    if warnings & 1 != 0 {
        dev.left_out(LeftOut::UnsupportedFont);
    }
    if warnings & 2 != 0 {
        dev.left_out(LeftOut::Image);
    }
    if dev.glyphs > 0 {
        dev.approximated("text runs using the drawing's Standard font");
    }
    let notes = dev.note();
    dev.drawing.read_notes.extend(notes);
    Ok((dev.drawing, count))
}

/// [`read`] with options as JSON, the form the engine's PDFIMPORT passes:
/// `{page?, password?, unit?, text?, fills?, lineweights?}`. A value of the wrong type is an error.
pub fn read_json(bytes: &[u8], opts: &serde_json::Value) -> Result<(Drawing, usize)> {
    let mut o = PdfImportOptions::default();
    let opts = opts.as_object().ok_or_else(|| IoError::Format("PDF: the options must be a JSON object".into()))?;
    let bad = |key: &str, want: &str| IoError::Format(format!("PDF: `{key}` must be {want}"));
    if let Some(v) = opts.get("page") {
        o.page = v.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n >= 1).ok_or_else(|| bad("page", "a page number from 1"))?;
    }
    if let Some(v) = opts.get("password") {
        o.password = Some(v.as_str().ok_or_else(|| bad("password", "text"))?.to_string());
    }
    if let Some(v) = opts.get("unit") {
        o.unit = v.as_f64().filter(|u| u.is_finite() && *u > 0.0).ok_or_else(|| bad("unit", "a positive number"))?;
    }
    for (key, slot) in [("text", &mut o.text), ("fills", &mut o.fills), ("lineweights", &mut o.lineweights)] {
        if let Some(v) = opts.get(key) {
            *slot = v.as_bool().ok_or_else(|| bad(key, "true or false"))?;
        }
    }
    read(bytes, &o)
}

/// Drawn content that isn't imported, named in the drawing's read note.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum LeftOut {
    Image,
    Type3,
    NoUnicode,
    UnsupportedFont,
    PatternFill,
    WhiteFill,
    OutOfRange,
}

impl LeftOut {
    fn describe(self, n: usize) -> String {
        let (one, many) = match self {
            Self::Image => ("raster image", "raster images"),
            Self::Type3 => ("Type 3 glyph", "Type 3 glyphs"),
            Self::NoUnicode => ("glyph without a Unicode value", "glyphs without a Unicode value"),
            Self::UnsupportedFont => ("unsupported font", "unsupported fonts"),
            Self::PatternFill => ("gradient or pattern fill", "gradient or pattern fills"),
            Self::WhiteFill => ("white or near-white fill", "white or near-white fills"),
            Self::OutOfRange => ("path with out-of-range coordinates", "paths with out-of-range coordinates"),
        };
        format!("{n} {}", if n == 1 { one } else { many })
    }
}

/// The glyphs of one baseline gathered so far.
struct Run {
    start: Vec2,
    /// Unit vector along the baseline.
    dir: Vec2,
    em: f64,
    color: Color,
    text: String,
    glyphs: usize,
    /// Where the last glyph's advance ends, when the font said.
    end: Option<Vec2>,
    last: Vec2,
}

struct Collector {
    drawing: Drawing,
    opts: PdfImportOptions,
    entities: usize,
    verts_left: usize,
    glyphs: usize,
    /// Characters of text the page may still add.
    text_left: usize,
    run: Option<Run>,
    /// The glyphs filled since the last shape, image or stroked glyph, in paint order: where each
    /// starts and its characters. Render mode 2 fills a whole text show and then draws it again for
    /// its stroke; a stroke glyph that repeats the next one here is that replay and is skipped.
    /// Each was charged to the page's text budget, which bounds the queue.
    filled: VecDeque<(Vec2, String)>,
    /// Whether a glyph was stroked since the last fill: the next fill starts a new queue.
    stroking: bool,
    left_out: BTreeMap<LeftOut, usize>,
    failure: Option<String>,
    /// The clips in force, outermost first: a rectangle in page points, or `None` for another shape.
    clips: Vec<Option<Rect>>,
    /// What was drawn only approximately, by description.
    approx: BTreeMap<&'static str, usize>,
    /// The bounding boxes (drawing units) of the fills drawn so far, for pure white ink: white over
    /// a fill is part of the picture, white over the bare page is the colour of the paper.
    backdrops: Vec<(Vec2, Vec2)>,
    /// Whether a fill was not remembered because `backdrops` was full.
    backdrops_full: bool,
}

fn v3(p: Vec2) -> Vec3 {
    Vec3::new(p.x, p.y, 0.0)
}

fn pt(p: Point) -> Vec2 {
    Vec2::new(p.x, p.y)
}

/// A PDF colour as a drawing colour; black and white (which a sheet of paper and a drawing screen
/// swap) become the automatic colour 7. White ink over a fill is made true white afterwards, by
/// [`Collector::ink`].
fn color_of(paint: &Paint<'_>) -> Option<Color> {
    let Paint::Color(c) = paint else { return None };
    let [r, g, b, a] = c.to_rgba().to_rgba8();
    if a == 0 {
        return None;
    }
    Some(match (r, g, b) {
        (0, 0, 0) | (255, 255, 255) => Color::Index(7),
        _ => Color::True(Rgb(r, g, b)),
    })
}

/// A fill this light (each of red, green and blue at least this, out of 255) counts as white: table
/// shading such as 245, 245, 245 is barely visible on paper, but as a solid hatch on a dark screen
/// it hides the text drawn over it (which turns white there).
const NEAR_WHITE: u8 = 240;

/// Whether the paint is exactly white, at any opacity.
fn is_pure_white(paint: &Paint<'_>) -> bool {
    matches!(paint, Paint::Color(c) if { let [r, g, b, _] = c.to_rgba().to_rgba8(); (r, g, b) == (255, 255, 255) })
}

/// The corners of the box around the points (infinite and inverted when there are none).
fn bounds(points: impl Iterator<Item = Vec2>) -> (Vec2, Vec2) {
    points.fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(lo, hi), p| {
        (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))
    })
}

fn is_white(paint: &Paint<'_>) -> bool {
    matches!(paint, Paint::Color(c) if { let [r, g, b, a] = c.to_rgba().to_rgba8(); a > 0 && r.min(g).min(b) >= NEAR_WHITE })
}

/// The nearest standard lineweight to a width in millimetres.
fn lineweight(mm: f64) -> Lineweight {
    let hundredths = (mm * 100.0).clamp(0.0, 211.0);
    let nearest =
        Lineweight::STANDARD.iter().copied().min_by(|a, b| (f64::from(*a) - hundredths).abs().total_cmp(&(f64::from(*b) - hundredths).abs()));
    Lineweight::Mm100(nearest.unwrap_or(0))
}

impl Collector {
    fn new(o: &PdfImportOptions) -> Self {
        Collector {
            drawing: Drawing::new_metric(),
            opts: o.clone(),
            entities: 0,
            verts_left: MAX_TOTAL_VERTS,
            glyphs: 0,
            text_left: MAX_TEXT_CHARS,
            run: None,
            filled: VecDeque::new(),
            stroking: false,
            left_out: BTreeMap::new(),
            failure: None,
            clips: Vec::new(),
            approx: BTreeMap::new(),
            backdrops: Vec::new(),
            backdrops_full: false,
        }
    }

    /// [`Collector::ink`] for the vertices of a stroke that is drawn. A stroke with an arc is judged
    /// by its arc-aware box, since an arc can bow past its end points.
    fn stroke_ink(&mut self, color: Color, white: bool, verts: &[PolyVertex], closed: bool) -> Color {
        if !white {
            return color;
        }
        let (lo, hi) = if verts.iter().any(|v| v.bulge != 0.0) {
            let b = Polyline { vertices: verts.to_vec(), closed }.bounds();
            (b.min, b.max)
        } else {
            bounds(verts.iter().map(|v| v.p))
        };
        self.ink(color, white, lo, hi)
    }

    /// The colour for ink that is `white` (pure white in the PDF) and was given `color` by
    /// [`color_of`]: it stays true white when the box `lo`..`hi` lies inside the box of a fill
    /// already drawn, and is the automatic colour otherwise. Any other ink keeps `color`.
    fn ink(&mut self, color: Color, white: bool, lo: Vec2, hi: Vec2) -> Color {
        // The ends of a line cut to a rectangle are interpolated and can land a rounding step beyond
        // an edge they lie on, as `relation` allows for.
        if !white {
            return color;
        }
        let over = self
            .backdrops
            .iter()
            .any(|(blo, bhi)| blo.x - BOX_EPS <= lo.x && blo.y - BOX_EPS <= lo.y && hi.x <= bhi.x + BOX_EPS && hi.y <= bhi.y + BOX_EPS);
        if over {
            return Color::True(Rgb(255, 255, 255));
        }
        if self.backdrops_full {
            self.approximated("white lines or text that may lie on a fill past the 1000th, kept as the automatic colour");
        }
        color
    }

    fn approximated(&mut self, what: &'static str) {
        *self.approx.entry(what).or_default() += 1;
    }

    /// The intersection of the rectangular clips in force, as corners in drawing units.
    fn clip(&self) -> Option<(Vec2, Vec2)> {
        let r = self.clips.iter().flatten().copied().reduce(|a, b| a.intersect(b))?;
        let u = self.opts.unit;
        Some((Vec2::new(r.x0 * u, r.y0 * u), Vec2::new(r.x1 * u, r.y1 * u)))
    }

    fn add_poly(&mut self, verts: Vec<PolyVertex>, closed: bool, color: Color, weight: Lineweight) {
        let n = verts.len();
        let straight = verts.iter().all(|v| v.bulge == 0.0);
        let kind = if n == 2 && !closed && straight {
            EntityKind::Line(Line { a: v3(verts[0].p), b: v3(verts[1].p) })
        } else {
            EntityKind::LwPolyline(LwPolyline { vertices: verts, closed, const_width: 0.0, elevation: 0.0, plinegen: false })
        };
        self.add(LAYER_GEOMETRY, color, weight, kind, n);
    }

    fn left_out(&mut self, kind: LeftOut) {
        *self.left_out.entry(kind).or_default() += 1;
    }

    fn note(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if !self.left_out.is_empty() {
            let list: Vec<String> = self.left_out.iter().map(|(k, n)| k.describe(*n)).collect();
            notes.push(format!("PDF: CADCraft doesn't import these, so they were left out: {}", list.join(", ")));
        }
        if !self.approx.is_empty() {
            let list: Vec<String> = self.approx.iter().map(|(what, n)| format!("{n} {what}")).collect();
            notes.push(format!("PDF: drawn only approximately: {}", list.join(", ")));
        }
        notes
    }

    fn fail(&mut self, why: &str) {
        self.failure.get_or_insert_with(|| format!("PDF: {why}"));
    }

    fn add(&mut self, layer: &str, color: Color, lineweight: Lineweight, kind: EntityKind, verts: usize) {
        if self.failure.is_some() {
            return;
        }
        self.entities += 1;
        if self.entities > MAX_ENTITIES {
            return self.fail(&format!("more than {MAX_ENTITIES} objects on the page"));
        }
        let Some(left) = self.verts_left.checked_sub(verts) else { return self.fail("too much geometry on the page") };
        self.verts_left = left;
        let common = Common { layer: layer.into(), color, lineweight, ..Common::default() };
        if self.drawing.add(&Space::Model, common, kind).is_err() {
            self.fail("the drawing refused an object");
        }
    }

    /// The path's subpaths in drawing units: vertices (curves flattened or kept as bulges) and
    /// whether each is closed.
    fn subpaths(&mut self, path: &BezPath, to_page: Affine) -> Vec<(Vec<PolyVertex>, bool)> {
        let m = Affine::scale(self.opts.unit) * to_page;
        if !path_in_range(path, m) {
            self.left_out(LeftOut::OutOfRange);
            return Vec::new();
        }
        let tol = FLATTEN_TOL_PT * self.opts.unit;
        let mut out: Vec<(Vec<PolyVertex>, bool)> = Vec::new();
        let mut cur: Vec<PolyVertex> = Vec::new();
        let mut start = Vec2::ZERO;
        // The vertices in `out` so far: with those in `cur` they are held against what is left of
        // the page's budget here, before the objects are added, so that one path of many curves
        // can't build more than the page may hold.
        let mut kept = 0usize;
        let finish = |cur: &mut Vec<PolyVertex>, closed: bool, out: &mut Vec<(Vec<PolyVertex>, bool)>, kept: &mut usize| {
            let mut v = std::mem::take(cur);
            if closed && v.len() > 1 && v.first().zip(v.last()).is_some_and(|(a, b)| (a.p - b.p).len() < 1e-9) {
                v.pop();
            }
            if v.len() >= 2 {
                *kept = kept.saturating_add(v.len());
                out.push((v, closed));
            }
        };
        for el in path.elements() {
            if cur.len() > MAX_POLY_VERTS {
                self.fail("one path has too many vertices");
                return Vec::new();
            }
            if kept.saturating_add(cur.len()) > self.verts_left {
                self.fail("too much geometry on the page");
                return Vec::new();
            }
            match *el {
                PathEl::MoveTo(p) => {
                    finish(&mut cur, false, &mut out, &mut kept);
                    start = pt(m * p);
                    cur.push(PolyVertex::new(start));
                }
                PathEl::LineTo(p) => {
                    // After a close the current point is where the subpath started.
                    if cur.is_empty() {
                        cur.push(PolyVertex::new(start));
                    }
                    cur.push(PolyVertex::new(pt(m * p)));
                }
                PathEl::QuadTo(c, p) => {
                    if cur.is_empty() {
                        cur.push(PolyVertex::new(start));
                    }
                    let p0 = cur.last().map_or(start, |v| v.p);
                    let q = pt(m * c);
                    let p3 = pt(m * p);
                    let c1 = p0 + (q - p0) * (2.0 / 3.0);
                    let c2 = p3 + (q - p3) * (2.0 / 3.0);
                    curve(&mut cur, [p0, c1, c2, p3], tol);
                }
                PathEl::CurveTo(a, b, p) => {
                    if cur.is_empty() {
                        cur.push(PolyVertex::new(start));
                    }
                    let p0 = cur.last().map_or(start, |v| v.p);
                    curve(&mut cur, [p0, pt(m * a), pt(m * b), pt(m * p)], tol);
                }
                PathEl::ClosePath => {
                    finish(&mut cur, true, &mut out, &mut kept);
                    // A path may go on from the point it closed to.
                }
            }
        }
        if cur.len() > MAX_POLY_VERTS {
            self.fail("one path has too many vertices");
            return Vec::new();
        }
        if kept.saturating_add(cur.len()) > self.verts_left {
            self.fail("too much geometry on the page");
            return Vec::new();
        }
        finish(&mut cur, false, &mut out, &mut kept);
        out
    }

    fn stroke(&mut self, path: &BezPath, to_page: Affine, paint: &Paint<'_>, width: f32) {
        let Some(color) = color_of(paint) else { return };
        let det = to_page.determinant().abs().sqrt();
        let mm = f64::from(width) * det * MM_PER_PT;
        let weight = if self.opts.lineweights { lineweight(mm) } else { Lineweight::ByLayer };
        if translucent(paint) {
            self.approximated("translucent objects drawn opaque");
        }
        let clip = self.clip();
        let white = is_pure_white(paint);
        for (verts, closed) in self.subpaths(path, to_page) {
            let Some((lo, hi)) = clip else {
                let color = self.stroke_ink(color, white, &verts, closed);
                self.add_poly(verts, closed, color, weight);
                continue;
            };
            match relation(&verts, closed, lo, hi) {
                Relation::Inside => {
                    let color = self.stroke_ink(color, white, &verts, closed);
                    self.add_poly(verts, closed, color, weight);
                }
                Relation::Outside => {}
                Relation::Crossing if verts.iter().all(|v| v.bulge == 0.0) => {
                    for run in clipped_runs(&verts, closed, lo, hi) {
                        let color = self.stroke_ink(color, white, &run, false);
                        self.add_poly(run, false, color, weight);
                    }
                }
                Relation::Crossing => {
                    self.approximated("curved lines crossing a clip kept whole");
                    let color = self.stroke_ink(color, white, &verts, closed);
                    self.add_poly(verts, closed, color, weight);
                }
            }
        }
    }

    fn fill(&mut self, path: &BezPath, to_page: Affine, paint: &Paint<'_>, rule: &FillRule) {
        if !self.opts.fills {
            return;
        }
        if is_white(paint) {
            return self.left_out(LeftOut::WhiteFill);
        }
        let Some(color) = color_of(paint) else {
            if matches!(paint, Paint::Pattern(_)) {
                self.left_out(LeftOut::PatternFill);
            }
            return;
        };
        if translucent(paint) {
            self.approximated("translucent objects drawn opaque");
        }
        let clip = self.clip();
        let mut kept_whole = false;
        let loops: Vec<HatchLoop> = self
            .subpaths(path, to_page)
            .into_iter()
            // Two vertices enclose an area only through an arc.
            .filter(|(v, _)| v.len() >= 3 || (v.len() == 2 && v.iter().any(|p| p.bulge != 0.0)))
            .filter_map(|(v, closed)| {
                let Some((lo, hi)) = clip else { return Some((v, closed)) };
                match relation(&v, closed, lo, hi) {
                    Relation::Inside => Some((v, closed)),
                    Relation::Outside => None,
                    Relation::Crossing if v.iter().all(|p| p.bulge == 0.0) => {
                        let cut = clip_polygon(v.iter().map(|p| p.p).collect(), lo, hi);
                        (cut.len() >= 3).then(|| (cut.into_iter().map(PolyVertex::new).collect(), closed))
                    }
                    Relation::Crossing => {
                        kept_whole = true;
                        Some((v, closed))
                    }
                }
            })
            .enumerate()
            .map(|(i, (vertices, _))| HatchLoop { vertices, outer: i == 0, boundary_flags: None, open: false, sources: Vec::new() })
            .collect();
        if kept_whole {
            self.approximated("curved filled shapes crossing a clip kept whole");
        }
        if loops.is_empty() {
            return;
        }
        let curved = loops.iter().any(|l| l.vertices.iter().any(|v| v.bulge != 0.0));
        let loops = match fill::normalize(loops, *rule, self.verts_left, FLATTEN_TOL_PT * self.opts.unit) {
            Ok(loops) => loops,
            Err(reason) => return self.fail(reason),
        };
        if loops.is_empty() {
            return;
        }
        if curved && loops.iter().all(|l| l.vertices.iter().all(|v| v.bulge == 0.0)) {
            self.approximated("curved fill boundaries sampled for winding-rule conversion");
        }
        let verts = loops.iter().map(|l| l.vertices.len()).sum();
        if self.backdrops.len() >= MAX_BACKDROPS {
            self.backdrops_full = true;
        } else {
            // A bulged edge can bow past its end points, so the box is the arc-aware one.
            let boxes = loops.iter().map(|l| Polyline { vertices: l.vertices.clone(), closed: true }.bounds());
            // A box with no area paints nothing and is no backdrop: collinear points along a page
            // axis, or a fill that only touches a clip edge and is cut to a sliver by rounding.
            if let Some(b) = boxes.reduce(|a, b| a.union(&b))
                && b.max.x - b.min.x > BOX_EPS
                && b.max.y - b.min.y > BOX_EPS
            {
                self.backdrops.push((b.min, b.max));
            }
        }
        let hatch = Hatch {
            pattern: "SOLID".into(),
            solid: true,
            loops,
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: Vec::new(),
            pixel_size: None,
            open_loops: Vec::new(),
        };
        self.add(LAYER_FILLS, color, Lineweight::ByLayer, EntityKind::Hatch(hatch), verts);
    }

    fn glyph_text(&mut self, glyph: &Glyph<'_>, to_page: Affine, glyph_to_text: Affine, paint: &Paint<'_>, stroke: bool) {
        if !self.opts.text || self.failure.is_some() {
            return;
        }
        if stroke {
            self.stroking = true;
        } else if std::mem::take(&mut self.stroking) {
            self.filled.clear();
        }
        self.glyphs += 1;
        if self.glyphs > MAX_GLYPHS {
            return self.fail(&format!("more than {MAX_GLYPHS} glyphs on the page"));
        }
        let Glyph::Outline(g) = glyph else { return self.left_out(LeftOut::Type3) };
        let Some(color) = color_of(paint) else { return };
        let ch = match g.as_unicode() {
            Some(BfString::Char(c)) => c.to_string(),
            Some(BfString::String(s)) => s,
            None => return self.left_out(LeftOut::NoUnicode),
        };
        // A ToUnicode entry may map one code to a string of any length: one glyph gives at most
        // MAX_GLYPH_CHARS characters.
        if ch.chars().take(MAX_GLYPH_CHARS + 1).count() > MAX_GLYPH_CHARS {
            self.approximated("glyph text mappings shortened to 32 characters");
        }
        let ch: String = ch.chars().filter(|c| !c.is_control() && *c != '\u{FFFD}').take(MAX_GLYPH_CHARS).collect();
        if ch.is_empty() {
            return;
        }
        // The outline's 1000-unit em square on the page, in drawing units.
        let m = Affine::scale(self.opts.unit) * to_page * glyph_to_text;
        let origin = pt(m * Point::ZERO);
        let ex = pt(m * Point::new(1000.0, 0.0)) - origin;
        let ey = pt(m * Point::new(0.0, 1000.0)) - origin;
        let (lx, em) = (ex.len(), ey.len());
        if !(origin.x.is_finite() && origin.y.is_finite() && lx > 0.0 && lx.is_finite() && em > 0.0 && em.is_finite()) {
            return;
        }
        let dir = ex * (1.0 / lx);
        if !(dir.x.is_finite() && dir.y.is_finite()) {
            return;
        }
        let end = g.advance_width().map(|w| pt(m * Point::new(f64::from(w), 0.0))).filter(|e| e.x.is_finite() && e.y.is_finite());
        // A glyph is kept when its middle (half its advance along, half the cap height up) lies in
        // the clip. Its origin is no test: a plotter often clips each text to a box drawn through
        // that origin (or ends the page clip there), and rounding then puts it a hair outside. A clip
        // with no area (two clips that only touch) shows nothing.
        let half = end.map_or(dir * (0.25 * em), |e| (e - origin) * 0.5);
        let middle = origin + half + ey * (0.5 * CAP_HEIGHT);
        if let Some((lo, hi)) = self.clip()
            && !(lo.x < hi.x && lo.y < hi.y && (lo.x..=hi.x).contains(&middle.x) && (lo.y..=hi.y).contains(&middle.y))
        {
            return;
        }
        if stroke {
            // The fill of this glyph may wait behind fills that are never stroked (fill-only text
            // drawn before it): those go with it.
            if let Some(i) = self.filled.iter().position(|(at, s)| (*at - origin).len() <= 1e-9 * em.max(1.0) && *s == ch) {
                self.filled.drain(..=i);
                return;
            }
            self.filled.clear();
        }
        // Only a glyph that is drawn counts towards a read note.
        let color = self.ink(color, is_pure_white(paint), middle, middle);
        // The characters this glyph adds, and a space before them, against the page's text budget.
        let Some(left) = self.text_left.checked_sub(ch.chars().count().saturating_add(1)) else {
            return self.fail(&format!("more than {MAX_TEXT_CHARS} characters of text on the page"));
        };
        self.text_left = left;
        if !stroke {
            self.filled.push_back((origin, ch.clone()));
        }

        if let Some(run) = &mut self.run {
            // The same glyph drawn again at the same origin adds nothing; this is tested first,
            // since the gap measured from where the glyph ended is negative.
            if run.color == color && (origin - run.last).len() <= 1e-9 * em.max(1.0) && run.text.ends_with(&ch) {
                return;
            }
            let rel = origin - run.last;
            let along = rel.x * run.dir.x + rel.y * run.dir.y;
            // Measured from the first glyph, so a run cannot drift off its baseline a step at a time.
            let from_start = origin - run.start;
            let across = (from_start.x * run.dir.y - from_start.y * run.dir.x).abs();
            let same = run.color == color && (run.em - em).abs() <= 0.02 * em && run.dir.x * dir.x + run.dir.y * dir.y > 0.9999 && across <= 0.1 * em;
            // Where the previous glyph ended, else the previous origin plus an average glyph.
            let gap = match run.end {
                Some(e) => {
                    let d = origin - e;
                    d.x * run.dir.x + d.y * run.dir.y
                }
                None => along - 0.5 * em,
            };
            if same && (-0.3 * em..=1.5 * em).contains(&gap) {
                if gap > 0.15 * em && !run.text.ends_with(' ') && !ch.starts_with(' ') {
                    run.text.push(' ');
                }
                // The same glyph drawn again where the last one started adds nothing.
                if !(along.abs() < 1e-9 * em.max(1.0) && run.text.ends_with(&ch)) {
                    run.text.push_str(&ch);
                    run.glyphs += 1;
                }
                run.last = origin;
                run.end = end;
                return;
            }
        }
        self.flush_text();
        self.run = Some(Run { start: origin, dir, em, color, text: ch, glyphs: 1, end, last: origin });
    }

    fn flush_text(&mut self) {
        let Some(run) = self.run.take() else { return };
        let value = run.text.trim_end().to_string();
        if value.trim().is_empty() {
            return;
        }
        let fit_end = run.end.filter(|e| run.glyphs >= 2 && (*e - run.start).len() > 1e-9);
        let text = Text {
            insert: v3(run.start),
            align_pt: fit_end.map(v3),
            height: run.em * CAP_HEIGHT,
            value,
            rotation: run.dir.y.atan2(run.dir.x),
            width_factor: 1.0,
            oblique: 0.0,
            style: "Standard".into(),
            halign: if fit_end.is_some() { HAlign::Fit } else { HAlign::Left },
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        };
        self.add(LAYER_TEXT, run.color, Lineweight::ByLayer, EntityKind::Text(text), 1);
    }
}

/// Whether every point of the path, taken to drawing units by `m`, is finite and within
/// [`MAX_COORD`].
fn path_in_range(path: &BezPath, m: Affine) -> bool {
    let ok = |p: Point| {
        let q = m * p;
        q.x.is_finite() && q.y.is_finite() && q.x.abs() <= MAX_COORD && q.y.abs() <= MAX_COORD
    };
    path.elements().iter().all(|el| match *el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => ok(p),
        PathEl::QuadTo(a, b) => ok(a) && ok(b),
        PathEl::CurveTo(a, b, c) => ok(a) && ok(b) && ok(c),
        PathEl::ClosePath => true,
    })
}

/// Whether the paint is a colour that lets what is under it show through.
fn translucent(paint: &Paint<'_>) -> bool {
    matches!(paint, Paint::Color(c) if { let [_, _, _, a] = c.to_rgba().to_rgba8(); a > 0 && a < 255 })
}

/// The rectangle a clip path is, when it is one axis-aligned subpath of four or five straight
/// points; a rectangle with no area when its subpaths enclose none, since that clip shows nothing.
fn rect_of(path: &BezPath) -> Option<Rect> {
    let mut subpaths: Vec<Vec<Point>> = Vec::new();
    let mut closed = false;
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                subpaths.push(vec![p]);
                closed = false;
            }
            PathEl::LineTo(p) => {
                // A line after a close starts a new subpath where the closed one started.
                if closed {
                    let start = subpaths.last().and_then(|s| s.first()).copied().unwrap_or(p);
                    subpaths.push(vec![start]);
                    closed = false;
                }
                match subpaths.last_mut() {
                    Some(s) => s.push(p),
                    None => subpaths.push(vec![p]),
                }
            }
            PathEl::ClosePath => closed = true,
            _ => return None,
        }
    }
    if !subpaths.is_empty() && subpaths.iter().all(|s| collinear(s)) {
        return Some(Rect::ZERO);
    }
    let [pts] = subpaths.as_slice() else { return None };
    let mut pts = pts.clone();
    if !(4..=5).contains(&pts.len()) {
        return None;
    }
    if pts.len() == 5 {
        if pts.first() != pts.last() {
            return None;
        }
        pts.pop();
    }
    // Four corners connected diagonally can form a bow tie, not a rectangular clip.
    if !(0..4).all(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % 4]);
        a != b && ((a.x - b.x).abs() < 1e-6 || (a.y - b.y).abs() < 1e-6)
    }) {
        return None;
    }
    let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)));
    let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
    let on = |v: f64, a: f64, b: f64| (v - a).abs() < 1e-6 || (v - b).abs() < 1e-6;
    // A path that goes back along an edge touches the box without enclosing it; a box with no area
    // clips everything, as the PDF does.
    let flat = (x1 - x0).abs() < 1e-6 || (y1 - y0).abs() < 1e-6;
    let at = |p: &Point, x: f64, y: f64| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6;
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].iter().all(|&(x, y)| pts.iter().filter(|p| at(p, x, y)).count() == 1);
    (pts.iter().all(|p| on(p.x, x0, x1) && on(p.y, y0, y1)) && (flat || corners) && x0.is_finite() && y0.is_finite())
        .then(|| Rect::new(x0, y0, x1, y1))
}

/// Whether the points lie on one straight line, or at one point, to a millionth of a point.
fn collinear(pts: &[Point]) -> bool {
    let Some(&a) = pts.first() else { return true };
    let far = pts.iter().map(|p| *p - a).max_by(|u, v| u.hypot2().total_cmp(&v.hypot2())).unwrap_or_default();
    let len = far.hypot();
    len < 1e-6 || pts.iter().all(|p| (far.cross(*p - a) / len).abs() < 1e-6)
}

/// How a shape lies against a clip rectangle.
enum Relation {
    Inside,
    Outside,
    Crossing,
}

fn relation(verts: &[PolyVertex], closed: bool, lo: Vec2, hi: Vec2) -> Relation {
    if lo.x >= hi.x || lo.y >= hi.y {
        return Relation::Outside;
    }
    let (mut min, mut max) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
    for v in verts {
        min = Vec2::new(min.x.min(v.p.x), min.y.min(v.p.y));
        max = Vec2::new(max.x.max(v.p.x), max.y.max(v.p.y));
    }
    // A bulged edge can enter a clip even when both endpoints are outside it.
    if verts.iter().any(|v| v.bulge != 0.0) {
        let bounds = Polyline { vertices: verts.to_vec(), closed }.bounds();
        min = bounds.min;
        max = bounds.max;
    }
    if min.x >= lo.x - BOX_EPS && min.y >= lo.y - BOX_EPS && max.x <= hi.x + BOX_EPS && max.y <= hi.y + BOX_EPS {
        Relation::Inside
    } else if max.x < lo.x || min.x > hi.x || max.y < lo.y || min.y > hi.y {
        Relation::Outside
    } else {
        Relation::Crossing
    }
}

/// The part of the segment a to b inside the rectangle (Liang-Barsky).
fn clip_segment(a: Vec2, b: Vec2, lo: Vec2, hi: Vec2) -> Option<(Vec2, Vec2)> {
    let d = b - a;
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (p, q) in [(-d.x, a.x - lo.x), (d.x, hi.x - a.x), (-d.y, a.y - lo.y), (d.y, hi.y - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                t0 = t0.max(r);
            } else {
                if r < t0 {
                    return None;
                }
                t1 = t1.min(r);
            }
        }
    }
    Some((a + d * t0, a + d * t1))
}

/// The pieces of a straight-sided polyline inside the rectangle, each an open run of vertices.
fn clipped_runs(verts: &[PolyVertex], closed: bool, lo: Vec2, hi: Vec2) -> Vec<Vec<PolyVertex>> {
    fn flush(cur: &mut Vec<PolyVertex>, runs: &mut Vec<Vec<PolyVertex>>) {
        let run = std::mem::take(cur);
        if run.windows(2).any(|w| (w[0].p - w[1].p).len() > 1e-9) {
            runs.push(run);
        }
    }
    let n = verts.len();
    let segments = if closed { n } else { n.saturating_sub(1) };
    let (mut runs, mut cur) = (Vec::new(), Vec::new());
    for i in 0..segments {
        match clip_segment(verts[i].p, verts[(i + 1) % n].p, lo, hi) {
            None => flush(&mut cur, &mut runs),
            Some((p, q)) => {
                if cur.last().is_none_or(|l: &PolyVertex| (l.p - p).len() > 1e-9) {
                    flush(&mut cur, &mut runs);
                    cur.push(PolyVertex::new(p));
                }
                cur.push(PolyVertex::new(q));
            }
        }
    }
    flush(&mut cur, &mut runs);
    runs
}

/// A polygon cut to the rectangle (Sutherland-Hodgman).
fn clip_polygon(mut poly: Vec<Vec2>, lo: Vec2, hi: Vec2) -> Vec<Vec2> {
    // Each edge: the axis (0 = x, 1 = y), its value and whether the kept side is the greater one.
    for (axis, value, keep_greater) in [(0, lo.x, true), (0, hi.x, false), (1, lo.y, true), (1, hi.y, false)] {
        let get = |v: Vec2| if axis == 0 { v.x } else { v.y };
        let inside = |v: Vec2| if keep_greater { get(v) >= value } else { get(v) <= value };
        let mut out = Vec::with_capacity(poly.len() + 4);
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            if inside(a) {
                out.push(a);
            }
            if inside(a) != inside(b) {
                out.push(a + (b - a) * ((value - get(a)) / (get(b) - get(a))));
            }
        }
        poly = out;
        if poly.is_empty() {
            break;
        }
    }
    poly
}

/// Append a cubic from the last vertex of `cur`: a circular arc becomes a bulge on that vertex,
/// any other curve is flattened to `tol`.
fn curve(cur: &mut Vec<PolyVertex>, c: [Vec2; 4], tol: f64) {
    if let Some(bulge) = arc_bulge(c, tol) {
        if let Some(last) = cur.last_mut() {
            last.bulge = bulge;
        }
        cur.push(PolyVertex::new(c[3]));
        return;
    }
    let path = [
        PathEl::MoveTo(Point::new(c[0].x, c[0].y)),
        PathEl::CurveTo(Point::new(c[1].x, c[1].y), Point::new(c[2].x, c[2].y), Point::new(c[3].x, c[3].y)),
    ];
    // The segment count grows with the curve's size over the tolerance: keep the tolerance from
    // falling below a fixed fraction of the size.
    let (lo, hi) = c.iter().fold((Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN)), |(lo, hi), p| {
        (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))
    });
    let size = (hi.x - lo.x).max(hi.y - lo.y);
    kurbo::flatten(path, tol.max(size / CURVE_RESOLUTION).max(1e-9), |el| {
        // Past the cap the rest is dropped; the caller's next check refuses the path.
        if let PathEl::LineTo(p) = el
            && cur.len() <= MAX_POLY_VERTS
        {
            cur.push(PolyVertex::new(pt(p)));
        }
    });
}

fn cubic_at(c: &[Vec2; 4], t: f64) -> Vec2 {
    let u = 1.0 - t;
    c[0] * (u * u * u) + c[1] * (3.0 * u * u * t) + c[2] * (3.0 * u * t * t) + c[3] * (t * t * t)
}

/// The bulge of the circular arc a cubic stays within `tol` of, if it is one (and under a full turn).
fn arc_bulge(c: [Vec2; 4], tol: f64) -> Option<f64> {
    let (a, m, b) = (c[0], cubic_at(&c, 0.5), c[3]);
    let chord = b - a;
    let len = chord.len();
    if !(len.is_finite() && len > 100.0 * tol) {
        return None;
    }
    // The circle through the ends and the middle.
    let d = 2.0 * (a.x * (m.y - b.y) + m.x * (b.y - a.y) + b.x * (a.y - m.y));
    if d.abs() < 1e-12 * len * len {
        return None;
    }
    let (a2, m2, b2) = (a.x * a.x + a.y * a.y, m.x * m.x + m.y * m.y, b.x * b.x + b.y * b.y);
    let center =
        Vec2::new((a2 * (m.y - b.y) + m2 * (b.y - a.y) + b2 * (a.y - m.y)) / d, (a2 * (b.x - m.x) + m2 * (a.x - b.x) + b2 * (m.x - a.x)) / d);
    let r = (a - center).len();
    if !r.is_finite() || r < len * 0.5 * (1.0 - 1e-9) {
        return None;
    }
    // Every sample must lie on it.
    for t in [0.125, 0.25, 0.375, 0.625, 0.75, 0.875] {
        if ((cubic_at(&c, t) - center).len() - r).abs() > tol {
            return None;
        }
    }
    // The arc from a to b through m runs counter-clockwise when m lies to the right of a→b.
    let ccw = chord.x * (m.y - a.y) - chord.y * (m.x - a.x) < 0.0;
    let half = (len * 0.5 / r).clamp(-1.0, 1.0).asin();
    // The middle lies on the minor arc, unless it is further from the chord than the radius.
    let sag = ((m - a).x * chord.y - (m - a).y * chord.x).abs() / len;
    let theta = if sag > r { std::f64::consts::TAU - 2.0 * half } else { 2.0 * half };
    if theta >= std::f64::consts::TAU - 1e-6 {
        return None;
    }
    let bulge = (theta / 4.0).tan();
    Some(if ccw { bulge } else { -bulge })
}

impl<'a> Device<'a> for Collector {
    fn set_soft_mask(&mut self, mask: Option<SoftMask<'a>>) {
        if mask.is_some() {
            self.approximated("soft masks not applied");
        }
    }
    fn set_blend_mode(&mut self, mode: BlendMode) {
        if mode != BlendMode::Normal {
            self.approximated("blend modes not applied");
        }
    }
    fn draw_path(&mut self, path: &BezPath, transform: Affine, paint: &Paint<'a>, mode: &PathDrawMode) {
        if self.failure.is_some() {
            return;
        }
        self.flush_text();
        // Text drawn again after a shape is a new label on top, not the stroke of the text before.
        self.filled.clear();
        match mode {
            PathDrawMode::Fill(rule) => self.fill(path, transform, paint, rule),
            PathDrawMode::Stroke(p) => {
                if !p.dash_array.is_empty() {
                    self.approximated("dashed paths imported as continuous lines");
                }
                self.stroke(path, transform, paint, p.line_width);
            }
        }
    }
    fn push_clip_path(&mut self, clip: &ClipPath) {
        self.flush_text();
        let rect = rect_of(&clip.path);
        if rect.is_none() {
            self.approximated("clips by a shape other than a rectangle not applied");
        }
        self.clips.push(rect);
    }
    fn push_transparency_group(&mut self, opacity: f32, mask: Option<SoftMask<'a>>, mode: BlendMode) {
        self.flush_text();
        self.set_soft_mask(mask);
        self.set_blend_mode(mode);
        if opacity < 1.0 {
            self.approximated("translucent groups drawn opaque");
        }
    }
    fn draw_glyph(&mut self, glyph: &Glyph<'a>, transform: Affine, glyph_transform: Affine, paint: &Paint<'a>, mode: &GlyphDrawMode) {
        match mode {
            GlyphDrawMode::Fill => self.glyph_text(glyph, transform, glyph_transform, paint, false),
            GlyphDrawMode::Stroke(_) => self.glyph_text(glyph, transform, glyph_transform, paint, true),
            _ => {}
        }
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {
        self.flush_text();
        self.filled.clear();
        self.left_out(LeftOut::Image);
    }
    fn pop_clip_path(&mut self) {
        self.flush_text();
        self.clips.pop();
    }
    fn pop_transparency_group(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-page PDF, 600 x 800 points, drawing `content`.
    fn page(content: &str) -> Vec<u8> {
        format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
             2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
             3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R >> endobj\n\
             4 0 obj << /Length {} >> stream\n{content}\nendstream endobj\n\
             trailer << /Root 1 0 R >>\n%%EOF\n",
            content.len()
        )
        .into_bytes()
    }

    #[test]
    fn many_curves_in_one_path_stop_at_the_vertex_budget() {
        // About 500 vertices a curve and 200 curves in one path: some 100 000 vertices against a
        // budget of 10 000. The path is refused while its subpaths are built, also when a clip
        // would have left all of it out.
        let curves = "0 0 m 0 1 1 1 1 0 c ".repeat(200);
        let o = PdfImportOptions::default();
        let whole = format!("1000000 0 0 1000000 0 0 cm {curves}S");
        let clipped = format!("q 0 0 1 1 re W n 1000000 0 0 1000000 5000000 5000000 cm {curves}S Q");
        for content in [&whole, &clipped] {
            let e = read_within(&page(content), &o, 10_000).unwrap_err().to_string();
            assert!(e.contains("too much geometry on the page"), "{e}");
        }
        // Within the budget the same path is read.
        let (d, _) = read_within(&page(&whole), &o, MAX_TOTAL_VERTS).unwrap();
        assert_eq!(d.model.iter().count(), 200);
    }
}
