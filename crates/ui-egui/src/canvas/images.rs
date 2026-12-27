//! Raster images on the canvas. Each image is a pyramid of levels, each half the size of the one
//! before, cut into tiles that are uploaded as egui textures when first seen. The level drawn is
//! the smallest that still has a pixel for every screen pixel: zoomed in past the file's own
//! resolution that is the file's own pixels, smoothed by the texture filter (the pyramid adds no
//! detail); zoomed out it is an averaged-down level (halving stops at the first level whose
//! longer side is 256 px or less, or smaller when visible tone variants share the texture budget).
//! Tiles are uploaded when first seen; once an image holds more than 64 million texels, those
//! off screen are let go. Images are
//! drawn as meshes under the drawing's lines (the drawing itself goes through the GPU callback,
//! so images are not yet interleaved with it in draw order).
//!
//! A brightness and contrast that turns pixels fully dark or light has to be applied to the file's
//! own pixels to look as in a plot ([`Tone::clips`]), and doing that for a reduced level walks the
//! full-size picture. A tile is therefore painted at once with the setting applied to the averaged
//! pixels, and the exact one replaces it after the value has stayed for a moment: made on a worker
//! thread, one tile at a time. The web build has no threads and makes one a frame.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use cadcraft_doc::Raster;
use cadcraft_engine::ImageAdjust;
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::{DImage, DisplayList, Kind, Tone};
use egui::{Color32, Mesh, Rect, Shape, TextureHandle, TextureOptions, epaint::Vertex, pos2};

use super::Xf;

/// The longest tile side uploaded, whatever the device allows.
const MAX_TILE_SIDE: usize = 2048;
/// Above this many uploaded texels per image, tiles not drawn this frame are let go.
const MAX_UPLOADED_TEXELS: usize = 64_000_000;
/// The pyramid stops once a level's longer side is at most this.
const SMALLEST_LEVEL: usize = 256;
/// How long a rough tile is shown before its exact one is made: a moving slider passes its values
/// sooner, so no work is spent on them.
const SETTLE_SECONDS: f64 = 0.15;

/// One level of an image's pyramid.
struct Level {
    width: usize,
    height: usize,
    /// Its pixels; empty for the first level, which is the raster's own.
    rgba: Vec<u8>,
    /// Tiles uploaded so far, by column, row and the brightness and contrast they are drawn with.
    tiles: HashMap<(usize, usize, Tone), Tile>,
}

/// One uploaded tile.
struct Tile {
    texture: TextureHandle,
    /// Set while it shows the tone applied to the averaged pixels and the exact one is still to be
    /// made (see [`sharpen`]): the egui time it was uploaded.
    rough_since: Option<f64>,
}

/// The tile an exact one is made for: its level and key there, and the part of the level it is.
#[derive(Clone, Copy)]
struct Wanted {
    level: usize,
    at: (usize, usize, Tone),
    origin: (usize, usize),
    size: (usize, usize),
}

impl Wanted {
    fn make(self, raster: &Raster) -> Option<Vec<u8>> {
        toned(raster, self.level, self.origin, self.size, self.at.2)
    }
}

/// An exact tile being made on a worker thread.
struct Job {
    /// Also keeps the address of the pixels, their pyramid's key, from being used again.
    pixels: Weak<Raster>,
    wanted: Wanted,
    rx: Receiver<Option<Vec<u8>>>,
}

/// The work on exact tiles, apart from the tiles themselves.
#[derive(Default)]
struct Exact {
    /// At most one at a time, whatever the number of tiles and values waiting.
    job: Option<Job>,
    /// The egui pass a tile was last made in on the painting thread, where there are no workers.
    made_in: Option<u64>,
}

/// The pyramid of one image; it goes when its pixels do.
struct Pyramid {
    pixels: Weak<Raster>,
    /// Its levels, the first of them the raster, with the colours the file has: settings are
    /// applied to them as a tile is uploaded (see [`tile`]; some are redone from the file's pixels
    /// afterwards, see [`sharpen`]).
    levels: Vec<Level>,
    /// The brightness and contrast settings its tiles are for, each with the last egui pass that
    /// had an image with them.
    tones: HashMap<Tone, u64>,
    /// The tiles drawn in the egui pass `drawn_in`, as (level, column, row, tone): what the images of
    /// one pass share is kept together when the texels are over the limit.
    drawn: std::collections::HashSet<(usize, usize, usize, Tone)>,
    /// Those of the pass before it: an image drawn late in a pass is not the first of the next,
    /// so its tiles must outlast the first image's trim.
    drawn_before: std::collections::HashSet<(usize, usize, usize, Tone)>,
    drawn_in: u64,
}

/// Pyramids by the address of the pixels they were made from, and the work on their exact tiles,
/// kept between frames. Behind mutexes of their own: uploading a texture takes the context's lock,
/// which `Context::data_mut` holds. The pyramids are locked first.
#[derive(Clone, Default)]
struct Textures(Arc<Mutex<HashMap<usize, Pyramid>>>, Arc<Mutex<Exact>>);

/// The `width` x `height` pixels at the start of `rgba`, whose rows are `stride` pixels long, at half
/// the size: each pixel the average of up to four, with the red, green and blue values changed by
/// `table` first. A pixel counts for the colour by its opacity, so what is see-through adds none.
fn halved(rgba: &[u8], stride: usize, width: usize, height: usize, table: Option<&[u8; 256]>) -> Option<(Vec<u8>, usize, usize)> {
    let (w, h) = (width.div_ceil(2), height.div_ceil(2));
    let mut out = Vec::with_capacity(w.checked_mul(h)?.checked_mul(4)?);
    let new: [u16; 256] = std::array::from_fn(|v| table.map_or(v as u16, |t| u16::from(t[v])));
    let average = |four: [[u8; 4]; 4]| -> [u8; 4] {
        let [a, b, c, d] = four;
        let opacity = four.map(|p| u32::from(p[3]));
        let sum: u32 = opacity.iter().sum();
        if sum == 0 || opacity == [opacity[0]; 4] {
            return std::array::from_fn(|i| {
                let value = |p: [u8; 4]| if i < 3 { new[usize::from(p[i])] } else { u16::from(p[i]) };
                ((value(a) + value(b) + value(c) + value(d) + 2) / 4) as u8
            });
        }
        std::array::from_fn(|i| match i {
            3 => ((sum + 2) / 4) as u8,
            _ => ((four.iter().zip(opacity).map(|(p, o)| u32::from(new[usize::from(p[i])]) * o).sum::<u32>() + sum / 2) / sum) as u8,
        })
    };
    let (pitch, bytes) = (stride.checked_mul(4)?, width.checked_mul(4)?);
    let row = |y: usize| Some(rgba.get(y.checked_mul(pitch)?..)?.get(..bytes)?.as_chunks::<4>().0.as_chunks::<2>());
    for y in 0..h {
        // An odd last row or column counts twice.
        let ((upper, end), (lower, lower_end)) = (row(y * 2)?, row((y * 2 + 1).min(height - 1))?);
        for ([a, b], [c, d]) in upper.iter().zip(lower) {
            out.extend(average([*a, *b, *c, *d]));
        }
        if let ([a], [c]) = (end, lower_end) {
            out.extend(average([*a, *a, *c, *c]));
        }
    }
    Some((out, w, h))
}

