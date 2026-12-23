//! Raster images survive DXF save and reopen: the IMAGE entity's placement, clip boundary and
//! display settings, and its IMAGEDEF (file path and name), written with the IMAGEDEF_REACTOR,
//! RASTERVARIABLES and dictionaries the DXF Reference describes.

use cadcraft_doc::{Drawing, EntityKind, Image};
use cadcraft_geom::Vec2;
use craft_dxf::{Tag, records, sections};

/// A small DXF as another program writes it: a line, an image on layer `Pics` pointing at an
/// IMAGEDEF named `logo`, and an MLINE without vertices.
fn foreign_dxf() -> String {
    let groups: &[(i32, &str)] = &[
        (0, "SECTION"),
        (2, "ENTITIES"),
        (0, "LINE"),
        (5, "30"),
        (8, "0"),
        (10, "0"),
        (20, "0"),
        (11, "10"),
        (21, "0"),
        (0, "IMAGE"),
        (5, "31"),
        (100, "AcDbEntity"),
        (8, "Pics"),
        (100, "AcDbRasterImage"),
        (90, "0"),
        (10, "5"),
        (20, "5"),
        (30, "0"),
        (11, "0.01"),
        (21, "0"),
        (31, "0"),
        (12, "0"),
        (22, "0.01"),
        (32, "0"),
        (13, "640"),
        (23, "480"),
        (340, "40"),
        (70, "15"),
        (280, "1"),
        (281, "60"),
        (282, "40"),
        (283, "10"),
        (360, "42"),
        (71, "2"),
        (91, "4"),
        (14, "-0.5"),
        (24, "-0.5"),
        (14, "639.5"),
        (24, "-0.5"),
        (14, "320"),
        (24, "479.5"),
        (14, "-0.5"),
        (24, "-0.5"),
        (0, "MLINE"),
        (5, "32"),
        (100, "AcDbEntity"),
        (8, "0"),
        (100, "AcDbMline"),
        (2, "STANDARD"),
        (0, "ENDSEC"),
        (0, "SECTION"),
        (2, "OBJECTS"),
        (0, "DICTIONARY"),
        (5, "C"),
        (330, "0"),
        (100, "AcDbDictionary"),
        (3, "ACAD_IMAGE_DICT"),
        (350, "41"),
        (0, "DICTIONARY"),
        (5, "41"),
        (330, "C"),
        (100, "AcDbDictionary"),
        (3, "logo"),
        (350, "40"),
        (0, "IMAGEDEF"),
        (5, "40"),
        (102, "{ACAD_REACTORS"),
        (330, "41"),
        (330, "42"),
        (102, "}"),
        (330, "41"),
        (100, "AcDbRasterImageDef"),
        (90, "0"),
        (1, "images/logo.png"),
        (10, "640"),
        (20, "480"),
        (11, "0.25"),
        (21, "0.25"),
        (280, "1"),
        (281, "5"),
        (0, "IMAGEDEF_REACTOR"),
        (5, "42"),
        (330, "31"),
        (100, "AcDbRasterImageDefReactor"),
        (90, "2"),
        (330, "31"),
        (0, "ENDSEC"),
        (0, "EOF"),
    ];
    groups.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect()
}

fn images(d: &Drawing) -> Vec<Image> {
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Image(i) => Some(i.clone()),
            _ => None,
        })
        .collect()
}

/// The records of a section of a DXF text.
fn section(dxf: &str, name: &str) -> Vec<(String, Vec<Tag>)> {
    let tags = craft_dxf::parse(dxf.as_bytes()).unwrap();
    let s = sections(&tags).into_iter().find(|s| s.name == name).unwrap();
    records(&s.tags)
}

fn val(tags: &[Tag], code: i32) -> String {
    tags.iter().find(|t| t.code == code).map(Tag::str).unwrap_or_default()
}

