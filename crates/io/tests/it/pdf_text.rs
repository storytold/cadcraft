//! Real text in PDF plots (issue #560): text in TrueType fonts is written as text in an
//! embedded font subset (selectable and searchable through a ToUnicode map), placed with its
//! rotation, width factor and obliquing; fonts whose licence bits forbid embedding, the stroke
//! font and the `text: "geometry"` option keep filled outlines.
//!
//! The fonts are tiny synthetic TrueType files built by the shared test helper in
//! `crates/fonts/tests/support/sfnt.rs` (no font files in the repository).

use cadcraft_doc::{Common, Drawing, EntityKind, Space, Text, TextStyle, Viewport};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_io::plot;
use serde_json::json;

use crate::pdf_read;

use pdf_read::Doc;

// The synthetic TrueType file: the fonts layer's test-only helper, inlined rather than published
// or depended on.
#[path = "../../../fonts/tests/support/sfnt.rs"]
mod sfnt;

// ---------- a minimal TrueType font: .notdef, "A" (triangle), "B" (square) ----------

/// A TrueType font with glyphs .notdef (empty), A and B, and OS/2 `fsType`. `hmtx` holds
/// `metrics` of the three metrics `hhea` declares: fewer is a font the writer cannot subset.
fn test_font(fs_type: u16, metrics: usize) -> Vec<u8> {
    font_of(fs_type, metrics, &['A', 'B'])
}

/// [`test_font`] with a glyph for each of `chars` (BMP characters, ascending), alternately a
/// triangle and a square: one contour each.
fn font_of(fs_type: u16, metrics: usize, chars: &[char]) -> Vec<u8> {
    let shapes = [vec![(50, 0), (550, 0), (300, 700)], vec![(50, 0), (550, 0), (550, 700), (50, 700)]];
    let glyphs: Vec<sfnt::Glyph> = std::iter::once(sfnt::notdef()).chain((0..chars.len()).map(|i| sfnt::glyph(&[shapes[i % 2].clone()]))).collect();
    // One segment per character: chars[i] → glyph i + 1.
    let cmap: Vec<(u16, u16, i16)> = chars.iter().zip(1u16..).map(|(c, g)| (*c as u16, *c as u16, g.wrapping_sub(*c as u16) as i16)).collect();
    sfnt::bytes(&sfnt::Sfnt { glyphs: &glyphs, cmap: &cmap, advance: 600, lsb: 50, metrics, fs_type, ink_box: [0, 0, 600, 700], family: None })
}

/// The characters of the Thai test font: no, sara aa, sara am, mai tho and nikhahit.
const THAI: [char; 5] = ['\u{0E19}', '\u{0E32}', '\u{0E33}', '\u{0E49}', '\u{0E4D}'];

/// Register the test fonts once: an embeddable one, one with a restricted licence, one
/// the PDF writer accepts but can't subset (its `hmtx` is short), one with Thai letters
/// and one with an accented letter.
fn fonts() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        cadcraft_fonts::ttf::register("cadcraft-pdf-test.ttf", test_font(0, 3));
        cadcraft_fonts::ttf::register("cadcraft-pdf-restricted.ttf", test_font(0x0002, 3));
        cadcraft_fonts::ttf::register("cadcraft-pdf-short-hmtx.ttf", test_font(0, 1));
        cadcraft_fonts::ttf::register("cadcraft-pdf-thai.ttf", font_of(0, THAI.len() + 1, &THAI));
        cadcraft_fonts::ttf::register("cadcraft-pdf-accent.ttf", font_of(0, 4, &['A', '\u{C1}', '\u{0E19}']));
    });
}

// ---------- drawings and PDF reading ----------

fn style(d: &mut Drawing, name: &str, font: &str) {
    d.text_styles.push(TextStyle { name: name.into(), font: font.into(), ..TextStyle::default() });
}

fn text(d: &mut Drawing, space: &Space, style: &str, at: (f64, f64), value: &str, (rotation, width_factor, oblique): (f64, f64, f64)) {
    let t = Text {
        insert: Vec3::new(at.0, at.1, 0.0),
        align_pt: None,
        height: 10.0,
        value: value.into(),
        rotation,
        width_factor,
        oblique,
        style: style.into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    };
    d.add(space, Common::default(), EntityKind::Text(t)).unwrap();
}

