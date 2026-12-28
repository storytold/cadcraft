//! Decoded raster image pixels (IMAGE entities). The drawing keeps them for the session only:
//! they are loaded from the image files after a drawing opens and are never written to a file.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

/// The most bytes of pixels a drawing loads. JPEG files kept beside them get what the pixels leave of it
/// ([`Rasters::insert`]).
pub const MAX_RASTER_BYTES: u64 = 2 << 30;

/// The pixels of a raster image: 8-bit RGBA, not premultiplied, rows from the top.
pub struct Raster {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    opaque: bool,
    /// Let go of in place: the undo history and the screen hold this same image, and its pixels stay as they are.
    jpeg: Mutex<Option<Arc<[u8]>>>,
}

impl Clone for Raster {
    fn clone(&self) -> Raster {
        Raster { rgba: self.rgba.clone(), jpeg: Mutex::new(self.jpeg()), ..*self }
    }
}

/// Two images are equal when their pixels are.
impl PartialEq for Raster {
    fn eq(&self, other: &Raster) -> bool {
        (self.width, self.height) == (other.width, other.height) && self.rgba == other.rgba
    }
}

impl Raster {
    /// `None` unless both sides are at least one pixel and `rgba` holds exactly four bytes per pixel.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Raster> {
        let pixels = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?;
        if pixels == 0 || rgba.len() != pixels.checked_mul(4)? {
            return None;
        }
        let opaque = rgba.as_chunks::<4>().0.iter().all(|[_, _, _, alpha]| *alpha == u8::MAX);
        Some(Raster { width, height, rgba, opaque, jpeg: Mutex::new(None) })
    }
    /// These pixels with the JPEG file they were decoded from, for output that can hold a JPEG as it is.
    /// The caller answers for the two showing the same picture, and for the file holding nothing that must not go into
    /// that output, such as a photo's position.
    pub fn with_jpeg(mut self, jpeg: Vec<u8>) -> Raster {
        self.jpeg = Mutex::new(Some(jpeg.into()));
        self
    }
    /// The JPEG file of exactly these pixels, when it was kept.
    pub fn jpeg(&self) -> Option<Arc<[u8]>> {
        self.jpeg.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
    fn let_go_of_jpeg(&self) {
        *self.jpeg.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    /// Four bytes per pixel (red, green, blue, alpha), `width * height` pixels.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }
    /// No pixel is transparent.
    pub fn opaque(&self) -> bool {
        self.opaque
    }
    /// The pixel in column `x` of row `y` (from the top): red, green, blue, alpha.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let (x, y, width) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?, usize::try_from(self.width).ok()?);
        let pixels = self.rgba.as_chunks::<4>().0;
        pixels.get(y.checked_mul(width)?.checked_add(x)?).copied()
    }
}

impl std::fmt::Debug for Raster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Raster({}x{})", self.width, self.height)
    }
}

/// Identifies the picture of an OLE object among a drawing's rasters: a hash of the object's data after its corners,
/// and that data's length. It is a type of its own, never a file path, so a picture of an object and an image file
/// cannot be taken for one another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OleKey {
    pub(crate) hash: u64,
    pub(crate) length: usize,
}

/// The loaded pixels of a drawing's raster images, by image file path ([`crate::Image::path`]), and the pictures of
/// its OLE objects, by [`OleKey`].
/// Session data: two drawings are equal whatever images they have loaded, and copying a drawing
/// (undo) shares the pixels.
#[derive(Clone, Default)]
pub struct Rasters {
    files: Arc<BTreeMap<String, Arc<Raster>>>,
    ole: Arc<BTreeMap<OleKey, Arc<Raster>>>,
}