#[test]
fn image_and_its_definition_survive_save_and_reopen() {
    let d = cadcraft_io::read_dxf(foreign_dxf().as_bytes()).unwrap();
    let [img] = images(&d).try_into().unwrap();
    assert_eq!((img.path.as_str(), img.name.as_str()), ("images/logo.png", "logo"));
    assert_eq!(img.size, Vec2::new(640.0, 480.0));
    assert_eq!(img.clip.len(), 4);
    assert!(img.clipping);
    assert_eq!((img.display, img.brightness, img.contrast, img.fade), (15, 60, 40, 10));
    assert_eq!((img.pixel_size, img.resolution_units), (Vec2::new(0.25, 0.25), 5));

    let saved = cadcraft_io::write_dxf(&d);
    let back = cadcraft_io::read_dxf(saved.as_bytes()).unwrap();
    assert_eq!(images(&back), vec![img.clone()]);
    let e = back.model.iter().find(|e| matches!(e.kind, EntityKind::Image(_))).unwrap();
    assert_eq!(e.common.layer, "Pics");

    // The saved objects link up as the DXF Reference describes.
    let ents = section(&saved, "ENTITIES");
    let (_, it) = ents.iter().find(|(k, _)| k == "IMAGE").unwrap();
    let objs = section(&saved, "OBJECTS");
    let find = |kind: &str| objs.iter().filter(|(k, _)| k == kind).map(|(_, t)| t.clone()).collect::<Vec<_>>();
    let [def] = find("IMAGEDEF").try_into().unwrap();
    let [reactor] = find("IMAGEDEF_REACTOR").try_into().unwrap();
    assert_eq!(find("RASTERVARIABLES").len(), 1);
    assert_eq!(val(it, 340), val(&def, 5));
    assert_eq!(val(it, 360), val(&reactor, 5));
    assert_eq!(val(&reactor, 330), val(it, 5));
    assert!(def.iter().any(|t| t.code == 330 && t.str() == val(&reactor, 5)), "the IMAGEDEF lists its reactor");
    assert_eq!(val(&def, 1), "images/logo.png");
    let dicts = find("DICTIONARY");
    assert!(dicts.iter().any(|t| t.iter().any(|g| g.code == 3 && g.str() == "ACAD_IMAGE_DICT")));
    assert!(dicts.iter().any(|t| t.iter().any(|g| g.code == 3 && g.str() == "logo") && t.iter().any(|g| g.code == 350 && g.str() == val(&def, 5))));
    let classes = section(&saved, "CLASSES");
    for c in ["IMAGE", "IMAGEDEF", "IMAGEDEF_REACTOR", "RASTERVARIABLES"] {
        let entries: Vec<_> = classes.iter().filter(|(_, t)| val(t, 1) == c).collect();
        assert_eq!(entries.len(), 1, "CLASS {c}");
        assert_eq!(val(&entries[0].1, 3), "ISM", "CLASS {c} must load with the raster module");
    }
    // Saving again is stable.
    let again = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&back).as_bytes()).unwrap();
    assert_eq!(images(&again), vec![img]);
}

fn check_crop(path: &str, input: &[Vec2], expected: &[Vec2], clipping: bool) {
    let mut d = cadcraft_io::read_dxf(foreign_dxf().as_bytes()).unwrap();
    d.modify_entity(cadcraft_doc::Handle(0x31), |e| {
        let EntityKind::Image(i) = &mut e.kind else { panic!("expected IMAGE") };
        i.clip = input.to_vec();
        i.clipping = clipping;
        if !clipping {
            i.display &= !4;
        }
    })
    .unwrap();
    for save in 1..=2 {
        let bytes = cadcraft_io::write(&d, path).unwrap();
        let what = format!("{path} save {save}, clipping={clipping}, input={input:?}");
        if path.ends_with(".dxf") {
            let ents = section(std::str::from_utf8(&bytes).unwrap(), "ENTITIES");
            let (_, tags) = ents.iter().find(|(kind, _)| kind == "IMAGE").unwrap();
            assert_eq!(val(tags, 71), if expected.len() == 2 { "1" } else { "2" }, "{what}");
            assert_eq!(val(tags, 91), expected.len().to_string(), "{what}");
            assert_eq!(val(tags, 280), if clipping { "1" } else { "0" }, "{what}");
            assert!(!tags.iter().any(|t| t.code == 290), "{what}");
            let points: Vec<_> = tags.iter().filter(|t| matches!(t.code, 14 | 24)).map(|t| (t.code, t.f64())).collect();
            let pairs: Vec<_> = expected.iter().flat_map(|p| [(14, p.x), (24, p.y)]).collect();
            assert_eq!(points, pairs, "{what}");
        }
        d = cadcraft_io::read(&bytes, path).unwrap();
        let [image] = images(&d).try_into().unwrap();
        assert_eq!(image.clip, expected, "{what}");
        assert_eq!(image.clipping, clipping, "{what}");
        assert_eq!(image.display, if clipping { 15 } else { 11 }, "{what}");
    }
}

