//! A picture pasted from an office program is stored as an Enhanced Metafile. The records are
//! read by `craft-metafile` (craft-libs), which keeps what they draw as filled and stroked paths,
//! bitmaps, pattern fills and text, each with the clip it was drawn under, and bounds what it keeps.
//! [`rasterize`] paints that picture onto a bitmap, which the drawing then shows inside the OLE
//! frame like any other picture. The work of painting is limited too: a picture that repaints the
//! whole bitmap again and again ends when it has used the budget up.

use std::collections::HashMap;
use std::sync::Arc;

use cadcraft_doc::Raster;
use cadcraft_fonts::TextFont;
use craft_metafile::{Cap, HAlign, Item, Join, LineStyle, PlacedClip, PlacedItem, Text, VAlign};
use kurbo::{Affine, BezPath, PathEl, Rect};
use tiny_skia::{
    FillRule, FilterQuality, LineCap, LineJoin, Mask, Paint, PathBuilder, Pattern, Pixmap, PixmapPaint, SpreadMode, Stroke, StrokeDash, Transform,
};

/// Longest side of the bitmap, and most pixels in it.
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 16_000_000;
/// The side the bitmap is made about this long (a picture is shown larger than its own size).
const TARGET_SIDE: f64 = 1600.0;
/// Most work painted, in pixels touched (areas filled and stroked, bitmaps drawn, clip masks made, text boxes).
const MAX_WORK: u64 = 16 * MAX_PIXELS;
/// Most dashes one stroked path is cut into; a line that would make more is drawn solid, and the picture is said to be drawn in
/// part. (The dashes are made along the whole length of the path, also where it lies outside the bitmap.)
const MAX_DASHES: f64 = 20_000.0;
/// The work one dash counts for, in pixels touched: cutting a path into dashes is work the bitmap does not show, but a
/// dash is a few operations, far fewer than a pixel row (a dotted grid of hundreds of lines must be drawn whole, while
/// [`MAX_DASHES`] per path and this cost per dash still end a file made of dash counts).
const DASH_WORK: f64 = 16.0;
/// A CAD text height is the height of the capitals, about 0.72 of the em the metafile gives.
const CAP_HEIGHT: f64 = 0.72;

/// A clip as items name it: the region and the clip paths, by address (items under the same clip share them).
type ClipKey = (Option<usize>, Vec<usize>);

struct Painter {
    pm: Pixmap,
    work: u64,
    /// Whether anything was painted on the bitmap.
    drawn: bool,
    /// Whether an item was left out because the work allowed was spent (not merely used up by the last item drawn).
    omitted: bool,
    /// The mask of the clip last used, for the items that follow under the same clip (shared, not copied: a mask is as large as
    /// the bitmap).
    mask: Option<(ClipKey, Option<Arc<Mask>>)>,
    /// The fonts looked up so far, by the name the file gives (a few: a file's names are not trusted to be few).
    fonts: HashMap<String, TextFont>,
    /// The tiles of pattern fills made into bitmaps, by the address of the tile the reader shares between the fills of one
    /// brush. The tile is kept with its bitmap, so its address cannot be given to another tile while the entry lives.
    tiles: HashMap<*const craft_metafile::Tile, (Arc<craft_metafile::Tile>, Arc<Pixmap>)>,
}

/// The most fonts and tiles kept; past it the oldest are dropped all at once.
const MAX_CACHED: usize = 16;

fn color(rgba: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    p.anti_alias = true;
    p
}

fn transform(a: Affine) -> Transform {
    let c = a.as_coeffs();
    Transform::from_row(c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32, c[4] as f32, c[5] as f32)
}

/// A kurbo path as a tiny-skia one; `None` when it has a point that is not finite or no drawing.
fn skia_path(path: &BezPath) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    let pt = |p: kurbo::Point| (p.x as f32, p.y as f32);
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => pb.move_to(pt(p).0, pt(p).1),
            PathEl::LineTo(p) => pb.line_to(pt(p).0, pt(p).1),
            PathEl::QuadTo(a, b) => pb.quad_to(pt(a).0, pt(a).1, pt(b).0, pt(b).1),
            PathEl::CurveTo(a, b, c) => pb.cubic_to(pt(a).0, pt(a).1, pt(b).0, pt(b).1, pt(c).0, pt(c).1),
            PathEl::ClosePath => pb.close(),
        }
    }
    pb.finish()
}

fn stroke_of(width: f64, line: &LineStyle) -> Stroke {
    let mut s = Stroke {
        // A hairline (0) and anything thinner than a pixel is drawn one pixel wide.
        width: (width as f32).max(1.0),
        miter_limit: line.miter_limit.max(1.0),
        line_cap: match line.cap {
            Cap::Round => LineCap::Round,
            Cap::Square => LineCap::Square,
            Cap::Flat => LineCap::Butt,
        },
        line_join: match line.join {
            Join::Round => LineJoin::Round,
            Join::Bevel => LineJoin::Bevel,
            Join::Miter => LineJoin::Miter,
        },
        ..Stroke::default()
    };
    if !line.dash.is_empty() {
        s.dash = StrokeDash::new(line.dash.clone(), 0.0);
    }
    s
}

/// How many dashes (and gaps) `dash` cuts `path` into: its length over the length of one pattern, times the entries in it.
/// The control points of a curve are taken for its length, which is never less than the length of the curve.
fn dash_count(path: &tiny_skia::Path, dash: &[f32]) -> f64 {
    let period: f64 = dash.iter().map(|d| f64::from(*d)).sum();
    if !period.is_finite() || period <= 0.0 {
        return 0.0;
    }
    let mut length = 0.0f64;
    let mut at = tiny_skia::Point::zero();
    let mut start = at;
    let mut to = |from: &mut tiny_skia::Point, p: tiny_skia::Point| {
        length += f64::from((p.x - from.x).hypot(p.y - from.y));
        *from = p;
    };
    for seg in path.segments() {
        match seg {
            tiny_skia::PathSegment::MoveTo(p) => {
                at = p;
                start = p;
            }
            tiny_skia::PathSegment::LineTo(p) => to(&mut at, p),
            tiny_skia::PathSegment::QuadTo(a, b) => {
                to(&mut at, a);
                to(&mut at, b);
            }
            tiny_skia::PathSegment::CubicTo(a, b, c) => {
                to(&mut at, a);
                to(&mut at, b);
                to(&mut at, c);
            }
            tiny_skia::PathSegment::Close => to(&mut at, start),
        }
    }
    length / period * dash.len() as f64
}

