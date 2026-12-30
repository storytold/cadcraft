//! What Quick Look shows of a drawing file: a small picture of it for a Finder thumbnail and a large
//! one, which can be zoomed into, for the Space-bar preview.

use std::path::Path;
use std::sync::Arc;

use cadcraft_color::Rgb;
use cadcraft_doc::{Drawing, EntityKind, Space};
use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{self, IoHooks};
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::raster::{self, RasterOptions, View};
use cadcraft_render::{DisplayList, Options};

/// The largest file drawn for a thumbnail: Finder asks for a whole folder's at once.
pub const THUMBNAIL_LIMIT: u64 = 20_000_000;
/// The largest file drawn for a preview, which is of the one file asked for.
pub const PREVIEW_LIMIT: u64 = 64_000_000;
/// The longer side of a preview in pixels, for text that can be read when it is zoomed.
const PREVIEW_SIDE: f64 = 4096.0;
/// The shorter side is at least this part of the longer one, so a single line still gets a picture.
const MIN_ASPECT: f64 = 0.1;
/// Objects are far off when they make a model this many times the size of where most of it is.
const FAR_OFF: f64 = 50.0;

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
    #[error("There is nothing to show here.")]
    Empty,
    #[error("{0}")]
    System(&'static str),
}

pub type Result<T> = std::result::Result<T, PictureError>;

/// Opaque RGBA pixels, row by row from the top.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// The colour around the drawing.
    pub background: [u8; 3],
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

/// `space` of `d` in its own shape, as large as fits `max` pixels: model space on the app's dark
/// canvas, which its colours are chosen for, a layout on white paper.
fn draw(d: &Drawing, space: &Space, max: (f64, f64)) -> Result<Picture> {
    let list = cadcraft_render::build(d, space, &Options { transparency: true, on_screen: true, ..Options::default() });
    if list.prims.is_empty() || list.bounds.is_empty() {
        return Err(PictureError::Empty);
    }
    let bounds = if space.is_paper() { list.bounds } else { main_bounds(&list) };
    let (w, h) = shape(&bounds);
    let scale = (max.0 / w).min(max.1 / h);
    let side = |v: f64| (v * scale).round().clamp(1.0, PREVIEW_SIDE) as u32;
    let view = View::fit(&bounds, side(w), side(h), 0.05);
    let mut look = RasterOptions::default();
    if space.is_paper() {
        look.background = Rgb(255, 255, 255);
    }
    // A large picture is shown smaller than it is, which would fade one-pixel lines.
    look.hairline = (scale / 2048.0).max(1.0) as f32;
    let pixels = raster::render(&list, &view, &look).ok_or(PictureError::Empty)?;
    let Rgb(r, g, b) = look.background;
    // The background is opaque, so premultiplied and straight alpha are the same.
    Ok(Picture { width: pixels.width(), height: pixels.height(), background: [r, g, b], rgba: pixels.take() })
}

/// The part of a model to show: all of it, or, when a few objects lie so far off that the rest would
/// be a speck, where the rest is.
fn main_bounds(list: &DisplayList) -> Bounds2 {
    let boxes: Vec<Bounds2> = list.prims.iter().map(|p| Bounds2::from_points(list.points(p).iter().copied())).filter(|b| !b.is_empty()).collect();
    // By their extents: large objects may share a centre with a small one, and are not far from it.
    let sorted = |of: fn(&Bounds2) -> f64| {
        let mut all: Vec<f64> = boxes.iter().map(of).collect();
        all.sort_by(f64::total_cmp);
        all
    };
    let end = boxes.len() / 10;
    let low = |of| sorted(of).get(end).copied();
    let high = |of| sorted(of).iter().rev().nth(end).copied();
    let (Some(x0), Some(y0), Some(x1), Some(y1)) = (low(|b| b.min.x), low(|b| b.min.y), high(|b| b.max.x), high(|b| b.max.y)) else {
        return list.bounds;
    };
    let most = Bounds2::new(Vec2::new(x0, y0), Vec2::new(x1, y1));
    let size = most.width().max(most.height());
    if list.bounds.width().max(list.bounds.height()) <= size * FAR_OFF {
        return list.bounds;
    }
    let near = most.expand(size);
    let main = boxes.iter().filter(|b| near.contains_box(b)).fold(Bounds2::EMPTY, |all, b| all.union(b));
    if main.width().max(main.height()) > 0.0 { main } else { list.bounds }
}

/// The size of `b`'s shape with its longer side 1.
fn shape(b: &Bounds2) -> (f64, f64) {
    let longer = b.width().max(b.height());
    if longer > 0.0 && longer.is_finite() { ((b.width() / longer).max(MIN_ASPECT), (b.height() / longer).max(MIN_ASPECT)) } else { (1.0, 1.0) }
}

/// The drawing at `path` for a Finder thumbnail, within `max` pixels.
pub fn thumbnail(path: &Path, max: (f64, f64)) -> Result<Picture> {
    let (d, space) = open(path, THUMBNAIL_LIMIT)?;
    draw(&d, &space, max)
}

/// A drawing opened for the Space-bar preview, which shows one of its spaces at a time.
pub struct Preview {
    drawing: Arc<Drawing>,
    /// Model space, then the layouts in the order of their tabs.
    spaces: Vec<Space>,
    /// The one of [`Preview::names`] shown first.
    pub first: usize,
}

