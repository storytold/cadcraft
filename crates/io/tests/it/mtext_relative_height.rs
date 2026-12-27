//! Synthetic title text: inline formatting must not inflate saved drawing extents.

use cadcraft_doc::{EntityKind, Space};

#[test]
fn centered_relative_height_mtext_stays_inside_the_drawing() {
    let contents = r"{\pxqc;\fArial|b1|i0|c0|p34;\H0.36588x;Example Machine Company LLC\H1.2147x;\P\fArial|b0|i0|c0|p34;\H0.68751x;Springfield, ST}";
    let source = format!(
        "0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nTITLE\n70\n0\n10\n0\n20\n0\n0\nMTEXT\n8\n0\n10\n0\n20\n0\n40\n0.2186\n41\n0\n71\n1\n1\n{contents}\n0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n17\n21\n11\n0\nINSERT\n8\n0\n2\nTITLE\n10\n14\n20\n2\n0\nENDSEC\n0\nEOF\n"
    );
    let drawing = cadcraft_io::read(source.as_bytes(), "relative.dxf").unwrap();
    let text = drawing
        .block("TITLE")
        .unwrap()
        .entities
        .iter()
        .find_map(|entity| match &entity.kind {
            EntityKind::MText(text) => Some(text),
            _ => None,
        })
        .unwrap();
    let layout = cadcraft_render::layout_mtext_entity(&drawing, text);
    assert!(layout.bounds.width() > 1.0 && layout.bounds.width() < 3.5, "{:?}", layout.bounds);
    assert!(layout.bounds.height() < text.height, "{:?}", layout.bounds);
    assert_eq!(layout.lines.len(), 2);
    let first_height = text.height * 0.36588;
    let second_height = first_height * 1.2147 * 0.68751;
    let split = -first_height - second_height / 2.0;
    let first = cadcraft_geom::Bounds2::from_points(layout.strokes.iter().flatten().copied().filter(|point| point.y > split));
    let second = cadcraft_geom::Bounds2::from_points(layout.strokes.iter().flatten().copied().filter(|point| point.y <= split));
    assert!(first.height() <= first_height * 1.5 && second.height() <= second_height * 1.5, "first: {first:?}, second: {second:?}");
    assert!(second.width() < first.width());
    assert!((first.center().x - second.center().x).abs() < first_height, "first: {first:?}, second: {second:?}");
    assert!(first.min.x >= text.insert.x && first.min.x < text.insert.x + first_height);
    let extents = drawing.extents(&Space::Model);
    assert!(extents.min.x >= 0.0 && extents.max.x <= 17.0 && extents.min.y >= 0.0 && extents.max.y <= 11.0, "{extents:?}");
    let saved = cadcraft_io::write(&drawing, "relative.dxf").unwrap();
    let saved = String::from_utf8(saved).unwrap();
    let lines: Vec<_> = saved.lines().map(str::trim).collect();
    let extmax = lines.iter().position(|line| *line == "$EXTMAX").unwrap();
    let max_x: f64 = lines[extmax + 2].parse().unwrap();
    assert!(max_x <= 17.0, "stored EXTMAX X = {max_x}");
}