fn drawing() -> Drawing {
    fonts();
    let mut d = Drawing::new_metric();
    style(&mut d, "Real", "cadcraft-pdf-test.ttf");
    style(&mut d, "Locked", "cadcraft-pdf-restricted.ttf");
    style(&mut d, "Short", "cadcraft-pdf-short-hmtx.ttf");
    style(&mut d, "Thai", "cadcraft-pdf-thai.ttf");
    style(&mut d, "Accent", "cadcraft-pdf-accent.ttf");
    d
}

/// The uncompressed PDF, read back.
fn pdf(d: &Drawing, space: &Space, extra: serde_json::Value) -> Doc {
    let mut o = json!({"compress": false});
    if let (Some(m), Some(e)) = (o.as_object_mut(), extra.as_object()) {
        m.extend(e.clone());
    }
    pdf_read::read(&plot(d, space, &o).unwrap())
}

/// The glyph matrices (`a b c d e f`: em axes and origin on the page) of the text, in order.
fn matrices(doc: &Doc) -> Vec<[f64; 6]> {
    pdf_read::text_matrices(doc.content())
}

/// The glyph codes shown, in order (two bytes each).
fn codes(doc: &Doc) -> Vec<u32> {
    pdf_read::shown(&doc.pages[0].content_bytes)
        .iter()
        .flat_map(|s| s.chunks(2).map(|c| u32::from(c[0]) << 8 | u32::from(*c.get(1).unwrap_or(&0))).collect::<Vec<_>>())
        .collect()
}

/// Filled paths drawn (glyph outlines are fills).
fn fills(doc: &Doc) -> usize {
    pdf_read::count(doc.content(), "f")
}

/// Embedded font files.
fn font_files(doc: &Doc) -> usize {
    doc.pages.iter().flat_map(|p| &p.fonts).filter(|f| f.font_file.is_some()).count()
}

#[test]
fn truetype_text_is_embedded_as_text() {
    let mut d = drawing();
    text(&mut d, &Space::Model, "Real", (0.0, 0.0), "ABBA", (0.0, 1.0, 0.0));
    let doc = pdf(&d, &Space::Model, json!({}));
    let page = &doc.pages[0];
    // A Type0 font over a CIDFontType2 subset with a ToUnicode map.
    assert_eq!(page.fonts.len(), 1);
    let f = &page.fonts[0];
    assert_eq!((f.subtype.as_str(), f.encoding.as_deref(), f.descendant.as_deref()), ("Type0", Some("Identity-H"), Some("CIDFontType2")));
    assert!(f.cid_to_gid.as_deref() == Some("Identity") && f.font_file.is_some() && f.to_unicode.is_some());
    let base = f.base_font.as_bytes();
    assert!(base.len() > 7 && base[6] == b'+' && base[..6].iter().all(u8::is_ascii_uppercase), "{}", f.base_font);
    // Four glyphs written as text: A B B A.
    let c = codes(&doc);
    assert_eq!(c.len(), 4, "{c:?}");
    assert!(c[0] == c[3] && c[1] == c[2] && c[0] != c[1], "{c:?}");
    let map = pdf_read::to_unicode_map(f.to_unicode.as_deref().unwrap());
    assert!(map.contains(&(c[0], "A".into())) && map.contains(&(c[1], "B".into())), "ToUnicode maps the glyphs to A and B: {map:?}");
    for code in [c[0], c[1]] {
        assert!(f.widths.contains(&(code, 600.0)), "width of {code}: {:?}", f.widths);
    }
    // Text objects are balanced, at font size 1.
    assert_eq!(pdf_read::count(&page.content, "BT"), pdf_read::count(&page.content, "ET"));
    assert!(pdf_read::ops(&page.content).iter().filter(|o| o.op == "Tf").all(|o| o.nums == [1.0]));
    // No filled outlines left for them.
    assert_eq!(fills(&doc), 0, "glyph outlines are not drawn: {}", page.content);
    // The glyphs advance along the baseline by 600/1000 em, scaled like the outline would be.
    let m = matrices(&doc);
    assert!(m.iter().all(|m| m[1].abs() < 1e-3 && m[2].abs() < 1e-3 && (m[0] - m[3]).abs() < 1e-3 && m[0] > 0.0), "{m:?}");
    let step = m[1][4] - m[0][4];
    assert!((step - 0.6 * m[0][0]).abs() < 0.01, "advance {step} for em {}", m[0][0]);
    assert!(m.windows(2).all(|w| (w[0][5] - w[1][5]).abs() < 1e-3), "one baseline");
}