/// The `w` x `h` pixels from (`x`, `y`) on of level `index` of `raster`, with `tone` applied to the
/// file's own pixels. Nothing in between is kept: each value of a slider would keep its own. The
/// work grows with the full-size pixels under the tile, so it is not done while painting where
/// there are threads.
fn toned(raster: &Raster, index: usize, (x, y): (usize, usize), (w, h): (usize, usize), tone: Tone) -> Option<Vec<u8>> {
    let (width, height) = (usize::try_from(raster.width()).ok()?, usize::try_from(raster.height()).ok()?);
    let scale = 1usize.checked_shl(u32::try_from(index).ok()?)?;
    let (x, y) = (x.checked_mul(scale)?, y.checked_mul(scale)?);
    let size = (w.checked_mul(scale)?.min(width.checked_sub(x)?), h.checked_mul(scale)?.min(height.checked_sub(y)?));
    let from = raster.rgba().get(y.checked_mul(width)?.checked_add(x)?.checked_mul(4)?..)?;
    let mut done = halved(from, width, size.0, size.1, tone.table().as_ref())?;
    for _ in 1..index {
        done = halved(&done.0, done.1, done.1, done.2, None)?;
    }
    (done.1 == w && done.2 == h).then_some(done.0)
}

/// The level to draw at `px_per_unit` device pixels per world unit: the smallest with at least one
/// pixel per device pixel. Level `n` is `2^n` raster pixels to its pixel.
fn level_for(img: &DImage, px_per_unit: f64) -> usize {
    let per_device_pixel = 1.0 / (img.right.len().min(img.down.len()) * px_per_unit);
    if !(per_device_pixel.is_finite() && per_device_pixel > 1.0) {
        return 0;
    }
    per_device_pixel.log2().floor() as usize
}

/// The requested level, coarsened if several visible tone/level variants of one source
/// would together exceed that source's texture budget. This needs no pixel allocation.
fn budgeted_level(mut width: usize, mut height: usize, wanted: usize, variants: usize) -> usize {
    let mut level = 0;
    let budget = MAX_UPLOADED_TEXELS / variants.max(1);
    loop {
        let over = variants > 1 && width.saturating_mul(height) > budget;
        if (!over && (level >= wanted || width.max(height) <= SMALLEST_LEVEL)) || width.max(height) <= 1 {
            return level;
        }
        level += 1;
        width = width.div_ceil(2);
        height = height.div_ceil(2);
    }
}

impl Pyramid {
    fn new(raster: &Arc<Raster>) -> Pyramid {
        Pyramid {
            pixels: Arc::downgrade(raster),
            levels: Vec::new(),
            tones: HashMap::new(),
            drawn: Default::default(),
            drawn_before: Default::default(),
            drawn_in: 0,
        }
    }

    /// Level `wanted`, made if need be, or the last one of a small image, and its place.
    fn reach(&mut self, raster: &Raster, wanted: usize, variants: usize) -> Option<(usize, &mut Level)> {
        let (width, height) = (usize::try_from(raster.width()).ok()?, usize::try_from(raster.height()).ok()?);
        let wanted = budgeted_level(width, height, wanted, variants);
        if self.levels.is_empty() {
            self.levels.push(Level { width, height, rgba: Vec::new(), tiles: HashMap::new() });
        }
        while self.levels.len() <= wanted {
            let last = self.levels.last()?;
            let rgba = if last.rgba.is_empty() { raster.rgba() } else { &last.rgba };
            let Some((rgba, width, height)) = halved(rgba, last.width, last.width, last.height, None) else { break };
            self.levels.push(Level { width, height, rgba, tiles: HashMap::new() });
        }
        let index = wanted.min(self.levels.len().saturating_sub(1));
        Some((index, self.levels.get_mut(index)?))
    }

    fn texels(&self) -> usize {
        let tile = |t: &Tile| t.texture.size()[0].saturating_mul(t.texture.size()[1]);
        self.levels.iter().flat_map(|l| l.tiles.values()).map(tile).sum()
    }

    fn trim(&mut self, budget: usize) {
        if self.texels() > budget {
            // Tiles of other images of this pass and the one before stay: they would be made
            // again, one tone letting go of the other's.
            let Pyramid { levels, drawn, drawn_before, .. } = self;
            for (i, l) in levels.iter_mut().enumerate() {
                l.tiles.retain(|(col, row, tone), _| {
                    let key = (i, *col, *row, *tone);
                    drawn.contains(&key) || drawn_before.contains(&key)
                });
            }
        }
    }
}

/// Tile `at` (column, row, tone), `side` pixels on a side at most, of level `l`, number `index`,
/// uploaded if need be with the tone applied to the level's pixels. For a tone that clips
/// ([`Tone::clips`]) a reduced level is only rough that way, until [`sharpen`] redoes it.
fn tile<'a>(ctx: &egui::Context, l: &'a mut Level, index: usize, raster: &Raster, side: usize, at: (usize, usize, Tone)) -> Option<&'a mut Tile> {
    let (col, row, tone) = at;
    if !l.tiles.contains_key(&at) {
        let (x, y) = (col.checked_mul(side)?, row.checked_mul(side)?);
        let (w, h) = (side.min(l.width.checked_sub(x)?), side.min(l.height.checked_sub(y)?));
        let rgba = if l.rgba.is_empty() { raster.rgba() } else { &l.rgba };
        let mut bytes = Vec::with_capacity(w.checked_mul(h)?.checked_mul(4)?);
        for r in y..y + h {
            let start = r.checked_mul(l.width)?.checked_add(x)?.checked_mul(4)?;
            bytes.extend_from_slice(rgba.get(start..start.checked_add(w.checked_mul(4)?)?)?);
        }
        tone.apply(&mut bytes);
        let name = format!("raster-{:x}-{}x{}-{col}-{row}", std::ptr::from_ref(raster) as usize, l.width, l.height);
        let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &bytes);
        let texture = ctx.load_texture(name, image, TextureOptions::LINEAR);
        let rough_since = (index > 0 && tone.clips()).then(|| ctx.input(|i| i.time));
        l.tiles.insert(at, Tile { texture, rough_since });
    }
    l.tiles.get_mut(&at)
}

