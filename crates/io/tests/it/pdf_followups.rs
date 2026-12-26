//! Plot follow-ups (#626): model-space plots use the plot device's paper margins, PNG and SVG
//! plots draw plot style ends, joins and fills as PDF does, and hyperlinks a drawing file gives
//! its entities (`PE_URL` extended data) become PDF link annotations.

use cadcraft_doc::{Common, Drawing, EndStyle, EntityKind, Hatch, HatchLoop, Line, PlotStyle, PlotStyleTable, Space};
use cadcraft_geom::{PolyVertex, Vec2, Vec3};
use cadcraft_io::{plotter, read_dxf, write_dxf};
use serde_json::{Value, json};

fn line(d: &mut Drawing, a: (f64, f64), b: (f64, f64)) {
    let k = EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) });
    d.add(&Space::Model, Common::default(), k).unwrap();
}

fn pdf_doc(d: &Drawing, opts: Value) -> crate::pdf_read::Doc {
    let mut o = json!({"compress": false});
    if let (Some(m), Some(e)) = (o.as_object_mut(), opts.as_object()) {
        m.extend(e.clone());
    }
    crate::pdf_read::read(&plotter::plot(d, &Space::Model, &o).unwrap())
}

/// The plot area's clip rectangle (`x y w h`) of the first page.
fn clip(doc: &crate::pdf_read::Doc) -> Vec<f64> {
    crate::pdf_read::clip_rect(doc.content()).map(|r| vec![r[0], r[1], r[2] - r[0], r[3] - r[1]]).unwrap_or_default()
}

/// The link targets of the first page.
fn uris(doc: &crate::pdf_read::Doc) -> Vec<String> {
    doc.pages[0].links.iter().map(|l| l.uri.clone()).collect()
}

#[test]
fn model_space_pdf_uses_the_device_margins() {
    let mut d = Drawing::new_metric();
    line(&mut d, (0.0, 0.0), (100.0, 50.0));
    let mm = 72.0 / 25.4;
    // No device: the page setup's printable area, as before.
    let plain = clip(&pdf_doc(&d, json!({})));
    assert!(plain.first().is_some_and(|x| (x - 20.0 * mm).abs() > 1.0), "{plain:?}");
    // A device paper with 20 mm margins: the printable area starts 20 mm in.
    let r = clip(&pdf_doc(&d, json!({"width": 210, "height": 297, "margins": [20, 20, 20, 20]})));
    assert_eq!(r.len(), 4, "{r:?}");
    assert!((r[0] - 20.0 * mm).abs() < 0.01 && (r[1] - 20.0 * mm).abs() < 0.01, "{r:?}");
    let (w, h) = (r[2].min(r[3]), r[2].max(r[3]));
    assert!((w - 170.0 * mm).abs() < 0.01 && (h - 257.0 * mm).abs() < 0.01, "{r:?}");
    // Hostile margins are ignored.
    for bad in [json!([1e9, 0, 0, 0]), json!([1, 2, 3]), json!("wide"), json!([f64::NAN, 1, 1, 1])] {
        assert_eq!(clip(&pdf_doc(&d, json!({"margins": bad}))), plain, "{bad}");
    }
}

/// A drawing with two lines in a 2 mm wide style with round ends, and a plot style table holding it.
fn styled() -> Drawing {
    let mut d = Drawing::new_metric();
    line(&mut d, (0.0, 0.0), (100.0, 0.0));
    line(&mut d, (0.0, 40.0), (100.0, 60.0));
    let round = PlotStyle { name: "Round".into(), lineweight: Some(200), end: EndStyle::Round, ..PlotStyle::default() };
    d.plot_style_tables.push(PlotStyleTable::named("round.stb", "", vec![round]));
    let hs: Vec<_> = d.model.iter().map(|e| e.handle).collect();
    for h in hs {
        d.modify_entity(h, |e| e.common.plot_style = "Round".into()).unwrap();
    }
    d
}

