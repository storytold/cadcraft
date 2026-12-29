//! Raster images (IMAGEATTACH, IMAGE, IMAGEADJUST). An IMAGE entity names its file; the pixels
//! are decoded when the drawing opens or the image is attached and kept with the open drawing
//! ([`Drawing::rasters`]), never in the file. An image whose file can't be found or read stays in
//! the drawing as a crossed-out frame.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use cadcraft_doc::{Block, Drawing, Entity, EntityKind, Handle, Image, Raster};
use cadcraft_geom::{Vec2, Vec3};
use serde_json::{Value, json};

pub(crate) mod adjust;
mod paste;
mod world;

use super::blocks::xref::load::Outcome;
use super::file::base64_decode;
use super::helpers::lwpoly;
use super::{CommandSpec, bad, point_value, str_param};
use crate::image_lock::{self, ImageStore};
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

/// Most image files loaded per drawing.
pub(crate) const MAX_IMAGE_FILES: usize = 1000;
/// Largest image file read (bytes).
const MAX_IMAGE_BYTES: u64 = 256 << 20;
/// Longest base64 text taken for `data`: what a file of [`MAX_IMAGE_BYTES`] encodes to.
const MAX_IMAGE_BASE64: u64 = MAX_IMAGE_BYTES.div_ceil(3) * 4;
/// Longest `data` text with the line breaks and spaces base64 may carry (MIME breaks every 76
/// characters, under 3% more): the characters past [`MAX_IMAGE_BASE64`] are counted only up to
/// here, which also bounds what decoding sets aside.
const MAX_IMAGE_TEXT: u64 = MAX_IMAGE_BASE64 + MAX_IMAGE_BASE64 / 16;
/// Most decoded pixel bytes kept per drawing; images past it stay unloaded.
const MAX_LOADED_BYTES: u64 = 2 << 30;
/// Most bytes one decoded image takes: the image reader decodes at most 128 million pixels, four
/// bytes each (`cadcraft_io::raster::MAX_IMAGE_PIXELS`).
const MAX_DECODED_BYTES: u64 = 512_000_000;
/// Most image files decoded at the same time when a drawing opens.
const MAX_LOADERS: usize = 4;
/// Longest image path taken from a caller.
const MAX_PATH: usize = 4096;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("imageattach", "Raster Image Reference...", run_imageattach)
            .menu(&["Insert", "Raster Image Reference..."])
            .alias(&["iat"])
            .params(
                "{path: PNG/JPEG/BMP/TIFF file (saved as given; a relative path is relative to this drawing's folder), data?: base64 file contents \
                 (instead of reading `path`), at?: [x,y] lower-left corner (default 0,0), scale?: number (default 1: the image is one drawing unit \
                 wide), width?: width in drawing units (instead of `scale`), dpi?: positive resolution (instead of width/scale), \
                 autoDpi?: use file resolution with dpi as fallback, unitMm?: millimetres per drawing unit (default 1), rotation? (degrees), \
                 worldFile?: true (the .jgw, .pgw, .tfw, .bpw or .wld file beside the image; not with `data`) | path of a world file (instead of `at`, \
                 `scale`, `width`, DPI sizing and `rotation`: places the image by its coordinates, as they are, with no change of coordinate system), \
                 name? (default: the file name)} → {name, handle, path, pixels: [w, h], size: [w, h], worldFile?: the file read, \
                 at?: [x,y] the lower-left corner it gives, warnings?}",
            )
            .interactive(|_| Ok(Box::new(ImageM::default()))),
        paste::spec(),
        adjust::spec(),
        CommandSpec::new("image", "Raster Images", run_image)
            .menu(&["Insert", "Raster Images"])
            .alias(&["im"])
            .params("{} → {images: [{name, path, foundAt, status: Loaded|Not Found|Not loaded, references, pixels?: [w, h]}]}")
            .noundo(),
        CommandSpec::new("imageedit", "Edit Raster Image", run_imageedit)
            .params("{handle?, brightness?, contrast?, fade?, transparency?, clipping?, clip?, insert?, width?, height?, rotation?} → {handle}"),
        CommandSpec::new("imageframe", "Image Frame", run_imageframe)
            .params("{value?: 0|1|2} (none: report) → {value, message}")
            .transparent()
            .interactive(|_| Ok(Box::new(ImageframeM))),
        CommandSpec::new("imagepositionlock", "Image Position Lock", run_imagepositionlock)
            .alias(&["imlock"])
            .params(
                "{handle?: an IMAGE's handle, block?: the block definition holding a nested image, locked?: true|false (omit to report)}; without handle acts on all directly selected images, ignoring other objects; an image on a locked layer is left unchanged and counted in lockedLayer → \
                 {handle?, handles, count, skipped, lockedLayer?, space?, layout?, block?, locked, changed, changedCount?, message}",
            )
            .interactive(|_| Ok(Box::new(ImagePositionLockM::default()))),
    ]
}

/// Move or adjust one image, retaining the source pixels and the other placements of its file.
fn run_imageedit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "imageedit";
    let handles = super::targets(s, p)?;
    let [h] = handles.as_slice() else { return Err(bad(CMD, "select exactly one image")) };
    let h = *h;
    let d = s.doc()?;
    if d.space_of(h).as_ref() != Some(&s.space()) {
        return Err(bad(CMD, "the image must be in the current space"));
    }
    let e = d.entity(h).ok_or_else(|| bad(CMD, "object not found"))?;
    if d.layer(&e.common.layer).is_some_and(|l| l.locked) || super::blocks::refedit::locked(d, h) {
        return Err(bad(CMD, "the image is locked"));
    }
    let EntityKind::Image(old) = &e.kind else { return Err(bad(CMD, "object is not a raster image")) };
    let mut image = old.clone();
    let percent = |key: &str| -> Result<Option<u8>> {
        p.get(key).map(|v| adjust::percent(v).ok_or_else(|| bad(CMD, format!("`{key}` must be a number between 0 and 100")))).transpose()
    };
    adjust::ImageSettings { brightness: percent("brightness")?, contrast: percent("contrast")?, fade: percent("fade")? }.write(&mut image);
    if let Some(v) = p.get("transparency") {
        let enabled = v.as_bool().ok_or_else(|| bad(CMD, "`transparency` must be boolean"))?;
        if enabled {
            image.display |= 8;
        } else {
            image.display &= !8;
        }
    }
    if let Some(v) = p.get("clipping") {
        image.clipping = v.as_bool().ok_or_else(|| bad(CMD, "`clipping` must be boolean"))?;
    }
    if let Some(v) = p.get("clip") {
        let clip = v.as_array().filter(|v| v.len() <= 100_000).ok_or_else(|| bad(CMD, "`clip` must be an array of at most 100000 points"))?;
        image.clip = clip.iter().map(point_value).collect::<Option<Vec<_>>>().ok_or_else(|| bad(CMD, "`clip` must contain finite points"))?;
        if image.clip.len() == 1 {
            return Err(bad(CMD, "a clip needs two opposite corners or a polygon"));
        }
    }
    if let Some(v) = p.get("insert") {
        let a = v.as_array().filter(|a| (2..=3).contains(&a.len())).ok_or_else(|| bad(CMD, "`insert` must be [x,y] or [x,y,z]"))?;
        let xy = point_value(v).ok_or_else(|| bad(CMD, "`insert` must contain finite coordinates"))?;
        let z = if a.len() == 3 { a[2].as_f64().filter(|z| z.is_finite()).ok_or_else(|| bad(CMD, "invalid Z coordinate"))? } else { image.insert.z };
        image.insert = xy.to3(z);
    }
    let positive = |key: &str| -> Result<Option<f64>> {
        p.get(key)
            .map(|v| v.as_f64().filter(|v| v.is_finite() && *v > 0.0).ok_or_else(|| bad(CMD, format!("`{key}` must be a positive finite number"))))
            .transpose()
    };
    let (width, height) = (positive("width")?, positive("height")?);
    if let Some(width) = width {
        let factor = width / (image.size.x * image.u.xy().len());
        if !factor.is_normal() || factor <= 0.0 {
            return Err(bad(CMD, "invalid image width"));
        }
        image.u = image.u * factor;
        if height.is_none() {
            image.v = image.v * factor;
        }
    }
    if let Some(height) = height {
        let factor = height / (image.size.y * image.v.xy().len());
        if !factor.is_normal() || factor <= 0.0 {
            return Err(bad(CMD, "invalid image height"));
        }
        image.v = image.v * factor;
    }
    if let Some(v) = p.get("rotation") {
        let deg = v.as_f64().filter(|v| v.is_finite()).ok_or_else(|| bad(CMD, "`rotation` must be finite"))?;
        let angle = deg.rem_euclid(360.0).to_radians() - image.u.y.atan2(image.u.x);
        let (sin, cos) = angle.sin_cos();
        let rotate = |v: Vec3| Vec3::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos, v.z);
        image.u = rotate(image.u);
        image.v = rotate(image.v);
    }
    let u = image.u.xy() * image.size.x;
    let v = image.v.xy() * image.size.y;
    let o = image.insert.xy();
    if ![o, o + u, o + v, o + u + v].iter().all(|q| q.is_finite())
        || !u.len().is_normal()
        || !v.len().is_normal()
        || !image.u.z.is_finite()
        || !image.v.z.is_finite()
    {
        return Err(bad(CMD, "the image placement is not drawable"));
    }
    // IMLOCK protects geometry, while display adjustments remain available.
    if image_lock::is_locked(e) && !image_lock::same_placement_exactly(old, &image) {
        return Err(image_lock::refusal(&[h]));
    }
    if image != *old {
        s.doc_mut()?.modify_entity(h, |e| e.kind = EntityKind::Image(image))?;
    }
    Ok(json!({"handle": h.hex()}))
}

/// Whether `ext` (lower case, no dot) is an image file type IMAGEATTACH reads.
pub(crate) fn is_image_ext(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "bmp" | "tif" | "tiff")
}

/// Every IMAGE entity of `d`: in model space, on the layouts and in the blocks.
fn images(d: &Drawing) -> impl Iterator<Item = &Image> {
    let model = std::iter::once(&d.model);
    let layouts = d.layouts.iter().map(|l| &l.entities);
    let blocks = d.blocks.values().map(|b| &b.entities);
    model.chain(layouts).chain(blocks).flat_map(|store| store.iter()).filter_map(|e| match &e.kind {
        EntityKind::Image(i) => Some(i),
        _ => None,
    })
}

