//! Raster images (#956): IMAGEATTACH from a file and from handed-over bytes, the pixels loaded
//! again when the drawing is reopened, a missing file left as a frame, and bad input refused.

use std::path::{Path, PathBuf};

use cadcraft_engine::Session;
use cadcraft_engine::cmd::file::{IoHooks, base64_encode, set_image_decoder, set_io};
use cadcraft_engine::doc::{Drawing, EntityKind, Image, Raster};
use serde_json::{Value, json};

fn hooks() {
    set_io(IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: None,
    });
    set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
}

/// A fresh folder for one test.
fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cadcraft-image-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A PNG file of 4 x 2 pixels.
fn png() -> Vec<u8> {
    let px: Vec<u8> = (0..8u8).flat_map(|i| [i * 30, 255 - i * 30, 7, 255]).collect();
    cadcraft_io::raster::encode_png(&Raster::new(4, 2, px).unwrap()).unwrap()
}

fn images(s: &Session) -> Vec<Image> {
    let d = s.doc().unwrap();
    d.model.iter().filter_map(|e| if let EntityKind::Image(i) = &e.kind { Some(i.clone()) } else { None }).collect()
}

fn open(s: &mut Session, path: &Path) {
    s.execute("open", &json!({ "path": path.to_string_lossy() })).unwrap();
}

fn listed(s: &mut Session) -> Value {
    s.execute("image", &json!({})).unwrap()["images"].clone()
}

#[test]
fn attach_from_bytes_places_the_image() {
    hooks();
    let mut s = Session::new();
    let r = s.execute("imageattach", &json!({ "path": "maps/site.png", "data": base64_encode(&png()), "at": [10, 20], "width": 100 })).unwrap();
    assert_eq!((r["name"].as_str(), r["pixels"].clone(), r["size"].clone()), (Some("site"), json!([4.0, 2.0]), json!([100.0, 50.0])));
    let i = images(&s).pop().unwrap();
    assert_eq!((i.insert.x, i.insert.y, i.u.x, i.u.y, i.v.x, i.v.y), (10.0, 20.0, 25.0, 0.0, 0.0, 25.0));
    assert_eq!((i.size.x, i.size.y, i.path.as_str(), i.name.as_str()), (4.0, 2.0, "maps/site.png", "site"));
    assert_eq!(s.doc().unwrap().rasters.get("maps/site.png").map(|r| (r.width(), r.height())), Some((4, 2)));
    let l = listed(&mut s);
    assert_eq!((l[0]["status"].as_str(), l[0]["references"].as_u64(), l[0]["pixels"].clone()), (Some("Loaded"), Some(1), json!([4, 2])));

    // A second reference to the same file shares the definition and the pixels; another file
    // with the same file name gets its own name.
    s.execute("imageattach", &json!({ "path": "maps/site.png", "at": [200, 0], "rotation": 90, "scale": 8 })).unwrap();
    let r = s.execute("attach", &json!({ "path": "other/site.png", "data": base64_encode(&png()) })).unwrap();
    assert_eq!(r["name"], "site_2");
    let all = images(&s);
    assert_eq!(all.len(), 3);
    assert_eq!(all[1].name, "site");
    assert!((all[1].u.x).abs() < 1e-12 && (all[1].u.y - 2.0).abs() < 1e-12 && (all[1].v.x + 2.0).abs() < 1e-12, "{:?}", all[1]);
    assert_eq!(listed(&mut s)[0]["references"], 2);

    // Undo takes the reference away; the drawing draws with its pixels.
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(images(&s).len(), 2);
    let list = cadcraft_engine::render::build(s.doc().unwrap(), &cadcraft_engine::doc::Space::Model, &cadcraft_engine::render::Options::default());
    assert_eq!(list.images.len(), 2);
}