#[test]
fn the_subset_is_a_valid_truetype_font() {
    let mut d = drawing();
    text(&mut d, &Space::Model, "Real", (0.0, 0.0), "A", (0.0, 1.0, 0.0));
    let doc = pdf(&d, &Space::Model, json!({}));
    let file = doc.pages[0].fonts[0].font_file.clone().expect("an embedded font file");
    let face = cadcraft_fonts::ttf::Face::new(std::sync::Arc::new(file.clone()), 0).expect("the subset parses");
    assert_eq!(cadcraft_fonts::subset::embedding(&face), cadcraft_fonts::subset::Embedding::Allowed);
    // Glyph A kept, B (unused) left out: the subset is smaller than the font.
    assert!(file.len() < test_font(0, 3).len());
}

#[test]
fn rotation_width_factor_and_obliquing_go_into_the_text_matrix() {
    let mut d = drawing();
    let quarter = std::f64::consts::FRAC_PI_2;
    text(&mut d, &Space::Model, "Real", (0.0, 0.0), "A", (quarter, 1.0, 0.0));
    text(&mut d, &Space::Model, "Real", (0.0, 50.0), "A", (0.0, 2.0, 0.0));
    text(&mut d, &Space::Model, "Real", (0.0, 100.0), "A", (0.0, 1.0, 15f64.to_radians()));
    let m = matrices(&pdf(&d, &Space::Model, json!({})));
    assert_eq!(m.len(), 3, "{m:?}");
    // Rotated a quarter turn: the baseline points up, "up" points left.
    let [a, b, c, dd, _, _] = m[0];
    assert!(a.abs() < 1e-3 && b > 0.0 && c < 0.0 && dd.abs() < 1e-3, "{:?}", m[0]);
    // Width factor 2: twice as wide as high.
    assert!((m[1][0] - 2.0 * m[1][3]).abs() < 1e-2 && m[1][1].abs() < 1e-3, "{:?}", m[1]);
    // Oblique 15°: the up axis leans right by tan 15°.
    assert!((m[2][2] - m[2][3] * 15f64.to_radians().tan()).abs() < 1e-2, "{:?}", m[2]);
    // The em is sized so the cap height (here 700/1000 em) is the text height: 10 / 0.7.
    let em_pt = m[1][3];
    let em_mm = em_pt * 25.4 / 72.0;
    assert!(em_mm > 0.0);
}

/// #3401: a window plotted with the twist of the view it was picked in turns the text with the
/// drawing: text running along the turned X axis plots level; without the twist it does not.
#[test]
fn a_turned_window_plot_turns_the_text_with_the_drawing() {
    let mut d = drawing();
    text(&mut d, &Space::Model, "Real", (0.0, 0.0), "A", (-30f64.to_radians(), 1.0, 0.0));
    let window = json!([[-50, -50], [50, 50]]);
    let turned = matrices(&pdf(&d, &Space::Model, json!({"window": window, "twist": 30})));
    let [a, b, ..] = turned[0];
    assert!(a > 0.0 && b.abs() < 1e-3 * a, "the baseline is level: {turned:?}");
    let plain = matrices(&pdf(&d, &Space::Model, json!({"window": window})));
    assert!(plain[0][1] < -0.1 * plain[0][0], "the baseline slopes down unturned: {plain:?}");
}

#[test]
fn a_font_the_writer_cannot_subset_plots_as_outlines() {
    let mut d = drawing();
    text(&mut d, &Space::Model, "Short", (0.0, 0.0), "AB", (0.0, 1.0, 0.0));
    let p = pdf(&d, &Space::Model, json!({}));
    assert!(font_files(&p) == 0 && pdf_read::count(p.content(), "BT") == 0 && fills(&p) > 0, "outlines: {}", p.content());
}