/// The image files `d` names, each once, in the order they are first used.
pub(crate) fn paths(d: &Drawing) -> Vec<String> {
    distinct_paths(images(d))
}

fn distinct_paths<'a>(images: impl Iterator<Item = &'a Image>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut paths = Vec::new();
    for i in images {
        if !i.path.trim().is_empty() && seen.insert(i.path.as_str()) {
            paths.push(i.path.clone());
        }
    }
    paths
}

/// Whether `path` is a full path here, or on Windows where a drawing may have been written (a
/// drive, `C:\maps\a.png`, or a share, `\\server\maps`), which other systems read as relative.
#[cfg(not(target_arch = "wasm32"))]
fn full_path(path: &str) -> bool {
    let b = path.trim().as_bytes();
    std::path::Path::new(path.trim()).is_absolute() || b.starts_with(b"\\\\") || matches!(b, [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic())
}

/// The contents of the image file saved as `path` in a drawing at `host`. The loaders share `searches`, the folders that
/// may still be searched for a name in other letter case. Without it, `path` was just chosen by the user (at IMAGEATTACH's
/// prompt): it is used as given, and names that file or none.
fn read_file(path: &str, host: Option<&str>, searches: Option<&Mutex<usize>>) -> std::result::Result<Vec<u8>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use super::blocks::xref::{find_file_within, load::chosen_path};
        let file = if let Some(searches) = searches {
            // The one name that is not there waits for its turn to search, not the files found as they are spelled.
            find_file_within(path, host, &mut 0)
                .or_else(|| find_file_within(path, host, &mut searches.lock().unwrap_or_else(PoisonError::into_inner)))
        } else {
            let file = chosen_path(path, host.map(std::path::Path::new));
            // Before looking for it: the answer must not tell whether a file outside the automation roots is there.
            crate::file_access::check_read(&file)?;
            file.is_file().then_some(file)
        };
        let file = file.ok_or_else(|| {
            // An unsaved drawing has no folder for a relative path to be relative to.
            if host.is_none() && !full_path(path) { "file not found (save the drawing first, or give a full path)" } else { "file not found" }
        })?;
        crate::file_access::check_read(&file)?;
        let len = std::fs::metadata(&file).map_err(|e| e.to_string())?.len();
        if len > MAX_IMAGE_BYTES {
            return Err(format!("the file is larger than {} MB", MAX_IMAGE_BYTES >> 20));
        }
        // Read no more than the limit: the file can grow or change after the check above.
        let limit = usize::try_from(MAX_IMAGE_BYTES).unwrap_or(usize::MAX);
        crate::capped_read::read_capped(&file, limit).map_err(|e| {
            if e.kind() == std::io::ErrorKind::InvalidData { format!("the file is larger than {} MB", MAX_IMAGE_BYTES >> 20) } else { e.to_string() }
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (path, host, searches);
        Err("files are not available on the web".into())
    }
}

/// Decode an image file. A decoder that panics on a damaged file fails this image only: the
/// drawing it belongs to must still open.
fn decode(bytes: &[u8]) -> std::result::Result<Raster, String> {
    let hook = super::file::image_decoder().ok_or("image files can't be read in this build")?;
    match std::panic::catch_unwind(|| hook(bytes)) {
        Ok(r) => r,
        Err(_) => Err("the file is damaged and can't be read".into()),
    }
}

fn bytes_of(r: &Raster) -> u64 {
    u64::try_from(r.rgba().len()).unwrap_or(u64::MAX)
}

/// Whether one more OLE picture, `key` of `bytes` pixel bytes, can be added to `d` within the limits a drawing opens
/// under ([`MAX_LOADED_BYTES`] of pixels, [`MAX_IMAGE_FILES`] objects): a picture that opening would leave out is refused
/// where it is pasted, not lost when the drawing is saved and reopened. A picture the drawing already holds costs nothing.
fn ole_room(d: &Drawing, key: cadcraft_doc::OleKey, bytes: u64, max_bytes: u64, max_objects: usize) -> std::result::Result<(), String> {
    if d.rasters.get_ole(key).is_some() {
        return Ok(());
    }
    let layouts = d.layouts.iter().map(|l| &l.entities);
    let blocks = d.blocks.values().map(|b| &b.entities);
    let keys: std::collections::HashSet<_> = std::iter::once(&d.model)
        .chain(layouts)
        .chain(blocks)
        .flat_map(|store| store.iter())
        .filter_map(|e| match &e.kind {
            EntityKind::Unknown(u) if u.is_ole_frame() => cadcraft_doc::ole_key(&u.tags),
            _ => None,
        })
        .collect();
    if keys.len() >= max_objects {
        return Err(format!("the drawing already has {max_objects} OLE pictures, the most that are shown when it is opened"));
    }
    if d.rasters.bytes().saturating_add(bytes) > max_bytes {
        return Err(format!("the pictures of the drawing would take more than {} MB, the most that are shown when it is opened", max_bytes >> 20));
    }
    Ok(())
}

/// [`ole_room`] under the limits of opening.
pub(crate) fn check_ole_room(d: &Drawing, key: cadcraft_doc::OleKey, r: &Raster) -> std::result::Result<(), String> {
    ole_room(d, key, bytes_of(r), MAX_LOADED_BYTES, MAX_IMAGE_FILES)
}

/// Load the images of drawing `i`, just opened. Those that can't be loaded are reported and
/// stay crossed-out frames; opening never fails over an image.
pub(crate) fn after_open(s: &mut Session, i: usize) {
    let Some(st) = s.docs.get_mut(i) else { return };
    let paths = paths(&st.doc);
    let mut rasters = st.doc.rasters.clone();
    let (ole, ole_bytes, mut notes) = load_ole_pictures(&st.doc, &mut rasters);
    if paths.is_empty() && !ole && notes.is_empty() {
        return;
    }
    // The pictures of the OLE objects count against the same memory limit as the image files.
    let files: Vec<(&str, Option<&str>)> = paths.iter().map(|p| (p.as_str(), st.path.as_deref())).collect();
    notes.extend(load_missing(&files, &mut rasters, ole_bytes, MAX_IMAGE_FILES));
    if !rasters.is_empty() {
        // Loading pixels is not a change to the drawing. A drawing counts as unchanged while
        // it is the very one that was saved, so the saved one follows.
        let unchanged = Arc::ptr_eq(&st.doc, &st.saved);
        Arc::make_mut(&mut st.doc).rasters = rasters;
        if unchanged {
            st.saved = st.doc.clone();
        }
    }
    // A drawing with no saved view was fitted to its extents before the pictures were known, and they can add to them.
    if ole {
        s.fit_unsaved_view(i);
    }
    for n in notes {
        s.echo(n);
    }
}

/// The bytes of pixels a BMP file will decode to, from its header (width and height at bytes 18 and 22, or 16 bits each
/// at 18 and 20 in the 12-byte header of the oldest bitmaps); 0 when it has none, which leaves the decision to the decoder.
fn bmp_bytes(file: &[u8]) -> u64 {
    let field =
        |at: usize| file.get(at..at + 4).and_then(|b| b.try_into().ok()).map_or(0, |b: [u8; 4]| u64::from(i32::from_le_bytes(b).unsigned_abs()));
    let short = |at: usize| file.get(at..at + 2).and_then(|b| b.try_into().ok()).map_or(0, |b: [u8; 2]| u64::from(u16::from_le_bytes(b)));
    if field(14) == 12 {
        return short(18).saturating_mul(short(20)).saturating_mul(4);
    }
    field(18).saturating_mul(field(22)).saturating_mul(4)
}

/// Decode the picture of each OLE object of `d` that holds a bitmap into `rasters`, under
/// [`cadcraft_doc::ole_key`]. The object itself is not changed. Whether any was added, and how many bytes of
/// pixels were kept, and one message for the pictures left out for the memory limit.
fn load_ole_pictures(d: &Drawing, rasters: &mut cadcraft_doc::Rasters) -> (bool, u64, Vec<String>) {
    let model = std::iter::once(&d.model);
    let layouts = d.layouts.iter().map(|l| &l.entities);
    let blocks = d.blocks.values().map(|b| &b.entities);
    // The pictures the host's reader already put in the drawing count, as do those loaded here.
    let mut kept_bytes = rasters.bytes();
    let mut added = false;
    // Keys tried in this pass: a later copy of an object whose picture did not load or did not fit is not decoded again.
    let mut tried = std::collections::HashSet::new();
    let mut left_out = 0usize;
    let mut in_part = 0usize;
    for e in model.chain(layouts).chain(blocks).flat_map(|store| store.iter()) {
        let EntityKind::Unknown(u) = &e.kind else { continue };
        if !u.is_ole_frame() {
            continue;
        }
        let Some(key) = cadcraft_doc::ole_key(&u.tags) else { continue };
        if rasters.get_ole(key).is_some() || !tried.insert(key) {
            continue;
        }
        // Opening a drawing does not decode without end: with the memory limit used up, or after as many objects as
        // image files are read, the rest are left out unread.
        if kept_bytes >= MAX_LOADED_BYTES || tried.len() > MAX_IMAGE_FILES {
            left_out += 1;
            continue;
        }
        let data = cadcraft_doc::ole_data(&u.tags, usize::try_from(MAX_IMAGE_BYTES).unwrap_or(usize::MAX));
        // A metafile (cells or text pasted from an office program) is played onto a bitmap, and a bitmap is
        // decoded. The metafile is tried first, but one that does not play is not the end: a bitmap can look like
        // one (its width and a later pixel can spell the signature), so the bitmap decoder gets its turn. It goes
        // through `decode`, which holds a decoder that panics on a damaged bitmap to this one picture.
        let played = cadcraft_doc::ole_emf_bytes(&data).and_then(|emf| cadcraft_render::emf::rasterize_checked(&emf));
        let partial = played.as_ref().is_some_and(|(_, partial)| *partial);
        let picture = played.map(|(r, _)| r).or_else(|| {
            let file = cadcraft_doc::ole_bitmap_file(&data)?;
            // The size the bitmap will have is in its header: one that cannot fit is not decoded to find that out.
            if kept_bytes.saturating_add(bmp_bytes(&file)) > MAX_LOADED_BYTES {
                left_out += 1;
                return None;
            }
            decode(&file).ok()
        });
        let Some(r) = picture else { continue };
        // One that does not fit is left out, and counts for nothing; a smaller one after it may still fit.
        let bytes = bytes_of(&r);
        if kept_bytes.saturating_add(bytes) > MAX_LOADED_BYTES {
            left_out += 1;
            continue;
        }
        kept_bytes += bytes;
        in_part += usize::from(partial);
        rasters.insert_ole(key, Arc::new(r));
        added = true;
    }
    let mut notes = Vec::new();
    if left_out > 0 {
        notes.push(format!(
            "{left_out} OLE picture(s) not shown (more than {} MB of images, or more than {MAX_IMAGE_FILES} objects)",
            MAX_LOADED_BYTES >> 20
        ));
    }
    if in_part > 0 {
        notes.push(format!("{in_part} OLE picture(s) shown in part: the metafile has more to draw than one picture is given time for"));
    }
    (added, kept_bytes, notes)
}

/// Drop the pictures of OLE objects that `d` no longer holds (an xref was detached).
pub(crate) fn prune_pictures(d: &mut Drawing) {
    let model = std::iter::once(&d.model);
    let layouts = d.layouts.iter().map(|l| &l.entities);
    let blocks = d.blocks.values().map(|b| &b.entities);
    let used: std::collections::HashSet<cadcraft_doc::OleKey> = model
        .chain(layouts)
        .chain(blocks)
        .flat_map(|store| store.iter())
        .filter_map(|e| if let EntityKind::Unknown(u) = &e.kind { cadcraft_doc::ole_key(&u.tags) } else { None })
        .collect();
    d.rasters.retain_ole(|k| used.contains(&k));
}

/// Decode the pictures of the OLE objects that `d` holds now, after objects came in from another drawing (an xref loaded,
/// reloaded or saved back): the entities are copied but their pixels are not.
pub(crate) fn load_pictures_of(d: &mut Drawing) {
    let mut rasters = d.rasters.clone();
    if load_ole_pictures(d, &mut rasters).0 {
        d.rasters = rasters;
    }
}

/// The image files of the xrefs of one load.
pub(crate) struct XrefImages {
    /// The folders that may still be searched for a name in other letter case.
    searches: usize,
    /// Each file found, by its full name, with the drawing it was found from. That drawing's place says what may be read:
    /// one on a network share, which only the user can choose, may show files of that share.
    found: BTreeMap<String, Arc<str>>,
}

impl Default for XrefImages {
    fn default() -> Self {
        Self { searches: MAX_IMAGE_FILES, found: BTreeMap::new() }
    }
}

/// The pictures the xrefs just loaded, reloaded or saved back (`out`) brought into `d`, a drawing at `host`: their image
/// files, and those of their OLE objects ([`load_pictures_of`]). An image none of the xrefs found (`images`) is looked for
/// from `host`, as an image of `d` itself is. Returns one message per file that could not be loaded.
pub(crate) fn load_xref_pictures(d: &mut Drawing, out: &[Outcome], host: Option<&str>, images: XrefImages) -> Vec<String> {
    load_pictures_of(d);
    let loaded = out.iter().filter(|o| !o.name.is_empty() && o.status == cadcraft_doc::XrefStatus::Loaded);
    let loaded: BTreeSet<String> = loaded.map(|o| o.name.to_ascii_lowercase()).collect();
    let of_them = |b: &Block| b.name.split('|').next().is_some_and(|n| loaded.contains(&n.to_ascii_lowercase()));
    let shown = d.blocks.values().filter(|b| of_them(b)).flat_map(|b| b.entities.iter());
    let paths = distinct_paths(shown.filter_map(|e| if let EntityKind::Image(i) = &e.kind { Some(i) } else { None }));
    let from = |path: &str| images.found.get(path).map(AsRef::as_ref).or(host);
    let files: Vec<(&str, Option<&str>)> = paths.iter().map(|p| (p.as_str(), from(p))).collect();
    let mut rasters = d.rasters.clone();
    let already = rasters.bytes();
    let notes = load_missing(&files, &mut rasters, already, images.searches);
    d.rasters = rasters;
    notes
}

/// Load the image files `added` and the OLE pictures that came into `d`, a drawing at `host`, with
/// objects of another drawing. Returns one message for each that could not be loaded.
pub(crate) fn load_added(d: &mut Drawing, added: &[String], host: Option<&str>) -> Vec<String> {
    let mut rasters = d.rasters.clone();
    let (_, bytes, mut notes) = load_ole_pictures(d, &mut rasters);
    let files: Vec<(&str, Option<&str>)> = added.iter().map(|p| (p.as_str(), host)).collect();
    notes.extend(load_missing(&files, &mut rasters, bytes, MAX_IMAGE_FILES));
    d.rasters = rasters;
    notes
}

/// The image files loaded in `d` that its xrefs `names` show.
pub(crate) fn loaded_in(d: &Drawing, names: &[String]) -> BTreeSet<String> {
    if d.rasters.is_empty() {
        return BTreeSet::new();
    }
    let names: BTreeSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let of_them = |b: &Block| b.name.split('|').next().is_some_and(|n| names.contains(&n.to_lowercase()));
    let shown = d.blocks.values().filter(|b| of_them(b)).flat_map(|b| b.entities.iter());
    let paths = shown.filter_map(|e| if let EntityKind::Image(i) = &e.kind { Some(&i.path) } else { None });
    paths.filter(|p| d.rasters.get(p).is_some()).cloned().collect()
}

/// Drop the loaded image files `files` that no image of `d` shows any more: they count against what a drawing may load.
pub(crate) fn let_go(d: &mut Drawing, mut files: BTreeSet<String>) {
    if files.is_empty() {
        return;
    }
    for i in images(d) {
        files.remove(&i.path);
    }
    for f in files {
        d.rasters.remove(&f);
    }
}

/// The images of `d`, the drawing in `file`, whose files are found from there: each path with the file's full one, with no more
/// than `searches` of folders for a name in other letter case.
fn full_names(d: &Drawing, file: Option<&str>, searches: &mut usize) -> BTreeMap<String, String> {
    let mut find = |path: &str| super::blocks::xref::find_file_within(path, file, searches)?.to_str().map(str::to_string);
    paths(d).into_iter().filter_map(|path| Some((path.clone(), find(&path)?))).collect()
}

/// Whether `name`, saved in the drawing in `source`, reaches `file` by the place it names (or is `file` itself, a picture
/// that is gone), not only by the bare file name beside that drawing, which finds another file once one appears at the place.
pub(crate) fn names_directly(name: &str, file: &str, source: &str) -> bool {
    name == file || place(name, Some(source)).and_then(|p| Some(p.to_str()?.to_lowercase() == file.to_lowercase())) == Some(true)
}

/// The place `path`, saved in the drawing in `file`, names, whether or not there is a file.
fn place(path: &str, file: Option<&str>) -> Option<std::path::PathBuf> {
    crate::doc_path::resolve(path, file.map(std::path::Path::new)).ok()
}

fn put_path(e: &mut Entity, path: String) {
    if let EntityKind::Image(i) = &mut e.kind {
        i.path = path;
    }
}

/// Give each image of `d` whose file `names` has the name there.
fn rename_files(d: &mut Drawing, names: &BTreeMap<String, String>) {
    if names.is_empty() {
        return;
    }
    let new = |e: &Entity| if let EntityKind::Image(i) = &e.kind { names.get(&i.path).filter(|n| **n != i.path).cloned() } else { None };
    d.model.modify_each(new, put_path);
    for b in d.blocks.values_mut().filter(|b| b.entities.iter().any(|e| new(e).is_some())) {
        Arc::make_mut(b).entities.modify_each(new, put_path);
    }
}

/// Name in full the images of `d`, read from `file` to be shown in another drawing as an xref: from the folder of that one
/// a relative path is another file, or none. `images` is shared by the xrefs of one load.
pub(crate) fn name_in_full(d: &mut Drawing, file: &str, images: &mut XrefImages) {
    let names = full_names(d, Some(file), &mut images.searches);
    let from: Arc<str> = file.into();
    for full in names.values() {
        images.found.entry(full.clone()).or_insert_with(|| from.clone());
    }
    rename_files(d, &names);
}

/// The reverse, for `d` (a drawing at `host`) before the objects of its block `block` are written into `source`, an xref's
/// drawing as read from `file`: images are named in full, or as the file names the same picture by the place that name
/// says (a name that finds it only beside the drawing is not that picture's name). Those of the block in
/// `own` came from the file and still show what they did, so they get the name given there, the file's own, whether or
/// not the picture can be found now.
pub(crate) fn name_for_source(d: &mut Drawing, host: Option<&str>, source: &Drawing, file: &str, block: &str, own: &BTreeMap<Handle, String>) {
    // A picture that is gone goes by the place its path says.
    let full = |found: &BTreeMap<String, String>, path: &str, from: Option<&str>| {
        found.get(path).cloned().or_else(|| place(path, from)?.to_str().map(str::to_string))
    };
    // Each drawing has searches of its own: names that are gone from one must not hide the files of the other.
    let in_source = full_names(source, Some(file), &mut { MAX_IMAGE_FILES });
    let mut theirs: BTreeMap<String, String> = BTreeMap::new();
    // Each name there with its file: one picture can have several.
    let mut spelled: BTreeMap<String, String> = BTreeMap::new();
    let mut gone: BTreeSet<String> = BTreeSet::new();
    for path in paths(source) {
        if !in_source.contains_key(&path) {
            gone.insert(path.clone());
        }
        if let Some(f) = full(&in_source, &path, Some(file)) {
            spelled.insert(path.clone(), f.clone());
            if names_directly(&path, &f, file) {
                theirs.entry(f).or_insert(path);
            }
        }
    }
    let here = full_names(d, host, &mut { MAX_IMAGE_FILES });
    let name = |path: String| {
        // Gone here and there under one name: nothing tells the two apart.
        if !here.contains_key(&path) && gone.contains(&path) {
            return None;
        }
        let f = full(&here, &path, host)?;
        if spelled.get(&path) == Some(&f) {
            return None;
        }
        Some((path, theirs.get(&f).cloned().unwrap_or(f)))
    };
    let names = paths(d).into_iter().filter_map(name).collect();
    rename_files(d, &names);
    let key = super::blocks::block_entry(d, block).map(|(key, _)| key.clone());
    if let Some(b) = key.and_then(|key| d.blocks.get_mut(&key)) {
        Arc::make_mut(b).entities.modify_each(|e| own.get(&e.handle).cloned(), put_path);
    }
}

/// Read and decode into `rasters` the image files that are not in it yet: each of `files` is a path and the drawing it is
/// looked for from. No more than `searches` folders are searched for a name in other letter case. Returns one message per
/// file that could not be loaded.
fn load_missing(files: &[(&str, Option<&str>)], rasters: &mut cadcraft_doc::Rasters, already: u64, searches: usize) -> Vec<String> {
    let mut notes = Vec::new();
    let mut missing: Vec<(&str, Option<&str>)> = files.iter().copied().filter(|(path, _)| rasters.get(path).is_none()).collect();
    if missing.len() > MAX_IMAGE_FILES {
        missing.truncate(MAX_IMAGE_FILES);
        notes.push(format!("Images: only the first {MAX_IMAGE_FILES} image files are loaded"));
    }
    let decoded = decode_files(&missing, already, searches);
    // Kept in the order the drawing uses them, up to the memory limit.
    let mut kept_bytes = already;
    for ((path, _), result) in missing.iter().zip(decoded) {
        match result {
            Ok(r) => {
                kept_bytes = kept_bytes.saturating_add(bytes_of(&r));
                if kept_bytes > MAX_LOADED_BYTES {
                    notes.push(over_limit(path));
                    break;
                }
                rasters.insert(path, Arc::new(r));
            }
            Err(e) => notes.push(format!("Image {path}: {e}")),
        }
    }
    notes
}

fn over_limit(path: &str) -> String {
    format!("Image {path}: not loaded (more than {} MB of images)", MAX_LOADED_BYTES >> 20)
}

/// Read and decode the image `files`, each a path and the drawing it is looked for from, a few at a time (decoding is
/// what opening a drawing with large images waits for). The results are in the order of `files`.
fn decode_files(files: &[(&str, Option<&str>)], already: u64, searches: usize) -> Vec<std::result::Result<Raster, String>> {
    // Decoded bytes so far (`already` are kept from elsewhere), shared by the loaders: past the limit no further file is
    // started.
    let budget = Budget { spent: Mutex::new(Spent { decoded: already, decoding: 0 }), ..Budget::default() };
    let searches = Mutex::new(searches);
    let load = |(path, host): (&str, Option<&str>)| -> std::result::Result<Raster, String> {
        let mut decoding = budget.start().ok_or_else(|| format!("not loaded (more than {} MB of images)", MAX_LOADED_BYTES >> 20))?;
        let r = read_file(path, host, Some(&searches)).and_then(|bytes| decode(&bytes))?;
        decoding.bytes = bytes_of(&r);
        Ok(r)
    };
    let mut results: Vec<Option<std::result::Result<Raster, String>>> = files.iter().map(|_| None).collect();
    let loaders = loader_count(files.len());
    if loaders > 1 {
        // Each loader takes the next file nobody has started.
        let next = AtomicUsize::new(0);
        // The automation roots are per thread, so they go along with each loader.
        let roots = crate::file_access::current();
        let work = || {
            crate::file_access::confine(roots.as_ref(), || {
                let mut done = Vec::new();
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(file) = files.get(index) else { break };
                    done.push((index, load(*file)));
                }
                done
            })
        };
        let finished: Vec<_> = std::thread::scope(|scope| {
            let started: Vec<_> = (0..loaders).filter_map(|_| std::thread::Builder::new().spawn_scoped(scope, work).ok()).collect();
            started.into_iter().filter_map(|loader| loader.join().ok()).flatten().collect()
        });
        for (index, result) in finished {
            if let Some(slot) = results.get_mut(index) {
                *slot = Some(result);
            }
        }
    }
    // One loader, or files a loader that could not start or finish left behind.
    results.into_iter().zip(files).map(|(result, file)| result.unwrap_or_else(|| load(*file))).collect()
}