impl Painter {
    fn new(pm: Pixmap) -> Painter {
        Painter { pm, work: 0, drawn: false, omitted: false, mask: None, fonts: HashMap::new(), tiles: HashMap::new() }
    }

    fn spent(&self) -> bool {
        self.work > MAX_WORK
    }

    /// Count `pixels` of work.
    fn charge(&mut self, pixels: f64) {
        self.work = self.work.saturating_add(if pixels.is_finite() { pixels.clamp(1.0, u64::MAX as f64) as u64 } else { 1 });
    }

    /// Charge for painting inside `bounds`, and note that something may show: some of it on the bitmap and
    /// inside the clip `mask`.
    fn touch(&mut self, bounds: tiny_skia::Rect, margin: f32, mask: Option<&Mask>) {
        let (w, h) = (self.pm.width(), self.pm.height());
        let (x0, y0) = ((bounds.left() - margin).max(0.0) as u32, (bounds.top() - margin).max(0.0) as u32);
        let (x1, y1) = (((bounds.right() + margin).min(w as f32).ceil()) as u32, ((bounds.bottom() + margin).min(h as f32).ceil()) as u32);
        if x1 > x0 && y1 > y0 {
            self.charge(f64::from(x1 - x0) * f64::from(y1 - y0));
            // The clip lets nothing of it through when every mask pixel there is 0.
            let open = mask.is_none_or(|m| {
                (y0..y1).any(|y| m.data().get((y * w + x0) as usize..(y * w + x1) as usize).is_some_and(|row| row.iter().any(|a| *a != 0)))
            });
            self.drawn |= open;
        } else {
            self.charge(1.0);
        }
    }

