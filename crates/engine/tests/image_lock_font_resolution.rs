//! Process-wide font preferences need an isolated test binary. All font bytes below describe
//! original synthetic rectangles; no installed font, file asset or user configuration is used.

use std::sync::Arc;

use cadcraft_doc::{Attrib, Block, Common, Entity, EntityKind, Handle, Image, Insert, Line, Raster, Space, Text, TextStyle};
use cadcraft_engine::{Session, select};
use cadcraft_fonts::{shx, ttf};
use cadcraft_geom::{Bounds2, Vec2, Vec3};
use serde_json::json;

struct Preferences {
    alt: String,
    fallback: String,
}

impl Drop for Preferences {
    fn drop(&mut self) {
        ttf::set_font_alt(&self.alt);
        ttf::set_fallback_fonts(&self.fallback);
    }
}

/// A point on the drawn ink of `h` nearest `near`: a point pick hits it exactly, unlike a box
/// centre that a drawing with no lock does not hit.
fn ink_point(d: &cadcraft_doc::Drawing, h: Handle, near: Vec2) -> Vec2 {
    let list = cadcraft_render::build_entities_in_viewport(
        d,
        std::iter::once(d.entity(h).expect("the reference").as_ref()),
        &cadcraft_render::Options::default(),
        &[],
    );
    list.prims
        .iter()
        .flat_map(|p| {
            let pts = list.points(p);
            if pts.len() == 1 { vec![pts[0]] } else { pts.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect() }
        })
        .min_by(|a, b| a.dist(near).total_cmp(&b.dist(near)))
        .expect("the value draws ink")
}

/// A small original TrueType font: glyph 0 is empty, glyph 1 is a clockwise rectangle.
/// Its cmap maps only `character`. The cap height is 600 units in a 1000-unit em.
fn rectangle_font(width: i16, character: char) -> Vec<u8> {
    fn put16(v: &mut [u8], at: usize, n: u16) {
        v[at..at + 2].copy_from_slice(&n.to_be_bytes());
    }
    fn put32(v: &mut [u8], at: usize, n: u32) {
        v[at..at + 4].copy_from_slice(&n.to_be_bytes());
    }
    let mut head = vec![0; 54];
    put32(&mut head, 0, 0x0001_0000);
    put32(&mut head, 12, 0x5F0F_3CF5);
    put16(&mut head, 18, 1000);
    put16(&mut head, 40, width as u16);
    put16(&mut head, 42, 600);
    let mut hhea = vec![0; 36];
    put32(&mut hhea, 0, 0x0001_0000);
    put16(&mut hhea, 4, 600);
    put16(&mut hhea, 10, width as u16);
    put16(&mut hhea, 16, width as u16);
    put16(&mut hhea, 18, 1);
    put16(&mut hhea, 34, 2);
    let mut maxp = vec![0; 32];
    put32(&mut maxp, 0, 0x0001_0000);
    put16(&mut maxp, 4, 2);
    put16(&mut maxp, 6, 4);
    put16(&mut maxp, 8, 1);
    put16(&mut maxp, 14, 2);
    let mut hmtx = vec![0; 8];
    put16(&mut hmtx, 0, width as u16);
    put16(&mut hmtx, 4, width as u16);
    let mut glyph: Vec<u8> = [1i16, 0, 0, width, 600].into_iter().flat_map(i16::to_be_bytes).collect();
    glyph.extend(3u16.to_be_bytes()); // Last point of the one contour.
    glyph.extend(0u16.to_be_bytes()); // No bytecode instructions.
    glyph.extend([1; 4]); // Four on-curve points with signed 16-bit deltas.
    glyph.extend([0i16, 0, width, 0, 0, 600, 0, -600].into_iter().flat_map(i16::to_be_bytes));
    let mut loca = vec![0; 6];
    put16(&mut loca, 4, (glyph.len() / 2) as u16);
    let code = u16::try_from(u32::from(character)).unwrap();
    let cmap: Vec<u8> = [
        0u16,
        1,
        3,
        1,
        0,
        12, // One Windows Unicode subtable at byte 12.
        4,
        32,
        0,
        4,
        4,
        1,
        0, // Format 4, two segments.
        code,
        0xFFFF,
        0,
        code,
        0xFFFF,
        1u16.wrapping_sub(code),
        1,
        0,
        0,
    ]
    .into_iter()
    .flat_map(u16::to_be_bytes)
    .collect();
    let mut os2 = vec![0; 96];
    put16(&mut os2, 0, 2);
    put16(&mut os2, 4, 400);
    put16(&mut os2, 6, 5);
    put16(&mut os2, 68, 600);
    put16(&mut os2, 74, 600);
    put16(&mut os2, 86, 600);
    put16(&mut os2, 88, 600);
    let mut tables = vec![
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"maxp", maxp),
        (*b"hmtx", hmtx),
        (*b"loca", loca),
        (*b"glyf", glyph),
        (*b"cmap", cmap),
        (*b"OS/2", os2),
    ];
    tables.sort_by_key(|(tag, _)| *tag);
    let mut bytes = vec![0; 12 + 16 * tables.len()];
    put32(&mut bytes, 0, 0x0001_0000);
    put16(&mut bytes, 4, tables.len() as u16);
    put16(&mut bytes, 6, 128);
    put16(&mut bytes, 8, 3);
    for (i, (tag, table)) in tables.into_iter().enumerate() {
        let at = 12 + 16 * i;
        bytes[at..at + 4].copy_from_slice(&tag);
        let offset = bytes.len() as u32;
        put32(&mut bytes, at + 8, offset);
        put32(&mut bytes, at + 12, table.len() as u32);
        bytes.extend(table);
        while !bytes.len().is_multiple_of(4) {
            bytes.push(0);
        }
    }
    bytes
}