/// The decoded bytes the loaders of one drawing share.
#[derive(Default)]
struct Budget {
    spent: Mutex<Spent>,
    /// Signaled when a file finishes decoding.
    finished: Condvar,
}

/// Decoded bytes so far, and how many files are being decoded.
#[derive(Default)]
struct Spent {
    decoded: u64,
    decoding: u64,
}

/// Whether a loader may start decoding a file.
#[derive(Debug, PartialEq)]
enum Admit {
    Start,
    /// Not until another file finishes.
    Wait,
    /// The images decoded so far are past the limit.
    Full,
}

impl Spent {
    /// A file starts while the images decoded so far, and the largest image each file being
    /// decoded can become, fit under `limit`. A file always starts when no other one is being
    /// decoded, so that the images run past `limit` by one image at most.
    fn admit(&mut self, limit: u64, largest: u64) -> Admit {
        if self.decoded > limit {
            return Admit::Full;
        }
        let reserved = self.decoding.saturating_add(1).saturating_mul(largest);
        if self.decoding > 0 && self.decoded.saturating_add(reserved) > limit {
            return Admit::Wait;
        }
        self.decoding = self.decoding.saturating_add(1);
        Admit::Start
    }

    /// A file finished decoding into `bytes` (0 when it failed).
    fn finish(&mut self, bytes: u64) {
        self.decoding = self.decoding.saturating_sub(1);
        self.decoded = self.decoded.saturating_add(bytes);
    }
}