fn crop_cases(path: &str) {
    let a = Vec2::new(0.5, 1.5);
    let b = Vec2::new(100., 1.5);
    let c = Vec2::new(100., 80.);
    let d = Vec2::new(0.5, 80.);
    let notch = Vec2::new(40., 30.);
    for clipping in [true, false] {
        check_crop(path, &[a, c], &[a, c], clipping);
        for polygon in [&[a, b, c, d, a][..], &[a, b, c, notch, d, a]] {
            check_crop(path, polygon, polygon, clipping);
            check_crop(path, &polygon[..polygon.len() - 1], polygon, clipping);
        }
    }
}

#[test]
fn dxf_polygon_crops_close_once_and_rectangles_keep_two_corners() {
    crop_cases("crop.dxf");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn dwg_polygon_crops_keep_the_same_outline_on_both_saves() {
    cadcraft_io::dwg_worker::allow_in_process();
    crop_cases("crop.dwg");
}

#[test]
fn images_of_one_file_share_a_definition() {
    let mut d = cadcraft_io::read_dxf(foreign_dxf().as_bytes()).unwrap();
    let e = d.model.iter().find(|e| matches!(e.kind, EntityKind::Image(_))).unwrap().as_ref().clone();
    d.add(&cadcraft_doc::Space::Model, e.common.clone(), e.kind.clone()).unwrap();
    let saved = cadcraft_io::write_dxf(&d);
    let objs = section(&saved, "OBJECTS");
    assert_eq!(objs.iter().filter(|(k, _)| k == "IMAGEDEF").count(), 1);
    assert_eq!(objs.iter().filter(|(k, _)| k == "IMAGEDEF_REACTOR").count(), 2);
    let back = cadcraft_io::read_dxf(saved.as_bytes()).unwrap();
    assert!(images(&back).iter().all(|i| i.path == "images/logo.png" && i.name == "logo"));
    assert_eq!(images(&back).len(), 2);
}

#[test]
fn image_without_definition_is_still_written() {
    // An image whose IMAGEDEF is missing (or an empty path) keeps its placement.
    let text = foreign_dxf().replace("340\n40\n", "340\n99\n");
    let d = cadcraft_io::read_dxf(text.as_bytes()).unwrap();
    let [img] = images(&d).try_into().unwrap();
    assert_eq!(img.path, "");
    let back = cadcraft_io::read_dxf(cadcraft_io::write_dxf(&d).as_bytes()).unwrap();
    let [b] = images(&back).try_into().unwrap();
    assert_eq!((b.insert, b.size, b.clip.len()), (img.insert, img.size, 4));
    assert_eq!(b.name, "Image");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn image_survives_dwg_save_and_reopen() {
    cadcraft_io::dwg_worker::allow_in_process();
    let d = cadcraft_io::read_dxf(foreign_dxf().as_bytes()).unwrap();
    let [img] = images(&d).try_into().unwrap();
    let dwg = cadcraft_io::write(&d, "x.dwg").unwrap();
    let back = cadcraft_io::read(&dwg, "x.dwg").unwrap();
    let [b] = images(&back).try_into().unwrap();
    // The DWG bridge keeps everything but the definition's resolution unit.
    assert_eq!(Image { resolution_units: img.resolution_units, ..b }, img);
}

#[test]
fn images_repeating_a_handle_each_keep_their_own_definition() {
    // Two IMAGE records share handle 31 and point at different IMAGEDEFs. The second is given a
    // fresh handle on reading; each must still show its own file.
    let image = |def: &str| -> String {
        let groups: &[(i32, &str)] = &[
            (0, "IMAGE"),
            (5, "31"),
            (100, "AcDbEntity"),
            (8, "0"),
            (100, "AcDbRasterImage"),
            (10, "0"),
            (20, "0"),
            (13, "10"),
            (23, "10"),
            (340, def),
        ];
        groups.iter().map(|(c, v)| format!("{c}\n{v}\n")).collect()
    };
    let imagedef = |h: &str, path: &str| format!("0\nIMAGEDEF\n5\n{h}\n100\nAcDbRasterImageDef\n1\n{path}\n");
    let dxf = format!(
        "0\nSECTION\n2\nENTITIES\n{}{}0\nENDSEC\n0\nSECTION\n2\nOBJECTS\n{}{}0\nENDSEC\n0\nEOF\n",
        image("40"),
        image("43"),
        imagedef("40", "first.png"),
        imagedef("43", "second.png")
    );
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    let mut paths: Vec<(u64, String)> = d
        .model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Image(i) => Some((e.handle.0, i.path.clone())),
            _ => None,
        })
        .collect();
    paths.sort();
    assert_eq!(paths.len(), 2, "{paths:?}");
    assert_eq!(paths.first(), Some(&(0x31, "first.png".to_string())), "{paths:?}");
    assert_eq!(paths.get(1).map(|p| p.1.as_str()), Some("second.png"), "{paths:?}");
}