    /// The mask of what the clip lets through, `None` for no clip. A clip with no area gives a mask that
    /// lets nothing through. Making the mask of a clip counts as work, the size of the bitmap, once for the clip
    /// (the items that follow under it share it). A clipping rectangle of a record (`extra`) is cut on a copy of
    /// that mask, at the cost of its own area.
    fn clip(&mut self, region: &Option<Arc<BezPath>>, clips: &[Arc<PlacedClip>], extra: Option<Rect>) -> Option<Arc<Mask>> {
        if region.is_none() && clips.is_empty() && extra.is_none() {
            return None;
        }
        let (w, h) = (self.pm.width(), self.pm.height());
        let base = if region.is_none() && clips.is_empty() {
            None
        } else {
            let key: ClipKey = (region.as_ref().map(|r| Arc::as_ptr(r) as usize), clips.iter().map(|c| Arc::as_ptr(c) as usize).collect());
            if let Some((k, m)) = &self.mask
                && *k == key
            {
                m.clone()
            } else {
                self.charge(f64::from(w) * f64::from(h));
                let built = (|| {
                    let mut mask = Mask::new(w, h)?;
                    match region {
                        Some(r) => mask.fill_path(&skia_path(r)?, FillRule::Winding, true, Transform::identity()),
                        None => mask.fill_path(
                            &PathBuilder::from_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, w as f32, h as f32)?),
                            FillRule::Winding,
                            false,
                            Transform::identity(),
                        ),
                    }
                    for c in clips {
                        let rule = if c.even_odd { FillRule::EvenOdd } else { FillRule::Winding };
                        mask.intersect_path(&skia_path(&c.path)?, rule, true, Transform::identity());
                    }
                    Some(mask)
                })();
                // A clip that cannot be made (no area) shows nothing.
                let built = built.or_else(|| Mask::new(w, h)).map(Arc::new);
                self.mask = Some((key, built.clone()));
                built
            }
        };
        let Some(r) = extra else { return base };
        // The rectangle's own area, and a share of a full pass over the mask for the copy.
        let area = ((r.x1.min(f64::from(w)) - r.x0.max(0.0)).max(0.0)) * ((r.y1.min(f64::from(h)) - r.y0.max(0.0)).max(0.0));
        self.charge(area + f64::from(w) * f64::from(h) / 16.0);
        let cut = (|| {
            let rect = tiny_skia::Rect::from_ltrb(r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32)?;
            let mut mask = match &base {
                Some(b) => (**b).clone(),
                None => {
                    let mut m = Mask::new(w, h)?;
                    m.fill_path(
                        &PathBuilder::from_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, w as f32, h as f32)?),
                        FillRule::Winding,
                        false,
                        Transform::identity(),
                    );
                    m
                }
            };
            mask.intersect_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, Transform::identity());
            Some(mask)
        })();
        // A rectangle with no area shows nothing.
        cut.or_else(|| Mask::new(w, h)).map(Arc::new)
    }

    fn path(&mut self, path: &BezPath, fill: Option<[u8; 4]>, stroke: Option<([u8; 4], f64)>, line: &LineStyle, even_odd: bool, mask: Option<&Mask>) {
        let Some(p) = skia_path(path) else { return };
        let margin = stroke.map_or(0.0, |(_, w)| (w as f32).max(1.0));
        self.touch(p.bounds(), margin, mask);
        if self.spent() {
            self.omitted = true;
            return;
        }
        if let Some(c) = fill {
            let rule = if even_odd { FillRule::EvenOdd } else { FillRule::Winding };
            self.pm.fill_path(&p, &color(c), rule, Transform::identity(), mask);
        }
        if let Some((c, w)) = stroke {
            let mut st = stroke_of(w, line);
            if st.dash.is_some() {
                // Dashes are cut along the whole path before it is clipped to the bitmap: count them as work, and draw a line
                // that would be cut into too many solid.
                let dashes = dash_count(&p, &line.dash);
                if dashes > MAX_DASHES {
                    st.dash = None;
                    self.omitted = true;
                } else {
                    self.charge(dashes * DASH_WORK);
                }
            }
            self.pm.stroke_path(&p, &color(c), &st, Transform::identity(), mask);
        }
    }

    fn bitmap(&mut self, rect: Rect, tf: Affine, width: u32, height: u32, rgba: &[u8], mask: Option<&Mask>) {
        let Some(src) = pixmap(width, height, rgba) else {
            // A bitmap that is too large (or damaged) is not painted, and the picture says so.
            self.omitted |= width > 0 && height > 0;
            return;
        };
        if let Some(b) = tiny_skia::Rect::from_ltrb(rect.x0 as f32, rect.y0 as f32, rect.x1 as f32, rect.y1 as f32) {
            self.touch(b, 0.0, mask);
        }
        if self.spent() {
            self.omitted = true;
            return;
        }
        // The bitmap's pixels to the unit square, then to the picture.
        let to = transform(tf).pre_scale(1.0 / width as f32, 1.0 / height as f32);
        let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..PixmapPaint::default() };
        self.pm.draw_pixmap(0, 0, src.as_ref(), &paint, to, mask);
    }

    fn pattern(&mut self, path: &BezPath, even_odd: bool, tile: &Arc<craft_metafile::Tile>, tf: Affine, mask: Option<&Mask>) {
        let Some(p) = skia_path(path) else { return };
        self.touch(p.bounds(), 0.0, mask);
        if self.spent() {
            self.omitted = true;
            return;
        }
        // The tile is made into a bitmap once, and that costs its own pixels: the fills that share it do not pay again.
        let key = Arc::as_ptr(tile);
        let src = match self.tiles.get(&key) {
            Some((_, src)) => src.clone(),
            None => {
                self.charge(f64::from(tile.width) * f64::from(tile.height));
                let Some(src) = pixmap(tile.width, tile.height, &tile.rgba).map(Arc::new) else {
                    self.omitted |= tile.width > 0 && tile.height > 0;
                    return;
                };
                if self.tiles.len() >= MAX_CACHED {
                    self.tiles.clear();
                }
                self.tiles.insert(key, (tile.clone(), src.clone()));
                src
            }
        };
        let paint =
            Paint { shader: Pattern::new((*src).as_ref(), SpreadMode::Repeat, FilterQuality::Nearest, 1.0, transform(tf)), ..Paint::default() };
        let rule = if even_odd { FillRule::EvenOdd } else { FillRule::Winding };
        self.pm.fill_path(&p, &paint, rule, Transform::identity(), mask);
    }

    /// A string: its text space (x along the baseline, y down, the reference point at the origin) goes to the
    /// bitmap by `tf`.
    fn text(&mut self, t: &Text, tf: Affine, mask: Option<&Mask>) {
        // A transform whose numbers do not fit the bitmap's single-precision ones draws nothing.
        if !tf.as_coeffs().iter().all(|c| c.is_finite() && c.abs() < 1e15) {
            return;
        }
        let em = if t.font.height == 0.0 { 12.0 } else { f64::from(t.font.height).abs() };
        // A string of spaces has no ink, but its cell (an opaque background) and its lines still show.
        let lined = t.font.underline || t.font.strike;
        if !em.is_finite() || t.text.is_empty() || (t.text.trim().is_empty() && t.background.is_none() && !lined) {
            return;
        }
        let face = t.font.family.clone();
        if self.fonts.len() >= MAX_CACHED && !self.fonts.contains_key(&face) {
            self.fonts.clear();
        }
        let font = self.fonts.entry(face.clone()).or_insert_with(|| TextFont::resolve(&face)).clone();
        let oblique = if t.font.italic { 0.2 } else { 0.0 };
        let size = em * CAP_HEIGHT;
        let shaped = cadcraft_fonts::shape_line(&font, &t.text, size, 1.0, oblique);
        // The advances the file gives are the width the string had where it was made; the font drawn here may be
        // another one, so the text is fitted to them.
        let given: f64 = t.dx.iter().map(|d| f64::from(*d)).sum();
        let shaped = if given > 0.0 && shaped.width > 0.0 {
            cadcraft_fonts::shape_line(&font, &t.text, size, (given / shaped.width).clamp(0.5, 2.0), oblique)
        } else {
            shaped
        };
        let c = tf.as_coeffs();
        let scale = (c[0] * c[3] - c[1] * c[2]).abs().sqrt();
        self.charge(em * shaped.width.max(em) * scale * scale);
        if self.spent() {
            self.omitted = true;
            return;
        }
        let left = match t.h_align {
            HAlign::Center => -shaped.width / 2.0,
            HAlign::Right => -shaped.width,
            HAlign::Left => 0.0,
        };
        // Text space runs down: the reference is the baseline, the top of the cell (the em box's ascent lies below
        // it) or the bottom of the cell.
        let baseline = match t.v_align {
            VAlign::Baseline => 0.0,
            VAlign::Bottom => -em * 0.2,
            VAlign::Top => em * 0.8,
        };
        let to = transform(tf);
        let place = |p: &cadcraft_geom::Vec2| ((left + p.x) as f32, (baseline - p.y) as f32);
        // The box of the string, all four corners: a turned or sheared box is not spanned by two of them. The margin
        // keeps a box with no width (a line of text turned 45 degrees) from being a empty one.
        let (top, bottom) = (baseline - em, baseline + em * 0.3);
        let corners =
            [(left, top), (left + shaped.width, top), (left + shaped.width, bottom), (left, bottom)].map(|(x, y)| tf * kurbo::Point::new(x, y));
        let (mut lo, mut hi) = ((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY));
        for c in corners {
            (lo, hi) = ((lo.0.min(c.x), lo.1.min(c.y)), (hi.0.max(c.x), hi.1.max(c.y)));
        }
        if let Some(b) = tiny_skia::Rect::from_ltrb(lo.0 as f32, lo.1 as f32, hi.0 as f32, hi.1 as f32) {
            self.touch(b, (em * scale * 0.35) as f32, mask);
        }
        if let Some(bg) = t.background {
            let cell =
                tiny_skia::Rect::from_ltrb(left as f32, (baseline - em * 0.8) as f32, (left + shaped.width) as f32, (baseline + em * 0.2) as f32);
            if let Some(cell) = cell {
                self.pm.fill_path(&PathBuilder::from_rect(cell), &color(bg), FillRule::Winding, to, mask);
            }
        }
        let ink = color(t.color);
        let bold = t.font.weight >= 600;
        for glyph in &shaped.glyphs {
            let mut pb = PathBuilder::new();
            for contour in glyph {
                for (i, p) in contour.iter().enumerate() {
                    let (x, y) = place(p);
                    if i == 0 {
                        pb.move_to(x, y);
                    } else {
                        pb.line_to(x, y);
                    }
                }
                pb.close();
            }
            if let Some(path) = pb.finish() {
                self.pm.fill_path(&path, &ink, FillRule::Winding, to, mask);
                if bold {
                    let stroke = Stroke { width: (em * 0.03) as f32, ..Stroke::default() };
                    self.pm.stroke_path(&path, &ink, &stroke, to, mask);
                }
            }
        }
        // Underline and strike-out: a bar the length of the string, in the weight of the strokes.
        let bar = em * if bold { 0.08 } else { 0.05 };
        for (on, y) in [(t.font.underline, baseline + em * 0.12), (t.font.strike, baseline - em * 0.3)] {
            if let (true, Some(r)) =
                (on, tiny_skia::Rect::from_ltrb(left as f32, (y - bar / 2.0) as f32, (left + shaped.width) as f32, (y + bar / 2.0) as f32))
            {
                self.pm.fill_path(&PathBuilder::from_rect(r), &ink, FillRule::Winding, to, mask);
            }
        }
        let thin = Stroke { width: (em * if bold { 0.1 } else { 0.06 }) as f32, line_cap: LineCap::Round, ..Stroke::default() };
        for line in &shaped.strokes {
            let mut pb = PathBuilder::new();
            for (i, p) in line.iter().enumerate() {
                let (x, y) = place(p);
                if i == 0 {
                    pb.move_to(x, y);
                } else {
                    pb.line_to(x, y);
                }
            }
            if let Some(path) = pb.finish() {
                self.pm.stroke_path(&path, &ink, &thin, to, mask);
            }
        }
    }
}