impl Budget {
    /// Wait until a file may start decoding; `None` once the images decoded so far are past the
    /// limit.
    fn start(&self) -> Option<Decoding<'_>> {
        let mut spent = self.spent.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            match spent.admit(MAX_LOADED_BYTES, MAX_DECODED_BYTES) {
                Admit::Start => return Some(Decoding { budget: self, bytes: 0 }),
                Admit::Full => return None,
                Admit::Wait => spent = self.finished.wait(spent).unwrap_or_else(PoisonError::into_inner),
            }
        }
    }
}

/// A file being decoded. Dropping it counts `bytes` as decoded and lets a waiting loader check
/// again, also when the decoding failed.
struct Decoding<'a> {
    budget: &'a Budget,
    bytes: u64,
}

impl Drop for Decoding<'_> {
    fn drop(&mut self) {
        self.budget.spent.lock().unwrap_or_else(PoisonError::into_inner).finish(self.bytes);
        self.budget.finished.notify_all();
    }
}

/// How many files are decoded at once: one per processor, at most [`MAX_LOADERS`] (each large
/// image needs several hundred megabytes while it is decoded) and no more than there are files.
fn loader_count(files: usize) -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    let processors = std::thread::available_parallelism().map(std::num::NonZero::get).unwrap_or(1);
    #[cfg(target_arch = "wasm32")]
    let processors = 1;
    processors.min(MAX_LOADERS).min(files)
}

/// The file name without folders and extension (either separator).
fn stem(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match file.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => file.to_string(),
    }
}

/// The definition name for a new image of `path`: the name that file already has in `d`, else
/// `wanted`, numbered (`wanted_2`, `wanted_3`, …) when another file has taken it.
fn def_name(d: &Drawing, path: &str, wanted: &str) -> String {
    if let Some(i) = images(d).find(|i| i.path == path && !i.name.is_empty()) {
        return i.name.clone();
    }
    // The names other files have, compared without regard to case.
    let taken: BTreeSet<String> = images(d).filter(|i| i.path != path).map(|i| i.name.to_ascii_lowercase()).collect();
    let free = |name: &str| !taken.contains(&name.to_ascii_lowercase());
    if free(wanted) {
        return wanted.to_string();
    }
    // One of these is free: there are more candidates than names taken.
    let candidates = 2..taken.len().saturating_add(3);
    candidates.map(|n| format!("{wanted}_{n}")).find(|name| free(name)).unwrap_or_else(|| wanted.to_string())
}

const ID: &str = "imageattach";

/// IMAGEFRAME `{value?}`: the drawing's raster image frame mode. It is a system variable first
/// (SETVAR, GETVAR and AutoLISP's `setvar`/`getvar` reach it), so this command only reports it or
/// hands the value to the same validation: there is no second store.
fn run_imageframe(s: &mut Session, p: &Value) -> Result<Value> {
    // No `value` asks for the mode; an explicit `null` is a value, and the setter refuses it.
    let Some(v) = p.get("value") else { return frame_report(s) };
    crate::sysvars::set(s, "IMAGEFRAME", v)?;
    s.touch();
    frame_report(s)
}

fn frame_report(s: &Session) -> Result<Value> {
    let value = crate::sysvars::get(s, "IMAGEFRAME").unwrap_or_else(|| json!(1));
    let n = value.as_i64().unwrap_or(1);
    Ok(json!({ "value": value, "message": format!("<Imageframe {n}>") }))
}

/// IMAGEFRAME at the command line: "Enter image frame setting or [0/1/2] <1>".
#[derive(Default)]
struct ImageframeM;

impl Interactive for ImageframeM {
    fn name(&self) -> &'static str {
        "IMAGEFRAME"
    }
    fn prompt(&self, s: &Session) -> Prompt {
        let current = crate::sysvars::get(s, "IMAGEFRAME").map_or_else(|| "1".to_string(), |v| v.to_string());
        // Not a number-only prompt: a wrong entry is reported by the command, as SETVAR's value
        // prompt reports it, instead of being refused before it reaches the variable.
        Prompt::new("Enter image frame setting", Accept { number: true, ..Accept::TEXT }).kw(&["0", "1", "2"]).default(current)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        let text = match i {
            Input::Enter => return Ok(Step::Done),
            Input::Text(t) | Input::Keyword(t) => t,
            Input::Cancel => return Ok(Step::Cancel),
            _ => return Ok(Step::Continue),
        };
        let Ok(n) = text.trim().parse::<i64>() else {
            s.echo("Invalid value: enter 0, 1 or 2.".to_string());
            return Ok(Step::Continue);
        };
        match crate::sysvars::set(s, "IMAGEFRAME", &json!(n)) {
            Ok(()) => {
                s.touch();
                Ok(Step::Done)
            }
            Err(e) => {
                s.echo(e.to_string());
                Ok(Step::Continue)
            }
        }
    }
}