impl Rasters {
    /// Whether both hold the very same set of loaded images and OLE pictures (`==` is always true).
    pub fn same_as(&self, other: &Rasters) -> bool {
        Arc::ptr_eq(&self.files, &other.files) && Arc::ptr_eq(&self.ole, &other.ole)
    }
    pub fn get(&self, path: &str) -> Option<&Arc<Raster>> {
        self.files.get(path)
    }
    /// Every image given is held; JPEG files that no longer fit beside the pixels are let go.
    pub fn insert(&mut self, path: &str, raster: Arc<Raster>) {
        Arc::make_mut(&mut self.files).insert(path.to_string(), raster);
        self.keep_jpegs_within(MAX_RASTER_BYTES);
    }
    /// Let go of the JPEG files past what the pixels leave of `limit` bytes. They only make PDF output smaller.
    fn keep_jpegs_within(&self, limit: u64) {
        let mut room = limit.saturating_sub(self.bytes());
        for r in self.files.values().chain(self.ole.values()) {
            let Some(jpeg) = r.jpeg() else { continue };
            match room.checked_sub(u64::try_from(jpeg.len()).unwrap_or(u64::MAX)) {
                Some(left) => room = left,
                None => r.let_go_of_jpeg(),
            }
        }
    }
    pub fn remove(&mut self, path: &str) {
        if self.files.contains_key(path) {
            Arc::make_mut(&mut self.files).remove(path);
        }
    }
    /// Keep only the OLE pictures whose key `keep` accepts.
    pub fn retain_ole(&mut self, keep: impl Fn(OleKey) -> bool) {
        if self.ole.keys().any(|k| !keep(*k)) {
            Arc::make_mut(&mut self.ole).retain(|k, _| keep(*k));
        }
    }
    /// The picture of the OLE object with `key`.
    pub fn get_ole(&self, key: OleKey) -> Option<&Arc<Raster>> {
        self.ole.get(&key)
    }
    pub fn insert_ole(&mut self, key: OleKey, raster: Arc<Raster>) {
        Arc::make_mut(&mut self.ole).insert(key, raster);
        self.keep_jpegs_within(MAX_RASTER_BYTES);
    }
    /// Whether any OLE picture is loaded: without one, no object needs its key (a hash of the whole object) made.
    pub fn has_ole(&self) -> bool {
        !self.ole.is_empty()
    }
    /// The objects whose OLE pictures are loaded, by key, in order: an OLE frame with a picture is
    /// measured by its frame, one without by its proxy graphics.
    pub fn ole_keys(&self) -> impl Iterator<Item = OleKey> + '_ {
        self.ole.keys().copied()
    }
    pub fn len(&self) -> usize {
        self.files.len() + self.ole.len()
    }
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.ole.is_empty()
    }
    /// The bytes of pixels held, of files and of OLE pictures.
    pub fn bytes(&self) -> u64 {
        let size = |r: &Arc<Raster>| u64::try_from(r.rgba().len()).unwrap_or(u64::MAX);
        self.files.values().chain(self.ole.values()).map(size).fold(0, u64::saturating_add)
    }
    /// A reference to this very set of loaded images that doesn't keep their pixels alive
    /// ([`RastersRef::is`]).
    pub fn downgrade(&self) -> RastersRef {
        RastersRef { files: Arc::downgrade(&self.files), ole: Arc::downgrade(&self.ole) }
    }
}

/// A set of loaded images, by identity, without keeping it alive ([`Rasters::downgrade`]).
#[derive(Clone, Default)]
pub struct RastersRef {
    files: Weak<BTreeMap<String, Arc<Raster>>>,
    ole: Weak<BTreeMap<OleKey, Arc<Raster>>>,
}

impl RastersRef {
    /// Whether `r` holds this very set of loaded images and OLE pictures (not merely an equal one:
    /// `==` is always true for rasters). Loading or dropping one while a copy is kept makes a new
    /// set; each set's allocation outlives it while this reference does, so no other set can take
    /// its place.
    pub fn is(&self, r: &Rasters) -> bool {
        Weak::as_ptr(&self.files) == Arc::as_ptr(&r.files) && Weak::as_ptr(&self.ole) == Arc::as_ptr(&r.ole)
    }
}

impl PartialEq for Rasters {
    fn eq(&self, _: &Rasters) -> bool {
        true
    }
}

impl std::fmt::Debug for Rasters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Rasters({})", self.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpegs_give_way_to_pixels_and_no_image_is_dropped() {
        let image = |jpeg: usize| Arc::new(Raster::new(1, 1, vec![255; 4]).unwrap().with_jpeg(vec![0; jpeg]));
        let with_jpeg = |r: &Rasters| r.files.iter().filter(|(_, r)| r.jpeg().is_some()).map(|(p, _)| p.clone()).collect::<Vec<_>>();
        let mut r = Rasters::default();
        r.insert("a.jpg", image(60));
        r.insert("b.jpg", image(60));
        r.insert("c.jpg", image(40));
        r.keep_jpegs_within(12 + 100);
        assert_eq!(with_jpeg(&r), ["a.jpg", "c.jpg"]);
        // Pixels that come later take the room of files kept before, in an earlier state of the drawing (undo) too.
        let earlier = r.clone();
        let ole = OleKey { hash: 1, length: 1 };
        r.insert_ole(ole, Arc::new(Raster::new(5, 1, vec![0; 20]).unwrap().with_jpeg(vec![0; 50])));
        r.keep_jpegs_within(12 + 100);
        assert_eq!(with_jpeg(&r), ["a.jpg"]);
        assert_eq!(with_jpeg(&earlier), ["a.jpg"]);
        assert!(r.get_ole(ole).unwrap().jpeg().is_none(), "an OLE picture's file counts too");
        assert_eq!((r.len(), r.bytes()), (4, 32));
        assert!(Arc::ptr_eq(r.get("c.jpg").unwrap(), earlier.get("c.jpg").unwrap()), "the same image, as the screen knows it");
    }

    /// Ordinary IMAGE pixels are not OLE pictures: only an OLE picture makes the objects' keys worth making.
    #[test]
    fn only_an_ole_picture_counts_for_the_ole_gate() {
        let mut r = Rasters::default();
        let px = || Arc::new(Raster::new(1, 1, vec![0; 4]).unwrap());
        r.insert("a.png", px());
        assert!(!r.is_empty() && !r.has_ole(), "an image file alone: nothing to hash for");
        r.insert_ole(OleKey { hash: 1, length: 1 }, px());
        assert!(r.has_ole());
    }
}
