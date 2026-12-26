//! Attached raster images in SVG output: the picture is in the file, where the drawing has it, cut
//! to its clip boundary and to the viewports it is seen through.

use std::sync::Arc;

use cadcraft_doc::{Common, Drawing, EntityKind, Image, Raster, Space, Viewport};
use cadcraft_geom::{Bounds2, Vec2, Vec3};
use cadcraft_io::{plotter, svg};
use serde_json::json;

/// A 2 x 3 pixel picture turned a quarter turn: its top left corner is at (28, 5), its top right
/// one at (28, 11) and its bottom left one at (40, 5).
fn drawing(change: impl FnOnce(&mut Image)) -> Drawing {
    let mut d = Drawing::new_metric();
    let rgba: Vec<u8> = (0..6).flat_map(|i| [i * 40, 255 - i * 40, 0, 255]).collect();
    d.rasters.insert("site.png", Arc::new(Raster::new(2, 3, rgba).unwrap()));
    let mut image = Image {
        insert: Vec3::new(40.0, 5.0, 0.0),
        u: Vec3::new(0.0, 3.0, 0.0),
        v: Vec3::new(-4.0, 0.0, 0.0),
        size: Vec2::new(2.0, 3.0),
        path: "site.png".into(),
        name: "site".into(),
        ..Image::default()
    };
    change(&mut image);
    d.add(&Space::Model, Common::default(), EntityKind::Image(image)).unwrap();
    d
}

/// The values of attribute `name` of each `tag`, in order.
fn attrs<'a>(svg: &'a str, tag: &str, name: &str) -> Vec<&'a str> {
    let (tag, name) = (format!("<{tag}"), format!(" {name}=\""));
    svg.split(&tag).skip(1).filter_map(|t| t.split('>').next()?.split(&name).nth(1)?.split('"').next()).collect()
}

fn numbers(s: &str) -> Vec<f64> {
    s.split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-'))).filter_map(|n| n.parse().ok()).collect()
}

#[test]
fn an_image_is_drawn_where_it_lies() {
    let window = Bounds2::new(Vec2::ZERO, Vec2::new(100.0, 50.0));
    // The page has its origin at the window's top left corner, y down: the picture's top edge goes
    // 6 up from (28, 45), its left edge 12 to the right. Mirrored, its left edge goes 12 to the
    // left from (52, 45).
    for (v, want) in [(-4.0, [0.0, -6.0, 12.0, 0.0, 28.0, 45.0]), (4.0, [0.0, -6.0, -12.0, 0.0, 52.0, 45.0])] {
        let d = drawing(|i| (i.fade, i.v.x) = (50, v));
        let s = svg::export_window(&d, &Space::Model, Some(window));
        let matrix = numbers(attrs(&s, "use", "transform")[0]);
        assert!(matrix.len() == 6 && matrix.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3), "{matrix:?}");
        assert_eq!(attrs(&s, "use", "opacity"), ["0.50"], "faded");
        let data = attrs(&s, "image", "href")[0].strip_prefix("data:image/png;base64,").unwrap();
        let picture = craft_image_codecs::decode(&craft_mime::base64::STANDARD.decode(data).unwrap()).unwrap();
        assert_eq!((picture.width(), picture.height()), (2, 3));
        assert_eq!(picture.to_rgba8(), d.rasters.get("site.png").unwrap().rgba());
    }
}

