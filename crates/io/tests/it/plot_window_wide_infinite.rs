//! A wide XLINE or RAY that runs just beside a plot window still shows the part of its stroke
//! that lies inside the window in the PDF (#3087): the line is cut to the window before it is
//! given its width, so the cut has to leave room for the width.

use cadcraft_doc::{Common, Drawing, EntityKind, Lineweight, RayLine, Space};
use cadcraft_geom::Vec3;
use cadcraft_io::plotter;
use serde_json::json;

#[test]
fn a_wide_infinite_line_beside_the_window_keeps_its_edge_in_the_pdf() {
    // The window (0,0)-(60,100) fitted on A4 landscape is 1.9 mm a unit: a vertical line at
    // x = -0.1 runs 0.19 mm left of the window, and a 2.11 mm stroke reaches 0.86 mm into it.
    let beside = RayLine { base: Vec3::new(-0.1, 50.0, 0.0), dir: Vec3::new(0.0, 1.0, 0.0) };
    for kind in [EntityKind::XLine(beside.clone()), EntityKind::Ray(beside)] {
        let name = kind.type_name();
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common { lineweight: Lineweight::Mm100(211), ..Common::default() }, kind).unwrap();
        let o = json!({"compress": false, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": [[0, 0], [60, 100]]});
        let doc = crate::pdf_read::read(&plotter::plot(&d, &Space::Model, &o).unwrap());
        let clip = crate::pdf_read::clip_rect(doc.content()).unwrap();
        let path_xs: Vec<f64> =
            crate::pdf_read::drawn(doc.content()).iter().filter(|o| matches!(o.op.as_str(), "m" | "l")).map(|o| o.nums[0]).collect();
        // The centre line lies outside the page clip, which stays the window itself, and within
        // half the stroke's width of it.
        let half_width = 1.055 * 72.0 / 25.4;
        assert!(
            path_xs.iter().any(|x| *x < clip[0] && *x > clip[0] - half_width),
            "{name}: no stroke beside the window's left edge at {}: {path_xs:?}",
            clip[0]
        );
    }
}