#[test]
fn fonts_that_forbid_embedding_and_the_geometry_option_draw_outlines() {
    let mut d = drawing();
    text(&mut d, &Space::Model, "Locked", (0.0, 0.0), "AB", (0.0, 1.0, 0.0));
    let p = pdf(&d, &Space::Model, json!({}));
    assert!(font_files(&p) == 0 && pdf_read::count(p.content(), "BT") == 0 && fills(&p) > 0, "restricted licence: outlines");
    let mut d = drawing();
    text(&mut d, &Space::Model, "Real", (0.0, 0.0), "AB", (0.0, 1.0, 0.0));
    let p = pdf(&d, &Space::Model, json!({"text": "geometry"}));
    assert!(font_files(&p) == 0 && pdf_read::count(p.content(), "BT") == 0 && fills(&p) > 0, "text as geometry");
    // The stroke font is always geometry.
    let mut d = drawing();
    text(&mut d, &Space::Model, "Standard", (0.0, 0.0), "AB", (0.0, 1.0, 0.0));
    let p = pdf(&d, &Space::Model, json!({}));
    assert!(pdf_read::count(p.content(), "BT") == 0 && pdf_read::count(p.content(), "S") > 0);
}

#[test]
fn text_seen_through_a_viewport_and_on_layers() {
    let mut d = drawing();
    let paper = Space::Paper("Layout1".into());
    // Model: one word well inside the viewport, one cut by its right edge.
    text(&mut d, &Space::Model, "Real", (0.0, 0.0), "AB", (0.0, 1.0, 0.0));
    text(&mut d, &Space::Model, "Real", (88.0, 0.0), "BA", (0.0, 1.0, 0.0));
    let vp = Viewport {
        center: Vec3::new(150.0, 100.0, 0.0),
        width: 100.0,
        height: 100.0,
        view_center: Vec2::new(50.0, 5.0),
        view_height: 100.0,
        id: 2,
        locked: false,
        frozen_layers: Vec::new(),
        layer_colors: Vec::new(),
        clip: None,
        on: true,
        ucs: None,
        ucs_per_viewport: false,
        from_below: false,
        extra: Vec::new(),
        twist: 0.0,
    };
    d.add(&paper, Common::default(), EntityKind::Viewport(vp)).unwrap();
    text(&mut d, &paper, "Real", (20.0, 20.0), "B", (0.0, 1.0, 0.0));
    let p = pdf(&d, &paper, json!({}));
    // "AB" inside, the paper-space "B", and the glyph of "BA" left of the edge: real text. The
    // glyph the edge cuts stays a (clipped) outline.
    assert_eq!(pdf_read::count(p.content(), "Tj"), 4, "{}", p.content());
    assert!(fills(&p) > 0, "the cut glyph is an outline");
    // Text seen through the viewport sits in its layer's marked content.
    let ops = pdf_read::ops(p.content());
    let first_bt = ops.iter().position(|o| o.op == "BT").unwrap();
    let layer0 = p.pages[0].properties.iter().find(|(_, g)| g == "0").map(|(k, _)| k.clone()).unwrap();
    assert!(ops[..first_bt].iter().any(|o| o.op == "BDC" && o.names.get(1) == Some(&layer0)));
}

#[test]
fn text_sits_in_its_layers_marked_content() {
    let mut d = drawing();
    text(&mut d, &Space::Model, "Real", (0.0, 0.0), "AB", (0.0, 1.0, 0.0));
    let p = pdf(&d, &Space::Model, json!({}));
    let ops = pdf_read::ops(p.content());
    let first_bt = ops.iter().position(|o| o.op == "BT").unwrap();
    let layer0 = p.pages[0].properties.iter().find(|(_, g)| g == "0").map(|(k, _)| k.clone()).unwrap();
    assert!(ops[..first_bt].iter().any(|o| o.op == "BDC" && o.names.get(1) == Some(&layer0)));
}