/// IMAGEATTACH's JSON form: the image of `path` (or of the handed-over `data`) placed at `at`,
/// `scale` or `width` wide and turned by `rotation`.
pub(crate) fn run_imageattach(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path").map(str::trim).filter(|x| !x.is_empty()).ok_or_else(|| bad(ID, "`path` is required"))?.to_string();
    if path.len() > MAX_PATH {
        return Err(bad(ID, "`path` is too long"));
    }
    let place = requested_place(p)?;
    if p.get("name").is_some_and(|n| !(n.is_null() || n.is_string())) {
        return Err(bad(ID, "`name` must be text"));
    }
    let raster = pixels(s, p, &path)?;
    let (w, h) = (f64::from(raster.width()), f64::from(raster.height()));
    let (frame, placed, used_dpi) = match place {
        Place::Given(mut place, dpi) => {
            let used_dpi = dpi.map(|sizing| apply_physical_sizing(&mut place, &raster, w, sizing));
            (place.frame(w, h)?, None, used_dpi)
        }
        Place::World(which) => {
            let placed = world::place(s.state()?.path.as_deref(), &path, which, w, h)?;
            // After the world file is read, so that a change up to then is seen.
            if p.get("data").is_none() {
                check_unchanged(s, &path)?;
            }
            (placed.frame, Some(placed), None)
        }
    };
    let wanted = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    let mut r = attach(s, &path, raster, frame, wanted)?;
    if let Some(message) = used_dpi {
        s.echo(message);
    }
    if let Some(placed) = placed {
        r["worldFile"] = json!(placed.file);
        r["at"] = json!([frame.insert.x, frame.insert.y]);
        if let Some(warning) = placed.warning {
            r["warnings"] = json!([warning]);
            s.echo(warning);
        }
    }
    Ok(r)
}

/// Add an image of `raster`, the pixels of the file at `path`, placed in `frame`, under the
/// definition name `wanted` (default: the file name).
fn attach(s: &mut Session, path: &str, raster: Arc<Raster>, frame: Frame, wanted: Option<String>) -> Result<Value> {
    let (w, h) = (f64::from(raster.width()), f64::from(raster.height()));
    let wanted = wanted.unwrap_or_else(|| stem(path));
    let name = def_name(s.doc()?, path, &wanted);
    let image = Image {
        insert: frame.insert.to3(0.0),
        u: frame.u.to3(0.0),
        v: frame.v.to3(0.0),
        size: Vec2::new(w, h),
        path: path.to_string(),
        name: name.clone(),
        ..Image::default()
    };
    // The same picture again shares the pixels the drawing holds: undo steps keep every copy.
    let held = s.doc()?.rasters.get(path).filter(|held| same_picture(held, &raster) && held.dpi() == raster.dpi()).cloned();
    s.doc_mut()?.rasters.insert(path, held.unwrap_or(raster));
    let handle = s.add_entity(EntityKind::Image(image))?;
    Ok(json!({ "name": name, "handle": handle.hex(), "path": path, "pixels": [w, h], "size": frame.size }))
}

/// Whether two images have the same size and pixels.
fn same_picture(a: &Raster, b: &Raster) -> bool {
    (a.width(), a.height()) == (b.width(), b.height()) && a.rgba() == b.rgba()
}

/// An image's place in the drawing.
#[derive(Clone, Copy)]
struct Frame {
    /// The lower-left corner.
    insert: Vec2,
    /// One pixel in drawing units along the image's bottom edge, and along its left edge.
    u: Vec2,
    v: Vec2,
    /// The lengths of those edges.
    size: [f64; 2],
}

/// What places the image: a world file (`worldFile`), or the caller's numbers.
enum Place<'a> {
    World(&'a Value),
    Given(Placement, Option<PhysicalSizing>),
}

/// The fallback DPI, whether to read the file's DPI, and millimetres per drawing unit.
type PhysicalSizing = (f64, bool, f64);

fn requested_place(p: &Value) -> Result<Place<'_>> {
    let world = p.get("worldFile").filter(|v| !matches!(v, Value::Null | Value::Bool(false)));
    if let Some(which) = world {
        if let Some(key) =
            ["at", "scale", "width", "rotation", "dpi", "autoDpi", "unitMm"].into_iter().find(|k| p.get(*k).is_some_and(|v| !v.is_null()))
        {
            return Err(bad(ID, format!("`{key}` can't be given with `worldFile`, which places the image")));
        }
        if which == &Value::Bool(true) && p.get("data").is_some() {
            return Err(bad(ID, "with `data`, `worldFile` must be the path of the world file"));
        }
        Ok(Place::World(which))
    } else {
        Ok(Place::Given(placement(p)?, physical_sizing(p)?))
    }
}

/// Refuse a world file for an image the drawing loaded earlier whose file holds another picture now: the drawing still
/// shows the earlier one. A file that is gone has nothing newer to be about.
fn check_unchanged(s: &Session, path: &str) -> Result<()> {
    let Some(loaded) = s.doc()?.rasters.get(path) else { return Ok(()) };
    let host = s.state()?.path.as_deref();
    if super::blocks::xref::find_file(path, host).is_none() {
        return Ok(());
    }
    let now = read_file(path, host, Some(&Mutex::new(1))).and_then(|bytes| decode(&bytes)).map_err(|e| bad(ID, format!("{path}: {e}")))?;
    if same_picture(&now, loaded) {
        return Ok(());
    }
    Err(bad(ID, format!("{path}: the file has changed since this drawing loaded it; save the drawing and open it again, then attach the image")))
}

/// Opt-in physical sizing. Existing calls without DPI keep their one-unit default.
fn physical_sizing(p: &Value) -> Result<Option<PhysicalSizing>> {
    let Some(value) = p.get("dpi") else {
        if p.get("autoDpi").is_some() || p.get("unitMm").is_some() {
            return Err(bad(ID, "`dpi` is required for physical sizing"));
        }
        return Ok(None);
    };
    if p.get("width").is_some() || p.get("scale").is_some() {
        return Err(bad(ID, "use dpi or width/scale, not both"));
    }
    let positive = |v: &Value| v.as_f64().filter(|n| n.is_finite() && *n > 0.0);
    let fallback = positive(value).ok_or_else(|| bad(ID, "`dpi` must be positive"))?;
    let automatic = match p.get("autoDpi") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(ID, "`autoDpi` must be boolean"))?,
    };
    let unit_mm = p.get("unitMm").map_or(Some(1.0), positive).ok_or_else(|| bad(ID, "`unitMm` must be positive"))?;
    Ok(Some((fallback, automatic, unit_mm)))
}

/// The horizontal file resolution determines the width; drawing pixels stay square.
fn apply_physical_sizing(place: &mut Placement, raster: &Raster, w: f64, (fallback, automatic, unit_mm): PhysicalSizing) -> String {
    let metadata = if automatic { raster.dpi() } else { None };
    let resolution = metadata.map_or(fallback, |d| d[0]);
    place.width = w / resolution * 25.4 / unit_mm;
    let source = if metadata.is_some() {
        "file metadata"
    } else if automatic {
        "fallback"
    } else {
        "specified resolution"
    };
    format!("Image resolution: {resolution:.2} DPI ({source})")
}

/// Where and how large IMAGEATTACH puts the image.
struct Placement {
    /// The lower-left corner.
    at: Vec2,
    /// Radians, counter-clockwise.
    rotation: f64,
    /// The image's width in drawing units.
    width: f64,
}

impl Placement {
    /// The frame of an image of `w` by `h` pixels.
    fn frame(&self, w: f64, h: f64) -> Result<Frame> {
        let pixel = self.width / w;
        let u = Vec2::from_angle(self.rotation) * pixel;
        if !(pixel.is_normal() && (pixel * h).is_normal() && u.x.is_finite() && u.y.is_finite()) {
            return Err(bad(ID, "the image would be too small or too large to draw"));
        }
        Ok(Frame { insert: self.at, u, v: u.perp(), size: [self.width, pixel * h] })
    }
}

/// `at`, `rotation` and the width (`width`, else `scale`: an image is one unit wide at scale 1).
fn placement(p: &Value) -> Result<Placement> {
    let at = match p.get("at") {
        None | Some(Value::Null) => Vec2::ZERO,
        Some(v) => point_value(v).ok_or_else(|| bad(ID, "`at` must be a point"))?,
    };
    if !(at.x.is_finite() && at.y.is_finite()) {
        return Err(bad(ID, "`at` must be a point"));
    }
    // `scale` is checked even when `width` takes precedence over it.
    let scale = number(p, "scale")?;
    let width = match p.get("width") {
        Some(v) => v.as_f64().filter(|w| w.is_finite()).ok_or_else(|| bad(ID, "`width` must be a number"))?,
        None => scale.unwrap_or(1.0),
    };
    if !(width.is_finite() && width > 0.0) {
        return Err(bad(ID, "`scale` and `width` must be greater than zero"));
    }
    let rotation = number(p, "rotation")?.unwrap_or(0.0);
    Ok(Placement { at, rotation: rotation.to_radians(), width })
}

/// The number `key` of `p`: `None` when it is omitted or null, an error when it is not a number.
fn number(p: &Value, key: &str) -> Result<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).map(Some).ok_or_else(|| bad(ID, format!("`{key}` must be a number"))),
    }
}

/// The pixels of the image at `path`: decoded from `data` when the caller hands the file over,
/// else the ones already loaded for that path, else read from the file.
fn pixels(s: &Session, p: &Value, path: &str) -> Result<Arc<Raster>> {
    let bytes = match p.get("data") {
        Some(data) => {
            let text = data.as_str().ok_or_else(|| bad(ID, "`data` must be base64 text"))?;
            // Refused before decoding, which would hold all of it in memory. Line breaks and
            // spaces, which decoding skips, don't count.
            let len = u64::try_from(text.len()).unwrap_or(u64::MAX);
            let digits = || u64::try_from(text.bytes().filter(|b| !matches!(b, b'\n' | b'\r' | b' ')).count()).unwrap_or(u64::MAX);
            if len > MAX_IMAGE_TEXT || (len > MAX_IMAGE_BASE64 && digits() > MAX_IMAGE_BASE64) {
                return Err(bad(ID, format!("`data` is larger than {} MB", MAX_IMAGE_BYTES >> 20)));
            }
            let bytes = base64_decode(text).ok_or_else(|| bad(ID, "`data` is not valid base64"))?;
            // The longest text allowed can still hold a byte or two more than the limit.
            if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_IMAGE_BYTES {
                return Err(bad(ID, format!("`data` is larger than {} MB", MAX_IMAGE_BYTES >> 20)));
            }
            bytes
        }
        None => return file_pixels(s, path, false),
    };
    Ok(Arc::new(decode(&bytes).map_err(|e| bad(ID, format!("{path}: {e}")))?))
}

/// The pixels of the image file at `path`: the ones already loaded for it, else read and decoded.
/// A path the user just `chosen` is always read (as given, see [`read_file`]): pixels kept under
/// that name may have come with the JSON form's `data`, not from that file.
fn file_pixels(s: &Session, path: &str, chosen: bool) -> Result<Arc<Raster>> {
    if !chosen && let Some(loaded) = s.doc()?.rasters.get(path) {
        return Ok(loaded.clone());
    }
    let host = s.state()?.path.clone();
    let one_search = Mutex::new(1);
    let bytes = read_file(path, host.as_deref(), (!chosen).then_some(&one_search)).map_err(|e| bad(ID, format!("{path}: {e}")))?;
    Ok(Arc::new(decode(&bytes).map_err(|e| bad(ID, format!("{path}: {e}")))?))
}