fn reference(font: &str, value: &str) -> (Session, Handle, Text) {
    let mut s = Session::new();
    let d = s.doc_mut().unwrap();
    let mut common = Common::default();
    common.set_image_position_locked(true);
    let mut block = Block::new("SAMPLE_FONT_RESOLUTION");
    block.entities.push(Entity {
        handle: Handle(0x700),
        common,
        kind: EntityKind::Image(Image {
            insert: Vec3::ZERO,
            u: Vec3::new(2.0, 0.0, 0.0),
            v: Vec3::new(0.0, 2.0, 0.0),
            size: Vec2::new(4.0, 2.0),
            path: "gen/font.png".into(),
            ..Image::default()
        }),
    });
    d.blocks.insert(block.name.clone(), Arc::new(block));
    d.rasters.insert("gen/font.png", Arc::new(Raster::new(2, 2, vec![255; 16]).unwrap()));
    d.header.set_i64("IMAGEFRAME", 0);
    d.text_styles.push(TextStyle { name: "SAMPLE_FONT_B".into(), font: font.into(), ..TextStyle::default() });
    let text = Text {
        insert: Vec3::new(1.0, 1.0, 0.0),
        align_pt: None,
        height: 1.0,
        style: "SAMPLE_FONT_B".into(),
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        halign: cadcraft_doc::HAlign::Left,
        valign: cadcraft_doc::VAlign::Baseline,
        backwards: false,
        upside_down: false,
    };
    let h = d
        .add(
            &Space::Model,
            Common::default(),
            EntityKind::Insert(Insert {
                block: "SAMPLE_FONT_RESOLUTION".into(),
                attribs: vec![Attrib {
                    tag: "VALUE".into(),
                    text: text.clone(),
                    invisible: false,
                    constant: false,
                    prompt: String::new(),
                    props: Default::default(),
                    multiline: None,
                    modes: Default::default(),
                }],
                ..Insert::default()
            }),
        )
        .unwrap();
    for i in 0..512 {
        let x = 1000.0 + f64::from(i);
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) })).unwrap();
    }
    (s, h, text)
}