/// A picture alone is something drawn; one cut to an outline that holds nothing of it is not, nor
/// one faded away, and the export says that the file is empty.
#[test]
fn a_picture_cut_to_nothing_is_left_out() {
    let export = |clip: Vec<Vec2>, fade: u8| {
        let mut d = drawing(|i| (i.clipping, i.clip, i.fade) = (!clip.is_empty(), clip, fade));
        d.header.set_i64("IMAGEFRAME", 0);
        let (bytes, notes) = cadcraft_io::write_framed_noted(&d, "site.svg", None).unwrap();
        (String::from_utf8(bytes).unwrap().contains("<image"), notes.iter().any(|n| n.contains("no drawing geometry")))
    };
    let (a, b, c) = (Vec2::new(-0.5, -0.5), Vec2::new(1.5, -0.5), Vec2::new(1.5, 2.5));
    // An outline that crosses itself has something inside, though the two halves' areas cancel.
    let bow = vec![a, c, b, Vec2::new(-0.5, 2.5)];
    for drawn in [vec![], vec![a, c], vec![a, b, c], bow] {
        assert_eq!(export(drawn.clone(), 99), (true, false), "{drawn:?}");
    }
    let beside = vec![Vec2::new(9.5, 9.5), Vec2::new(10.5, 10.5)];
    for empty in [vec![a, b], vec![a, a, a], vec![a, Vec2::new(0.5, -0.5), b], vec![Vec2::new(f64::NAN, -0.5), b, c], beside] {
        assert_eq!(export(empty.clone(), 0), (false, true), "{empty:?}");
    }
    assert_eq!(export(vec![], 100), (false, true), "faded away");
}

/// The pixels are in the file once, however many viewports show them, and each shows its own part.
#[test]
fn viewports_and_clip_boundaries_cut_an_image() {
    let mut d = drawing(|i| (i.clip, i.clipping, i.display) = (vec![Vec2::new(-0.5, -0.5), Vec2::new(0.5, 2.5)], true, 5));
    let layout = Space::Paper("Layout1".into());
    for (id, x) in [(2, 50.0), (3, 150.0)] {
        let vp = Viewport {
            center: Vec3::new(x, 100.0, 0.0),
            width: 40.0,
            height: 20.0,
            view_center: Vec2::new(30.0, 8.0),
            view_height: 20.0,
            id,
            on: true,
            ..Viewport::default()
        };
        d.add(&layout, Common::default(), EntityKind::Viewport(vp)).unwrap();
    }
    let s = String::from_utf8(plotter::plot(&d, &layout, &json!({ "output": "svg" })).unwrap()).unwrap();
    assert_eq!((attrs(&s, "image", "href").len(), attrs(&s, "use", "href").len()), (1, 2), "{s}");
    // The width and height of each clip outline: the picture's own and the viewport's.
    let mut sizes: Vec<(i64, i64)> = Vec::new();
    for outline in attrs(&s, "polygon", "points") {
        let p: Vec<Vec2> = numbers(outline).chunks(2).map(|c| Vec2::new(c[0], c[1])).collect();
        let b = Bounds2::from_points(p);
        sizes.push((b.width().round() as i64, b.height().round() as i64));
    }
    assert_eq!(sizes, [(12, 3), (40, 20), (12, 3), (40, 20)]);
    assert_eq!(s.matches("<g ").count(), s.matches("</g>").count());
}

/// Images of one file at different brightness and contrast are each written as adjusted, and those
/// set alike share one picture.
#[test]
fn each_image_has_its_own_brightness_and_contrast() {
    let mut d = drawing(|_| {});
    for (brightness, contrast) in [(80, 50), (80, 50), (50, 90)] {
        let of = drawing(|i| (i.brightness, i.contrast) = (brightness, contrast));
        let image = of.model.iter().next().unwrap().kind.clone();
        d.add(&Space::Model, Common::default(), image).unwrap();
    }
    let s = svg::export(&d, &Space::Model);
    let pictures: Vec<Vec<u8>> = attrs(&s, "image", "href")
        .iter()
        .map(|href| {
            let png = craft_mime::base64::STANDARD.decode(href.strip_prefix("data:image/png;base64,").unwrap()).unwrap();
            craft_image_codecs::decode(&png).unwrap().to_rgba8().to_vec()
        })
        .collect();
    assert_eq!(pictures.len(), 3, "as attached, brighter (shared by two) and more contrast");
    assert!(pictures[0] != pictures[1] && pictures[1] != pictures[2] && pictures[0] != pictures[2]);
    let used = attrs(&s, "use", "href");
    assert!(used.len() == 4 && used[1] == used[2] && used[0] != used[1] && used[3] != used[1], "{used:?}");
}
