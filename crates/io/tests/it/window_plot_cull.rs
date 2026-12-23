//! A window plot builds only the objects that reach the window (#1455): objects far from it leave
//! the written page unchanged, and a wide line beside it still shows the part of its width inside.

use cadcraft_doc::{Common, Drawing, EntityKind, Hatch, HatchLoop, Line, Space};
use cadcraft_geom::{Bounds2, PolyVertex, Vec2, Vec3};
use cadcraft_io::{PdfOptions, pdf};

fn line(d: &mut Drawing, a: (f64, f64), b: (f64, f64)) {
    d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })).unwrap();
}

fn drawing() -> Drawing {
    let mut d = Drawing::new_imperial();
    d.linetypes.extend(cadcraft_doc::library::standard_linetypes());
    line(&mut d, (1.0, 1.0), (9.0, 8.0));
    line(&mut d, (2.0, 9.0), (30.0, 9.5));
    d
}

fn window_pdf(d: &Drawing) -> Vec<u8> {
    let window = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
    pdf(d, &Space::Model, &PdfOptions { window: Some(window), ..PdfOptions::default() }).unwrap()
}

#[test]
fn far_objects_leave_a_window_page_unchanged() {
    let a = drawing();
    let mut far = a.clone();
    for i in 0..1000 {
        let y = 5000.0 + i as f64;
        far.add(
            &Space::Model,
            Common { linetype: "DASHED".into(), ..Default::default() },
            EntityKind::Line(Line { a: Vec3::new(5000.0, y, 0.0), b: Vec3::new(5400.0, y + 3.0, 0.0) }),
        )
        .unwrap();
    }
    assert_eq!(window_pdf(&far), window_pdf(&a));
}

#[test]
fn a_wide_line_beside_the_window_still_plots() {
    // Full size, in inches: the line runs 0.9 mm right of the window and is 2.11 mm wide.
    let window = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0));
    let page = |d: &Drawing| pdf(d, &Space::Model, &PdfOptions { window: Some(window), fit: Some(false), ..PdfOptions::default() }).unwrap();
    let a = drawing();
    let mut wide = a.clone();
    let x = 1.0 + 0.9 / 25.4;
    wide.add(
        &Space::Model,
        Common { lineweight: cadcraft_doc::Lineweight::Mm100(211), ..Default::default() },
        EntityKind::Line(Line { a: Vec3::new(x, 0.0, 0.0), b: Vec3::new(x, 1.0, 0.0) }),
    )
    .unwrap();
    assert_ne!(page(&wide), page(&a));
}

#[test]
fn a_layout_window_plot_at_a_set_scale_keeps_hatch_patterns() {
    // The layout's page setup plots a window away from the paper's corner, not fitted to the page:
    // the pattern lines are generated where the window is.
    let space = Space::Paper("Layout1".into());
    let page = |hatched: bool, scale: f64| {
        let mut d = Drawing::new_imperial();
        let layout = d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap();
        layout.page.plot_area = "window".into();
        layout.page.plot_window = [100.0, 100.0, 110.0, 110.0];
        (layout.page.scale_to_fit, layout.page.scale) = (false, scale);
        if hatched {
            let vertices = [(101.0, 101.0), (109.0, 101.0), (109.0, 109.0), (101.0, 109.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
            let hatch = Hatch {
                pattern: "ANSI31".into(),
                solid: false,
                loops: vec![HatchLoop { vertices, outer: true, boundary_flags: None, sources: Vec::new() }],
                scale: 4.0,
                angle: 0.0,
                associative: false,
                style: 0,
                elevation: 0.0,
                gradient: None,
                origin: Vec2::ZERO,
                background: None,
                pattern_lines: Vec::new(),
                pixel_size: None,
            };
            d.add(&space, Common::default(), EntityKind::Hatch(hatch)).unwrap();
        }
        pdf(&d, &space, &PdfOptions::default()).unwrap()
    };
    for scale in [0.5, 1.0] {
        assert_ne!(page(true, scale), page(false, scale), "scale {scale}");
    }
}

#[test]
fn far_block_contents_leave_a_window_page_unchanged() {
    // A block reference over the window whose block also holds geometry far from it.
    let page = |far: bool| {
        let mut d = drawing();
        let mut blk = cadcraft_doc::Block::new("PLAN");
        let mut add = |a: (f64, f64), b: (f64, f64)| {
            let h = cadcraft_doc::Handle(blk.entities.len() as u64 + 1);
            blk.entities.push(cadcraft_doc::Entity::new(h, EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })));
        };
        add((3.0, 3.0), (6.0, 4.0));
        if far {
            for i in 0..200 {
                let y = 3000.0 + f64::from(i);
                add((3000.0, y), (3400.0, y + 3.0));
            }
        }
        d.blocks.insert("PLAN".into(), std::sync::Arc::new(blk));
        let ins = cadcraft_doc::Insert {
            block: "PLAN".into(),
            insert: Vec3::new(0.0, 0.0, 0.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: vec![],
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        d.add(&Space::Model, Common::default(), EntityKind::Insert(ins)).unwrap();
        window_pdf(&d)
    };
    assert_eq!(page(true), page(false));
    assert_ne!(page(false), window_pdf(&drawing()), "the near block contents plot");
}

#[test]
fn a_turned_view_keeps_what_the_window_shows() {
    // The view is turned about a point far from the window: the window and the objects are compared
    // before the turn, so what is in the window plots and what is far from it leaves no trace.
    let window = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
    let options =
        PdfOptions { window: Some(window), model_view: Some((std::f64::consts::FRAC_PI_4, Vec2::new(500.0, 0.0))), ..PdfOptions::default() };
    let page = |d: &Drawing| pdf(d, &Space::Model, &options).unwrap();
    let a = drawing();
    let mut far = a.clone();
    line(&mut far, (5000.0, 5000.0), (5400.0, 5003.0));
    assert_eq!(page(&far), page(&a));
    let mut near = a.clone();
    line(&mut near, (4.0, 9.0), (6.0, 2.0));
    assert_ne!(page(&near), page(&a));
}

#[test]
fn a_window_in_turned_view_coordinates_keeps_what_it_shows() {
    // The window is given in the view, turned an eighth about (500, 0): what it shows lies elsewhere
    // in the drawing's own coordinates.
    let (twist, centre) = (std::f64::consts::FRAC_PI_4, Vec2::new(500.0, 0.0));
    let window = Bounds2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
    let options = PdfOptions { window: Some(window), window_in_view: true, model_view: Some((twist, centre)), ..PdfOptions::default() };
    let page = |d: &Drawing| pdf(d, &Space::Model, &options).unwrap();
    let world = |x: f64, y: f64| {
        let p = centre + (Vec2::new(x, y) - centre).rotate(-twist);
        (p.x, p.y)
    };
    let a = drawing();
    let mut shown = a.clone();
    line(&mut shown, world(3.0, 4.0), world(7.0, 6.0));
    assert_ne!(page(&shown), page(&a));
    let mut far = a.clone();
    line(&mut far, world(3000.0, 4.0), world(3007.0, 6.0));
    assert_eq!(page(&far), page(&a));
}