/// A bitmap from straight-alpha RGBA rows: `None` when there are not exactly `width` x `height` pixels, or too many.
fn pixmap(width: u32, height: u32, rgba: &[u8]) -> Option<Pixmap> {
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return None;
    }
    let mut pm = Pixmap::new(width, height)?;
    if rgba.len() != pm.data().len() {
        return None;
    }
    let (dst, _) = pm.data_mut().as_chunks_mut::<4>();
    let (src, _) = rgba.as_chunks::<4>();
    for (d, s) in dst.iter_mut().zip(src) {
        let a = u16::from(s[3]);
        let pre = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
        *d = [pre(s[0]), pre(s[1]), pre(s[2]), s[3]];
    }
    Some(pm)
}

/// The path elements `craft-metafile` keeps when it places a picture; past it the rest of the items are left out without a
/// word. (Its own limit, `MAX_PLACED_ELEMENTS`, is private: this is the same number.)
const PLACED_ELEMENTS: usize = 500_000;

/// Whether placing the picture stopped at the limit on the path elements it keeps. The reader says nothing about it, so it is
/// read from what it placed: the elements of the paths and of the clip regions (counted again where the region changes
/// between items, as the reader does) reach the limit. A cut made by a region of an item that was then left out is not seen.
fn placement_was_cut(placed: &[PlacedItem]) -> bool {
    let mut total = 0usize;
    let mut last: Option<&Arc<BezPath>> = None;
    for item in placed {
        let (own, region) = match item {
            PlacedItem::Path { path, region, .. } | PlacedItem::Pattern { path, region, .. } => (path.elements().len(), region),
            PlacedItem::Bitmap { region, .. } | PlacedItem::Text { region, .. } => (0, region),
        };
        if let Some(r) = region
            && !last.is_some_and(|l| Arc::ptr_eq(l, r))
        {
            total = total.saturating_add(r.elements().len());
        }
        last = region.as_ref();
        total = total.saturating_add(own);
    }
    total >= PLACED_ELEMENTS
}

/// Paint the Enhanced Metafile `emf` on a white bitmap. `None` when it is not a metafile, has no size to
/// speak of, or draws nothing. The bitmap is about [`TARGET_SIDE`] pixels on its longer side.
pub fn rasterize(emf: &[u8]) -> Option<Raster> {
    rasterize_checked(emf).map(|(r, _)| r)
}