// ---------------- interactive ----------------

/// Where IMAGEATTACH is in its prompt sequence.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    File,
    Point,
    Scale,
    Rotation,
}

/// IMAGEATTACH at the command line, with AutoCAD's prompts after its dialog: the file, the
/// insertion point, the scale factor (the image's width in drawing units) and the rotation. The
/// image's frame follows the cursor.
#[derive(Default)]
struct ImageM {
    stage: Stage,
    /// The file as given, and its pixels.
    file: Option<(String, Arc<Raster>)>,
    at: Option<Vec2>,
    width: Option<f64>,
}

impl ImageM {
    /// The width the cursor gives at the scale prompt: its distance from the insertion point.
    fn width_at(&self, cursor: Vec2) -> f64 {
        let d = self.at.unwrap_or_default().dist(cursor);
        if d.is_normal() { d } else { 1.0 }
    }
}

/// An error at a prompt is reported and the prompt asked again.
fn report(s: &mut Session, e: EngineError) -> Result<Step> {
    match e {
        EngineError::BadParams { msg, .. } => s.echo(msg),
        other => s.echo(other.to_string()),
    }
    Ok(Step::Continue)
}

impl Interactive for ImageM {
    fn name(&self) -> &'static str {
        "IMAGEATTACH"
    }
    /// The file, then the insertion point, the scale factor and the rotation, each with
    /// AutoCAD's default.
    fn prompt(&self, _s: &Session) -> Prompt {
        let at = self.at.unwrap_or_default();
        match self.stage {
            Stage::File => Prompt::new("Enter image file name", Accept::TEXT),
            Stage::Point => Prompt::new("Specify insertion point", Accept::POINT).default("0,0"),
            Stage::Scale => Prompt::new("Specify scale factor", Accept::POINT_OR_NUMBER).default("1").base(at).distance(),
            Stage::Rotation => Prompt::new("Specify rotation angle", Accept::POINT_OR_NUMBER).default("0").base(at),
        }
    }
    /// One answer: a file that can't be read, or a scale or angle that isn't one, is reported and
    /// asked again; the rotation places the image.
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if matches!(i, Input::Cancel) {
            return Ok(Step::Cancel);
        }
        match self.stage {
            Stage::File => {
                let Input::Text(t) = i else { return Ok(Step::Continue) };
                // A path copied with its quotes ("Copy as path") names the file inside them.
                let path = t.trim().trim_matches('"').trim().to_string();
                if path.is_empty() {
                    return Ok(Step::Continue);
                }
                if path.len() > MAX_PATH {
                    s.echo("The file name is too long.");
                    return Ok(Step::Continue);
                }
                // A file picked or typed here is the user's own choice, as XATTACH takes it.
                let raster = match file_pixels(s, &path, true) {
                    Ok(r) => r,
                    Err(e) => return report(s, e),
                };
                let (w, h) = (f64::from(raster.width()), f64::from(raster.height()));
                s.echo(format!("Base image size: Width: 1, Height: {:.6}, Unitless", h / w));
                // A drawing without a folder yet found a relative name in the working folder:
                // it keeps the full path, which still names that file once the drawing is saved.
                let path = match s.state()?.path.as_ref() {
                    None => {
                        let read = super::blocks::xref::load::chosen_path(&path, None);
                        if read.is_absolute() { path } else { std::path::absolute(&read).map(|p| p.to_string_lossy().into_owned()).unwrap_or(path) }
                    }
                    _ => path,
                };
                // Drawings don't make the app contact another computer by themselves.
                let host = s.state()?.path.as_ref().map(std::path::PathBuf::from);
                if crate::doc_path::resolve(&path, host.as_deref()) == Err(crate::doc_path::Refused::Network) {
                    s.echo("This image is on a network share. Save the drawing on the same share, or the image will not load when the drawing is opened again.");
                }
                self.file = Some((path, raster));
                self.stage = Stage::Point;
            }
            Stage::Point => {
                self.at = Some(match i {
                    Input::Point(p) => p,
                    Input::Enter => Vec2::ZERO,
                    _ => return Ok(Step::Continue),
                });
                self.stage = Stage::Scale;
            }
            Stage::Scale => {
                let width = match i {
                    Input::Point(p) => self.at.unwrap_or_default().dist(p),
                    Input::Text(t) => super::machines::number(&t).unwrap_or(0.0),
                    Input::Enter => 1.0,
                    _ => return Ok(Step::Continue),
                };
                if !(width.is_finite() && width > 0.0) {
                    s.echo("Requires a positive number.");
                    return Ok(Step::Continue);
                }
                // A pixel, and the image's height, must have a size that can be drawn (the
                // checks `attach` makes), or the scale is asked again.
                if let Some((_, raster)) = &self.file {
                    let pixel = width / f64::from(raster.width());
                    if !(pixel.is_normal() && (pixel * f64::from(raster.height())).is_normal()) {
                        s.echo("The image would be too small or too large to draw.");
                        return Ok(Step::Continue);
                    }
                }
                self.width = Some(width);
                self.stage = Stage::Rotation;
            }
            Stage::Rotation => {
                let at = self.at.unwrap_or_default();
                let rotation = match i {
                    Input::Point(p) => at.angle_to(p),
                    Input::Text(t) => match s.angle_settings().direction(&t) {
                        Some(a) => a,
                        None => {
                            s.echo("Requires an angle.");
                            return Ok(Step::Continue);
                        }
                    },
                    // The default, as 0 typed: from ANGBASE, in the UCS.
                    Input::Enter => s.angle_settings().direction("0").unwrap_or(0.0),
                    _ => return Ok(Step::Continue),
                };
                let Some((path, raster)) = self.file.clone() else { return Ok(Step::Cancel) };
                let place = Placement { at, rotation, width: self.width.unwrap_or(1.0) };
                // One path is one picture in a drawing, as when it opens again.
                let replaces = s.doc()?.rasters.get(&path).is_some_and(|held| !same_picture(held, &raster));
                // Refused: reported, and the scale asked again rather than the command ended.
                let placed = place.frame(f64::from(raster.width()), f64::from(raster.height()));
                if let Err(e) = placed.and_then(|frame| attach(s, &path, raster, frame, None)) {
                    self.stage = Stage::Scale;
                    return report(s, e);
                }
                if replaces {
                    s.echo("The file has changed: the images already attached from it show the new picture too.");
                }
                return Ok(Step::Done);
            }
        }
        Ok(Step::Continue)
    }
    /// The image's frame as it would be placed with the cursor's point, width or direction.
    fn preview(&self, _s: &Session, cursor: Vec2) -> Vec<EntityKind> {
        let Some((_, raster)) = &self.file else { return Vec::new() };
        let at = self.at.unwrap_or(cursor);
        let width = self.width.unwrap_or(if self.stage == Stage::Scale { self.width_at(cursor) } else { 1.0 });
        let rotation = if self.stage == Stage::Rotation { at.angle_to(cursor) } else { 0.0 };
        let u = Vec2::from_angle(rotation) * width;
        let v = u.perp() * (f64::from(raster.height()) / f64::from(raster.width()));
        if !(u.x.is_finite() && u.y.is_finite() && v.x.is_finite() && v.y.is_finite()) {
            return Vec::new();
        }
        let corners = [at, at + u, at + u + v, at + v];
        vec![lwpoly(corners.into_iter().map(cadcraft_geom::PolyVertex::new).collect(), true)]
    }
}

/// One referenced raster file, derived exclusively from the in-memory drawing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageReference {
    pub name: String,
    pub path: String,
    pub references: usize,
    pub pixels: Option<[u32; 2]>,
}

/// The file references and their loaded pixels, without touching the filesystem.
pub fn image_references(d: &Drawing) -> Vec<ImageReference> {
    let mut uses: BTreeMap<&str, (&str, usize)> = BTreeMap::new();
    for i in images(d) {
        uses.entry(i.path.as_str()).or_insert((i.name.as_str(), 0)).1 += 1;
    }
    paths(d)
        .into_iter()
        .map(|path| {
            let (name, references) = uses.get(path.as_str()).copied().unwrap_or_default();
            let pixels = d.rasters.get(&path).map(|r| [r.width(), r.height()]);
            ImageReference { name: name.to_string(), path, references, pixels }
        })
        .collect()
}

/// Resolve an image through the same drawing-relative search and read roots as IMAGE.
/// This can touch network drives; the UI calls it on a background thread.
pub fn image_file_found_at(path: &str, host: Option<&str>) -> Option<String> {
    super::blocks::xref::find_file(path, host).map(|f| f.to_string_lossy().into_owned())
}

fn run_image(s: &mut Session, _p: &Value) -> Result<Value> {
    let host = s.state()?.path.clone();
    let rows: Vec<Value> = image_references(s.doc()?)
        .into_iter()
        .map(|row| {
            let found_at = image_file_found_at(&row.path, host.as_deref());
            let status = match (row.pixels, &found_at) {
                (Some(_), _) => "Loaded",
                (None, None) => "Not Found",
                // The file is there but could not be read as an image.
                (None, Some(_)) => "Not loaded",
            };
            json!({
                "name": row.name, "path": row.path, "references": row.references,
                "foundAt": found_at, "status": status, "pixels": row.pixels
            })
        })
        .collect();
    Ok(json!({ "images": rows }))
}

// ---------------- image position lock ----------------

const LOCK_ID: &str = "imagepositionlock";

/// The `space`/`block`/`layout` fields of a lock result.
fn store_json(store: &ImageStore) -> Value {
    match store {
        ImageStore::Model => json!({ "space": "model" }),
        ImageStore::Paper(name) => json!({ "space": "paper", "layout": name }),
        ImageStore::Block(name) => json!({ "space": "block", "block": name }),
    }
}

fn with_store(mut out: Value, store: &ImageStore) -> Value {
    let fields = store_json(store);
    if let (Some(o), Some(s)) = (out.as_object_mut(), fields.as_object()) {
        for (k, v) in s {
            o.insert(k.clone(), v.clone());
        }
    }
    out
}

