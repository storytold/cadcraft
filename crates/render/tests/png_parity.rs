//! The shared PNG writer preserves tiny-skia's straight-alpha export pixels.
#[test]
fn shared_png_matches_tiny_skia_for_premultiplied_pixels() {
    let pixmap =
        tiny_skia::Pixmap::from_vec(vec![0, 0, 0, 0, 32, 64, 96, 128, 1, 2, 3, 4, 255, 63, 9, 255], tiny_skia::IntSize::from_wh(4, 1).unwrap())
            .unwrap();
    let expected = tiny_skia::Pixmap::decode_png(&pixmap.encode_png().unwrap()).unwrap();
    let actual = tiny_skia::Pixmap::decode_png(&cadcraft_render::raster::encode_png(&pixmap).unwrap()).unwrap();
    assert_eq!(actual.data(), expected.data());
}

/// JPEG XL can't hold a side of one pixel: no bytes come back, so no caller writes a file.
#[test]
fn a_one_pixel_side_is_not_encoded_as_jpeg_xl() {
    let encode = |w, h| cadcraft_render::raster::encode_jxl(&tiny_skia::Pixmap::new(w, h).unwrap());
    assert!(encode(1, 5).is_none() && encode(5, 1).is_none());
    assert!(encode(2, 2).is_some_and(|jxl| jxl.starts_with(&[0xff, 0x0a])));
}