#[test]
fn hostile_text_never_panics() {
    let mut d = drawing();
    for (v, h, r) in
        [("A".repeat(5000), 10.0, 0.0), ("AB".into(), 1e300, 0.0), ("AB".into(), 1e-300, 1e300), ("\u{0}A\u{FFFF}B".into(), 5.0, f64::NAN)]
    {
        let t = Text {
            insert: Vec3::new(0.0, 0.0, 0.0),
            align_pt: None,
            height: h,
            value: v,
            rotation: r,
            width_factor: 1.0,
            oblique: 0.0,
            style: "Real".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        };
        d.add(&Space::Model, Common::default(), EntityKind::Text(t)).unwrap();
    }
    pdf(&d, &Space::Model, json!({}));
    pdf(&d, &Space::Model, json!({"compress": true}));
}

#[test]
fn pdf_culls_text_outside_plot_window() {
    // Why: embedded glyphs completely outside `clip_pt` add redundant font/text operators and bloat PDFs.
    let mut d = drawing();
    text(&mut d, &Space::Model, "Real", (5.0, 5.0), "AB", (0.0, 1.0, 0.0));
    text(&mut d, &Space::Model, "Real", (200.0, 200.0), "AB", (0.0, 1.0, 0.0));
    let p = pdf(&d, &Space::Model, json!({ "window": [[0.0, 0.0], [30.0, 30.0]] }));
    assert_eq!(
        pdf_read::count(p.content(), "Tj"),
        2,
        "only in-window AB (2 glyphs) should be emitted, out-of-window AB must be culled: {}",
        p.content()
    );
}

#[test]
fn pdf_keeps_glyph_when_origin_outside_but_bounds_intersect_clip() {
    // Why: culling on `g.origin` alone would drop wide or rotated glyphs whose ink reaches inside `clip_pt`.
    let mut d = drawing();
    // 'A' origin at x = -15 is outside [0, 30], but width_factor = 3.0 extends its outline into [0, 30].
    text(&mut d, &Space::Model, "Real", (-15.0, 5.0), "A", (0.0, 3.0, 0.0));
    text(&mut d, &Space::Model, "Real", (-100.0, 5.0), "B", (0.0, 1.0, 0.0));
    let p = pdf(&d, &Space::Model, json!({ "window": [[0.0, 0.0], [30.0, 30.0]] }));
    assert_eq!(pdf_read::count(p.content(), "Tj"), 1, "clipped-in A must be retained and far-outside B must be culled: {}", p.content());
}

#[test]
fn pdf_culls_text_in_paper_margin_outside_aspect_mismatched_window() {
    // Why: when a plot window's aspect ratio differs from the paper's printable area, both the
    // page clip rectangle (`W n`) and embedded text culling must use `printable ∩ window` so
    // margin strokes and margin text are clipped identically.
    let mut d = drawing();
    text(&mut d, &Space::Model, "Real", (10.0, 10.0), "A", (0.0, 1.0, 0.0));
    text(&mut d, &Space::Model, "Real", (120.0, 10.0), "B", (0.0, 1.0, 0.0));
    let p = pdf(&d, &Space::Model, json!({ "width": 200.0, "height": 100.0, "landscape": false, "window": [[0.0, 0.0], [100.0, 100.0]] }));
    assert_eq!(pdf_read::count(p.content(), "Tj"), 1, "only in-window A must be emitted; paper-margin B must be culled: {}", p.content());
    let clip = pdf_read::clip_rect(p.content()).expect("page clip rect");
    assert!(((clip[2] - clip[0]) - (clip[3] - clip[1])).abs() < 1e-2, "vector clip path must also match the square 100x100 window: {clip:?}");
}

#[test]
fn pdf_plots_raster_image_xobject() {
    let mut d = drawing();
    let rgba = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
    d.rasters.insert("test.png", std::sync::Arc::new(cadcraft_doc::Raster::new(2, 2, rgba.to_vec()).unwrap()));
    let img = cadcraft_doc::Image {
        insert: Vec3::new(0.0, 0.0, 0.0),
        u: Vec3::new(10.0, 0.0, 0.0),
        v: Vec3::new(0.0, 5.0, 0.0),
        size: cadcraft_geom::Vec2::new(2.0, 2.0),
        path: "test.png".into(),
        name: "test".into(),
        clip: Vec::new(),
        clipping: false,
        display: 1,
        brightness: 50,
        contrast: 50,
        fade: 0,
        pixel_size: cadcraft_geom::Vec2::ZERO,
        resolution_units: 0,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Image(img)).unwrap();
    let bytes = plot(&d, &Space::Model, &json!({"compress": false})).unwrap();
    let p = pdf_read::read(&bytes);
    assert!(pdf_read::count(p.content(), "Do") >= 1, "page stream must invoke Image XObject with Do: {}", p.content());
}