#[test]
fn png_and_svg_plots_draw_plot_style_ends() {
    let d = styled();
    let png = |table: &str| plotter::plot(&d, &Space::Model, &json!({"output": "png", "resolution": 72, "plotStyleTable": table})).unwrap();
    assert_ne!(png("round.stb"), png("None"), "round ends change the image");

    let svg = |table: &str| String::from_utf8(plotter::plot(&d, &Space::Model, &json!({"output": "svg", "plotStyleTable": table})).unwrap()).unwrap();
    let plain = svg("None");
    assert!(plain.contains("<polyline") && !plain.contains("<path"), "{plain}");
    let round = svg("round.stb");
    assert!(round.contains("<path") && !round.contains("<polyline"), "wide lines with round ends are outlines: {round}");
}

/// DXF text of `d` with `PE_URL` extended data on each LINE, one URL per line in order.
fn with_pe_urls(d: &Drawing, urls: &[&str]) -> String {
    let text = write_dxf(d);
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let mut out: Vec<String> = Vec::new();
    let mut urls = urls.iter();
    let mut in_line = false;
    // Extended data goes last in an entity, before the next `0` group.
    for pair in lines.chunks(2) {
        let [code, value] = pair else { continue };
        if *code == "0" {
            if in_line && let Some(url) = urls.next() {
                for (c, v) in [("1001", "PE_URL"), ("1000", url), ("1002", "{"), ("1000", "A link"), ("1002", "}")] {
                    out.push(c.to_string());
                    out.push(v.to_string());
                }
            }
            in_line = *value == "LINE";
        }
        out.push(code.to_string());
        out.push(value.to_string());
    }
    out.join("\n") + "\n"
}

#[test]
fn pe_url_hyperlinks_become_link_annotations() {
    let mut d = Drawing::new_metric();
    line(&mut d, (0.0, 0.0), (100.0, 0.0));
    line(&mut d, (0.0, 20.0), (100.0, 20.0));
    line(&mut d, (0.0, 40.0), (100.0, 40.0));
    let text = with_pe_urls(&d, &["https://example.com/plan", "javascript:alert(1)", "data:text/html,x"]);
    assert_eq!(text.matches("PE_URL").count(), 3, "the test drawing carries the links");
    let read = read_dxf(text.as_bytes()).unwrap();
    let pdf = uris(&pdf_doc(&read, json!({})));
    assert_eq!(pdf, ["https://example.com/plan"], "only the web link");
    // Turned off, and given explicitly for the same object (the explicit one wins).
    assert!(uris(&pdf_doc(&read, json!({"hyperlinks": false}))).is_empty());
    let first = read.model.iter().next().unwrap().handle.hex();
    let own = uris(&pdf_doc(&read, json!({"links": [{"handle": first, "url": "https://example.org/own"}]})));
    assert!(own.contains(&"https://example.org/own".to_string()) && !own.contains(&"https://example.com/plan".to_string()), "{own:?}");
}

/// Only web and mail targets become links: a drawing's links to files, network shares, other
/// protocols and relative targets are left out of the plot, and so is one given in the plot
/// options. A web address written without a scheme links over https.
#[test]
fn pe_url_links_to_files_and_shares_are_left_out() {
    let urls = [
        "https://example.com/plan",
        "mailto:office@example.com",
        "www.example.com/site",
        "file:///C:/plans/site.dwg",
        "\\\\fileserver\\plans\\site.dwg",
        "smb://fileserver/plans/site.dwg",
        "otherapp://open?file=site.dwg",
        "sheet2.pdf",
    ];
    let mut d = Drawing::new_metric();
    let mut y = 0.0;
    for _ in urls {
        line(&mut d, (0.0, y), (100.0, y));
        y += 20.0;
    }
    let text = with_pe_urls(&d, &urls);
    assert_eq!(text.matches("PE_URL").count(), urls.len(), "the test drawing carries the links");
    let read = read_dxf(text.as_bytes()).unwrap();
    let mut pdf = uris(&pdf_doc(&read, json!({})));
    pdf.sort();
    assert_eq!(pdf, ["https://example.com/plan", "https://www.example.com/site", "mailto:office@example.com"], "only web and mail links");
    // A file given in the plot options replaces the object's web link and is left out too.
    let first = read.model.iter().next().unwrap().handle.hex();
    let own = uris(&pdf_doc(&read, json!({"links": [{"handle": first, "url": "file:///C:/plans/site.dwg"}]})));
    assert!(own.len() == 2 && own.iter().all(|u| !u.starts_with("file:")), "{own:?}");
}