#[test]
fn font_preferences_and_truetype_registration_refresh_warm_displayed_geometry() {
    let _restore = Preferences { alt: ttf::font_alt(), fallback: ttf::fallback_fonts() };
    let source = |width| format!("*0,4,original rectangle\n6,2,0,0\n*65,18,A\n1,8,{width},0,8,0,6,8,-{width},0,8,0,-6,2,8,{width},0,0\n");
    shx::register("original-narrow.shx", &shx::compile(&source(6)).unwrap()).unwrap();
    shx::register("original-wide.shx", &shx::compile(&source(60)).unwrap()).unwrap();
    ttf::register("original-narrow.ttf", rectangle_font(600, '\u{2603}'));
    ttf::register("original-wide.ttf", rectangle_font(6000, '\u{2603}'));
    assert!(ttf::find("original-narrow.ttf").unwrap().has_glyph('\u{2603}'), "the original TrueType cmap is usable");
    assert!(ttf::find("original-wide.ttf").unwrap().has_glyph('\u{2603}'));
    let mut outcomes = Vec::new();
    for variable in ["FONTALT", "FONTFALLBACK", "REGISTER"] {
        ttf::set_font_alt("");
        ttf::set_fallback_fonts("");
        let (font, value, narrow, wide) = match variable {
            "FONTALT" => ("original-missing.shx", "A", "original-narrow.shx", "original-wide.shx"),
            "FONTFALLBACK" => (cadcraft_fonts::BUILTIN_FONT, "\u{2603}", "original-narrow.ttf", "original-wide.ttf"),
            _ => {
                ttf::register("original-replaced.ttf", rectangle_font(600, 'A'));
                ("original-replaced.ttf", "A", "", "")
            }
        };
        let (mut s, h, text) = reference(font, value);
        if variable != "REGISTER" {
            s.execute("setvar", &json!({ "name": variable, "value": narrow })).unwrap();
            let unchanged = (ttf::generation(), shx::generation());
            s.execute("setvar", &json!({ "name": variable, "value": narrow })).unwrap();
            assert_eq!((ttf::generation(), shx::generation()), unchanged, "an unchanged preference keeps warm caches usable");
        }
        let d = s.doc().unwrap();
        let control = ink_point(d, h, Vec2::new(1.5, 1.5));
        let before_doc = s.state().unwrap().doc.clone();
        let before_styles = d.text_styles.clone();
        let before_width = cadcraft_render::place_text_entity(d, &text, value).1.width();
        assert!((0.9..1.1).contains(&before_width), "the narrow original glyph draws first: {variable} {before_width}");
        let point = Vec2::new(9.5, 1.0);
        assert_eq!(select::pick(d, &Space::Model, control, 0.001), Some(h));
        assert_eq!(select::pick(d, &Space::Model, point, 0.001), None, "warm the narrow displayed envelope");
        if variable == "FONTALT" {
            let unchanged = (ttf::generation(), shx::generation());
            assert!(shx::register(narrow, b"invalid font").is_err(), "a failed registration keeps the existing face");
            assert_eq!((ttf::generation(), shx::generation()), unchanged);
            assert_eq!(cadcraft_render::place_text_entity(d, &text, value).1.width(), before_width);
            assert_eq!(select::pick(d, &Space::Model, control, 0.001), Some(h));
            assert_eq!(select::pick(d, &Space::Model, point, 0.001), None);
        }
        let before = (ttf::generation(), shx::generation());
        if variable == "REGISTER" {
            ttf::register(font, rectangle_font(6000, 'A'));
        } else {
            s.execute("setvar", &json!({ "name": variable, "value": wide })).unwrap();
        }
        let after = (ttf::generation(), shx::generation());
        let d = s.doc().unwrap();
        assert!(Arc::ptr_eq(&before_doc, &s.state().unwrap().doc));
        assert_eq!(d.text_styles, before_styles);
        let width = cadcraft_render::place_text_entity(d, &text, value).1.width();
        assert!((9.9..10.1).contains(&width), "the real font route changes displayed geometry: {variable} {width}");
        let shown = cadcraft_render::build(d, &Space::Model, &cadcraft_render::Options::default());
        assert!(
            shown.prims.iter().any(|p| shown.points(p).windows(2).any(|ps| cadcraft_geom::Line::new(ps[0], ps[1]).dist(point) < 1e-9)),
            "the actual renderer draws the newly wide glyph: {variable}"
        );
        let fresh = cadcraft_render::drawn_content_boxes_scan(d, d.entity(h).unwrap(), cadcraft_doc::AnnoView::Drawing, &[]);
        assert!(fresh.complete && fresh.boxes.iter().any(|b| b.contains(point)));
        let bx = Bounds2::new(point, point).expand(0.01);
        let actual = vec![
            select::pick(d, &Space::Model, point, 0.001).into_iter().collect::<Vec<_>>(),
            select::select_window(d, &Space::Model, bx, true),
            select::select_fence(
                d,
                &Space::Model,
                &[point + Vec2::new(-0.01, -0.01), point + Vec2::new(0.01, -0.01), point + Vec2::new(0.01, 0.01), point + Vec2::new(-0.01, 0.01)],
            ),
            select::select_polygon(d, &Space::Model, &bx.corners(), true),
        ];
        eprintln!("{variable}: generations {before:?}->{after:?}, width {before_width}->{width}, selections={actual:?}");
        outcomes.push((variable, before.0 != after.0 && before.1 == after.1, actual == vec![vec![h]; 4]));
    }
    assert_eq!(
        outcomes,
        vec![("FONTALT", true, true), ("FONTFALLBACK", true, true), ("REGISTER", true, true)],
        "every actual font-resolution change must refresh the displayed cache without a drawing edit"
    );
}