/// A photo's own JPEG data goes into the PDF: its pixels stored again without loss are several times larger.
/// With its brightness or contrast adjusted, the pixels are plotted: the JPEG holds them as they were.
#[test]
fn pdf_holds_an_attached_jpeg_as_it_is() {
    use craft_pdf::syntax::object::{Dict, Stream};
    let mut jpeg = std::io::Cursor::new(Vec::new());
    let rgb: Vec<u8> = (0..64u32 * 48 * 3).map(|i| u8::try_from(i.wrapping_mul(2_654_435_761) >> 24).unwrap()).collect();
    image::write_buffer_with_format(&mut jpeg, &rgb, 64, 48, image::ExtendedColorType::Rgb8, image::ImageFormat::Jpeg).unwrap();
    let raster = cadcraft_io::raster::decode(&jpeg.into_inner()).unwrap();
    let kept = raster.jpeg().unwrap().to_vec();
    let raster = std::sync::Arc::new(raster);
    for (brightness, contrast) in [(50, 50), (80, 50), (50, 80)] {
        let mut d = drawing();
        d.rasters.insert("site.jpg", raster.clone());
        let img = cadcraft_doc::Image {
            insert: Vec3::ZERO,
            u: Vec3::new(64.0, 0.0, 0.0),
            v: Vec3::new(0.0, 48.0, 0.0),
            size: cadcraft_geom::Vec2::new(64.0, 48.0),
            path: "site.jpg".into(),
            name: "site".into(),
            brightness,
            contrast,
            ..cadcraft_doc::Image::default()
        };
        d.add(&Space::Model, Common::default(), EntityKind::Image(img)).unwrap();
        let bytes = plot(&d, &Space::Model, &json!({})).unwrap();
        let pdf = craft_pdf::open_slice(&bytes, None).expect("valid PDF");
        let xobjs = pdf.pages()[0].raw().get::<Dict<'_>>(b"Resources").unwrap().get::<Dict<'_>>(b"XObject").unwrap();
        let image = xobjs.keys().find_map(|k| xobjs.get::<Stream<'_>>(k.as_ref())).unwrap();
        assert_eq!((image.dict().get::<i64>(b"Width"), image.dict().get::<i64>(b"Height")), (Some(64), Some(48)));
        let as_it_is = bytes.windows(kept.len()).any(|w| w == kept);
        assert_eq!(as_it_is, (brightness, contrast) == (50, 50), "brightness {brightness}, contrast {contrast}");
    }
}

#[test]
fn pdf_plots_crossed_frame_when_image_file_is_missing() {
    let mut d = drawing();
    let img = cadcraft_doc::Image {
        insert: Vec3::new(0.0, 0.0, 0.0),
        u: Vec3::new(10.0, 0.0, 0.0),
        v: Vec3::new(0.0, 5.0, 0.0),
        size: cadcraft_geom::Vec2::new(2.0, 2.0),
        path: "missing.png".into(),
        name: "missing".into(),
        clip: Vec::new(),
        clipping: false,
        display: 1,
        brightness: 50,
        contrast: 50,
        fade: 0,
        pixel_size: cadcraft_geom::Vec2::ZERO,
        resolution_units: 0,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Image(img)).unwrap();
    let bytes = plot(&d, &Space::Model, &json!({"compress": false})).unwrap();
    let p = pdf_read::read(&bytes);
    assert_eq!(pdf_read::count(p.content(), "Do"), 0, "missing image must not emit Do: {}", p.content());
    assert!(pdf_read::count(p.content(), "S") >= 1, "missing image must draw crossed placeholder strokes: {}", p.content());
}

#[test]
fn pdf_keeps_distinct_xobjects_for_2x1_and_1x2_transparent_rasters() {
    use craft_pdf::syntax::object::{Dict, Stream};
    let mut d = drawing();
    // Same RGBA bytes, different dimensions (2x1 vs 1x2) with alpha < 255.
    let rgba = vec![255, 0, 0, 128, 0, 0, 255, 128];
    d.rasters.insert("r2x1.png", std::sync::Arc::new(cadcraft_doc::Raster::new(2, 1, rgba.clone()).unwrap()));
    d.rasters.insert("r1x2.png", std::sync::Arc::new(cadcraft_doc::Raster::new(1, 2, rgba).unwrap()));
    let make_img = |path: &str, x: f64| cadcraft_doc::Image {
        insert: Vec3::new(x, 0.0, 0.0),
        u: Vec3::new(10.0, 0.0, 0.0),
        v: Vec3::new(0.0, 10.0, 0.0),
        size: cadcraft_geom::Vec2::new(1.0, 1.0),
        path: path.into(),
        name: path.into(),
        clip: Vec::new(),
        clipping: false,
        display: 1,
        brightness: 50,
        contrast: 50,
        fade: 0,
        pixel_size: cadcraft_geom::Vec2::ZERO,
        resolution_units: 0,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Image(make_img("r2x1.png", 0.0))).unwrap();
    d.add(&Space::Model, Common::default(), EntityKind::Image(make_img("r1x2.png", 20.0))).unwrap();
    let bytes = plot(&d, &Space::Model, &json!({"compress": false})).unwrap();
    let pdf = craft_pdf::open_slice(&bytes, None).expect("valid PDF");
    let xobjs = pdf.pages()[0].raw().get::<Dict<'_>>(b"Resources").unwrap().get::<Dict<'_>>(b"XObject").unwrap();
    let mut dims: Vec<(i64, i64)> = xobjs
        .keys()
        .filter_map(|k| {
            let st = xobjs.get::<Stream<'_>>(k.as_ref())?;
            Some((st.dict().get::<i64>(b"Width")?, st.dict().get::<i64>(b"Height")?))
        })
        .collect();
    dims.sort_unstable();
    assert_eq!(dims, vec![(1, 2), (2, 1)], "2x1 and 1x2 transparent rasters must not collide");
}

/// Images of one file at different brightness and contrast are each plotted as adjusted, and
/// those set alike still share one stored picture.
#[test]
fn pdf_plots_each_image_with_its_own_brightness_and_contrast() {
    use craft_pdf::syntax::object::{Dict, Stream};
    let mut d = drawing();
    d.rasters.insert("test.png", std::sync::Arc::new(cadcraft_doc::Raster::new(1, 1, vec![100, 100, 100, 255]).unwrap()));
    for (n, (brightness, contrast)) in [(50, 50), (80, 50), (80, 50), (50, 90)].into_iter().enumerate() {
        let img = cadcraft_doc::Image {
            insert: Vec3::new(20.0 * n as f64, 0.0, 0.0),
            u: Vec3::new(10.0, 0.0, 0.0),
            v: Vec3::new(0.0, 10.0, 0.0),
            size: cadcraft_geom::Vec2::new(1.0, 1.0),
            path: "test.png".into(),
            name: "test".into(),
            brightness,
            contrast,
            ..cadcraft_doc::Image::default()
        };
        d.add(&Space::Model, Common::default(), EntityKind::Image(img)).unwrap();
    }
    let bytes = plot(&d, &Space::Model, &json!({"compress": false})).unwrap();
    let pdf = craft_pdf::open_slice(&bytes, None).expect("valid PDF");
    let xobjs = pdf.pages()[0].raw().get::<Dict<'_>>(b"Resources").unwrap().get::<Dict<'_>>(b"XObject").unwrap();
    let pictures = xobjs.keys().filter(|k| xobjs.get::<Stream<'_>>(k.as_ref()).is_some_and(|st| st.dict().get::<i64>(b"Width").is_some())).count();
    assert_eq!(pictures, 3, "as attached, brighter (shared by two) and more contrast");
}

/// The text layer reads as typed (issue #2899): the shaper splits sara am into nikhahit and
/// sara aa and draws the nikhahit before the tone mark, so in น้ำ the sara aa carries ำ, after
/// the tone mark, and the nikhahit is drawn as an outline. Every glyph is still drawn.
#[test]
fn thai_text_reads_in_typed_order() {
    let mut d = drawing();
    text(&mut d, &Space::Model, "Thai", (0.0, 0.0), "น้ำ", (0.0, 1.0, 0.0));
    let doc = pdf(&d, &Space::Model, json!({}));
    let f = &doc.pages[0].fonts[0];
    let map = pdf_read::to_unicode_map(f.to_unicode.as_deref().unwrap());
    let read: String = codes(&doc).iter().map(|c| map.iter().find(|(k, _)| k == c).map_or("?", |(_, s)| s.as_str())).collect();
    assert_eq!(read, "น้ำ", "{map:?}");
    assert_eq!(pdf_read::count(doc.content(), "Tj") + fills(&doc), 4, "no, nikhahit, mai tho and sara aa: {}", doc.content());
}

/// The text the page reads as, glyph by glyph in content order: a glyph's `/ActualText` when it
/// has one, else its code through the font's `ToUnicode` map.
fn read_text(doc: &Doc) -> String {
    let map = pdf_read::to_unicode_map(doc.pages[0].fonts[0].to_unicode.as_deref().unwrap());
    let mut out = String::new();
    for text in doc.content().split("BT").skip(1) {
        if let Some((_, rest)) = text.split_once("/ActualText<") {
            let hex = rest.split('>').next().unwrap();
            let units: Vec<u16> = hex.as_bytes().chunks(4).map(|u| u16::from_str_radix(std::str::from_utf8(u).unwrap(), 16).unwrap()).collect();
            out.extend(char::decode_utf16(units.into_iter().skip_while(|u| *u == 0xFEFF)).map(Result::unwrap));
            continue;
        }
        for s in pdf_read::shown(text.as_bytes()) {
            for c in s.chunks(2).map(|c| u32::from(c[0]) << 8 | u32::from(c[1])) {
                out.push_str(map.iter().find(|(k, _)| *k == c).map_or("?", |(_, s)| s.as_str()));
            }
        }
    }
    out
}

/// One glyph shows sara am in น้ำ and sara aa in นา: whichever comes second gets its own
/// `/ActualText`, so both read right whichever comes first.
#[test]
fn a_glyph_shared_by_two_characters_reads_right_in_both() {
    for words in [["นา", "น้ำ"], ["น้ำ", "นา"]] {
        let mut d = drawing();
        text(&mut d, &Space::Model, "Thai", (0.0, 50.0), words[0], (0.0, 1.0, 0.0));
        text(&mut d, &Space::Model, "Thai", (0.0, 0.0), words[1], (0.0, 1.0, 0.0));
        let doc = pdf(&d, &Space::Model, json!({}));
        assert_eq!(read_text(&doc), words.concat(), "{}", doc.content());
    }
}

/// A letter and its mark drawn as one glyph read as both: the glyph shows the whole pair, on the
/// sheet and through a viewport, and a plain letter beside it still reads as itself.
#[test]
fn a_glyph_that_joins_characters_reads_as_all_of_them() {
    // The Thai letter has the line shaped, which joins A and the acute accent as the font's Á.
    let typed = "\u{0E19}A\u{301}A";
    let mut d = drawing();
    text(&mut d, &Space::Model, "Accent", (0.0, 0.0), typed, (0.0, 1.0, 0.0));
    let doc = pdf(&d, &Space::Model, json!({}));
    assert_eq!(codes(&doc).len(), 3, "the letter and its mark are one glyph: {}", doc.content());
    assert_eq!(read_text(&doc), typed);
    let vp = Viewport {
        center: Vec3::new(50.0, 50.0, 0.0),
        width: 100.0,
        height: 100.0,
        view_center: Vec2::new(10.0, 5.0),
        view_height: 100.0,
        id: 2,
        ..Viewport::default()
    };
    let sheet = Space::Paper("Layout1".into());
    d.add(&sheet, Common::default(), EntityKind::Viewport(vp)).unwrap();
    assert_eq!(read_text(&pdf(&d, &sheet, json!({}))), typed);
}