/// Put `bytes`, the exact pixels, `size` of them, on `tile`. Without any the rough ones stay, and
/// they are not asked for again.
fn finish(tile: &mut Tile, (w, h): (usize, usize), bytes: Option<Vec<u8>>) {
    tile.rough_since = None;
    if let Some(bytes) = bytes
        && tile.texture.size() == [w, h]
        && w.checked_mul(h).and_then(|n| n.checked_mul(4)) == Some(bytes.len())
    {
        tile.texture.set(egui::ColorImage::from_rgba_unmultiplied([w, h], &bytes), TextureOptions::LINEAR);
    }
}

/// `tile`, on screen, is to be made exact if it is rough: once it has been shown for
/// [`SETTLE_SECONDS`], and after the tile being made now.
fn sharpen(ctx: &egui::Context, exact: &mut Exact, raster: &Arc<Raster>, wanted: Wanted, tile: &mut Tile) {
    let Some(since) = tile.rough_since else { return };
    // The worker asks for a frame when it is done, but only of the window it was started from.
    let wait = if exact.job.is_some() { SETTLE_SECONDS } else { since + SETTLE_SECONDS - ctx.input(|i| i.time) };
    if wait > 0.0 {
        ctx.request_repaint_after(Duration::from_secs_f64(wait.min(SETTLE_SECONDS)));
        return;
    }
    match spawn(raster.clone(), wanted, ctx) {
        Some(rx) => exact.job = Some(Job { pixels: Arc::downgrade(raster), wanted, rx }),
        None => {
            let now = ctx.cumulative_pass_nr();
            if exact.made_in != Some(now) {
                exact.made_in = Some(now);
                finish(tile, wanted.size, wanted.make(raster));
            }
            ctx.request_repaint();
        }
    }
}

/// Put the exact tile a worker has finished on the tile it is for; one let go meanwhile is thrown
/// away.
fn collect(pyramids: &mut HashMap<usize, Pyramid>, exact: &mut Exact) {
    let Some(job) = &exact.job else { return };
    let bytes = match job.rx.try_recv() {
        Ok(bytes) => bytes,
        Err(TryRecvError::Empty) => return,
        // It panicked.
        Err(TryRecvError::Disconnected) => None,
    };
    let Some(Job { pixels, wanted, .. }) = exact.job.take() else { return };
    let level = pyramids.get_mut(&(pixels.as_ptr() as usize)).and_then(|p| p.levels.get_mut(wanted.level));
    if let Some(tile) = level.and_then(|l| l.tiles.get_mut(&wanted.at)) {
        finish(tile, wanted.size, bytes);
    }
}

/// Make the exact tile on a worker thread, which asks `ctx` for a frame when it is done. `None`
/// when there are no threads (the web build) or none could be started.
#[cfg(not(target_arch = "wasm32"))]
fn spawn(raster: Arc<Raster>, wanted: Wanted, ctx: &egui::Context) -> Option<Receiver<Option<Vec<u8>>>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (ctx, window) = (ctx.clone(), ctx.viewport_id());
    let spawned = std::thread::Builder::new().name("cadcraft-tone".into()).spawn(move || {
        let _ = tx.send(wanted.make(&raster));
        ctx.request_repaint_of(window);
    });
    match spawned {
        Ok(_) => Some(rx),
        Err(e) => {
            log::warn!("canvas: could not start a thread for an image tile ({e}); making it on the UI thread");
            None
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn spawn(_raster: Arc<Raster>, _wanted: Wanted, _ctx: &egui::Context) -> Option<Receiver<Option<Vec<u8>>>> {
    None
}

/// `poly` cut to the rectangle `min`..`max` (Sutherland-Hodgman; keeps the order of its points).
fn clip_to_rect(poly: &[Vec2], min: Vec2, max: Vec2) -> Vec<Vec2> {
    let mut out = poly.to_vec();
    // Inside is `v * sign >= limit`, for each side in turn.
    for (x_axis, sign, limit) in [(true, 1.0, min.x), (true, -1.0, -max.x), (false, 1.0, min.y), (false, -1.0, -max.y)] {
        let dist = |q: Vec2| (if x_axis { q.x } else { q.y }) * sign - limit;
        let input = std::mem::take(&mut out);
        let mut prev = input.last().copied();
        for cur in input {
            if let Some(p) = prev {
                let (dp, dc) = (dist(p), dist(cur));
                if (dp < 0.0) != (dc < 0.0) {
                    out.push(p + (cur - p) * (dp / (dp - dc)));
                }
            }
            if dist(cur) >= 0.0 {
                out.push(cur);
            }
            prev = Some(cur);
        }
    }
    out
}

/// `outline` as a rectangle when it is one with sides along the axes.
fn axis_rect(outline: &[Vec2]) -> Option<Bounds2> {
    if outline.len() != 4 {
        return None;
    }
    let bounds = Bounds2::from_points(outline.iter().copied());
    // Four points are such a rectangle when each lies on a corner of their bounding box.
    let close = (bounds.width() + bounds.height()) * 1e-9;
    let on_either = |v: f64, low: f64, high: f64| (v - low).abs() <= close || (v - high).abs() <= close;
    let on_a_corner = |q: &Vec2| on_either(q.x, bounds.min.x, bounds.max.x) && on_either(q.y, bounds.min.y, bounds.max.y);
    outline.iter().all(on_a_corner).then_some(bounds)
}

/// Set (or with `None` clear) the running IMAGEADJUST: until the next call its images are drawn
/// with its values instead of the drawing's.
pub(super) fn set_preview(ctx: &egui::Context, adjust: Option<ImageAdjust>) {
    ctx.data_mut(|d| d.insert_temp(preview_id(), adjust.filter(|a| !a.images.is_empty()).map(Arc::new)));
}

fn preview_id() -> egui::Id {
    egui::Id::unique("cadcraft-image-adjust")
}

/// `img` as it is drawn while `adjust` runs.
fn previewed<'a>(img: &'a DImage, adjust: Option<&ImageAdjust>) -> std::borrow::Cow<'a, DImage> {
    use std::borrow::Cow;
    let Some(set) = adjust.filter(|a| a.images.contains(&img.object)).map(|a| a.set) else { return Cow::Borrowed(img) };
    let tone = Tone { brightness: set.brightness.unwrap_or(img.tone.brightness), contrast: set.contrast.unwrap_or(img.tone.contrast) };
    Cow::Owned(DImage { tone, fade: set.fade.unwrap_or(img.fade), ..img.clone() })
}

