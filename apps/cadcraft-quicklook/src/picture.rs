//! What Quick Look shows of a drawing file: a small picture of it for a Finder thumbnail and a large
//! one, which can be zoomed into, for the Space-bar preview.

use std::path::Path;
use std::sync::Arc;

use cadcraft_color::Rgb;
use cadcraft_doc::{Drawing, EntityKind, Space};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{self, IoHooks};
use cadcraft_geom::Bounds2;
use cadcraft_render::Options;
use cadcraft_render::raster::{self, RasterOptions, View};
use tiny_skia::Pixmap;

/// The largest file drawn for a thumbnail: Finder asks for a whole folder's at once.
pub const THUMBNAIL_LIMIT: u64 = 20_000_000;
/// The largest file drawn for a preview, which is of the one file asked for.
pub const PREVIEW_LIMIT: u64 = 64_000_000;
/// The longer side of a preview in pixels, for text that can be read when it is zoomed.
const PREVIEW_SIDE: f64 = 4096.0;
/// The shorter side is at least this part of the longer one, so a single line still gets a picture.
const MIN_ASPECT: f64 = 0.1;

#[derive(Debug, thiserror::Error)]
pub enum PictureError {
    #[error("{0}")]
    Read(#[from] std::io::Error),
    #[error("{0}")]
    Drawing(String),
    #[error("{0}")]
    Open(#[from] cadcraft_engine::EngineError),
    #[error("This drawing is {} MB, too large to preview here. Open it in CADCraft.", .0 / 1_000_000)]
    TooLarge(u64),
    #[error("the drawing shows nothing")]
    Empty,
    #[error("{0}")]
    System(&'static str),
}

pub type Result<T> = std::result::Result<T, PictureError>;

/// Opaque RGBA pixels, row by row from the top.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The drawing at `path` as the app opens it, with its external references and images, and the
/// space it opens on: the one it was saved on, or the first layout with something on it when that
/// is an empty model. An error when its file is over `limit` bytes.
fn open(path: &Path, limit: u64) -> Result<(Arc<Drawing>, Space)> {
    let size = std::fs::metadata(path)?.len();
    if size > limit {
        return Err(PictureError::TooLarge(size));
    }
    file::set_io(IoHooks {
        read: |bytes, name| cadcraft_io::read(bytes, name).map_err(|e| e.to_string()),
        write: |_, _| Err("the preview only reads".into()),
        plot: None,
    });
    file::set_image_decoder(|bytes| cadcraft_io::raster::decode(bytes).map_err(|e| e.to_string()));
    let mut session = Session::new();
    file::finish_open(&mut session, file::read_file(path).map_err(PictureError::Drawing)?)?;
    let state = session.state()?;
    let space = if state.space == Space::Model { shown_space(&state.doc) } else { state.space.clone() };
    Ok((state.doc.clone(), space))
}

/// Model space, or the first layout with something on it when the model is empty.
fn shown_space(d: &Drawing) -> Space {
    if !d.model.is_empty() {
        return Space::Model;
    }
    d.layouts
        .iter()
        .filter(|l| l.entities.iter().any(|e| !matches!(e.kind, EntityKind::Viewport(_))))
        .min_by_key(|l| l.tab_order)
        .map_or(Space::Model, |l| Space::Paper(l.name.clone()))
}

/// The drawing at `path` in its own shape, as large as fits `max` pixels: model space on the app's
/// dark canvas, which its colours are chosen for, a layout on white paper.
fn draw(path: &Path, limit: u64, max: (f64, f64)) -> Result<Pixmap> {
    let (d, space) = open(path, limit)?;
    let list = cadcraft_render::build(&d, &space, &Options { transparency: true, on_screen: true, ..Options::default() });
    if list.prims.is_empty() || list.bounds.is_empty() {
        return Err(PictureError::Empty);
    }
    let (w, h) = shape(&list.bounds);
    let scale = (max.0 / w).min(max.1 / h);
    let side = |v: f64| (v * scale).round().clamp(1.0, PREVIEW_SIDE) as u32;
    let view = View::fit(&list.bounds, side(w), side(h), 0.05);
    let mut look = RasterOptions::default();
    if space.is_paper() {
        look.background = Rgb(255, 255, 255);
    }
    // A large picture is shown smaller than it is, which would fade one-pixel lines.
    look.hairline = (scale / 2048.0).max(1.0) as f32;
    raster::render(&list, &view, &look).ok_or(PictureError::Empty)
}

/// The size of `b`'s shape with its longer side 1.
fn shape(b: &Bounds2) -> (f64, f64) {
    let longer = b.width().max(b.height());
    if longer > 0.0 && longer.is_finite() { ((b.width() / longer).max(MIN_ASPECT), (b.height() / longer).max(MIN_ASPECT)) } else { (1.0, 1.0) }
}

/// The drawing at `path` for a Finder thumbnail, within `max` pixels.
pub fn thumbnail(path: &Path, max: (f64, f64)) -> Result<Picture> {
    let pixels = draw(path, THUMBNAIL_LIMIT, max)?;
    // The background is opaque, so premultiplied and straight alpha are the same.
    Ok(Picture { width: pixels.width(), height: pixels.height(), rgba: pixels.take() })
}

/// The drawing at `path` for the Space-bar preview: a PNG and its size in pixels.
pub fn preview(path: &Path) -> Result<(Vec<u8>, u32, u32)> {
    let pixels = draw(path, PREVIEW_LIMIT, (PREVIEW_SIDE, PREVIEW_SIDE))?;
    let png = raster::encode_png(&pixels).ok_or(PictureError::System("unable to encode the preview"))?;
    Ok((png, pixels.width(), pixels.height()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    /// A drawing file of the test's own, removed when it is dropped.
    struct TestFile(PathBuf);

    impl TestFile {
        fn new(name: &str) -> TestFile {
            TestFile(std::env::temp_dir().join(format!("cadcraft-quicklook-{}-{name}", std::process::id())))
        }
        fn with(name: &str, d: &Drawing) -> TestFile {
            let file = TestFile::new(name);
            std::fs::write(&file.0, cadcraft_io::write(d, &file.0).unwrap()).unwrap();
            file
        }
    }

    impl Drop for TestFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// One line from the origin to `(x, y)`.
    fn line(x: f64, y: f64) -> Drawing {
        let dxf = format!("0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n{x}\n21\n{y}\n0\nENDSEC\n0\nEOF\n");
        cadcraft_io::read_dxf(dxf.as_bytes()).unwrap()
    }

    fn inked(p: &Picture) -> bool {
        p.rgba.as_chunks::<4>().0.iter().any(|c| c != &p.rgba[..4])
    }

    #[test]
    fn dwg_and_dxf_thumbnails_show_the_drawing_in_its_own_shape() {
        cadcraft_io::dwg_worker::allow_in_process();
        for name in ["wide.dxf", "wide.dwg"] {
            let file = TestFile::with(name, &line(200.0, 100.0));
            let p = thumbnail(&file.0, (256.0, 256.0)).unwrap();
            assert!(p.width <= 256 && p.height <= 256 && p.width > p.height, "{name}: {} x {}", p.width, p.height);
            assert!(inked(&p), "{name} came out blank");
        }
    }

    #[test]
    fn a_drawing_with_an_empty_model_shows_its_layout() {
        let mut d = line(50.0, 50.0);
        d.layouts.last_mut().unwrap().entities = std::mem::take(&mut d.model);
        let file = TestFile::with("layout.dxf", &d);
        assert!(open(&file.0, THUMBNAIL_LIMIT).unwrap().1.is_paper());
        assert!(inked(&thumbnail(&file.0, (128.0, 128.0)).unwrap()));
        let (_, w, h) = preview(&file.0).unwrap();
        assert!(w.max(h) > 128, "the preview is larger than a thumbnail");
    }

    #[test]
    fn a_drawing_saved_on_a_layout_shows_it_with_its_references() {
        let part = TestFile::with("part.dxf", &line(200.0, 100.0));
        let mut session = Session::new();
        open(&part.0, THUMBNAIL_LIMIT).unwrap(); // installs the readers
        session.execute("new", &json!({})).unwrap();
        session.execute("xattach", &json!({ "path": part.0, "at": [0, 0] })).unwrap();
        let mut d = Drawing::clone(&session.state().unwrap().doc);
        let host = TestFile::with("host.dxf", &d);
        let (opened, space) = open(&host.0, THUMBNAIL_LIMIT).unwrap();
        assert_eq!(space, Space::Model);
        assert!(opened.blocks.values().any(|b| b.xref_status == cadcraft_doc::XrefStatus::Loaded && !b.entities.is_empty()));
        d.layouts.last_mut().unwrap().entities = line(10.0, 10.0).model;
        d.header.set_i64("TILEMODE", 0);
        let host = TestFile::with("host.dxf", &d);
        assert!(open(&host.0, THUMBNAIL_LIMIT).unwrap().1.is_paper());
    }

    #[test]
    fn a_drawing_with_nothing_in_it_is_an_error() {
        let mut d = line(1.0, 1.0);
        d.model = Default::default();
        let file = TestFile::with("empty.dxf", &d);
        assert!(matches!(thumbnail(&file.0, (64.0, 64.0)), Err(PictureError::Empty)));
        assert!(matches!(preview(&file.0), Err(PictureError::Empty)));
    }

    #[test]
    fn a_file_too_large_for_a_thumbnail_can_still_be_previewed() {
        // A sparse file: only its size matters.
        let file = TestFile::new("large.dxf");
        let handle = std::fs::File::create(&file.0).unwrap();
        handle.set_len(THUMBNAIL_LIMIT + 1).unwrap();
        assert!(matches!(thumbnail(&file.0, (64.0, 64.0)), Err(PictureError::TooLarge(_))));
        assert!(!matches!(preview(&file.0), Err(PictureError::TooLarge(_))));
        handle.set_len(PREVIEW_LIMIT + 1).unwrap();
        assert!(matches!(preview(&file.0), Err(PictureError::TooLarge(_))));
    }
}
