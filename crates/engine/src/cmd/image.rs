//! Raster images (IMAGEATTACH, IMAGE). An IMAGE entity names its file; the pixels are decoded
//! when the drawing opens or the image is attached and kept with the open drawing
//! ([`Drawing::rasters`]), never in the file. An image whose file can't be found or read stays in
//! the drawing as a crossed-out frame.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use cadcraft_doc::{Drawing, EntityKind, Handle, Image, Raster};
use cadcraft_geom::Vec2;
use serde_json::{Value, json};

mod paste;

use super::file::base64_decode;
use super::{CommandSpec, bad, point_value, str_param};
use crate::image_lock::{self, ImageStore};
use crate::{Accept, Input, Interactive, Prompt, Result, Session, Step};

/// Most image files loaded per drawing.
const MAX_IMAGE_FILES: usize = 1000;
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
        CommandSpec::new("imageattach", "Raster Image Reference...", run_imageattach).alias(&["iat"]).params(
            "{path: PNG/JPEG/BMP/TIFF file (saved as given; a relative path is relative to this drawing's folder), data?: base64 file contents \
             (instead of reading `path`), at?: [x,y] lower-left corner (default 0,0), scale?: number (default 1: the image is one drawing unit \
             wide), width?: width in drawing units (instead of `scale`), rotation? (degrees), name? (default: the file name)} → {name, handle, \
             path, pixels: [w, h], size: [w, h]}",
        ),
        paste::spec(),
        CommandSpec::new("image", "Raster Images", run_image)
            .alias(&["im"])
            .params("{} → {images: [{name, path, foundAt, status: Loaded|Not Found|Not loaded, references, pixels?: [w, h]}]}")
            .noundo(),
        CommandSpec::new("imageframe", "Image Frame", run_imageframe)
            .params("{value?: 0|1|2} (none: report) → {value, message}")
            .transparent()
            .interactive(|_| Ok(Box::new(ImageframeM))),
        CommandSpec::new("imagepositionlock", "Image Position Lock", run_imagepositionlock)
            .alias(&["imlock"])
            .params(
                "{handle?: an IMAGE's handle, block?: the block definition holding a nested image, locked?: true|false (omit to report)} → \
                 {handle, space, layout?, block?, locked, changed, message}",
            )
            .interactive(|_| Ok(Box::new(ImagePositionLockM::default()))),
    ]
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
fn paths(d: &Drawing) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut paths = Vec::new();
    for i in images(d) {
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

/// The contents of the image file saved as `path` in a drawing at `host`.
fn read_file(path: &str, host: Option<&str>) -> std::result::Result<Vec<u8>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let file = super::blocks::xref::find_file(path, host).ok_or_else(|| {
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
        let _ = (path, host);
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
    notes.extend(load_missing(&paths, st.path.as_deref(), &mut rasters, ole_bytes));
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

/// Read and decode into `rasters` the files of `paths` that are not in it yet, for a drawing at
/// `host`. Returns one message per file that could not be loaded.
fn load_missing(paths: &[String], host: Option<&str>, rasters: &mut cadcraft_doc::Rasters, already: u64) -> Vec<String> {
    let mut notes = Vec::new();
    let mut missing: Vec<&str> = paths.iter().map(String::as_str).filter(|p| rasters.get(p).is_none()).collect();
    if missing.len() > MAX_IMAGE_FILES {
        missing.truncate(MAX_IMAGE_FILES);
        notes.push(format!("Images: only the first {MAX_IMAGE_FILES} image files are loaded"));
    }
    let decoded = decode_files(&missing, host, already);
    // Kept in the order the drawing uses them, up to the memory limit.
    let mut kept_bytes = already;
    for (path, result) in missing.iter().zip(decoded) {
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

/// Read and decode the image files `paths` of a drawing at `host`, a few at a time (decoding is
/// what opening a drawing with large images waits for). The results are in the order of `paths`.
fn decode_files(paths: &[&str], host: Option<&str>, already: u64) -> Vec<std::result::Result<Raster, String>> {
    // Decoded bytes so far (`already` are kept from elsewhere), shared by the loaders: past the limit no further file is
    // started.
    let budget = Budget { spent: Mutex::new(Spent { decoded: already, decoding: 0 }), ..Budget::default() };
    let load = |path: &str| -> std::result::Result<Raster, String> {
        let mut decoding = budget.start().ok_or_else(|| format!("not loaded (more than {} MB of images)", MAX_LOADED_BYTES >> 20))?;
        let r = read_file(path, host).and_then(|bytes| decode(&bytes))?;
        decoding.bytes = bytes_of(&r);
        Ok(r)
    };
    let mut results: Vec<Option<std::result::Result<Raster, String>>> = paths.iter().map(|_| None).collect();
    let loaders = loader_count(paths.len());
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
                    let Some(path) = paths.get(index) else { break };
                    done.push((index, load(path)));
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
    results.into_iter().zip(paths).map(|(result, path)| result.unwrap_or_else(|| load(path))).collect()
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

pub(crate) fn run_imageattach(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path").map(str::trim).filter(|x| !x.is_empty()).ok_or_else(|| bad(ID, "`path` is required"))?.to_string();
    if path.len() > MAX_PATH {
        return Err(bad(ID, "`path` is too long"));
    }
    let place = placement(p)?;
    if p.get("name").is_some_and(|n| !(n.is_null() || n.is_string())) {
        return Err(bad(ID, "`name` must be text"));
    }
    let raster = pixels(s, p, &path)?;
    let (w, h) = (f64::from(raster.width()), f64::from(raster.height()));
    // One pixel in drawing units, along the image's bottom edge (`u`) and its left edge (`v`).
    let pixel = place.width / w;
    let u = Vec2::from_angle(place.rotation) * pixel;
    let v = u.perp();
    if !(pixel.is_normal() && (pixel * h).is_normal() && u.x.is_finite() && u.y.is_finite()) {
        return Err(bad(ID, "the image would be too small or too large to draw"));
    }
    let wanted = str_param(p, "name").map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| stem(&path));
    let name = def_name(s.doc()?, &path, &wanted);
    let image = Image {
        insert: place.at.to3(0.0),
        u: u.to3(0.0),
        v: v.to3(0.0),
        size: Vec2::new(w, h),
        path: path.clone(),
        name: name.clone(),
        ..Image::default()
    };
    s.doc_mut()?.rasters.insert(&path, raster);
    let handle = s.add_entity(EntityKind::Image(image))?;
    Ok(json!({ "name": name, "handle": handle.hex(), "path": path, "pixels": [w, h], "size": [place.width, pixel * h] }))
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
        None => {
            if let Some(loaded) = s.doc()?.rasters.get(path) {
                return Ok(loaded.clone());
            }
            let host = s.state()?.path.clone();
            read_file(path, host.as_deref()).map_err(|e| bad(ID, format!("{path}: {e}")))?
        }
    };
    Ok(Arc::new(decode(&bytes).map_err(|e| bad(ID, format!("{path}: {e}")))?))
}

fn run_image(s: &mut Session, _p: &Value) -> Result<Value> {
    let host = s.state()?.path.clone();
    let d = s.doc()?;
    // Per file: its definition name and how many images show it.
    let mut uses: BTreeMap<&str, (&str, usize)> = BTreeMap::new();
    for i in images(d) {
        uses.entry(i.path.as_str()).or_insert((i.name.as_str(), 0)).1 += 1;
    }
    let rows: Vec<Value> = paths(d)
        .iter()
        .map(|path| {
            let (name, references) = uses.get(path.as_str()).copied().unwrap_or_default();
            let mut row = describe(d, path, host.as_deref());
            row["name"] = json!(name);
            row["references"] = json!(references);
            row
        })
        .collect();
    Ok(json!({ "images": rows }))
}

/// The state of image file `path` of drawing `d` (saved at `host`): where it is and whether its
/// pixels are loaded.
fn describe(d: &Drawing, path: &str, host: Option<&str>) -> Value {
    let loaded = d.rasters.get(path);
    let found_at = super::blocks::xref::find_file(path, host).map(|f| f.to_string_lossy().into_owned());
    let status = match (loaded, &found_at) {
        (Some(_), _) => "Loaded",
        (None, None) => "Not Found",
        // The file is there but could not be read as an image.
        (None, Some(_)) => "Not loaded",
    };
    json!({ "path": path, "foundAt": found_at, "status": status, "pixels": loaded.map(|r| json!([r.width(), r.height()])) })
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
        let results = decode_files(&paths, None, 0);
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
        let results = decode_files(&["a.png"], None, MAX_LOADED_BYTES + 1);
        let reason = results.into_iter().next().and_then(std::result::Result::err).unwrap_or_default();
        assert!(reason.contains("more than"), "{reason}");
        let results = decode_files(&["a.png"], None, 0);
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
    // Bind the fields first: a temporary `Value` would be dropped before the loop below.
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
        return Err(bad(LOCK_ID, format!("no image {} in block \"{}\"", h.hex(), name)));
    }
    image_lock::image_entry(d, h).map(|(store, _)| (store, h)).ok_or_else(|| bad(LOCK_ID, format!("no image with handle {}", h.hex())))
}

/// The image the selection names: a selected image, else the single image leaf of a selected
/// block reference (what its edge control reaches without selecting the definition by name).
fn selected_image(s: &Session) -> Result<(ImageStore, Handle)> {
    let d = s.doc()?;
    let mut found: Option<(ImageStore, Handle)> = None;
    let mut ambiguous = false;
    let mut incomplete = false;
    let mut note = |store: ImageStore, leaf: Handle| match &found {
        Some((_, h)) if *h != leaf => ambiguous = true,
        Some(_) => {}
        None => found = Some((store, leaf)),
    };
    for h in s.selection() {
        if let Some((store, _)) = image_lock::image_entry(d, h) {
            note(store, h);
            continue;
        }
        if let Some(e) = d.entity(h) {
            // Two leaves are enough to know the reference is ambiguous; do not walk or allocate
            // for the rest of a large definition. A scan a walk limit stopped is not evidence of
            // exactly one leaf.
            let scan = image_lock::leaf_images_bounded(d, e, 2, s.pick_view());
            incomplete |= !scan.complete;
            for (owner, leaf) in scan.leaves {
                if let Some(name) = owner {
                    note(ImageStore::Block(name), leaf);
                }
            }
        }
    }
    match found {
        Some(target) if !ambiguous && !incomplete => Ok(target),
        _ => Err(bad(LOCK_ID, "select one image edge, or a reference that shows one image")),
    }
}

fn lock_state(d: &Drawing, store: &ImageStore, h: Handle) -> Result<bool> {
    image_lock::entity_in(d, store, h)
        .filter(|e| matches!(e.kind, EntityKind::Image(_)))
        .map(|e| e.common.image_position_locked())
        .ok_or_else(|| bad(LOCK_ID, format!("no image with handle {}", h.hex())))
}

/// Lock or unlock through copy-on-write; the caller's command records the one undo step. The
/// state is read first: `doc_mut` is copy-on-write, so taking it for a request that changes
/// nothing would clone the drawing and mark it dirty.
fn apply_lock(s: &mut Session, store: &ImageStore, h: Handle, locked: bool) -> Result<bool> {
    if let Some(r) = s.doc()?.refedit.as_ref() {
        // A picture of a linked drawing edited in place belongs to the source file. Saving the
        // edit writes it back there, so a lock set here would be written into a drawing this one
        // does not own: every lock change is refused for the whole edit, before it is made. The
        // working copies (including objects added to the working set) and the edited definition's
        // own objects are all part of that drawing.
        if r.xref.is_some() && (r.owns(h) || matches!(store, ImageStore::Block(_))) {
            return Err(bad(LOCK_ID, "This picture comes from a linked drawing. Change its lock in the source drawing."));
        }
        // REFEDIT restricts edits to its working set. The lock is an edit of the image entity, so
        // it follows the same rule: a nested image's definition is never part of the working set,
        // and a ghost copy is not editable there either. A layer lock is not consulted: it still
        // stops the image moving, and the position lock changes no geometry.
        if matches!(store, ImageStore::Block(_)) || !r.is_working(h) {
            return Err(bad(LOCK_ID, "Only the working set can be edited during REFEDIT (REFSET adds objects, REFCLOSE ends the edit)."));
        }
    }
    if lock_state(s.doc()?, store, h)? == locked {
        return Ok(false);
    }
    // A picture inside a linked drawing is owned by the source file: reloading that file would
    // replace this entity and lose a local lock. Its definition is the xref itself, or a block
    // dependent on one (AutoCAD names those "XR|CHILD"). A bound xref is an ordinary block.
    if let ImageStore::Block(name) = store
        && let Some(b) = s.doc()?.block(name)
        && (b.xref_path.is_some() || b.name.contains('|'))
    {
        return Err(bad(LOCK_ID, "This picture comes from a linked drawing. Change its lock in the source drawing."));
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

/// IMAGEPOSITIONLOCK `{handle?, block?, locked?}`: report an image's position lock, or set it.
/// The lock belongs to the image entity, so a nested image is named by its handle and the block
/// definition that holds it, and every reference of that block shares the state. A report or a
/// request that changes nothing returns the same drawing, so it records no undo step; a change is
/// one undoable action.
fn run_imagepositionlock(s: &mut Session, p: &Value) -> Result<Value> {
    let block = str_param(p, "block").map(str::trim).filter(|b| !b.is_empty()).map(str::to_string);
    // An explicit `handle` names the image; only a missing one falls back to the selection. A
    // handle that is present but malformed, null or the wrong type is an error before any
    // fallback or history change: silently using the selected image instead could unlock it.
    let (store, h) = match p.get("handle") {
        Some(v) => {
            let h = super::curves::handle_value(v).ok_or_else(|| bad(LOCK_ID, "`handle` must be a hex handle or a handle number"))?;
            let d = s.doc()?;
            if let Some(name) = block.as_deref()
                && s.state()?.block_editor().is_some_and(|active| match (d.block(name), d.block(active)) {
                    (Some(requested), Some(edited)) => Arc::ptr_eq(requested, edited),
                    (None, None) => active.eq_ignore_ascii_case(name),
                    _ => false,
                })
            {
                (ImageStore::Model, h)
            } else {
                resolve_image(d, h, block.as_deref())?
            }
        }
        None => selected_image(s)?,
    };
    let current = lock_state(s.doc()?, &store, h)?;
    let mut out = with_store(json!({ "handle": h.hex(), "locked": current, "changed": false }), &store);
    // No `locked` asks for the state; an explicit `null` is a value, and the setter refuses it.
    let Some(locked) = p.get("locked") else {
        out["message"] = json!(if current { "Image position is locked." } else { "Image position is not locked." });
        return Ok(out);
    };
    let want = locked.as_bool().ok_or_else(|| bad(LOCK_ID, "`locked` must be true or false"))?;
    let changed = apply_lock(s, &store, h, want)?;
    out["changed"] = json!(changed);
    out["locked"] = json!(want);
    out["message"] = json!(match (changed, want) {
        (true, true) => "Image position locked.",
        (true, false) => "Image position unlocked.",
        (false, true) => "Image position is already locked.",
        (false, false) => "Image position is already unlocked.",
    });
    Ok(out)
}

/// IMAGEPOSITIONLOCK at the command line: pick an image edge, then Lock/Unlock.
#[derive(Default)]
struct ImagePositionLockM {
    target: Option<(ImageStore, Handle)>,
    locked: bool,
}

impl Interactive for ImagePositionLockM {
    fn name(&self) -> &'static str {
        "IMAGEPOSITIONLOCK"
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        // A pickfirst selection names the image, as it does for the other image commands.
        if let Ok((store, h)) = selected_image(s)
            && let Some(locked) = s.doc().ok().and_then(|d| image_lock::entity_in(d, &store, h)).map(|e| e.common.image_position_locked())
        {
            self.locked = locked;
            self.target = Some((store, h));
        }
        Ok(Step::Continue)
    }
    fn prompt(&self, _s: &Session) -> Prompt {
        match &self.target {
            None => Prompt::new("Select image edge", Accept { select: true, ..Accept::TEXT }),
            // The default is the one action the edge control offers for the current state.
            Some(_) => {
                Prompt::new("Enter image lock option", Accept::TEXT).kw(&["Lock", "Unlock"]).default(if self.locked { "Unlock" } else { "Lock" })
            }
        }
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        match i {
            Input::Cancel => Ok(Step::Cancel),
            Input::Enter => {
                // The prompt shows the one action for the current state as its default; Enter
                // takes it. With no image target yet, Enter only ends the command.
                let Some((store, h)) = self.target.clone() else { return Ok(Step::Done) };
                apply_lock(s, &store, h, !self.locked)?;
                Ok(Step::Done)
            }
            Input::Pick(hs) => {
                let Some(h) = hs.first().copied() else { return Ok(Step::Continue) };
                let resolved: Option<(ImageStore, Handle)> = {
                    let d = s.doc()?;
                    if let Some((store, _)) = image_lock::image_entry(d, h) {
                        Some((store, h))
                    } else {
                        // The edge control's target may be the one image of the picked reference.
                        // Two leaves are enough to know it is ambiguous; an incomplete scan is not
                        // evidence of one either.
                        d.entity(h).and_then(|e| {
                            let scan = image_lock::leaf_images_bounded(d, e, 2, s.pick_view());
                            let mut leaves: Vec<(ImageStore, Handle)> =
                                scan.leaves.into_iter().filter_map(|(owner, leaf)| owner.map(|n| (ImageStore::Block(n), leaf))).collect();
                            if scan.complete && leaves.len() == 1 { leaves.pop() } else { None }
                        })
                    }
                };
                let Some((store, target)) = resolved else {
                    s.echo("Select an image edge.".to_string());
                    return Ok(Step::Continue);
                };
                self.locked = lock_state(s.doc()?, &store, target)?;
                self.target = Some((store, target));
                Ok(Step::Continue)
            }
            Input::Keyword(k) | Input::Text(k) => {
                let Some((store, h)) = self.target.clone() else { return Ok(Step::Continue) };
                let want = if k.trim().eq_ignore_ascii_case("lock") {
                    true
                } else if k.trim().eq_ignore_ascii_case("unlock") {
                    false
                } else {
                    s.echo("Enter Lock or Unlock.".to_string());
                    return Ok(Step::Continue);
                };
                apply_lock(s, &store, h, want)?;
                Ok(Step::Done)
            }
            _ => Ok(Step::Continue),
        }
    }
}