/// Draw the images of `list`.
pub(super) fn draw(p: &egui::Painter, xf: &Xf, list: &DisplayList) {
    let adjust: Option<Arc<ImageAdjust>> = p.ctx().data(|d| d.get_temp(preview_id())).flatten();
    let shown: Vec<_> = list.images.iter().map(|i| previewed(i, adjust.as_deref())).collect();
    let cache = textures(p.ctx());
    if let Ok(mut pyramids) = cache.0.lock() {
        if let Ok(mut exact) = cache.1.lock() {
            collect(&mut pyramids, &mut exact);
        }
        // Pyramids whose pixels are gone (drawing closed, image undone) go, also when the list has
        // no images left to draw.
        pyramids.retain(|_, pyramid| pyramid.pixels.strong_count() > 0);
        // So do the tiles of a brightness and contrast no image has any more: a slider makes new
        // ones at every step. A pass can draw several lists (a layout and its viewport), so a
        // tone goes only when the pass before this one had no image with it either.
        let now = p.ctx().cumulative_pass_nr();
        for i in &shown {
            if let Some(pyramid) = pyramids.get_mut(&(Arc::as_ptr(&i.raster) as usize)) {
                pyramid.tones.insert(i.tone, now);
            }
        }
        for pyramid in pyramids.values_mut() {
            pyramid.tones.retain(|_, last| last.saturating_add(1) >= now);
            if pyramid.tones.is_empty() {
                continue;
            }
            let Pyramid { levels, tones, .. } = pyramid;
            for l in levels {
                l.tiles.retain(|(_, _, tone), _| tones.contains_key(tone));
            }
        }
    }
    if list.images.is_empty() {
        return;
    }
    let vis = xf.world_bounds();
    let scale = xf.scale * f64::from(p.ctx().pixels_per_point());
    let visible = list.prims.iter().filter_map(|prim| {
        let Kind::Image { index } = prim.kind else { return None };
        let img = shown.get(index as usize)?.as_ref();
        Bounds2::from_points(img.corners()).intersects(&vis).then_some((img, prim.alpha(), level_for(img, scale)))
    });
    let mut variants = HashMap::<usize, HashSet<(Tone, usize)>>::new();
    for (img, _, level) in visible.clone() {
        variants.entry(Arc::as_ptr(&img.raster) as usize).or_default().insert((img.tone, level));
    }
    for (img, alpha, level) in visible {
        let count = variants.get(&(Arc::as_ptr(&img.raster) as usize)).map_or(1, HashSet::len);
        draw_one(p, xf, img, alpha, level, count);
    }
}

/// The image tiles uploaded so far, kept between frames.
fn textures(ctx: &egui::Context) -> Textures {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Textures>(egui::Id::unique("cadcraft-raster-textures")).clone())
}

/// Draw one image as textured meshes, one per tile on screen: its rectangle, or the outline it is
/// clipped to.
fn draw_one(p: &egui::Painter, xf: &Xf, img: &DImage, alpha: u8, wanted: usize, variants: usize) {
    let ctx = p.ctx();
    let raster = &img.raster;
    let cut = cut(img, xf, p.clip_rect());
    if !cut.rect.is_positive() {
        return;
    }
    // Where in the raster the triangles are.
    let Some(tris) = triangles(img, cut.outline).iter().map(|q| img.pixel_of(*q)).collect::<Option<Vec<Vec2>>>() else { return };
    let color = Color32::from_white_alpha((img.opacity(alpha) * 255.0) as u8);
    let textures = textures(ctx);
    let Ok(mut pyramids) = textures.0.lock() else { return };
    let Ok(mut exact) = textures.1.lock() else { return };
    let key = Arc::as_ptr(raster) as usize;
    let pyramid = pyramids.entry(key).or_insert_with(|| Pyramid::new(raster));
    let now = ctx.cumulative_pass_nr();
    if pyramid.drawn_in != now {
        // Only the pass just before counts; after a longer pause nothing of it is still in use.
        pyramid.drawn_before = if pyramid.drawn_in.saturating_add(1) == now { std::mem::take(&mut pyramid.drawn) } else { Default::default() };
        pyramid.drawn.clear();
        pyramid.drawn_in = now;
    }
    let Some((index, level)) = pyramid.reach(raster, wanted, variants) else { return };
    let side = ctx.input(|i| i.max_texture_side).clamp(1, MAX_TILE_SIDE);
    // Raster pixels per pixel of this level (not quite 2^index for an odd size).
    let (kx, ky) = (f64::from(raster.width()) / level.width as f64, f64::from(raster.height()) / level.height as f64);
    let mut drawn = Vec::new();
    for row in 0..level.height.div_ceil(side) {
        for col in 0..level.width.div_ceil(side) {
            let (tw, th) = (side.min(level.width - col * side), side.min(level.height - row * side));
            let min = Vec2::new((col * side) as f64 * kx, (row * side) as f64 * ky);
            let max = Vec2::new(((col * side + tw) as f64) * kx, ((row * side + th) as f64) * ky);
            let corners = [img.at(min.x, min.y), img.at(max.x, min.y), img.at(max.x, max.y), img.at(min.x, max.y)];
            let on_screen = Rect::from_points(&corners.map(|q| xf.to_screen(q)));
            if !on_screen.intersects(cut.rect) {
                continue;
            }
            let mut mesh = Mesh::default();
            for t in tris.as_chunks::<3>().0 {
                let piece = clip_to_rect(t, min, max);
                // A fan over the piece, each triangle laid out in turn.
                for pair in piece.get(1..).unwrap_or(&[]).windows(2) {
                    for q in [piece.first(), pair.first(), pair.last()].into_iter().flatten() {
                        let at = img.at(q.x, q.y);
                        let uv =
                            pos2(((q.x - min.x) / (max.x - min.x)).clamp(0.0, 1.0) as f32, ((q.y - min.y) / (max.y - min.y)).clamp(0.0, 1.0) as f32);
                        mesh.indices.push(mesh.vertices.len() as u32);
                        mesh.vertices.push(Vertex { pos: xf.to_screen(at), uv, color });
                    }
                }
            }
            if mesh.indices.is_empty() {
                continue;
            }
            let at = (col, row, img.tone);
            let Some(tile) = tile(ctx, level, index, raster, side, at) else { continue };
            sharpen(ctx, &mut exact, raster, Wanted { level: index, at, origin: (col * side, row * side), size: (tw, th) }, tile);
            mesh.texture_id = tile.texture.id();
            p.with_clip_rect(cut.rect).add(Shape::mesh(mesh));
            drawn.push(at);
        }
    }
    pyramid.drawn.extend(drawn.into_iter().map(|(col, row, tone)| (index, col, row, tone)));
    pyramid.trim(MAX_UPLOADED_TEXELS);
}