/// The pixel size (groups 10/20) of the IMAGEDEF each IMAGE of a DXF text points to, next to the
/// image's own (13/23).
fn sizes_with_definitions(dxf: &str) -> Vec<([f64; 2], [f64; 2])> {
    let num = |tags: &[Tag], code: i32| tags.iter().rfind(|t| t.code == code).map(Tag::f64).unwrap();
    let defs = section(dxf, "OBJECTS");
    section(dxf, "ENTITIES")
        .iter()
        .filter(|(k, _)| k == "IMAGE")
        .map(|(_, image)| {
            let (_, def) = defs.iter().find(|(k, d)| k == "IMAGEDEF" && val(d, 5) == val(image, 340)).unwrap();
            ([num(image, 13), num(image, 23)], [num(def, 10), num(def, 20)])
        })
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn images_without_definitions_keep_their_own_pixel_sizes() {
    cadcraft_io::dwg_worker::allow_in_process();
    // Four images whose IMAGEDEF is missing, in three sizes. A definition holds the pixel size
    // other programs show its images with, so one definition for all gives them the first's.
    let sizes = [[40.0, 30.0], [120.0, 90.0], [40.0, 30.0], [38.0, 28.0]];
    let images_dxf: String = sizes
        .iter()
        .enumerate()
        .map(|(i, [w, h])| {
            format!(
                "0\nIMAGE\n5\n{}\n100\nAcDbEntity\n8\n0\n100\nAcDbRasterImage\n10\n{i}\n20\n0\n11\n0.1\n21\n0\n12\n0\n22\n0.1\n13\n{w}\n23\n{h}\n340\n99\n",
                31 + i
            )
        })
        .collect();
    let dxf = format!("0\nSECTION\n2\nENTITIES\n{images_dxf}0\nENDSEC\n0\nEOF\n");
    let mut d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    // The second round reads the definitions the first one wrote.
    for round in ["first", "second"] {
        for name in ["x.dxf", "x.dwg"] {
            let bytes = cadcraft_io::write(&d, name).unwrap();
            let text = if name.ends_with("dwg") { craft_dwg::dwg_to_dxf(&bytes).unwrap() } else { bytes.clone() };
            let text = String::from_utf8(text).unwrap();
            let saved = sizes_with_definitions(&text);
            assert_eq!(saved, sizes.map(|s| (s, s)), "{round} {name}");
            assert_eq!(section(&text, "OBJECTS").iter().filter(|(k, _)| k == "IMAGEDEF").count(), 3, "{round} {name}: one per size");
            if name.ends_with("dwg") {
                d = cadcraft_io::read(&bytes, name).unwrap();
            }
        }
    }
}