/// A small arc plots smooth: its chords stay within a dot of a 2400 dpi plotter of the circle (#4615).
#[test]
fn a_small_circle_plots_without_flats() {
    let mut d = Drawing::new_metric();
    let r = 3.0;
    let k = EntityKind::Circle(cadcraft_doc::Circle { center: Vec3::ZERO, radius: r });
    d.add(&Space::Model, Common::default(), k).unwrap();
    let doc = pdf_doc(&d, json!({"fit": false, "scale": 1.0}));
    let mm = 72.0 / 25.4;
    let pts: Vec<(f64, f64)> = crate::pdf_read::drawn(doc.content())
        .iter()
        .filter(|o| matches!(o.op.as_str(), "m" | "l"))
        .map(|o| (o.nums[0] / mm, o.nums[1] / mm))
        .collect();
    let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
    let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
    assert!(pts.len() > 2 && (x1 - x0 - 2.0 * r).abs() < 0.1, "the circle at its size: {pts:?}");
    let c = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let dot = 25.4 / 2400.0;
    for w in pts.windows(2) {
        let mid = ((w[0].0 + w[1].0) / 2.0 - c.0, (w[0].1 + w[1].1) / 2.0 - c.1);
        assert!(r - mid.0.hypot(mid.1) < dot, "a flat of {} mm", r - mid.0.hypot(mid.1));
    }
}

/// A solid hatch of thousands of small discs is still filled: at the plot's own tolerance its arcs have
/// more edges than a fill takes (#4615).
#[test]
fn a_hatch_of_thousands_of_discs_is_filled() {
    let mut d = Drawing::new_metric();
    let arc = |x: f64, y: f64| PolyVertex { bulge: 1.0, ..PolyVertex::new(Vec2::new(x, y)) };
    let disc = |i: usize| {
        let (x, y) = ((i % 80) as f64 * 7.0, (i / 80) as f64 * 7.0);
        HatchLoop { vertices: vec![arc(x - 3.0, y), arc(x + 3.0, y)], outer: true, boundary_flags: None, sources: vec![] }
    };
    let hatch = Hatch {
        origin: Vec2::ZERO,
        pattern: "SOLID".into(),
        solid: true,
        loops: (0..4000).map(disc).collect(),
        scale: 1.0,
        angle: 0.0,
        associative: false,
        style: 0,
        elevation: 0.0,
        gradient: None,
        background: None,
        pattern_lines: vec![],
        pixel_size: None,
    };
    d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch)).unwrap();
    let doc = pdf_doc(&d, json!({"fit": false, "scale": 1.0, "paper": "A1"}));
    assert!(crate::pdf_read::drawn(doc.content()).iter().any(|o| o.op.starts_with('f')), "nothing filled");
}

#[test]
fn frame_pdf_rotates_portrait_printer_margins() {
    let mut d = Drawing::new_metric();
    line(&mut d, (0.0, 0.0), (100.0, 50.0));

    let frame = json!({
        "window": [[0, 0], [100, 50]],
        "paper": "A4",
        "landscape": true
    });

    let actual = clip(&pdf_doc(
        &d,
        json!({
            "pages": [frame.clone()],
            "margins": [10, 20, 30, 40],
            "portraitMargins": true
        }),
    ));

    let expected = clip(&pdf_doc(
        &d,
        json!({
            "pages": [frame.clone()],
            "margins": [40, 10, 20, 30]
        }),
    ));

    let unrotated = clip(&pdf_doc(
        &d,
        json!({
            "pages": [frame],
            "margins": [10, 20, 30, 40]
        }),
    ));

    assert_eq!(actual.len(), 4);
    assert_ne!(expected, unrotated);
    assert_eq!(actual, expected);
}
