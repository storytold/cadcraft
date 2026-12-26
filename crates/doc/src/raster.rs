//! Decoded raster image pixels (IMAGE entities). The drawing keeps them for the session only:
//! they are loaded from the image files after a drawing opens and are never written to a file.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

/// The pixels of a raster image: 8-bit RGBA, not premultiplied, rows from the top.
#[derive(Clone, PartialEq)]
pub struct Raster {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    opaque: bool,
    jpeg: Option<Box<[u8]>>,
}

impl Raster {
    /// `None` unless both sides are at least one pixel and `rgba` holds exactly four bytes per pixel.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Raster> {
        let pixels = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?;
        if pixels == 0 || rgba.len() != pixels.checked_mul(4)? {
            return None;
        }
        let opaque = rgba.as_chunks::<4>().0.iter().all(|[_, _, _, alpha]| *alpha == u8::MAX);
        Some(Raster { width, height, rgba, opaque, jpeg: None })
    }
    /// These pixels with the JPEG file they were decoded from, for output that can hold a JPEG as it is.
    /// The caller answers for the two showing the same picture.
    pub fn with_jpeg(mut self, jpeg: Vec<u8>) -> Raster {
        // Boxed, so that no more than the file itself stays in memory.
        self.jpeg = Some(jpeg.into_boxed_slice());
        self
    }
    /// These pixels alone.
    pub fn without_jpeg(mut self) -> Raster {
        self.jpeg = None;
        self
    }
    /// The JPEG file of exactly these pixels, when it was kept.
    pub fn jpeg(&self) -> Option<&[u8]> {
        self.jpeg.as_deref()
    }
    /// The bytes of the JPEG kept with the pixels, 0 without one.
    pub fn jpeg_bytes(&self) -> u64 {
        self.jpeg().map_or(0, |j| u64::try_from(j.len()).unwrap_or(u64::MAX))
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
    pub fn insert(&mut self, path: &str, raster: Arc<Raster>) {
        Arc::make_mut(&mut self.files).insert(path.to_string(), raster);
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
    /// The bytes of JPEG files held beside the pixels.
    pub fn jpeg_bytes(&self) -> u64 {
        self.files.values().map(|r| r.jpeg_bytes()).fold(0, u64::saturating_add)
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