/// Where the image `h` is, in block `block` when the caller names a block definition (a nested
/// image), else wherever the drawing keeps it.
fn resolve_image(d: &Drawing, h: Handle, block: Option<&str>) -> Result<(ImageStore, Handle)> {
    if let Some(name) = block {
        let store = ImageStore::Block(name.to_string());
        if image_lock::entity_in(d, &store, h).is_some_and(|e| matches!(e.kind, EntityKind::Image(_))) {
            return Ok((store, h));
        }
        return Err(bad(LOCK_ID, format!("no image {} in block \"{name}\"", h.hex())));
    }
    image_lock::image_entry(d, h).map(|(store, _)| (store, h)).ok_or_else(|| bad(LOCK_ID, format!("no image with handle {}", h.hex())))
}

const SELECT_IMAGE: &str = "select at least one image directly (use handle and block for a nested image)";

/// One directly selected image target.
#[derive(Clone)]
struct LockTarget {
    store: ImageStore,
    handle: Handle,
}

/// The directly selected images and how many selected objects were not images (skipped).
struct LockSelection {
    targets: Vec<LockTarget>,
    skipped: usize,
}

/// A directly selected image handle, with the store that holds it. Block references are not
/// searched: name a nested image by its handle and block instead.
fn image_target_in(d: &Drawing, h: Handle) -> Option<(ImageStore, Handle)> {
    if !matches!(d.entity(h)?.kind, EntityKind::Image(_)) {
        return None;
    }
    image_lock::image_entry(d, h).map(|(store, _)| (store, h))
}

/// Collect every directly selected image, ignoring other selected objects and counting them as
/// skipped. Refuse only when no selected object is an image.
fn direct_image_targets(d: &Drawing, hs: &[Handle]) -> Result<LockSelection> {
    let mut targets = Vec::new();
    let mut skipped = 0usize;
    let mut seen = std::collections::HashSet::new();
    for h in hs {
        if !seen.insert(*h) {
            continue;
        }
        if let Some((store, handle)) = image_target_in(d, *h) {
            targets.push(LockTarget { store, handle });
        } else {
            skipped += 1;
        }
    }
    if targets.is_empty() {
        let detail = if skipped == 0 {
            SELECT_IMAGE.to_string()
        } else {
            format!("{SELECT_IMAGE}; {skipped} other {} skipped", if skipped == 1 { "object" } else { "objects" })
        };
        return Err(bad(LOCK_ID, detail));
    }
    Ok(LockSelection { targets, skipped })
}

fn selected_targets(s: &Session) -> Result<LockSelection> {
    let d = s.doc()?;
    direct_image_targets(d, &s.selection())
}

/// A message suffix that says how many selected non-image objects were skipped.
fn skipped_note(skipped: usize) -> String {
    if skipped == 0 {
        String::new()
    } else if skipped == 1 {
        " 1 other object was skipped.".to_string()
    } else {
        format!(" {skipped} other objects were skipped.")
    }
}

/// A message suffix that says how many selected images were left unchanged on a locked layer.
fn layer_note(held: usize) -> String {
    match held {
        0 => String::new(),
        1 => " 1 image was on a locked layer and was left unchanged.".to_string(),
        n => format!(" {n} images were on a locked layer and were left unchanged."),
    }
}

fn lock_state(d: &Drawing, store: &ImageStore, h: Handle) -> Result<bool> {
    image_lock::entity_in(d, store, h)
        .filter(|e| matches!(e.kind, EntityKind::Image(_)))
        .map(|e| e.common.image_position_locked())
        .ok_or_else(|| bad(LOCK_ID, format!("no image with handle {}", h.hex())))
}

/// Whether a lock change on this target is allowed (not a linked drawing, a host layout while the
/// Block Editor is editing a block definition, or outside a REFEDIT working set). Checked for
/// every target before any target is written.
fn check_lock_change(s: &Session, store: &ImageStore, h: Handle) -> Result<()> {
    if matches!(store, ImageStore::Paper(_))
        && let Some(block) = s.state()?.edited_key()
    {
        return Err(bad(
            LOCK_ID,
            format!("Cannot change a layout image's lock while the Block Editor is editing \"{block}\"; close it first (BCLOSE)."),
        ));
    }
    if let Some(r) = s.doc()?.refedit.as_ref() {
        if r.xref.is_some() && (r.owns(h) || matches!(store, ImageStore::Block(_))) {
            return Err(bad(LOCK_ID, "This picture comes from a linked drawing. Change its lock in the source drawing."));
        }
        if matches!(store, ImageStore::Block(_)) || !r.is_working(h) {
            return Err(bad(LOCK_ID, "Only the working set can be edited during REFEDIT (REFSET adds objects, REFCLOSE ends the edit)."));
        }
    }
    if let ImageStore::Block(name) = store
        && let Some(b) = s.doc()?.block(name)
        && (b.xref_path.is_some() || b.name.contains('|'))
    {
        return Err(bad(LOCK_ID, "This picture comes from a linked drawing. Change its lock in the source drawing."));
    }
    Ok(())
}

/// Refuse new locks that a save would lose, naming the first few such images and how many more
/// there are, as [`image_lock::refusal`] does. Checked before any target is written.
fn check_lock_room<'a>(d: &Drawing, targets: impl Iterator<Item = &'a LockTarget>) -> Result<()> {
    let full: Vec<Handle> = targets
        .filter(|t| image_lock::entity_in(d, &t.store, t.handle).is_some_and(|e| !image_lock::has_room_for_lock(&e)))
        .map(|t| t.handle)
        .collect();
    if full.is_empty() {
        return Ok(());
    }
    let (images, hold) = if full.len() == 1 { ("image", "holds") } else { ("images", "hold") };
    let (names, max) = (image_lock::name_list(&full), cadcraft_doc::MAX_XDATA_GROUPS);
    let why = format!("{images} {names} {hold} so much data of other applications (xdata) that a lock would be lost on saving");
    Err(bad(LOCK_ID, format!("Nothing was locked: {why}. An object can have {max} xdata groups, and the lock takes 2.")))
}

/// Lock or unlock through copy-on-write. The state is read first: `doc_mut` is copy-on-write, so
/// taking it for a request that changes nothing would clone the drawing and mark it dirty.
fn apply_lock(s: &mut Session, store: &ImageStore, h: Handle, locked: bool) -> Result<bool> {
    check_lock_change(s, store, h)?;
    if lock_state(s.doc()?, store, h)? == locked {
        return Ok(false);
    }
    let changed = image_lock::set_locked(s.doc_mut()?, store, h, locked).ok_or_else(|| bad(LOCK_ID, format!("no image with handle {}", h.hex())))?;
    if changed
        && !locked
        && let Some(r) = s.doc_mut()?.refedit.as_mut()
        && let Some(source) = r.items.iter().find(|i| i.copy == h).and_then(|i| i.source)
        && !r.unlocked_images.contains(&source)
    {
        r.unlocked_images.push(source);
    }
    if changed {
        s.touch();
    }
    Ok(changed)
}

/// Report or set the lock on every target image. `skipped` is the number of selected non-image
/// objects ignored; every message states it. Multiple images are all acted on, and the message
/// states how many changed and how many were already in the requested state.
fn execute_lock_targets(s: &mut Session, targets: &[LockTarget], skipped: usize, locked: Option<bool>) -> Result<Value> {
    let n = targets.len();
    let states: Vec<bool> = targets.iter().map(|t| lock_state(s.doc()?, &t.store, t.handle)).collect::<Result<_>>()?;
    let handles: Vec<String> = targets.iter().map(|t| t.handle.hex()).collect();
    let Some(want) = locked else {
        let note = skipped_note(skipped);
        if n == 1 {
            let current = states.first().copied().unwrap_or(false);
            let mut out = with_store(
                json!({ "handle": targets[0].handle.hex(), "handles": handles, "count": n, "skipped": skipped, "locked": current, "changed": false }),
                &targets[0].store,
            );
            out["message"] = json!(format!("{}{note}", if current { "Image position is locked." } else { "Image position is not locked." }));
            return Ok(out);
        }
        let locked_n = states.iter().filter(|s| **s).count();
        let state = if locked_n == n {
            json!(true)
        } else if locked_n == 0 {
            json!(false)
        } else {
            Value::Null
        };
        return Ok(json!({
            "handles": handles,
            "count": n,
            "skipped": skipped,
            "locked": state,
            "changed": false,
            "message": format!("Selected {n} images: {locked_n} locked, {} unlocked.{note}", n - locked_n),
        }));
    };
    // As `properties.set` does, leave an image on a locked layer alone and count it. The refusal
    // checks and the writes below see only the other images.
    let on_locked_layer: Vec<bool> = {
        let d = s.doc()?;
        targets
            .iter()
            .map(|t| image_lock::entity_in(d, &t.store, t.handle).is_some_and(|e| d.layer(&e.common.layer).is_some_and(|l| l.locked)))
            .collect()
    };
    let held = on_locked_layer.iter().filter(|h| **h).count();
    let free = n - held;
    for (t, _) in targets.iter().zip(&on_locked_layer).filter(|(_, h)| !**h) {
        check_lock_change(s, &t.store, t.handle)?;
    }
    if want {
        let new = targets.iter().zip(&states).zip(&on_locked_layer).filter(|((_, was), held)| !**was && !**held);
        check_lock_room(s.doc()?, new.map(|((t, _), _)| t))?;
    }
    let mut changed_count = 0usize;
    for ((t, was), _) in targets.iter().zip(states.iter()).zip(&on_locked_layer).filter(|(_, h)| !**h) {
        if *was != want && apply_lock(s, &t.store, t.handle, want)? {
            changed_count += 1;
        }
    }
    let note = format!("{}{}", layer_note(held), skipped_note(skipped));
    let message = if free == 0 {
        format!("Nothing was changed.{note}")
    } else if free == 1 {
        match (changed_count > 0, want) {
            (true, true) => format!("Image position locked.{note}"),
            (true, false) => format!("Image position unlocked.{note}"),
            (false, true) => format!("Image position is already locked.{note}"),
            (false, false) => format!("Image position is already unlocked.{note}"),
        }
    } else {
        let already = free - changed_count;
        let core = match (want, changed_count) {
            (true, 0) => format!("{free} images are already locked."),
            (true, c) if c == free => format!("Locked {free} images."),
            (true, c) => format!("Locked {c} of {free} images; {already} already locked."),
            (false, 0) => format!("{free} images are already unlocked."),
            (false, c) if c == free => format!("Unlocked {free} images."),
            (false, c) => format!("Unlocked {c} of {free} images; {already} already unlocked."),
        };
        format!("{core}{note}")
    };
    // The state the images are in now: an image left alone on a locked layer keeps its own, so the
    // answer is `want` only when every image has it.
    let now: Vec<bool> = targets.iter().map(|t| lock_state(s.doc()?, &t.store, t.handle)).collect::<Result<_>>()?;
    let state = if now.iter().all(|b| *b) {
        json!(true)
    } else if now.iter().all(|b| !*b) {
        json!(false)
    } else {
        Value::Null
    };
    let mut out = json!({
        "handles": handles,
        "count": n,
        "skipped": skipped,
        "lockedLayer": held,
        "locked": state,
        "changed": changed_count > 0,
        "changedCount": changed_count,
        "message": message,
    });
    if n == 1 {
        out["handle"] = json!(targets[0].handle.hex());
        out = with_store(out, &targets[0].store);
    }
    Ok(out)
}

