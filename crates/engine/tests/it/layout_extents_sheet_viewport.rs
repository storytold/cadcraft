//! A layout's own paper-space viewport (id 1, the sheet itself) is not content: some programs
//! store its frame centred on 0,0 whatever the sheet, which must not stretch the layout's extents
//! (EXTMIN/EXTMAX) or ZOOM Extents (#3903).

use cadcraft_doc::Space;
use cadcraft_engine::Session;
use serde_json::json;

/// A viewport record: paper-space centre `c`, size `w` x `h`, id `id`.
fn viewport(id: u32, c: (f64, f64), w: f64, h: f64) -> String {
    format!(
        "0\nVIEWPORT\n5\n{handle:X}\n67\n1\n8\n0\n10\n{}\n20\n{}\n30\n0\n40\n{w}\n41\n{h}\n68\n1\n69\n{id}\n12\n50\n22\n50\n45\n100\n",
        c.0,
        c.1,
        handle = 0x100 + id
    )
}

fn line(a: (f64, f64), b: (f64, f64)) -> String {
    format!("0\nLINE\n67\n1\n8\n0\n10\n{}\n20\n{}\n30\n0\n11\n{}\n21\n{}\n31\n0\n", a.0, a.1, b.0, b.1)
}

/// Model line 0,0 to 10,10; a layout with the sheet's own viewport centred on 0,0 and larger than
/// the sheet, a user viewport reaching past the right edge, and a rectangle 0,0 to 400,280.
fn session() -> (Session, String) {
    let mut dxf = String::from("0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n10\n21\n10\n31\n0\n");
    dxf += &viewport(1, (0.0, 0.0), 639.0, 282.0);
    dxf += &viewport(2, (300.0, 140.0), 300.0, 100.0);
    for (a, b) in [((0.0, 0.0), (400.0, 0.0)), ((400.0, 0.0), (400.0, 280.0)), ((400.0, 280.0), (0.0, 280.0)), ((0.0, 280.0), (0.0, 0.0))] {
        dxf += &line(a, b);
    }
    dxf += "0\nENDSEC\n0\nEOF\n";
    let mut s = Session::new();
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    let name = d.layouts.first().expect("a layout").name.clone();
    s.open_drawing(d, "sheet.dxf", None);
    s.viewport_px = (1600.0, 900.0);
    (s, name)
}

#[test]
fn the_sheets_own_viewport_does_not_stretch_the_layout_extents() {
    let (s, name) = session();
    let d = s.doc().unwrap();
    let paper = d.extents(&Space::Paper(name));
    // The rectangle and the user viewport's frame (to x = 450) count; the id 1 frame (to -319.5) does not.
    assert!(paper.min.x >= -1e-9 && paper.min.y >= -1e-9, "{paper:?}");
    assert!(paper.max.x >= 450.0 - 1e-9 && paper.max.y >= 280.0 - 1e-9, "{paper:?}");
    // Model space is as it was.
    let model = d.extents(&Space::Model);
    assert!(model.max.x < 20.0 && model.min.x > -1.0, "{model:?}");
}

#[test]
fn extmin_and_zoom_extents_on_a_layout_fit_its_content() {
    let (mut s, name) = session();
    s.execute("layout.set", &json!({"name": name})).unwrap();
    let min = s.execute("getvar", &json!({"name": "EXTMIN"})).unwrap()["value"].clone();
    assert!(min[0].as_f64().unwrap() >= -1e-9 && min[1].as_f64().unwrap() >= -1e-9, "{min}");
    s.execute("zoom", &json!({"mode": "extents"})).unwrap();
    let v = s.state().unwrap().view();
    // The content is 450 x 280: the view is about that tall, not the 420 the id 1 frame would need.
    assert!(v.height >= 280.0 && v.height < 280.0 * 1.2, "{v:?}");
    assert!(v.center.x > 150.0 && v.center.y > 100.0, "{v:?}");
}

/// The layout of [`session`] with a point drawn as a figure sized by the view (PDMODE 3,
/// PDSIZE 0) and a circle on the sheet, and the sheet's own viewport at `c`, `w` x `h`.
fn plotted_layout(c: (f64, f64), w: f64, h: f64) -> Vec<u8> {
    let mut dxf = String::from("0\nSECTION\n2\nHEADER\n9\n$PDMODE\n70\n3\n9\n$PDSIZE\n40\n0\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
    dxf += &viewport(1, c, w, h);
    dxf += &viewport(2, (300.0, 140.0), 300.0, 100.0);
    for (a, b) in [((0.0, 0.0), (400.0, 0.0)), ((400.0, 0.0), (400.0, 280.0)), ((400.0, 280.0), (0.0, 280.0)), ((0.0, 280.0), (0.0, 0.0))] {
        dxf += &line(a, b);
    }
    dxf += "0\nPOINT\n67\n1\n8\n0\n10\n100\n20\n200\n30\n0\n0\nCIRCLE\n67\n1\n8\n0\n10\n100\n20\n100\n30\n0\n40\n60\n";
    dxf += "0\nENDSEC\n0\nEOF\n";
    let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
    let name = d.layouts.first().expect("a layout").name.clone();
    cadcraft_io::plotter::plot(&d, &Space::Paper(name), &json!({"output": "png", "fit": true})).unwrap()
}

#[test]
fn a_fitted_plot_of_a_layout_does_not_depend_on_the_sheets_own_viewport() {
    // The plot is fitted to what is drawn, and the sheet's own viewport draws nothing. The point
    // figure is sized by the layout's extents, though: with the frame far off the sheet it must
    // come out as with the frame on the sheet.
    let stray = plotted_layout((0.0, 0.0), 639.0, 282.0);
    let on_sheet = plotted_layout((200.0, 140.0), 400.0, 280.0);
    assert!(stray == on_sheet, "the two plots differ");
}