/// How an image's clip outlines are applied on the canvas, which can clip a painter to a
/// rectangle but has no general clip.
struct Cut<'a> {
    /// The screen rectangle the painter is clipped to: the canvas, narrowed by every outline
    /// that is a rectangle along the axes (viewports, an upright image's own boundary).
    rect: Rect,
    /// The first outline of another shape, which the mesh itself is cut to. Further ones are
    /// not applied on screen.
    outline: Option<&'a [Vec2]>,
}

fn cut<'a>(img: &'a DImage, xf: &Xf, canvas: Rect) -> Cut<'a> {
    let mut cut = Cut { rect: canvas, outline: None };
    for outline in &img.clips {
        // In a twisted view a rectangle along the drawing's axes is turned on screen.
        match axis_rect(outline).filter(|_| xf.twist == 0.0) {
            Some(b) => cut.rect = cut.rect.intersect(Rect::from_two_pos(xf.to_screen(b.min), xf.to_screen(b.max))),
            None if cut.outline.is_none() => cut.outline = Some(outline),
            None => {}
        }
    }
    cut
}

/// World points, three per triangle, covering what is drawn of `img`: the area inside
/// `outline`, or the whole rectangle.
fn triangles(img: &DImage, outline: Option<&[Vec2]>) -> Vec<Vec2> {
    match outline {
        Some(o) => {
            let mut t = cadcraft_render::triangulate_evenodd(&[o.to_vec()]);
            t.truncate(t.len() - t.len() % 3);
            t
        }
        None => {
            let [a, b, c, d] = img.corners();
            vec![a, b, c, a, c, d]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::{Common, Drawing, EntityKind, Handle, Image, Space};
    use cadcraft_geom::Vec3;
    use cadcraft_render::{Options, build};
    use egui::epaint::ClippedShape;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// `w` x `h` pixels, each with its column in red and its row in green.
    fn raster(w: u32, h: u32) -> Arc<Raster> {
        let px: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [x as u8, y as u8, 0, 255])).collect();
        Arc::new(Raster::new(w, h, px).unwrap())
    }

    /// A drawing with a 10 x 10 unit image of 2 x 2 pixels at the origin, changed by `f`.
    fn list(f: impl FnOnce(&mut Image)) -> DisplayList {
        let mut i = Image { u: Vec3::new(5.0, 0.0, 0.0), v: Vec3::new(0.0, 5.0, 0.0), size: v(2.0, 2.0), path: "a.png".into(), ..Image::default() };
        f(&mut i);
        let mut d = Drawing::new_imperial();
        d.add(&Space::Model, Common::default(), EntityKind::Image(i)).unwrap();
        d.rasters.insert("a.png", raster(2, 2));
        build(&d, &Space::Model, &Options::default())
    }

    /// A 100 x 100 point canvas showing the 10 x 10 square, and what `draw` painted on it.
    fn painted(list: &DisplayList) -> (egui::Context, Vec<ClippedShape>) {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
        let xf = Xf { rect, center: v(5.0, 5.0), scale: 10.0, twist: 0.0 };
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            let painter = ui.ctx().layer_painter(egui::LayerId::background()).with_clip_rect(rect);
            draw(&painter, &xf, list);
        });
        // No renderer takes the uploads in a test.
        out.textures_delta.clear();
        let shapes = std::mem::take(&mut out.shapes);
        (ctx, shapes)
    }

    fn meshes(shapes: &[ClippedShape]) -> Vec<(Rect, &Mesh)> {
        shapes.iter().filter_map(|s| if let Shape::Mesh(m) = &s.shape { Some((s.clip_rect, &**m)) } else { None }).collect()
    }

    #[test]
    fn a_rectangle_along_the_axes_is_recognised() {
        assert!(axis_rect(&[v(0.0, 0.0), v(4.0, 0.0), v(4.0, 2.0), v(0.0, 2.0)]).is_some());
        assert!(axis_rect(&[v(4.0, 2.0), v(0.0, 2.0), v(0.0, 0.0), v(4.0, 0.0)]).is_some());
        assert!(axis_rect(&[v(0.0, 0.0), v(4.0, 1.0), v(4.0, 2.0), v(0.0, 2.0)]).is_none(), "a slanted side");
        assert!(axis_rect(&[v(0.0, 0.0), v(4.0, 0.0), v(0.0, 2.0)]).is_none(), "a triangle");
        assert!(axis_rect(&[]).is_none());
        assert!(axis_rect(&[v(f64::NAN, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)]).is_none());
    }

    #[test]
    fn each_level_is_half_the_size_and_averages_its_pixels() {
        let r = raster(4, 3);
        let (half, w, h) = halved(r.rgba(), 4, 4, 3, None).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(half.len(), 16);
        // Columns 0 and 1 of rows 0 and 1: red 0.5 rounds up, green likewise.
        assert_eq!(&half[..4], &[1, 1, 0, 255]);
        // The odd last row counts twice in the bottom-right pixel: columns 2 and 3 of row 2.
        assert_eq!(&half[12..16], &[3, 2, 0, 255]);
    }

    #[test]
    fn the_level_follows_the_zoom() {
        let img = |px: f64| DImage {
            raster: raster(1, 1),
            origin: v(0.0, 0.0),
            right: v(px, 0.0),
            down: v(0.0, -px),
            clips: Vec::new(),
            fade: 0,
            tone: Tone::default(),
            object: Handle(0),
        };
        // One raster pixel to a screen pixel or larger: all of them.
        assert_eq!(level_for(&img(1.0), 1.0), 0);
        assert_eq!(level_for(&img(1.0), 5.0), 0);
        // Eight raster pixels to a screen pixel.
        assert_eq!(level_for(&img(1.0), 0.125), 3);
        assert_eq!(level_for(&img(1.0), 0.2), 2);
        // Squashed flat: never a number that means anything.
        assert_eq!(level_for(&img(0.0), 1.0), 0);
    }

    #[test]
    fn clipping_keeps_the_points_inside_and_cuts_the_rest() {
        let tri = [v(0.0, 0.0), v(10.0, 0.0), v(0.0, 10.0)];
        assert_eq!(clip_to_rect(&tri, v(-1.0, -1.0), v(11.0, 11.0)), tri, "all inside, in order");
        assert!(clip_to_rect(&tri, v(20.0, 20.0), v(30.0, 30.0)).is_empty());
        let cut = clip_to_rect(&tri, v(0.0, 0.0), v(5.0, 10.0));
        assert_eq!(cut.len(), 4);
        assert!(cut.iter().all(|q| q.x <= 5.0));
    }

    #[test]
    fn an_image_larger_than_a_tile_is_cut_into_tiles_that_meet() {
        let side = 4096;
        let d = {
            let mut d = Drawing::new_imperial();
            let i = Image {
                u: Vec3::new(1.0, 0.0, 0.0),
                v: Vec3::new(0.0, 1.0, 0.0),
                size: v(side as f64, 1.0),
                path: "a.png".into(),
                ..Image::default()
            };
            d.add(&Space::Model, Common::default(), EntityKind::Image(i)).unwrap();
            d.rasters.insert("a.png", Arc::new(Raster::new(side, 1, vec![255; side as usize * 4]).unwrap()));
            d
        };
        let l = build(&d, &Space::Model, &Options::default());
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(8192.0, 100.0));
        let xf = Xf { rect, center: v(side as f64 / 2.0, 0.5), scale: 2.0, twist: 0.0 };
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), max_texture_side: Some(1 << 14), ..Default::default() }, |ui| {
            let painter = ui.ctx().layer_painter(egui::LayerId::background()).with_clip_rect(rect);
            draw(&painter, &xf, &l);
        });
        out.textures_delta.clear();
        let m = meshes(&out.shapes);
        assert_eq!(m.len(), 2, "two tiles of {MAX_TILE_SIDE} pixels");
        let edge = |m: &Mesh, right: bool| {
            m.vertices.iter().map(|q| q.pos.x).fold(if right { f32::MIN } else { f32::MAX }, if right { f32::max } else { f32::min })
        };
        assert_eq!(edge(m[0].1, true), edge(m[1].1, false), "no gap between them");
        assert_ne!(m[0].1.texture_id, m[1].1.texture_id);
    }

    #[test]
    fn image_manager_tone_precedes_averaging_and_keeps_alpha() {
        let pixels = [[0, 0, 0, 80], [255, 255, 255, 180]].concat().repeat(256);
        let r = Raster::new(512, 1, pixels.clone()).unwrap();
        let bright = Tone { brightness: 75, contrast: 50 };
        for tone in [bright, Tone::default(), bright] {
            let mut expected = pixels.clone();
            tone.apply(&mut expected);
            let (half, w, h) = halved(&expected, 512, 512, 1, None).unwrap();
            assert_eq!(toned(&r, 1, (0, 0), (w, h), tone).unwrap(), half);
            assert_eq!(half[3], 130);
        }
        assert_eq!(r.rgba(), pixels);
    }

    #[test]
    fn image_manager_shared_budget_reduces_large_variants() {
        // Only arithmetic on dimensions, with no allocation of large images.
        let full = budgeted_level(4096, 4096, 0, 1);
        let shared = budgeted_level(4096, 4096, 0, 4);
        assert!(shared > full);
        let reduced = 4096usize.div_ceil(1 << shared);
        assert!(4 * reduced * reduced <= MAX_UPLOADED_TEXELS);
        assert_eq!(budgeted_level(4096, 4096, 0, 1), full);
    }

    #[test]
    fn image_manager_budget_keeps_both_visible_tones() {
        let ctx = egui::Context::default();
        let r = raster(4, 4);
        let mut p = Pyramid::new(&r);
        let mut ids = Vec::new();
        let mut frame = |p: &mut Pyramid| {
            let mut current = Vec::new();
            let mut output = ctx.run_ui(Default::default(), |ui| {
                for brightness in [50, 75] {
                    let tone = Tone { brightness, contrast: 50 };
                    let (index, l) = p.reach(&r, 0, 2).unwrap();
                    current.push(tile(ui.ctx(), l, index, &r, 4, (0, 0, tone)).unwrap().texture.id());
                    p.drawn.insert((index, 0, 0, tone));
                }
                p.trim(16);
            });
            output.textures_delta.clear();
            if !ids.is_empty() {
                assert_eq!(current, ids);
            }
            ids = current;
        };
        frame(&mut p);
        frame(&mut p);
    }

    #[test]
    fn image_tone_uses_distinct_texture_tiles_for_the_same_source() {
        let mut l = list(|_| {});
        let mut img = l.images[0].clone();
        img.tone = Tone { brightness: 75, contrast: 50 };
        l.images.push(img);
        let mut prim = *l.prims.iter().find(|p| matches!(p.kind, Kind::Image { .. })).unwrap();
        prim.kind = Kind::Image { index: 1 };
        l.prims.push(prim);
        let (_ctx, shapes) = painted(&l);
        let m = meshes(&shapes);
        assert_eq!(m.len(), 2);
        assert_ne!(m[0].1.texture_id, m[1].1.texture_id);
        assert!(Arc::ptr_eq(&l.images[0].raster, &l.images[1].raster));
    }

    #[test]
    fn an_image_is_one_textured_rectangle() {
        let l = list(|_| {});
        let (_ctx, shapes) = painted(&l);
        let m = meshes(&shapes);
        assert_eq!(m.len(), 1);
        let (_, mesh) = m[0];
        assert_ne!(mesh.texture_id, egui::TextureId::default());
        assert_eq!(mesh.indices, [0, 1, 2, 3, 4, 5], "two triangles");
        // On screen and in the texture: top left, top right, bottom right, then top left, bottom
        // right, bottom left of the picture.
        let (tl, tr, br, bl) = (pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(100.0, 100.0), pos2(0.0, 100.0));
        let uv = |p: egui::Pos2| pos2(p.x / 100.0, p.y / 100.0);
        let got: Vec<(egui::Pos2, egui::Pos2)> = mesh.vertices.iter().map(|v| (v.pos, v.uv)).collect();
        assert_eq!(got, [tl, tr, br, tl, br, bl].map(|p| (p, uv(p))));
        assert!(mesh.vertices.iter().all(|v| v.color == Color32::WHITE));
    }

    #[test]
    fn fade_dims_the_image_and_nothing_is_drawn_when_fully_faded_or_out_of_view() {
        let (_c, shapes) = painted(&list(|i| i.fade = 50));
        assert_eq!(meshes(&shapes)[0].1.vertices[0].color, Color32::from_white_alpha(127));
        // Far from the view: skipped.
        let (_c, shapes) = painted(&list(|i| i.insert = Vec3::new(1000.0, 1000.0, 0.0)));
        assert!(meshes(&shapes).is_empty());
        // No images at all.
        let (_c, shapes) = painted(&DisplayList::default());
        assert!(shapes.is_empty());
    }

    #[test]
    fn an_upright_clip_boundary_clips_the_painter_and_another_shapes_the_mesh() {
        // The left pixel column: a rectangle along the axes.
        let (_c, shapes) = painted(&list(|i| {
            i.clip = vec![v(-0.5, -0.5), v(0.5, 1.5)];
            i.clipping = true;
        }));
        let m = meshes(&shapes);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].0, Rect::from_min_max(pos2(0.0, 0.0), pos2(50.0, 100.0)));
        assert_eq!(m[0].1.vertices.len(), 6, "the whole rectangle, cut by the clip");

        // A triangle over the top-left half: the mesh is the triangle, with matching texture points.
        let (_c, shapes) = painted(&list(|i| {
            i.clip = vec![v(-0.5, -0.5), v(1.5, -0.5), v(-0.5, 1.5)];
            i.clipping = true;
        }));
        let m = meshes(&shapes);
        let mesh = m[0].1;
        assert!(mesh.vertices.len() >= 3 && mesh.indices.len().is_multiple_of(3) && mesh.indices.len() == mesh.vertices.len());
        for vert in &mesh.vertices {
            assert!((vert.pos.x / 100.0 - vert.uv.x).abs() < 1e-4 && (vert.pos.y / 100.0 - vert.uv.y).abs() < 1e-4, "{vert:?}");
            assert!(vert.pos.x + vert.pos.y <= 100.0 + 1e-3, "inside the triangle: {vert:?}");
        }
    }

    #[test]
    fn a_tile_is_uploaded_once_and_dropped_with_its_pixels() {
        let r = raster(4, 4);
        let mut l = list(|_| {});
        // The list's pixels are this test's.
        l.images[0].raster = r.clone();
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
        let xf = Xf { rect, center: v(5.0, 5.0), scale: 10.0, twist: 0.0 };
        let frame = |list: &DisplayList| {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
                let painter = ui.ctx().layer_painter(egui::LayerId::background()).with_clip_rect(rect);
                draw(&painter, &xf, list);
            });
            let uploads = out.textures_delta.set.len();
            out.textures_delta.clear();
            uploads
        };
        assert!(frame(&l) >= 1, "the first frame also uploads the font atlas");
        assert_eq!(frame(&l), 0, "already uploaded");
        // The pixels gone (drawing closed, image undone): the pyramid goes on the next draw.
        let count = |ctx: &egui::Context| textures(ctx).0.lock().unwrap().len();
        assert_eq!(count(&ctx), 1);
        drop(l);
        drop(r);
        let next = list(|_| {});
        frame(&next);
        assert_eq!(count(&ctx), 1, "only the new image's");
        // A list with no images still lets go of the pictures that are gone.
        drop(next);
        frame(&DisplayList::default());
        assert_eq!(count(&ctx), 0);
    }

    /// A known limit, kept visible here: on screen images are painted first, so they lie under
    /// lines drawn before them. (Pictures and plots keep the draw order; see the renderer's
    /// `draw_order_is_kept_in_pictures`.) When the canvas learns to interleave them, this test
    /// changes with it.
    #[test]
    fn on_screen_images_lie_under_the_lines_whatever_the_draw_order() {
        use cadcraft_doc::Line;
        let line = EntityKind::Line(Line { a: Vec3::new(0.0, 5.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) });
        let image = EntityKind::Image(Image {
            u: Vec3::new(5.0, 0.0, 0.0),
            v: Vec3::new(0.0, 5.0, 0.0),
            size: v(2.0, 2.0),
            path: "a.png".into(),
            ..Image::default()
        });
        for order in [[line.clone(), image.clone()], [image, line]] {
            let mut d = Drawing::new_imperial();
            for k in order {
                d.add(&Space::Model, Common::default(), k).unwrap();
            }
            d.rasters.insert("a.png", raster(2, 2));
            let l = build(&d, &Space::Model, &Options::default());
            let ctx = egui::Context::default();
            let rect = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
            let xf = Xf { rect, center: v(5.0, 5.0), scale: 10.0, twist: 0.0 };
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
                let painter = ui.ctx().layer_painter(egui::LayerId::background()).with_clip_rect(rect);
                crate::canvas::draw_list(&painter, &xf, &l, cadcraft_color::Rgb(0, 0, 0), crate::gpu::Weights::Off);
            });
            out.textures_delta.clear();
            let kinds: Vec<bool> = out.shapes.iter().map(|s| matches!(s.shape, Shape::Mesh(_))).collect();
            assert!(kinds.len() >= 2, "the image and the lines: {kinds:?}");
            assert_eq!(kinds.iter().position(|m| *m), Some(0), "the image comes first: {kinds:?}");
            assert_eq!(kinds.iter().filter(|m| **m).count(), 1);
        }
    }

    /// Dragging a slider over an image makes a tile for each value it passes; only those of the
    /// last frames stay uploaded.
    #[test]
    fn tiles_of_values_passed_over_are_let_go() {
        let l = list(|_| {});
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
        let xf = Xf { rect, center: v(5.0, 5.0), scale: 10.0, twist: 0.0 };
        let mut most = 0;
        for brightness in 0..=100 {
            set_preview(
                &ctx,
                Some(ImageAdjust {
                    images: vec![l.images[0].object],
                    set: cadcraft_engine::ImageSettings { brightness: Some(brightness), ..Default::default() },
                    ..Default::default()
                }),
            );
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
                draw(&ui.ctx().layer_painter(egui::LayerId::background()), &xf, &l);
            });
            out.textures_delta.clear();
            let tiles: usize = textures(&ctx).0.lock().unwrap().values().flat_map(|p| &p.levels).map(|l| l.tiles.len()).sum();
            assert!(tiles > 0, "the image is drawn");
            most = most.max(tiles);
        }
        assert!(most <= 3, "{most} tiles for one image");
    }

    /// Whether no tile on the canvas is still waiting for its exact pixels.
    fn all_exact(ctx: &egui::Context) -> bool {
        textures(ctx).0.lock().unwrap().values().flat_map(|p| &p.levels).flat_map(|l| l.tiles.values()).all(|t| t.rough_since.is_none())
    }

    /// Zoomed out, a setting that turns pixels fully dark or light does so to the file's pixels, as
    /// in a plot, not to their averages, and see-through pixels lend no colour to their neighbours.
    /// The first paint does not wait for that: it shows the setting on the averages.
    #[test]
    fn a_high_contrast_is_applied_before_pixels_are_averaged() {
        let side = 1024;
        // The middle pixel uploaded for columns of a dark and a light grey, the dark ones of this
        // opacity: as first painted, and once nothing is left to redo.
        let middle = |tone: Tone, opacity: u8| {
            let px = (0..side * side).flat_map(|i| if i % 2 == 0 { [60, 60, 60, opacity] } else { [200, 200, 200, 255] }).collect();
            let mut l = list(|_| {});
            let img = &mut l.images[0];
            img.raster = Arc::new(Raster::new(side, side, px).unwrap());
            (img.right, img.down, img.tone) = (v(10.0 / f64::from(side), 0.0), v(0.0, -10.0 / f64::from(side)), tone);
            let ctx = egui::Context::default();
            let rect = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
            let xf = Xf { rect, center: v(5.0, 5.0), scale: 10.0, twist: 0.0 };
            let (mut first, mut last) = (None, None);
            for _ in 0..1000 {
                let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
                    draw(&ui.ctx().layer_painter(egui::LayerId::background()), &xf, &l);
                });
                let texture = meshes(&out.shapes)[0].1.texture_id;
                if let Some((_, delta)) = out.textures_delta.set.iter().find(|(id, _)| **id == texture) {
                    let egui::ImageData::Color(image) = &delta.last().unwrap().image;
                    assert!(image.width() < side as usize, "an averaged level");
                    last = Some(image[(image.width() / 2, image.height() / 2)].to_srgba_unmultiplied());
                    first = first.or(last);
                }
                out.textures_delta.clear();
                if all_exact(&ctx) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(all_exact(&ctx), "the exact tile never came");
            (first.unwrap(), last.unwrap())
        };
        let near = |got: [u8; 4], want: [u8; 4]| assert!(got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1), "{got:?}, not {want:?}");
        let (hard, soft) = (Tone { brightness: 50, contrast: 100 }, Tone { brightness: 50, contrast: 50 });
        let (first, exact) = middle(hard, 255);
        near(first, [255, 255, 255, 255]);
        near(exact, [128, 128, 128, 255]);
        near(middle(soft, 255).1, [130, 130, 130, 255]);
        near(middle(hard, 0).1, [255, 255, 255, 128]);
        near(middle(soft, 0).1, [200, 200, 200, 128]);
    }

    /// While a slider moves over a picture shown reduced, no value it passes is redone from the
    /// file's pixels.
    #[test]
    fn a_moving_slider_starts_no_exact_tiles() {
        let mut l = list(|_| {});
        let img = &mut l.images[0];
        img.raster = raster(1024, 1024);
        (img.right, img.down) = (v(10.0 / 1024.0, 0.0), v(0.0, -10.0 / 1024.0));
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(100.0, 100.0));
        let xf = Xf { rect, center: v(5.0, 5.0), scale: 10.0, twist: 0.0 };
        for contrast in 80..=100 {
            l.images[0].tone = Tone { brightness: 50, contrast };
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
                draw(&ui.ctx().layer_painter(egui::LayerId::background()), &xf, &l);
            });
            out.textures_delta.clear();
            assert!(!all_exact(&ctx), "shown rough");
            assert!(textures(&ctx).1.lock().unwrap().job.is_none(), "work was started for contrast {contrast}");
        }
    }

    /// A tile of a level made straight from the file's pixels is that part of the level, also at the
    /// odd end of an image.
    #[test]
    fn a_toned_tile_is_its_part_of_the_level() {
        let r = raster(101, 45);
        let tone = Tone { brightness: 60, contrast: 95 };
        let (all, w, h) =
            (0..3).fold((r.rgba().to_vec(), 101, 45), |(px, w, h), i| halved(&px, w, w, h, tone.table().filter(|_| i == 0).as_ref()).unwrap());
        assert_eq!(toned(&r, 3, (0, 0), (w, h), tone).unwrap(), all);
        let part: Vec<u8> = (2..h).flat_map(|y| all[(y * w + 8) * 4..(y + 1) * w * 4].to_vec()).collect();
        assert_eq!(toned(&r, 3, (8, 2), (w - 8, h - 2), tone).unwrap(), part);
    }

    #[test]
    fn degenerate_images_do_not_panic() {
        for f in [
            (|i: &mut Image| i.u = Vec3::ZERO) as fn(&mut Image),
            |i| i.v = i.u,
            |i| i.u = Vec3::new(1e300, 0.0, 0.0),
            |i| i.insert = Vec3::new(-1e300, 1e300, 0.0),
            |i| {
                i.clip = vec![v(0.0, 0.0), v(0.0, 0.0), v(0.0, 0.0)];
                i.clipping = true;
            },
            |i| {
                i.clip = vec![v(f64::NAN, 0.0), v(1.0, f64::INFINITY), v(-1e300, 1e300)];
                i.clipping = true;
            },
        ] {
            let _ = painted(&list(f));
        }
    }
}