impl Preview {
    pub fn open(path: &Path) -> Result<Preview> {
        let (drawing, shown) = open(path, PREVIEW_LIMIT)?;
        let mut layouts: Vec<_> = drawing.layouts.iter().collect();
        layouts.sort_by_key(|l| l.tab_order);
        let mut spaces = vec![Space::Model];
        for l in layouts {
            // A malformed file can repeat a name, which stands for the first layout that has it.
            if !spaces.iter().any(|s| s.layout() == Some(l.name.as_str())) {
                spaces.push(Space::Paper(l.name.clone()));
            }
        }
        let first = spaces.iter().position(|s| *s == shown).unwrap_or(0);
        Ok(Preview { drawing, spaces, first })
    }

    /// What the spaces are called, in the order of the app's tabs.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.spaces.iter().map(|s| s.layout().unwrap_or("Model"))
    }

    /// The space at `index` of [`Preview::names`], large enough to zoom into.
    pub fn draw(&self, index: usize) -> Result<Picture> {
        draw(&self.drawing, self.spaces.get(index).ok_or(PictureError::Empty)?, (PREVIEW_SIDE, PREVIEW_SIDE))
    }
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
        let preview = Preview::open(&file.0).unwrap();
        assert_ne!(preview.first, 0, "opens on the layout");
        let sheet = preview.draw(preview.first).unwrap();
        assert!(sheet.width.max(sheet.height) > 128, "the preview is larger than a thumbnail");
        assert!(matches!(preview.draw(0), Err(PictureError::Empty)), "the empty model can be chosen too");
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
        d.layouts.iter_mut().for_each(|l| l.entities = line(10.0, 10.0).model);
        d.header.set_i64("TILEMODE", 0);
        let host = TestFile::with("host.dxf", &d);
        assert!(open(&host.0, THUMBNAIL_LIMIT).unwrap().1.is_paper());
        let preview = Preview::open(&host.0).unwrap();
        assert_eq!(preview.names().next(), Some("Model"));
        assert_ne!(preview.first, 0);
        assert_ne!(preview.draw(0).unwrap().background, preview.draw(preview.first).unwrap().background, "canvas and paper");
    }

    #[test]
    fn a_far_off_object_does_not_shrink_the_rest_to_a_speck() {
        let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n");
        for i in 0..100 {
            let far = if i == 99 { 1e7 } else { f64::from(i) };
            dxf += &format!("0\nLINE\n8\n0\n10\n{far}\n20\n0\n11\n{far}\n21\n50\n");
        }
        let d = cadcraft_io::read_dxf((dxf + "0\nENDSEC\n0\nEOF\n").as_bytes()).unwrap();
        let list = cadcraft_render::build(&d, &Space::Model, &Options::default());
        assert!(list.bounds.width() > 1e6 && main_bounds(&list).width() < 1000.0);
        let near = cadcraft_render::build(&line(200.0, 100.0), &Space::Model, &Options::default());
        assert_eq!(main_bounds(&near), near.bounds, "all of an ordinary drawing is shown");
    }

    #[test]
    fn large_objects_around_a_small_one_are_not_far_off() {
        let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n0\nCIRCLE\n8\n0\n10\n0.5\n20\n0\n40\n0.1\n");
        for i in 0..10 {
            dxf += &format!("0\nCIRCLE\n8\n0\n10\n{}\n20\n0\n40\n100\n", i % 2);
        }
        let d = cadcraft_io::read_dxf((dxf + "0\nENDSEC\n0\nEOF\n").as_bytes()).unwrap();
        let list = cadcraft_render::build(&d, &Space::Model, &Options::default());
        assert_eq!(main_bounds(&list), list.bounds);
    }

    #[test]
    fn a_repeated_layout_name_is_listed_once() {
        let mut d = line(200.0, 100.0);
        let layout = d.layouts.first().unwrap().clone();
        for (name, order) in [("A", 1), ("A", 2), ("a", 3)] {
            d.layouts.push(cadcraft_doc::Layout { name: name.into(), tab_order: order, entities: line(10.0, 10.0).model, ..layout.clone() });
        }
        let file = TestFile::with("repeated.dxf", &d);
        let read = open(&file.0, PREVIEW_LIMIT).unwrap().0;
        assert_eq!(read.layouts.iter().filter(|l| l.name == "A").count(), 2, "the file repeats a name");
        let preview = Preview::open(&file.0).unwrap();
        assert_eq!(preview.names().filter(|n| *n == "A").count(), 1);
        assert!(preview.names().any(|n| n == "a"), "a name in another case is another layout");
    }

    #[test]
    fn a_drawing_with_nothing_in_it_is_an_error() {
        let mut d = line(1.0, 1.0);
        d.model = Default::default();
        let file = TestFile::with("empty.dxf", &d);
        assert!(matches!(thumbnail(&file.0, (64.0, 64.0)), Err(PictureError::Empty)));
        assert!(matches!(Preview::open(&file.0).unwrap().draw(0), Err(PictureError::Empty)));
    }

    #[test]
    fn a_file_too_large_for_a_thumbnail_can_still_be_previewed() {
        // A sparse file: only its size matters.
        let file = TestFile::new("large.dxf");
        let handle = std::fs::File::create(&file.0).unwrap();
        handle.set_len(THUMBNAIL_LIMIT + 1).unwrap();
        assert!(matches!(thumbnail(&file.0, (64.0, 64.0)), Err(PictureError::TooLarge(_))));
        assert!(!matches!(Preview::open(&file.0), Err(PictureError::TooLarge(_))));
        handle.set_len(PREVIEW_LIMIT + 1).unwrap();
        assert!(matches!(Preview::open(&file.0), Err(PictureError::TooLarge(_))));
    }
}