#[test]
fn a_file_is_found_next_to_the_drawing_and_loaded_again_on_open() {
    hooks();
    let dir = folder("file");
    std::fs::write(dir.join("map.png"), png()).unwrap();
    let host = dir.join("host.dxf");
    std::fs::write(&host, cadcraft_io::write(&Drawing::new_metric(), "host.dxf").unwrap()).unwrap();
    let mut s = Session::new();
    open(&mut s, &host);
    let r = s.execute("imageattach", &json!({ "path": "map.png" })).unwrap();
    assert_eq!(r["size"], json!([1.0, 0.5]), "one drawing unit wide by default");
    s.execute("qsave", &json!({})).unwrap();

    // Reopened: the pixels come back from the file.
    let mut s = Session::new();
    open(&mut s, &host);
    assert_eq!(images(&s).len(), 1);
    assert!(s.doc().unwrap().rasters.get("map.png").is_some());
    assert!(!s.state().unwrap().is_dirty(), "loading images is not a change");
    let l = listed(&mut s);
    assert_eq!(l[0]["status"], "Loaded");
    assert!(l[0]["foundAt"].as_str().is_some_and(|f| f.ends_with("map.png")));

    // The file gone: the drawing still opens, says so, and keeps the reference.
    std::fs::remove_file(dir.join("map.png")).unwrap();
    let mut s = Session::new();
    open(&mut s, &host);
    assert_eq!(images(&s).len(), 1);
    assert!(s.doc().unwrap().rasters.get("map.png").is_none());
    assert!(s.log.iter().any(|l| l.contains("map.png") && l.contains("file not found")), "{:?}", s.log);
    assert_eq!(listed(&mut s)[0]["status"], "Not Found");

    // A file that is not an image is reported the same way.
    std::fs::write(dir.join("map.png"), b"not an image").unwrap();
    let mut s = Session::new();
    open(&mut s, &host);
    assert!(s.doc().unwrap().rasters.get("map.png").is_none());
    assert!(s.log.iter().any(|l| l.contains("map.png")), "{:?}", s.log);
    assert_eq!(listed(&mut s)[0]["status"], "Not loaded");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_input_is_refused_and_changes_nothing() {
    hooks();
    let mut s = Session::new();
    let data = base64_encode(&png());
    for p in [
        json!({}),
        json!({ "path": "  " }),
        json!({ "path": "nowhere/missing.png" }),
        json!({ "path": "a.png", "data": "***" }),
        json!({ "path": "a.png", "data": 5 }),
        json!({ "path": "a.png", "data": base64_encode(b"plain text") }),
        json!({ "path": "a.png", "data": data, "scale": 0 }),
        json!({ "path": "a.png", "data": data, "width": -3 }),
        json!({ "path": "a.png", "data": data, "width": "wide" }),
        json!({ "path": "a.png", "data": data, "width": 1e-320 }),
        // A value of the wrong type is refused, not taken as omitted.
        json!({ "path": "a.png", "data": data, "scale": "big" }),
        json!({ "path": "a.png", "data": data, "width": 2, "scale": "big" }),
        json!({ "path": "a.png", "data": data, "rotation": "right" }),
        json!({ "path": "a.png", "data": data, "at": "nowhere" }),
        json!({ "path": "a.png", "data": data, "at": [1] }),
        json!({ "path": "a.png", "data": data, "name": 7 }),
        json!({ "path": "x".repeat(5000), "data": data }),
    ] {
        assert!(s.execute("imageattach", &p).is_err(), "{p}");
    }
    assert!(images(&s).is_empty());
    assert!(s.execute("attach", &json!({ "path": "plan.pdf" })).unwrap_err().to_string().contains("not available yet"));
    assert_eq!(listed(&mut s), json!([]));
}

/// `data` longer than the largest image file encodes to is refused before it is decoded.
#[test]
fn oversized_data_is_refused_before_decoding() {
    hooks();
    const LIMIT: u64 = 256 << 20;
    let mut s = Session::new();
    // Not base64 at all: only the check before decoding tells it is too long ("not valid base64"
    // otherwise), and nothing is decoded.
    let too_long = "!".repeat(usize::try_from(LIMIT.div_ceil(3) * 4 + 1).unwrap());
    let e = s.execute("imageattach", &json!({ "path": "a.png", "data": too_long })).unwrap_err().to_string();
    assert!(e.contains("`data` is larger than 256 MB"), "{e}");
    // Line breaks don't count: base64 wrapped as MIME writes it is taken.
    let wrapped: String = base64_encode(&png()).as_bytes().chunks(76).map(|c| format!("{}\r\n", String::from_utf8_lossy(c))).collect();
    s.execute("imageattach", &json!({ "path": "wrapped.png", "data": wrapped })).unwrap();
    s.execute("undo", &json!({})).unwrap();

    // The longest text allowed, holding one byte more than the limit, is refused once decoded.
    let groups = usize::try_from(LIMIT / 3).unwrap();
    let one_over = format!("{}AAA=", "AAAA".repeat(groups));
    assert_eq!(u64::try_from(one_over.len()).unwrap(), LIMIT.div_ceil(3) * 4, "as long as the text for the limit itself");
    let e = s.execute("imageattach", &json!({ "path": "a.png", "data": one_over })).unwrap_err().to_string();
    assert!(e.contains("`data` is larger than 256 MB"), "{e}");
    assert!(images(&s).is_empty());
}

/// A relative path in an unsaved drawing has nothing to be relative to, and the error says so.
#[test]
fn a_relative_path_in_an_unsaved_drawing_says_what_to_do() {
    hooks();
    let mut s = Session::new();
    let e = s.execute("imageattach", &json!({ "path": "missing.png" })).unwrap_err().to_string();
    assert!(e.contains("save the drawing first, or give a full path"), "{e}");

    let dir = folder("unsaved");
    let full = dir.join("missing.png");
    let e = s.execute("imageattach", &json!({ "path": full.to_string_lossy() })).unwrap_err().to_string();
    assert!(e.contains("file not found") && !e.contains("save the drawing"), "{e}");
    // A full Windows path, read as relative elsewhere, is a full path all the same.
    for windows in [r"C:\nowhere\a.png", "D:/nowhere/a.png", r"\\server\maps\a.png"] {
        let e = s.execute("imageattach", &json!({ "path": windows })).unwrap_err().to_string();
        assert!(e.contains("file not found") && !e.contains("save the drawing"), "{windows}: {e}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_image_among_many_objects_keeps_its_pixels() {
    // More objects than one build task takes: the display list is built in parts and joined,
    // and the image must still point at its own pixels.
    hooks();
    let mut s = Session::new();
    for i in 0..700 {
        s.execute("line", &json!({ "points": [[i, 0], [i, 1]] })).unwrap();
    }
    s.execute("imageattach", &json!({ "path": "a.png", "data": base64_encode(&png()), "at": [0, 5], "width": 4 })).unwrap();
    for i in 0..700 {
        s.execute("line", &json!({ "points": [[i, 2], [i, 3]] })).unwrap();
    }
    s.execute("imageattach", &json!({ "path": "b.png", "data": base64_encode(&png()), "at": [10, 5], "width": 8 })).unwrap();
    let list = cadcraft_engine::render::build(s.doc().unwrap(), &cadcraft_engine::doc::Space::Model, &cadcraft_engine::render::Options::default());
    let widths: Vec<f64> = list
        .prims
        .iter()
        .filter_map(|p| match p.kind {
            cadcraft_engine::render::Kind::Image { index } => list.images.get(index as usize).map(|i| i.right.x * 4.0),
            _ => None,
        })
        .collect();
    assert_eq!(widths, [4.0, 8.0]);
}

fn drawn_images(s: &Session) -> usize {
    cadcraft_engine::render::build(s.doc().unwrap(), &cadcraft_engine::doc::Space::Model, &cadcraft_engine::render::Options::default()).images.len()
}

#[test]
fn editing_commands_work_on_images_and_undo_keeps_the_pixels() {
    hooks();
    let mut s = Session::new();
    let r = s.execute("imageattach", &json!({ "path": "a.png", "data": base64_encode(&png()), "at": [10, 0], "width": 4 })).unwrap();
    let h = r["handle"].as_str().unwrap().to_string();

    // Move, then a quarter turn about the origin: the corner and both axes follow.
    s.execute("move", &json!({ "handles": [h], "delta": [0, 5] })).unwrap();
    s.execute("rotate", &json!({ "handles": [h], "base": [0, 0], "angle": 90 })).unwrap();
    let i = images(&s).pop().unwrap();
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    assert!(close(i.insert.x, -5.0) && close(i.insert.y, 10.0), "{i:?}");
    assert!(close(i.u.x, 0.0) && close(i.u.y, 1.0) && close(i.v.x, -1.0) && close(i.v.y, 0.0), "{i:?}");
    assert_eq!(drawn_images(&s), 1);

    // A copy is a second reference to the same file.
    s.execute("copy", &json!({ "handles": [h], "delta": [20, 0] })).unwrap();
    assert_eq!((images(&s).len(), drawn_images(&s)), (2, 2));
    assert_eq!(listed(&mut s)[0]["references"], 2);
    assert_eq!(listed(&mut s).as_array().map(Vec::len), Some(1));

    // Scaled about its corner: twice the size, still the same pixels.
    s.execute("scale", &json!({ "handles": [h], "base": [-5, 10], "factor": 2 })).unwrap();
    let i = images(&s).into_iter().find(|i| close(i.insert.x, -5.0)).unwrap();
    assert!(close(i.u.y, 2.0) && close(i.size.x, 4.0), "{i:?}");

    // Erased, then brought back by undo, with its picture; redo erases again.
    s.execute("erase", &json!({ "handles": [h] })).unwrap();
    assert_eq!((images(&s).len(), drawn_images(&s)), (1, 1));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!((images(&s).len(), drawn_images(&s)), (2, 2));
    s.execute("redo", &json!({})).unwrap();
    assert_eq!(images(&s).len(), 1);

    // Everything undone: no image, and nothing left to draw.
    for _ in 0..10 {
        let _ = s.execute("undo", &json!({}));
    }
    assert!(images(&s).is_empty());
    assert_eq!(drawn_images(&s), 0);
    assert_eq!(listed(&mut s), json!([]));
}

#[test]
fn the_alias_and_the_command_line_reach_the_command() {
    hooks();
    assert_eq!(cadcraft_engine::cmd::resolve_alias("IAT"), "imageattach");
    assert_eq!(cadcraft_engine::cmd::resolve_alias("im"), "image");
    let spec = |id: &str| cadcraft_engine::cmd::command_specs().iter().find(|c| c.id == id).unwrap();
    assert!(!spec("imageattach").params.is_empty() && !spec("image").params.is_empty());
    // Typed without a file it has nothing to attach: an error, not a crash or a stuck prompt.
    let mut s = Session::new();
    let _ = s.cmdline("imageattach");
    let _ = s.cmdline("");
    s.cancel();
    assert!(s.running.is_none() && images(&s).is_empty());
}

#[test]
fn images_in_blocks_and_layouts_are_loaded_on_open() {
    use cadcraft_engine::doc::geom::{Vec2, Vec3};
    use cadcraft_engine::doc::{Block, Common, Entity, Space};
    hooks();
    let dir = folder("spaces");
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(dir.join("maps").join("a.png"), png()).unwrap();
    std::fs::write(dir.join("b.png"), png()).unwrap();
    let image = |path: &str, name: &str| {
        EntityKind::Image(Image {
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(4.0, 2.0),
            path: path.into(),
            name: name.into(),
            ..Image::default()
        })
    };
    let mut d = Drawing::new_metric();
    // The same file in model space, in a block and on a layout; another only on the layout,
    // saved with a folder that no longer exists (found by its name next to the drawing); and
    // one that is nowhere.
    d.add(&Space::Model, Common::default(), image("maps/a.png", "a")).unwrap();
    let mut blk = Block::new("MAP");
    let bh = d.new_handle();
    blk.entities.push(Entity::new(bh, image("maps/a.png", "a")));
    d.blocks.insert("MAP".into(), std::sync::Arc::new(blk));
    let layout = Space::Paper("Layout1".into());
    d.add(&layout, Common::default(), image("maps/a.png", "a")).unwrap();
    d.add(&layout, Common::default(), image("C:\\old\\place\\b.png", "b")).unwrap();
    d.add(&layout, Common::default(), image("gone.png", "gone")).unwrap();
    let host = dir.join("host.dxf");
    std::fs::write(&host, cadcraft_io::write(&d, "host.dxf").unwrap()).unwrap();

    let mut s = Session::new();
    open(&mut s, &host);
    let doc = s.doc().unwrap();
    assert_eq!(doc.rasters.len(), 2, "each file once");
    assert!(doc.rasters.get("maps/a.png").is_some() && doc.rasters.get("C:\\old\\place\\b.png").is_some());
    assert!(!s.state().unwrap().is_dirty());
    assert_eq!(s.log.iter().filter(|l| l.starts_with("Image ")).count(), 1, "{:?}", s.log);
    let l = listed(&mut s);
    let row = |name: &str| l.as_array().unwrap().iter().find(|r| r["name"] == name).cloned().unwrap();
    assert_eq!((row("a")["status"].clone(), row("a")["references"].clone()), (json!("Loaded"), json!(3)));
    assert_eq!(row("b")["status"], "Loaded");
    assert_eq!(row("gone")["status"], "Not Found");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_drawing_opened_from_bytes_gets_its_pixels_handed_over() {
    // The web app's way: no file system, the drawing arrives as bytes and so do the images.
    use cadcraft_engine::doc::geom::{Vec2, Vec3};
    use cadcraft_engine::doc::{Common, Space};
    hooks();
    let mut d = Drawing::new_metric();
    let i = Image {
        u: Vec3::new(1.0, 0.0, 0.0),
        v: Vec3::new(0.0, 1.0, 0.0),
        size: Vec2::new(4.0, 2.0),
        path: "no-such-folder/web.png".into(),
        name: "web".into(),
        ..Image::default()
    };
    d.add(&Space::Model, Common::default(), EntityKind::Image(i)).unwrap();
    let dxf = cadcraft_io::write(&d, "plan.dxf").unwrap();

    let mut s = Session::new();
    s.execute("open", &json!({ "data": base64_encode(&dxf), "name": "plan.dxf" })).unwrap();
    assert_eq!(images(&s).len(), 1, "opened with its image reference");
    assert!(s.doc().unwrap().rasters.is_empty());
    assert!(s.log.iter().any(|l| l.contains("web.png")), "{:?}", s.log);
    assert_eq!(listed(&mut s)[0]["status"], "Not Found");
    assert_eq!(drawn_images(&s), 0);

    // The same file handed over as bytes: the reference that was there draws too.
    s.execute("imageattach", &json!({ "path": "no-such-folder/web.png", "data": base64_encode(&png()), "at": [10, 0] })).unwrap();
    assert_eq!((images(&s).len(), drawn_images(&s)), (2, 2));
    let l = listed(&mut s);
    assert_eq!((l[0]["status"].clone(), l[0]["references"].clone(), l[0]["name"].clone()), (json!("Loaded"), json!(2), json!("web")));

    // Saved and read back: the references are kept, the pixels are not in the file.
    let bytes = cadcraft_io::write(s.doc().unwrap(), "plan.dxf").unwrap();
    let back = cadcraft_io::read(&bytes, "plan.dxf").unwrap();
    assert!(back.rasters.is_empty());
    assert_eq!(back.model.iter().filter(|e| matches!(e.kind, EntityKind::Image(_))).count(), 2);
}

#[test]
fn many_files_are_loaded_together_and_reported_in_order() {
    // More files than loaders, with missing and unreadable ones among them: each good file is
    // loaded, each bad one reported once, in the order the drawing uses them.
    use cadcraft_engine::doc::geom::{Vec2, Vec3};
    use cadcraft_engine::doc::{Common, Space};
    hooks();
    let dir = folder("many");
    let mut d = Drawing::new_metric();
    let mut expected_notes = Vec::new();
    for n in 0..60u32 {
        let name = format!("tile{n:02}.png");
        match n % 10 {
            3 => expected_notes.push(format!("Image {name}: file not found")),
            7 => {
                std::fs::write(dir.join(&name), b"not an image").unwrap();
                expected_notes.push(format!("Image {name}: "));
            }
            _ => {
                // A different width per file, so a mix-up would show.
                let px = vec![200u8; (n as usize + 1) * 4];
                std::fs::write(dir.join(&name), cadcraft_io::raster::encode_png(&Raster::new(n + 1, 1, px).unwrap()).unwrap()).unwrap();
            }
        }
        let i = Image {
            insert: Vec3::new(f64::from(n) * 3.0, 0.0, 0.0),
            u: Vec3::new(1.0, 0.0, 0.0),
            v: Vec3::new(0.0, 1.0, 0.0),
            size: Vec2::new(f64::from(n + 1), 1.0),
            path: name.clone(),
            name: format!("tile{n:02}"),
            ..Image::default()
        };
        d.add(&Space::Model, Common::default(), EntityKind::Image(i)).unwrap();
    }
    let host = dir.join("host.dxf");
    std::fs::write(&host, cadcraft_io::write(&d, "host.dxf").unwrap()).unwrap();

    for _ in 0..3 {
        let mut s = Session::new();
        open(&mut s, &host);
        let doc = s.doc().unwrap();
        assert_eq!(doc.rasters.len(), 48);
        for n in 0..60u32 {
            let loaded = doc.rasters.get(&format!("tile{n:02}.png")).map(|r| r.width());
            assert_eq!(loaded, if matches!(n % 10, 3 | 7) { None } else { Some(n + 1) }, "tile {n}");
        }
        let notes: Vec<&String> = s.log.iter().filter(|l| l.starts_with("Image ")).collect();
        assert_eq!(notes.len(), expected_notes.len(), "{notes:?}");
        assert!(notes.iter().zip(&expected_notes).all(|(got, want)| got.starts_with(want.as_str())), "{notes:?}");
        assert!(!s.state().unwrap().is_dirty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A one-pixel 24-bit BMP with a physical resolution of 10,000 pixels/m in each direction.
fn physical_bmp() -> Vec<u8> {
    let mut b = vec![0_u8; 58];
    b[..2].copy_from_slice(b"BM");
    for (at, v) in [(2, 58_u32), (10, 54), (14, 40), (18, 1), (22, 1), (34, 4), (38, 10_000), (42, 10_000)] {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    b[26..28].copy_from_slice(&1_u16.to_le_bytes());
    b[28..30].copy_from_slice(&24_u16.to_le_bytes());
    b[54..57].copy_from_slice(&[17, 22, 33]);
    b
}

#[test]
fn physical_image_sizing_uses_metadata_or_the_chosen_fallback() {
    hooks();
    let mut s = Session::new();
    let data = base64_encode(&physical_bmp());
    let auto = s.execute("imageattach", &json!({"path":"a.bmp", "data":data, "dpi":127, "autoDpi":true, "unitMm":1})).unwrap();
    let manual = s.execute("imageattach", &json!({"path":"a.bmp", "dpi":127, "autoDpi":false, "unitMm":1})).unwrap();
    let metres = s.execute("imageattach", &json!({"path":"a.bmp", "dpi":127, "autoDpi":true, "unitMm":1000})).unwrap();
    let fallback = s.execute("imageattach", &json!({"path":"b.png", "data":base64_encode(&png()), "dpi":127, "autoDpi":true})).unwrap();
    let w = |v: &Value| v["size"][0].as_f64().unwrap();
    assert!((w(&auto) - 0.1).abs() < 1e-6);
    assert!((w(&manual) / w(&auto) - 2.0).abs() < 1e-6);
    assert!((w(&auto) / w(&metres) - 1000.0).abs() < 1e-6);
    assert!((w(&fallback) - 0.8).abs() < 1e-6);
    assert!(s.execute("imageattach", &json!({"path":"a.bmp", "dpi":127, "width":2})).is_err());
    assert!(s.execute("imageattach", &json!({"path":"a.bmp", "dpi":127, "unitMm":0})).is_err());
    assert_eq!(images(&s).len(), 4);
}

#[test]
fn image_edit_respects_position_lock_but_allows_display_changes() {
    hooks();
    let mut s = Session::new();
    let a = s.execute("imageattach", &json!({"path":"locked.png","data":base64_encode(&png())})).unwrap();
    let h = &a["handle"];
    s.execute("imagepositionlock", &json!({"handle":h, "locked":true})).unwrap();
    let before = images(&s);
    for params in [json!({"handle":h,"insert":[4,5],"brightness":80}), json!({"handle":h,"width":8}), json!({"handle":h,"rotation":20})] {
        assert!(s.execute("imageedit", &params).is_err());
        assert_eq!(images(&s), before);
    }
    s.execute("imageedit", &json!({"handle":h,"brightness":80})).unwrap();
    assert_eq!(images(&s)[0].brightness, 80);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(images(&s), before);
}

#[test]
fn image_edit_preserves_the_other_reference_and_can_be_undone() {
    hooks();
    let mut s = Session::new();
    let a = s.execute("imageattach", &json!({"path": "edit.png", "data": base64_encode(&png()), "width": 8})).unwrap();
    s.execute("imageattach", &json!({"path": "edit.png", "at": [30, 40], "width": 4})).unwrap();
    let original = images(&s);
    let pixels = s.doc().unwrap().rasters.get("edit.png").unwrap().clone();
    let handle = a["handle"].clone();
    s.execute(
        "imageedit",
        &json!({"handle": handle, "insert": [3, 7, 2], "width": 16, "rotation": 90,
        "brightness": 75, "contrast": 22, "fade": 30, "transparency": true,
        "clip": [[-0.5,-0.5], [1.5,0.5]], "clipping": true}),
    )
    .unwrap();
    let edited = images(&s);
    let i = &edited[0];
    assert_eq!(edited[1], original[1]);
    assert_eq!((i.insert.x, i.insert.y, i.insert.z), (3.0, 7.0, 2.0));
    assert!((i.size.x * i.u.xy().len() - 16.0).abs() < 1e-9);
    assert!((i.size.y * i.v.xy().len() - 8.0).abs() < 1e-9);
    assert!((i.u.y - 4.0).abs() < 1e-9 && i.u.x.abs() < 1e-9);
    assert_eq!((i.brightness, i.contrast, i.fade), (75, 22, 30));
    assert!(i.display & 8 != 0 && i.clipping && i.clip.len() == 2);
    assert!(std::sync::Arc::ptr_eq(&pixels, s.doc().unwrap().rasters.get("edit.png").unwrap()));
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(images(&s), original);
}

#[test]
fn image_edit_refuses_invalid_values_before_mutating_geometry() {
    hooks();
    let mut s = Session::new();
    let a = s.execute("imageattach", &json!({"path": "invalid.png", "data": base64_encode(&png())})).unwrap();
    let handle = a["handle"].clone();
    let original = images(&s);
    for invalid in [
        json!({"handle": handle, "brightness": 101, "width": 2}),
        json!({"handle": handle, "width": "not a width"}),
        json!({"handle": handle, "height": 0}),
        json!({"handle": handle, "insert": [1, 2, "bad"]}),
        json!({"handle": handle, "rotation": "bad"}),
        json!({"handle": handle, "clipping": "yes"}),
        json!({"handle": "not-a-handle", "brightness": 80}),
    ] {
        assert!(s.execute("imageedit", &invalid).is_err(), "{invalid}");
        assert_eq!(images(&s), original);
    }
}

/// Where the image shows the centre of pixel (`col`, `row`), counted from the top left.
fn centre(i: &Image, col: f64, row: f64) -> [f64; 2] {
    let (a, b) = (col + 0.5, i.size.y - row - 0.5);
    [i.insert.x + i.u.x * a + i.v.x * b, i.insert.y + i.u.y * a + i.v.y * b]
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
}

/// A world file gives the centres of the pixels, from the top row down, with any turn and pixel shape.
#[test]
fn a_world_file_places_every_pixel_by_its_coordinates() {
    hooks();
    let dir = folder("world");
    let image = dir.join("site.png");
    std::fs::write(&image, png()).unwrap();
    let path = image.to_string_lossy().into_owned();
    // North up in map coordinates, then turned with pixels that are not square, then skewed.
    for (ext, [a, d, b, e, c, f]) in [
        ("PGW", [0.25, 0.0, 0.0, -0.25, 390_000.5, 6_460_000.25]),
        ("pgw", [0.3, 0.4, 0.8, -0.6, 1000.0, 2000.0]),
        ("pgw", [1.0, 0.0, 0.5, -1.0, 1000.0, 2000.0]),
    ] {
        let world = dir.join("site").with_extension(ext);
        std::fs::write(&world, format!("{a}\r\n{d}\r\n{b}\r\n{e}\r\n{c}\r\n{f}\r\n")).unwrap();
        // Beside the image, and named.
        for which in [json!(true), json!(world.to_string_lossy())] {
            let mut s = Session::new();
            let r = s.execute("imageattach", &json!({ "path": path, "worldFile": which })).unwrap();
            assert!(r.get("warnings").is_none(), "{r}");
            assert!(r["worldFile"].as_str().is_some_and(|f| f.to_lowercase().ends_with("site.pgw")), "{r}");
            let i = images(&s).pop().unwrap();
            assert_eq!(r["at"], json!([i.insert.x, i.insert.y]));
            for (col, row) in [(0.0, 0.0), (3.0, 0.0), (0.0, 1.0), (3.0, 1.0)] {
                let want = [a * col + b * row + c, d * col + e * row + f];
                assert!(near(centre(&i, col, row), want), "pixel {col},{row} of {ext}: {:?}, not {want:?}", centre(&i, col, row));
            }
        }
        std::fs::remove_file(&world).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A world file written with decimal commas places the image as the same one with points.
#[test]
fn a_world_file_with_decimal_commas_is_read() {
    hooks();
    let dir = folder("world-comma");
    std::fs::write(dir.join("site.png"), png()).unwrap();
    let points = "0.25\n0.0\n0.0\n-0.25\n390000.5\n6460000.25\n";
    let placed = [points.to_string(), points.replace('.', ",")].map(|text| {
        std::fs::write(dir.join("site.pgw"), text).unwrap();
        let mut s = Session::new();
        s.execute("imageattach", &json!({ "path": dir.join("site.png").to_string_lossy(), "worldFile": true })).unwrap();
        let i = images(&s).pop().unwrap();
        (i.insert, i.u, i.v)
    });
    assert_eq!(placed[0], placed[1]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A fourth number with the wrong sign turns the picture over: it is placed as the file says, and the caller is told.
#[test]
fn a_world_file_that_mirrors_the_image_is_reported() {
    hooks();
    let dir = folder("world-mirror");
    std::fs::write(dir.join("site.png"), png()).unwrap();
    std::fs::write(dir.join("site.wld"), "0.5\n0\n0\n0.5\n10\n20\n").unwrap();
    let mut s = Session::new();
    let r = s.execute("imageattach", &json!({ "path": dir.join("site.png").to_string_lossy(), "worldFile": true })).unwrap();
    assert!(r["warnings"][0].as_str().is_some_and(|w| w.contains("mirrors")), "{r}");
    assert!(s.log.iter().any(|l| l.contains("mirrors")), "{:?}", s.log);
    let i = images(&s).pop().unwrap();
    assert!(near(centre(&i, 0.0, 0.0), [10.0, 20.0]) && near(centre(&i, 0.0, 1.0), [10.0, 20.5]), "{i:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_world_file_that_cannot_place_the_image_is_refused() {
    hooks();
    let dir = folder("world-bad");
    let image = dir.join("site.png");
    std::fs::write(&image, png()).unwrap();
    let path = image.to_string_lossy().into_owned();
    let mut s = Session::new();
    let e = s.execute("imageattach", &json!({ "path": path, "worldFile": true })).unwrap_err().to_string();
    assert!(e.contains(".pgw") && e.contains(".wld"), "the names looked for: {e}");
    let world = dir.join("site.pgw");
    for text in [
        "",
        "1 0 0 -1 5",
        "1 0 0 -1 5 5 5",
        "1 0 0 -1 east 5",
        "NaN 0 0 -1 5 5",
        "0 0 0 0 5 5",
        "1 1 -1 -1 5 5",
        "1e308 0 0 -1e308 1e308 5",
        "0.25 0 0 -0.25 390,000.5 6,460,000.25",
        "1,0,0,-1,5,5",
    ]
    .map(str::to_string)
    .into_iter()
    .chain(["1 0 0 -1 5 5".to_string() + &" ".repeat(1 << 20)])
    {
        std::fs::write(&world, &text).unwrap();
        let e = s.execute("imageattach", &json!({ "path": path, "worldFile": true })).unwrap_err().to_string();
        assert!(e.contains("world file"), "{:.40}: {e}", text);
    }
    std::fs::write(&world, "1 0 0 -1 5 5").unwrap();
    for p in [
        json!({ "path": path, "worldFile": 3 }),
        json!({ "path": path, "worldFile": " " }),
        json!({ "path": path, "worldFile": dir.join("none.pgw").to_string_lossy() }),
        json!({ "path": path, "worldFile": true, "width": 5 }),
        json!({ "path": path, "worldFile": true, "dpi": 127 }),
        json!({ "path": path, "worldFile": true, "autoDpi": true }),
        json!({ "path": path, "worldFile": true, "unitMm": 1000 }),
        json!({ "path": path, "worldFile": true, "at": [0, 0] }),
        // Handed-over pixels need not be those of the file the world file lies beside.
        json!({ "path": path, "worldFile": true, "data": base64_encode(&png()) }),
    ] {
        assert!(s.execute("imageattach", &p).is_err(), "{p}");
    }
    assert!(images(&s).is_empty());
    // A null is an omitted value.
    s.execute("imageattach", &json!({ "path": path, "worldFile": true, "at": null, "scale": null, "width": null, "rotation": null })).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// An image file replaced by one of another size since the drawing loaded it: its new world file is not about the
/// pixels the drawing shows.
#[test]
fn a_world_file_is_not_paired_with_the_pixels_of_an_earlier_file() {
    hooks();
    let dir = folder("world-replaced");
    let image = dir.join("site.png");
    std::fs::write(&image, png()).unwrap();
    std::fs::write(dir.join("site.pgw"), "1 0 0 -1 5 5").unwrap();
    let p = json!({ "path": image.to_string_lossy(), "worldFile": true });
    let mut s = Session::new();
    s.execute("imageattach", &p).unwrap();
    s.execute("imageattach", &p).unwrap();
    let larger = Raster::new(8, 4, vec![9; 8 * 4 * 4]).unwrap();
    std::fs::write(&image, cadcraft_io::raster::encode_png(&larger).unwrap()).unwrap();
    let e = s.execute("imageattach", &p).unwrap_err().to_string();
    assert!(e.contains("changed"), "{e}");
    assert_eq!(images(&s).len(), 2);
    // A drawing that has not loaded the earlier file takes the new one.
    let r = Session::new().execute("imageattach", &p).unwrap();
    assert_eq!(r["pixels"], json!([8.0, 4.0]));
    // A file that is there but can't be read is not taken for the earlier one: here, one too large to read.
    std::fs::File::create(&image).unwrap().set_len((256 << 20) + 1).unwrap();
    let e = s.execute("imageattach", &p).unwrap_err().to_string();
    assert!(e.contains("larger than"), "{e}");
    // With the file gone, the pixels the drawing has are the only ones a named world file can be about.
    std::fs::remove_file(&image).unwrap();
    s.execute("imageattach", &json!({ "path": image.to_string_lossy(), "worldFile": dir.join("site.pgw").to_string_lossy() })).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Automation reads no world file outside its folders.
#[test]
fn a_world_file_outside_the_automation_folders_is_not_read() {
    use cadcraft_engine::file_access::{AutomationRoots, confine};
    hooks();
    let dir = folder("world-roots");
    let (inside, outside) = (dir.join("in"), dir.join("out"));
    for d in [&inside, &outside] {
        std::fs::create_dir_all(d).unwrap();
    }
    let image = inside.join("site.png");
    std::fs::write(&image, png()).unwrap();
    std::fs::write(outside.join("site.pgw"), "1 0 0 -1 5 5").unwrap();
    let p = json!({ "path": image.to_string_lossy(), "worldFile": outside.join("site.pgw").to_string_lossy() });
    let roots = AutomationRoots::new(Some(&inside), None).unwrap();
    let mut s = Session::new();
    assert!(confine(roots.as_ref(), || s.execute("imageattach", &p)).is_err());
    assert!(images(&s).is_empty());
    s.execute("imageattach", &p).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