/// [`rasterize`], and whether the picture is drawn in part: the work allowed for one picture ran out and the records
/// after that point are left out.
pub fn rasterize_checked(emf: &[u8]) -> Option<(Raster, bool)> {
    craft_metafile::sniff(emf)?;
    let picture = craft_metafile::parse(emf).ok()?;
    if !picture.has_size() || picture.items.is_empty() {
        return None;
    }
    let (w, h) = (f64::from(picture.width), f64::from(picture.height));
    if w > 1e7 || h > 1e7 {
        return None;
    }
    let longest = w.max(h);
    // A small picture is made larger, up to 8 times, and a large one smaller, so no picture keeps more pixels than
    // [`TARGET_SIDE`] asks for.
    let k = (TARGET_SIDE / longest).min(8.0).min(f64::from(MAX_SIDE) / longest);
    let mut k = k.max(f64::MIN_POSITIVE);
    while (w * k).ceil() as u64 * (h * k).ceil() as u64 > MAX_PIXELS {
        k *= 0.9;
    }
    let (pw, ph) = (((w * k).ceil() as u32).max(1), ((h * k).ceil() as u32).max(1));
    let mut pm = Pixmap::new(pw, ph)?;
    pm.fill(tiny_skia::Color::WHITE);
    let mut p = Painter::new(pm);
    let placed = picture.place(Rect::new(0.0, 0.0, f64::from(pw), f64::from(ph)), [0.0; 4]);
    // The reader parsed less than the file holds, left images or records out, or placed less than the picture holds.
    p.omitted |= picture.truncated || picture.dropped_images > 0 || picture.skipped_records > 0 || placement_was_cut(&placed);
    for item in placed {
        if p.spent() {
            p.omitted = true;
            break;
        }
        match item {
            PlacedItem::Path { path, fill, stroke, line, even_odd, region, clips } => {
                let mask = p.clip(&region, &clips, None);
                p.path(&path, fill, stroke, &line, even_odd, mask.as_deref());
            }
            PlacedItem::Bitmap { index, rect, transform, region, clips } => {
                if let Some(Item::Bitmap { width, height, rgba, .. }) = picture.items.get(index) {
                    let mask = p.clip(&region, &clips, None);
                    p.bitmap(rect, transform, *width, *height, rgba, mask.as_deref());
                }
            }
            PlacedItem::Pattern { index, path, even_odd, tile, region, clips } => {
                if let Some(Item::Pattern { tile: t, .. }) = picture.items.get(index) {
                    let mask = p.clip(&region, &clips, None);
                    p.pattern(&path, even_odd, t, tile, mask.as_deref());
                }
            }
            PlacedItem::Text { index, transform, clip, region, clips } => {
                if let Some(Item::Text(t)) = picture.items.get(index) {
                    let mask = p.clip(&region, &clips, clip);
                    p.text(t, transform, mask.as_deref());
                }
            }
        }
    }
    // A metafile none of whose records drew is not a picture: the white canvas would hide what the object shows otherwise.
    if !p.drawn {
        return None;
    }
    // The pixels are opaque, so premultiplied and plain bytes are the same.
    let partial = p.omitted;
    Some((Raster::new(pw, ph, p.pm.take())?, partial))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRCCOPY: u32 = 0x00CC_0020;

    fn rec(ty: u32, body: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&ty.to_le_bytes());
        v.extend_from_slice(&u32::try_from(8 + body.len().div_ceil(4) * 4).unwrap().to_le_bytes());
        v.extend_from_slice(body);
        v.resize(8 + body.len().div_ceil(4) * 4, 0);
        v
    }

    fn i32s(v: &[i32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    /// A metafile 40 x 20 pixels with `records` after the header.
    fn emf(records: &[Vec<u8>]) -> Vec<u8> {
        let mut h = vec![0u8; 88];
        h[0..4].copy_from_slice(&1u32.to_le_bytes());
        h[4..8].copy_from_slice(&88u32.to_le_bytes());
        h[8..24].copy_from_slice(&i32s(&[0, 0, 39, 19]));
        h[40..44].copy_from_slice(&0x464D_4520u32.to_le_bytes());
        h[44..48].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        for r in records {
            h.extend_from_slice(r);
        }
        h.extend_from_slice(&rec(14, &[0; 12]));
        h
    }

    fn red_rectangle() -> Vec<Vec<u8>> {
        vec![
            // A solid red brush, handle 1, selected, and no pen.
            rec(39, &[i32s(&[1, 0]), 0x0000_00FFu32.to_le_bytes().to_vec(), vec![0; 4]].concat()),
            rec(37, &1u32.to_le_bytes()),
            rec(37, &0x8000_0008u32.to_le_bytes()),
            rec(43, &i32s(&[10, 5, 30, 15])),
        ]
    }

    fn dark(r: &Raster) -> usize {
        (0..r.height()).flat_map(|y| (0..r.width()).map(move |x| (x, y))).filter(|(x, y)| r.pixel(*x, *y).is_some_and(|p| p[0] < 100)).count()
    }

    #[test]
    fn a_filled_rectangle_lands_where_its_records_say_on_a_white_picture() {
        let r = rasterize(&emf(&red_rectangle())).expect("a picture");
        let at = |x: f64, y: f64| r.pixel((x * f64::from(r.width()) / 40.0) as u32, (y * f64::from(r.height()) / 20.0) as u32).unwrap();
        assert_eq!(at(20.0, 10.0), [255, 0, 0, 255], "inside the rectangle");
        assert_eq!(at(3.0, 2.0), [255, 255, 255, 255], "outside it");
        assert_eq!(at(35.0, 17.0), [255, 255, 255, 255], "outside it");
    }

    #[test]
    fn a_pen_draws_lines_in_its_colour() {
        let records = vec![
            rec(38, &[i32s(&[1, 0, 3, 0]), 0x00FF_0000u32.to_le_bytes().to_vec()].concat()),
            rec(37, &1u32.to_le_bytes()),
            rec(27, &i32s(&[0, 10])),
            rec(54, &i32s(&[39, 10])),
        ];
        let r = rasterize(&emf(&records)).unwrap();
        let p = r.pixel(r.width() / 2, r.height() / 2).unwrap();
        assert!(p[2] > 200 && p[0] < 60, "blue line through the middle: {p:?}");
    }

    fn text_record(clip: bool) -> Vec<u8> {
        let mut body = i32s(&[0, 0, 39, 19, 1]);
        body.extend_from_slice(&[0; 8]);
        body.extend_from_slice(&i32s(&[2, 2]));
        body.extend_from_slice(&2u32.to_le_bytes());
        body.extend_from_slice(&76u32.to_le_bytes());
        body.extend_from_slice(&(if clip { 4u32 } else { 0 }).to_le_bytes());
        body.extend_from_slice(&i32s(&[30, 0, 39, 19]));
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&[b'H', 0, b'i', 0]);
        rec(84, &body)
    }

    /// ExtTextOut of `s` with its reference point at (2, 5).
    fn text_of(s: &str) -> Vec<u8> {
        let mut body = i32s(&[0, 0, 39, 19, 1]);
        body.extend_from_slice(&[0; 8]);
        body.extend_from_slice(&i32s(&[2, 5]));
        body.extend_from_slice(&(s.len() as u32).to_le_bytes());
        body.extend_from_slice(&76u32.to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&i32s(&[0, 0, 0, 0]));
        body.extend_from_slice(&0u32.to_le_bytes());
        for c in s.bytes() {
            body.extend_from_slice(&[c, 0]);
        }
        rec(84, &body)
    }

    /// A font (slot 1, 8 units high) made and selected, with its underline and strike-out flags.
    fn font_records(underline: bool, strike: bool) -> Vec<Vec<u8>> {
        let mut body = 1u32.to_le_bytes().to_vec();
        body.extend_from_slice(&i32s(&[-8, 0, 0, 0, 400]));
        body.extend_from_slice(&[0, u8::from(underline), u8::from(strike), 0, 0, 0, 0, 0]);
        let mut face = [0u8; 64];
        face[..2].copy_from_slice(&[b'A', 0]);
        body.extend_from_slice(&face);
        vec![rec(82, &body), rec(37, &1u32.to_le_bytes())]
    }

    #[test]
    fn a_string_of_spaces_still_paints_its_opaque_background() {
        let red = |r: &Raster| {
            (0..r.height())
                .flat_map(|y| (0..r.width()).map(move |x| (x, y)))
                .filter(|(x, y)| r.pixel(*x, *y).is_some_and(|p| p[0] > 200 && p[1] < 60))
                .count()
        };
        let mut records = vec![rec(18, &2u32.to_le_bytes()), rec(25, &0x0000_00FFu32.to_le_bytes())];
        records.push(text_of("   "));
        let r = rasterize(&emf(&records)).expect("the cell is a picture");
        assert!(red(&r) > 0, "the background of the spaces is painted");
        // Under a transparent background there is nothing to see.
        assert!(rasterize(&emf(&[rec(18, &1u32.to_le_bytes()), text_of("   ")])).is_none());
    }

    #[test]
    fn underline_and_strike_out_add_ink_to_a_string() {
        let ink = |underline, strike| {
            let mut records = font_records(underline, strike);
            records.push(text_of("Hi"));
            let r = rasterize(&emf(&records)).unwrap();
            (0..r.height())
                .flat_map(|y| (0..r.width()).map(move |x| (x, y)))
                .filter_map(|(x, y)| r.pixel(x, y))
                .map(|p| 255 - usize::from(p[0]))
                .sum::<usize>()
        };
        let plain = ink(false, false);
        assert!(ink(true, false) > plain, "the underline is drawn");
        assert!(ink(false, true) > plain, "the strike-out is drawn");
    }

    #[test]
    fn text_makes_dark_pixels_and_is_cut_at_the_clipping_rectangle_of_its_record() {
        let r = rasterize(&emf(&[text_record(false)])).unwrap();
        assert!(dark(&r) > 5, "the letters are drawn: {} dark pixels", dark(&r));
        // Nothing else drew, so there is no picture: the object keeps what it shows otherwise.
        assert!(rasterize(&emf(&[text_record(true)])).is_none(), "the string lies outside its clipping rectangle");
    }

    /// A string 'Hi' with its reference point at (x, 2), cut at a clipping rectangle of its record, the width of a cell.
    fn clipped_text_at(x: i32) -> Vec<u8> {
        let mut body = i32s(&[0, 0, 39, 19, 1]);
        body.extend_from_slice(&[0; 8]);
        body.extend_from_slice(&i32s(&[x, 2]));
        body.extend_from_slice(&2u32.to_le_bytes());
        body.extend_from_slice(&76u32.to_le_bytes());
        body.extend_from_slice(&4u32.to_le_bytes());
        body.extend_from_slice(&i32s(&[x - 1, 0, x + 12, 19]));
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&[b'H', 0, b'i', 0]);
        rec(84, &body)
    }

    #[test]
    fn many_strings_with_their_own_clipping_rectangle_are_all_painted() {
        // A spreadsheet writes each cell as a clipped string; the last one must show as the first does.
        let mut records = vec![clipped_text_at(2); 5000];
        records.push(clipped_text_at(24));
        let (r, partial) = rasterize_checked(&emf(&records)).unwrap();
        assert!(!partial, "the work allowed was enough");
        let right_half = (0..r.height())
            .flat_map(|y| (r.width() / 2..r.width()).map(move |x| (x, y)))
            .filter(|(x, y)| r.pixel(*x, *y).is_some_and(|p| p[0] < 100))
            .count();
        assert!(right_half > 5, "the last string is drawn: {right_half} dark pixels");
    }

    #[test]
    fn a_picture_that_is_more_than_the_work_allowed_says_it_is_drawn_in_part() {
        // Each string that is wider than the bitmap's full clip would be makes work; far more of them than any picture needs.
        let mut records = vec![text_record(false); 200_000];
        records.push(text_record(false));
        let (_, partial) = rasterize_checked(&emf(&records)).unwrap();
        assert!(partial);
        let (_, whole) = rasterize_checked(&emf(&[text_record(false)])).unwrap();
        assert!(!whole);
    }

    /// A straight line of `length` pixels from the left edge, stroked one pixel wide in a pattern of `dash`.
    fn dashed_line(p: &mut Painter, length: f64, dash: &[f32]) {
        let mut path = BezPath::new();
        path.move_to((0.0, 10.0));
        path.line_to((length, 10.0));
        let line = LineStyle { dash: dash.to_vec(), ..LineStyle::default() };
        p.path(&path, None, Some(([0, 0, 0, 255], 1.0)), &line, false, None);
    }

    #[test]
    fn a_line_cut_into_far_too_many_dashes_is_drawn_solid_and_the_picture_is_partial() {
        // Ten million pixels of line in dashes of a pixel: millions of dashes made before the line is cut at the bitmap.
        let mut p = Painter::new(Pixmap::new(40, 20).unwrap());
        dashed_line(&mut p, 10_000_000.0, &[1.0, 1.0]);
        assert!(p.omitted, "the dashes were left out, and that is said");
        // Solid, it still shows on the bitmap: no gap in the middle of the first pixels.
        assert!((0..40).all(|x| p.pm.pixel(x, 10).is_some_and(|c| c.alpha() > 0)), "drawn solid");
    }

    #[test]
    fn dashes_count_as_work_and_a_dashed_line_that_is_long_enough_is_not_partial() {
        // 10,000 dashes and gaps: dashed as asked, and the work they made is counted.
        let mut p = Painter::new(Pixmap::new(40, 20).unwrap());
        dashed_line(&mut p, 10_000.0, &[1.0, 1.0]);
        assert!(!p.omitted);
        assert!(p.work > 40 * 20, "more than the bitmap's own pixels: {}", p.work);
        // A file made of long dash counts still ends: lines just under the limit on one path use the work allowed up, and the
        // rest are left out and said.
        for _ in 0..2000 {
            dashed_line(&mut p, 19_000.0, &[1.0, 1.0]);
        }
        assert!(p.spent());
        assert!(p.omitted);
    }

    #[test]
    fn a_last_fill_that_uses_up_the_work_is_painted_and_the_picture_is_not_called_partial() {
        // A pattern tile is charged for its own pixels when it is first made: that may bring the work past the limit, with
        // the fill itself still painted and no record left out.
        let mut p = Painter::new(Pixmap::new(40, 20).unwrap());
        p.work = MAX_WORK - 1000;
        let tile = Arc::new(craft_metafile::Tile { width: 256, height: 256, rgba: vec![255; 256 * 256 * 4], cell: [1.0, 1.0], origin: [0.0, 0.0] });
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((40.0, 0.0));
        path.line_to((40.0, 20.0));
        path.line_to((0.0, 20.0));
        path.close_path();
        p.pattern(&path, false, &tile, Affine::IDENTITY, None);
        assert!(p.spent());
        assert!(!p.omitted);
        assert!(p.pm.data().iter().any(|b| *b != 0));
        p.pattern(&path, false, &tile, Affine::IDENTITY, None);
        assert!(p.omitted);
    }

    /// A DIB pattern brush (slot 1) of a `side` x `side` 24-bit tile of one grey, selected, with no pen.
    fn dib_brush(side: i32, grey: u8, bit_count: u16) -> Vec<Vec<u8>> {
        let mut info = vec![0u8; 40];
        info[0..4].copy_from_slice(&40u32.to_le_bytes());
        info[4..8].copy_from_slice(&side.to_le_bytes());
        info[8..12].copy_from_slice(&side.to_le_bytes());
        info[12..14].copy_from_slice(&1u16.to_le_bytes());
        info[14..16].copy_from_slice(&bit_count.to_le_bytes());
        let bits = vec![grey; (side * side * 3) as usize];
        let mut body = 1u32.to_le_bytes().to_vec();
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&32u32.to_le_bytes());
        body.extend_from_slice(&40u32.to_le_bytes());
        body.extend_from_slice(&72u32.to_le_bytes());
        body.extend_from_slice(&u32::try_from(bits.len()).unwrap().to_le_bytes());
        body.extend_from_slice(&info);
        body.extend_from_slice(&bits);
        vec![rec(94, &body), rec(37, &1u32.to_le_bytes()), rec(37, &0x8000_0008u32.to_le_bytes())]
    }

    #[test]
    fn many_fills_that_share_one_brush_tile_pay_for_it_once() {
        // 5000 fills of one 256 x 256 tile: charged per fill that is 300 million pixels of work, more than one picture may use.
        let mut records = dib_brush(256, 200, 24);
        records.extend(std::iter::repeat_n(rec(43, &i32s(&[30, 5, 32, 7])), 5000));
        records.push(text_of("Hi"));
        let (r, partial) = rasterize_checked(&emf(&records)).expect("a picture");
        assert!(!partial, "the tile is made once: the work allowed was enough");
        assert!(dark(&r) > 5, "the string after the fills is painted: {} dark pixels", dark(&r));
        let at = r.pixel(r.width() * 31 / 40, r.height() * 6 / 20).unwrap();
        assert!(at[0] < 250, "the fills are painted with the tile: {at:?}");
    }

    #[test]
    fn a_record_the_reader_skips_makes_the_picture_partial() {
        let mut records = red_rectangle();
        let (_, whole) = rasterize_checked(&emf(&records)).unwrap();
        assert!(!whole);
        // A record type the reader does not know.
        records.push(rec(5000, &[0; 8]));
        let (_, partial) = rasterize_checked(&emf(&records)).unwrap();
        assert!(partial);
    }

    #[test]
    fn an_image_the_reader_could_not_decode_makes_the_picture_partial() {
        // A pattern brush whose bitmap says 99 bits a pixel: not read, and the fills with it show nothing.
        let mut records = dib_brush(4, 0, 99);
        records.extend(red_rectangle());
        let (_, partial) = rasterize_checked(&emf(&records)).expect("the red rectangle is drawn");
        assert!(partial);
    }

    #[test]
    fn a_picture_cut_at_the_reader_item_limit_is_partial() {
        // More items than the reader keeps from one file: it stops and keeps what came before (the rest lie beside the bitmap, so they cost no work).
        let mut records = red_rectangle();
        records.extend(std::iter::repeat_n(rec(43, &i32s(&[50, 5, 60, 15])), 200_001));
        let (_, partial) = rasterize_checked(&emf(&records)).unwrap();
        assert!(partial);
    }

    #[test]
    fn a_picture_placed_up_to_the_element_limit_is_partial() {
        // One path of more than 500,000 points, then a rectangle the placing leaves out.
        let points = 520_000usize;
        let mut body = i32s(&[0, 0, 39, 19]);
        body.extend_from_slice(&u32::try_from(points).unwrap().to_le_bytes());
        for i in 0..points {
            let (x, y) = if i % 2 == 0 { (5i16, 5i16) } else { (30, 15) };
            body.extend_from_slice(&x.to_le_bytes());
            body.extend_from_slice(&y.to_le_bytes());
        }
        let mut records = vec![
            rec(39, &[i32s(&[1, 0]), 0x0000_00FFu32.to_le_bytes().to_vec(), vec![0; 4]].concat()),
            rec(37, &1u32.to_le_bytes()),
            rec(37, &0x8000_0008u32.to_le_bytes()),
            rec(59, &[]),
            rec(27, &i32s(&[5, 5])),
            rec(89, &body),
            rec(60, &[]),
            rec(62, &i32s(&[0, 0, 39, 19])),
        ];
        records.push(rec(43, &i32s(&[10, 5, 30, 15])));
        let (_, partial) = rasterize_checked(&emf(&records)).unwrap();
        assert!(partial);
    }

    #[test]
    fn six_hundred_dotted_lines_are_drawn_whole() {
        // A dotted grid: each line a thousand dash entries long, far less work than the bitmap's pixels it crosses.
        let mut p = Painter::new(Pixmap::new(1600, 20).unwrap());
        for _ in 0..600 {
            dashed_line(&mut p, 1600.0, &[1.0, 2.0]);
        }
        assert!(!p.spent());
        assert!(!p.omitted, "every line was drawn");
    }

    #[test]
    fn a_bitmap_too_large_to_paint_makes_the_picture_partial() {
        // 5000 x 5000 source pixels are more than one picture takes: the bitmap is left out, and that is said.
        let mut p = Painter::new(Pixmap::new(40, 20).unwrap());
        p.bitmap(Rect::new(0.0, 0.0, 40.0, 20.0), Affine::IDENTITY, 5000, 5000, &[], None);
        assert!(p.omitted);
        // An empty bitmap has nothing to leave out.
        let mut q = Painter::new(Pixmap::new(40, 20).unwrap());
        q.bitmap(Rect::new(0.0, 0.0, 40.0, 20.0), Affine::IDENTITY, 0, 0, &[], None);
        assert!(!q.omitted);
    }

    #[test]
    fn a_line_of_text_turned_by_a_quarter_turn_is_drawn() {
        // eM11, eM12, eM21, eM22, eDx, eDy
        let turned: Vec<u8> = [0.0f32, 1.0, -1.0, 0.0, 30.0, 2.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let r = rasterize(&emf(&[rec(35, &turned), text_record(false)])).unwrap();
        assert!(dark(&r) > 5, "the letters are drawn: {} dark pixels", dark(&r));
    }

    /// A 2 x 1 bitmap record (green, blue) over the rectangle (x, 0, w, 20) with the given raster operation.
    fn stretch(x: i32, w: i32, rop: u32) -> Vec<u8> {
        let mut info = vec![0u8; 40];
        info[0..4].copy_from_slice(&40u32.to_le_bytes());
        info[4..8].copy_from_slice(&2i32.to_le_bytes());
        info[8..12].copy_from_slice(&1i32.to_le_bytes());
        info[12..14].copy_from_slice(&1u16.to_le_bytes());
        info[14..16].copy_from_slice(&24u16.to_le_bytes());
        let bits = [0u8, 255, 0, 255, 0, 0, 0, 0];
        let mut body = i32s(&[0, 0, 39, 19, x, 0, 0, 0, 2, 1]);
        body.extend_from_slice(&80u32.to_le_bytes());
        body.extend_from_slice(&40u32.to_le_bytes());
        body.extend_from_slice(&120u32.to_le_bytes());
        body.extend_from_slice(&8u32.to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&rop.to_le_bytes());
        body.extend_from_slice(&i32s(&[w, 20]));
        body.extend_from_slice(&info);
        body.extend_from_slice(&bits);
        rec(81, &body)
    }

    #[test]
    fn a_bitmap_is_stretched_over_its_rectangle() {
        // A 2 x 1 pixel 24-bit bitmap: green, then blue, drawn over the left half.
        let r = rasterize(&emf(&[stretch(0, 20, SRCCOPY)])).unwrap();
        let w = f64::from(r.width());
        let left = r.pixel((w * 0.1) as u32, r.height() / 2).unwrap();
        let right = r.pixel((w * 0.4) as u32, r.height() / 2).unwrap();
        assert!(left[1] > 200 && left[0] < 60, "green on the left: {left:?}");
        assert!(right[2] > 200 && right[0] < 60, "blue on the right: {right:?}");
        assert_eq!(r.pixel((w * 0.8) as u32, r.height() / 2).unwrap(), [255, 255, 255, 255], "white beyond it");
    }

    #[test]
    fn a_metafile_that_draws_nothing_on_the_picture_is_not_a_picture() {
        assert!(rasterize(&emf(&[])).is_none());
        assert!(rasterize(&emf(&[rec(37, &1u32.to_le_bytes())])).is_none());
        assert!(rasterize(&[]).is_none());
        assert!(rasterize(&[1, 0, 0, 0]).is_none());
        let outside = vec![
            rec(39, &[i32s(&[1, 0]), 0x0000_00FFu32.to_le_bytes().to_vec(), vec![0; 4]].concat()),
            rec(37, &1u32.to_le_bytes()),
            rec(37, &0x8000_0008u32.to_le_bytes()),
            rec(43, &i32s(&[50, 5, 60, 15])),
        ];
        assert!(rasterize(&emf(&outside)).is_none(), "the fill is clipped away");
        assert!(rasterize(&emf(&red_rectangle())).is_some());
    }

    #[test]
    fn a_large_metafile_is_made_smaller() {
        let mut big = emf(&red_rectangle());
        big[8..24].copy_from_slice(&i32s(&[0, 0, 3999, 3999]));
        let r = rasterize(&big).expect("a picture");
        assert!(r.width() < 2000 && r.height() < 2000, "about the target side, not the 4000 pixels it says: {}", r.width());
    }

    #[test]
    fn records_that_repaint_the_picture_again_and_again_end_with_the_work_limit() {
        let full = [rec(43, &i32s(&[0, 0, 39, 19]))];
        let many: Vec<Vec<u8>> = full.iter().cycle().take(100_000).cloned().collect();
        let started = std::time::Instant::now();
        let _ = rasterize(&emf(&many));
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "bounded work");
    }

    #[test]
    fn damaged_metafiles_give_none_or_a_picture_and_never_panic() {
        let full = emf(&red_rectangle());
        for n in 0..full.len() {
            let _ = rasterize(&full[..n]);
        }
        // A record that claims to be longer than the data, and a huge picture.
        let mut cut = full.clone();
        cut[88 + 4..88 + 8].copy_from_slice(&0x00FF_FFF0u32.to_le_bytes());
        let _ = rasterize(&cut);
        let mut huge = full;
        huge[8..24].copy_from_slice(&i32s(&[0, 0, 900_000, 900_000]));
        assert!(rasterize(&huge).is_none_or(|r| u64::from(r.width()) * u64::from(r.height()) <= MAX_PIXELS));
    }
}
