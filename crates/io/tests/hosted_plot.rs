#![cfg(windows)]

use cadcraft_doc::{Common, Drawing, EntityKind, Layout, Line, PageSetup, Space};
use cadcraft_geom::Vec3;
use cadcraft_io::{pdf, winprint};

#[test]
fn plot_ordered_real_layouts_through_the_selected_file_queue() {
    let queue = std::env::var("CADCRAFT_TEST_QUEUE").expect("disposable file-output queue");
    let media = std::env::var("CADCRAFT_PLOT_MEDIA").unwrap();
    let output = std::path::PathBuf::from(std::env::var_os("CADCRAFT_PLOT_OUTPUT").expect("plot evidence directory"));
    assert!(output.is_absolute());
    let (width, height) = match media.as_str() {
        "Letter" => (215.9, 279.4),
        "A4" => (210.0, 297.0),
        _ => panic!("unknown fixture medium"),
    };
    let mut drawing = Drawing::new_metric();
    let mut spaces = Vec::new();
    for sheet in 1..=3 {
        let name = format!("QA sheet {sheet}");
        let mut layout = Layout::new(&name, sheet + 10);
        layout.page = PageSetup {
            width_mm: width,
            height_mm: height,
            landscape: false,
            margins_mm: [0.0; 4],
            plot_area: "window".into(),
            plot_window: [0.0, 0.0, width, height],
            scale_to_fit: false,
            center: false,
            scale: 1.0,
            ..PageSetup::default()
        };
        drawing.layouts.push(layout);
        let space = Space::Paper(name);
        for bar in 1..=sheet {
            for stroke in 0..15 {
                let x = 35.0 * f64::from(bar) + f64::from(stroke) * 0.17;
                let geometry = Line { a: Vec3::new(x, 35.0, 0.0), b: Vec3::new(x, 225.0, 0.0) };
                drawing.add(&space, Common::default(), EntityKind::Line(geometry)).unwrap();
            }
        }
        spaces.push(space);
    }
    let bytes = pdf::pdf_sheets(&drawing, &spaces, &pdf::PdfOptions::default()).unwrap();
    std::fs::write(output.join(format!("{media}-source.pdf")), &bytes).unwrap();
    let receipt = winprint::print(&queue, &media, 1, "CadCraft numbered plot", &bytes).unwrap();
    println!("{media}: {receipt}");
}