/// IMAGEPOSITIONLOCK `{handle?, block?, locked?}`: report an image's position lock, or set it.
/// Without `handle`, acts on every directly selected IMAGE and ignores other selected objects,
/// stating how many were skipped. A selection with no image is refused. A report or a request
/// that changes nothing records no undo step; changes across selected images are one command.
/// As `properties.set` does, an image on a locked layer is left unchanged and counted in
/// `lockedLayer`; the message says so.
fn run_imagepositionlock(s: &mut Session, p: &Value) -> Result<Value> {
    // A `block` that is given must be a string: taking `"block": 123` as absent would lock or
    // unlock an image the caller did not name (#4662).
    let block = match p.get("block") {
        None | Some(Value::Null) => None,
        Some(Value::String(b)) => Some(b.trim()).filter(|b| !b.is_empty()).map(str::to_string),
        Some(v) => return Err(bad(LOCK_ID, format!("`block` must be a string, got {v}"))),
    };
    let selection = match p.get("handle") {
        Some(v) => {
            let h = super::curves::handle_value(v).ok_or_else(|| bad(LOCK_ID, "`handle` must be a hex handle or a handle number"))?;
            let d = s.doc()?;
            let store = if let Some(name) = block.as_deref()
                && s.state()?.block_editor().is_some_and(|active| match (d.block(name), d.block(active)) {
                    (Some(requested), Some(edited)) => Arc::ptr_eq(requested, edited),
                    (None, None) => active.eq_ignore_ascii_case(name),
                    _ => false,
                }) {
                ImageStore::Model
            } else {
                resolve_image(d, h, block.as_deref())?.0
            };
            LockSelection { targets: vec![LockTarget { store, handle: h }], skipped: 0 }
        }
        None => selected_targets(s)?,
    };
    let want = p.get("locked").map(|v| v.as_bool().ok_or_else(|| bad(LOCK_ID, "`locked` must be true or false"))).transpose()?;
    execute_lock_targets(s, &selection.targets, selection.skipped, want)
}

/// IMAGEPOSITIONLOCK at the command line: pick directly selected images, then Lock/Unlock up to the
/// selected images. Non-image objects are skipped and reported. With several images or skipped
/// objects the default option is Lock, so Enter never silently unlocks a multi-object selection.
#[derive(Default)]
struct ImagePositionLockM {
    targets: Vec<LockTarget>,
    skipped: usize,
    default_lock: bool,
}

impl ImagePositionLockM {
    fn set_targets(&mut self, s: &mut Session, selection: LockSelection) -> Result<()> {
        let n = selection.targets.len();
        let states: Vec<bool> = selection.targets.iter().map(|t| lock_state(s.doc()?, &t.store, t.handle)).collect::<Result<_>>()?;
        let locked_n = states.iter().filter(|s| **s).count();
        self.default_lock = n > 1 || selection.skipped > 0 || locked_n == 0;
        let summary = if n == 1 {
            format!("1 image selected ({}).", if locked_n == 1 { "locked" } else { "unlocked" })
        } else {
            format!("{n} images selected ({locked_n} locked, {} unlocked).", n - locked_n)
        };
        let suffix = skipped_note(selection.skipped);
        let default = if self.default_lock { "Lock" } else { "Unlock" };
        s.echo(format!("IMLOCK: {summary}{suffix} Enter defaults to {default}."));
        self.targets = selection.targets;
        self.skipped = selection.skipped;
        Ok(())
    }

    fn finish(&self, s: &mut Session, want: bool) -> Result<Step> {
        let out = execute_lock_targets(s, &self.targets, self.skipped, Some(want))?;
        if let Some(message) = out["message"].as_str() {
            s.echo(message.to_string());
        }
        Ok(Step::Done)
    }
}

impl Interactive for ImagePositionLockM {
    fn name(&self) -> &'static str {
        "IMAGEPOSITIONLOCK"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        if !s.selection().is_empty() {
            let selection = selected_targets(s)?;
            self.set_targets(s, selection)?;
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        if self.targets.is_empty() {
            Prompt::new("Select an image directly", Accept { select: true, ..Accept::TEXT })
        } else {
            Prompt::new("Enter image lock option", Accept::TEXT).kw(&["Lock", "Unlock"]).default(if self.default_lock { "Lock" } else { "Unlock" })
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Cancel => Ok(Step::Cancel),
            Input::Enter => {
                if self.targets.is_empty() {
                    return Ok(Step::Done);
                }
                self.finish(s, self.default_lock)
            }
            Input::Pick(hs) => {
                let resolved = {
                    let d = s.doc()?;
                    direct_image_targets(d, &hs)
                };
                match resolved {
                    Ok(selection) => {
                        self.set_targets(s, selection)?;
                        Ok(Step::Continue)
                    }
                    Err(e) => {
                        s.echo(e.to_string());
                        Ok(Step::Continue)
                    }
                }
            }
            Input::Keyword(k) | Input::Text(k) => {
                if self.targets.is_empty() {
                    return Ok(Step::Continue);
                }
                let want = if k.trim().eq_ignore_ascii_case("lock") {
                    true
                } else if k.trim().eq_ignore_ascii_case("unlock") {
                    false
                } else {
                    s.echo("Enter Lock or Unlock.".to_string());
                    return Ok(Step::Continue);
                };
                self.finish(s, want)
            }
            _ => Ok(Step::Continue),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file starts only while the largest image each file being decoded can become still fits,
    /// one file always starts when none is being decoded, and none starts past the limit.
    #[test]
    fn loaders_start_files_within_the_limit() {
        let mut s = Spent::default();
        // Room for two of the largest images.
        assert_eq!(s.admit(10, 4), Admit::Start);
        assert_eq!(s.admit(10, 4), Admit::Start);
        assert_eq!(s.admit(10, 4), Admit::Wait);
        s.finish(3);
        assert_eq!(s.admit(10, 4), Admit::Wait, "3 decoded and two files that can become 4 each are past 10");
        s.finish(5);
        // Over the limit only by the one file being decoded.
        assert_eq!(s.admit(10, 4), Admit::Start);
        s.finish(4);
        assert_eq!(s.admit(10, 4), Admit::Full);
        // A failed file counts nothing.
        let mut s = Spent::default();
        assert_eq!(s.admit(10, 4), Admit::Start);
        s.finish(0);
        assert_eq!((s.decoded, s.decoding), (0, 0));
    }

    /// Files that fail still let the other loaders go on: every file gets a result.
    #[test]
    fn decode_files_finishes_when_every_file_fails() {
        let paths = ["a.png", "b.png", "c.png", "d.png", "e.png", "f.png"];
        let results = decode_files(&paths.map(|p| (p, None)), 0, 0);
        assert_eq!(results.len(), paths.len());
        assert!(results.iter().all(std::result::Result::is_err), "none of these files exists");
    }

    #[test]
    fn a_bitmaps_pixel_bytes_come_from_its_header() {
        let mut file = vec![0u8; 54];
        file[18..22].copy_from_slice(&1000i32.to_le_bytes());
        file[22..26].copy_from_slice(&(-2000i32).to_le_bytes());
        assert_eq!(bmp_bytes(&file), 1000 * 2000 * 4, "a top-down bitmap has a negative height");
        assert_eq!(bmp_bytes(&[0u8; 10]), 0);
    }

    #[test]
    fn the_oldest_bitmap_header_has_sixteen_bit_sizes() {
        // 1 x 1: the 32-bit fields read over a 12-byte header would give a size of billions.
        let mut file = vec![0u8; 14 + 12 + 4];
        file[14..18].copy_from_slice(&12u32.to_le_bytes());
        file[18..20].copy_from_slice(&1u16.to_le_bytes());
        file[20..22].copy_from_slice(&1u16.to_le_bytes());
        file[22..24].copy_from_slice(&1u16.to_le_bytes());
        file[24..26].copy_from_slice(&24u16.to_le_bytes());
        assert_eq!(bmp_bytes(&file), 4);
    }

    /// The pictures of OLE objects count against the limit the image files share: with it already used up, no file is
    /// started, and the refusal says why (not that the file is missing).
    #[test]
    fn bytes_kept_by_ole_pictures_count_against_the_image_limit() {
        let results = decode_files(&[("a.png", None)], MAX_LOADED_BYTES + 1, 0);
        let reason = results.into_iter().next().and_then(std::result::Result::err).unwrap_or_default();
        assert!(reason.contains("more than"), "{reason}");
        let results = decode_files(&[("a.png", None)], 0, 0);
        let reason = results.into_iter().next().and_then(std::result::Result::err).unwrap_or_default();
        assert!(!reason.contains("more than"), "{reason}");
    }

    /// A picture that opening would leave out (past the pixel memory limit, or past the number of objects) is refused,
    /// and one the drawing already holds is not counted again.
    #[test]
    fn an_ole_picture_is_added_only_where_opening_would_show_it() {
        let tag = |value: &str| cadcraft_doc::RawTag { code: 310, value: value.into() };
        let key = cadcraft_doc::ole_key(&[tag(&"AB".repeat(300))]).unwrap();
        let mut d = Drawing::new_imperial();
        assert!(ole_room(&d, key, 16, 16, 1).is_ok(), "room for exactly this one");
        assert!(ole_room(&d, key, 17, 16, 1).is_err(), "one byte past the memory limit");
        assert!(ole_room(&d, key, 16, 16, 0).is_err(), "no object may be added");
        d.rasters.insert_ole(key, Arc::new(Raster::new(2, 2, vec![0; 16]).unwrap()));
        assert!(ole_room(&d, key, 16, 16, 0).is_ok(), "a picture already held costs nothing");
        let other = cadcraft_doc::ole_key(&[tag(&"CD".repeat(300))]).unwrap();
        assert!(ole_room(&d, other, 1, 16, 5).is_err(), "the held picture's bytes count against the limit");
    }
}
