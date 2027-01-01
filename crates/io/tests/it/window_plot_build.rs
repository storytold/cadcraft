//! A window plot builds only the objects that reach the window (#1455): objects far from it leave
//! the written page unchanged, a wide line beside it still shows the part of its width inside, and
//! an object that draws past its measured box is kept.

use cadcraft_doc::{
    Attrib, Block, ClipBoundary, Common, DashElement, DimKind, Dimension, Drawing, Entity, EntityKind, HAlign, Handle, Hatch, HatchLoop, Insert,
    Line, Linetype, LwPolyline, MText, Point, RayLine, Space, Text, VAlign,
};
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

fn text(insert: (f64, f64), height: f64, value: &str) -> Text {
    Text {
        insert: Vec3::new(insert.0, insert.1, 0.0),
        align_pt: None,
        height,
        value: value.into(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: "Standard".into(),
        halign: HAlign::Left,
        valign: VAlign::Baseline,
        backwards: false,
        upside_down: false,
    }
}

fn attrib(text: Text) -> Attrib {
    Attrib {
        tag: "A".into(),
        text,
        invisible: false,
        constant: false,
        prompt: String::new(),
        props: Default::default(),
        multiline: None,
        modes: Default::default(),
    }
}

fn reference(block: &str, x: f64) -> Insert {
    Insert {
        block: block.into(),
        insert: Vec3::new(x, 0.0, 0.0),
        scale: Vec3::new(1.0, 1.0, 1.0),
        rotation: 0.0,
        attribs: vec![],
        cols: 1,
        rows: 1,
        col_spacing: 0.0,
        row_spacing: 0.0,
        clip: None,
    }
}

fn define(d: &mut Drawing, name: &str, kinds: Vec<EntityKind>) {
    let mut blk = Block::new(name);
    for (i, k) in kinds.into_iter().enumerate() {
        blk.entities.push(Entity::new(Handle(i as u64 + 1), k));
    }
    d.blocks.insert(name.into(), std::sync::Arc::new(blk));
}

/// An object outside the window (0,0)-(10,10) that draws into it, past the box
/// `cadcraft_doc::entity_bounds` measures or past the points it is defined by, with the drawing
/// set up for it.
type Overhanging = (&'static str, fn(&mut Drawing) -> (Common, EntityKind));

const OVERHANGING: [Overhanging; 9] = [
    ("a constant attribute longer than its tag", |d| {
        let value = Attrib { constant: true, ..attrib(text((0.0, 5.0), 1.0, &"M".repeat(50))) };
        define(d, "CONSTANT", vec![EntityKind::AttDef(value)]);
        (Common::default(), EntityKind::Insert(reference("CONSTANT", -20.0)))
    }),
    ("an invisible attribute shown by ATTMODE 2", |d| {
        d.header.set_i64("ATTMODE", 2);
        define(d, "INVISIBLE", vec![EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 0.0, 0.0) })]);
        let shown = Attrib { invisible: true, ..attrib(text((3.0, 5.0), 1.0, "HIDDEN")) };
        (Common::default(), EntityKind::Insert(Insert { attribs: vec![shown], ..reference("INVISIBLE", -20.0) }))
    }),
    ("the text of a dimension without a block", |_| {
        let dim = Dimension {
            kind: DimKind::Ordinate { x_type: false, rotation: 0.0 },
            defpt: Vec3::ZERO,
            text_mid: Vec3::ZERO,
            p13: Vec3::new(-12.0, 5.0, 0.0),
            p14: Vec3::new(-2.0, 5.0, 0.0),
            p15: Vec3::ZERO,
            p16: Vec3::ZERO,
            text: "ABCDEFGHIJKLMNOPQRSTUVWXYZ".into(),
            style: "Standard".into(),
            measurement: 0.0,
            text_rotation: 0.0,
            user_text_pos: false,
            block: None,
            overrides: Default::default(),
            assoc: Vec::new(),
            marks: Default::default(),
            insertion_point: Vec3::ZERO,
        };
        (Common::default(), EntityKind::Dimension(dim))
    }),
    ("the mitred corner of a wide polyline", |_| {
        let vertices = [(-20.0, 7.0), (-3.0, 5.0), (-20.0, 3.0)].map(|(x, y)| PolyVertex::new(Vec2::new(x, y))).to_vec();
        let wide = LwPolyline { vertices, closed: false, const_width: 1.0, elevation: 0.0, plinegen: false };
        (Common::default(), EntityKind::LwPolyline(wide))
    }),
    ("the text of a linetype", |d| {
        let gas = DashElement { text: Some("GAS".into()), style: Some("Standard".into()), scale: 5.0, ..DashElement::dash(-12.0) };
        d.linetypes.push(Linetype {
            name: "GAS".into(),
            description: String::new(),
            pattern: vec![DashElement::dash(5.0), gas, DashElement::dash(-2.0)],
        });
        let below = Line { a: Vec3::new(-10.0, -2.0, 0.0), b: Vec3::new(30.0, -2.0, 0.0) };
        (Common { linetype: "GAS".into(), ..Default::default() }, EntityKind::Line(below))
    }),
    ("the figure of a point", |d| {
        // PDMODE 3 is a cross; it is four units wide.
        d.header.set_i64("PDMODE", 3);
        d.header.set_f64("PDSIZE", 4.0);
        (Common::default(), EntityKind::Point(Point { p: Vec3::new(-1.0, 5.0, 0.0), angle: 0.0 }))
    }),
    ("the lower lines of wrapped MTEXT", |_| {
        let wrapped = MText {
            insert: Vec3::new(1.0, 14.0, 0.0),
            height: 1.0,
            width: 6.0,
            attach: 1,
            rotation: 0.0,
            style: "Standard".into(),
            contents: "alpha beta gamma delta epsilon zeta eta theta".into(),
            line_spacing: 1.0,
            line_spacing_exact: false,
            columns: None,
            background: None,
        };
        (Common::default(), EntityKind::MText(wrapped))
    }),
    ("the plotted frame of a clipped reference", |d| {
        d.header.set_i64("XCLIPFRAME", 1);
        define(d, "CLIPPED", vec![EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(1.0, 1.0, 0.0) })]);
        let clip = ClipBoundary::new(vec![Vec2::new(-1.0, -1.0), Vec2::new(25.0, 5.0)]);
        (Common::default(), EntityKind::Insert(Insert { clip: Some(clip), ..reference("CLIPPED", -20.0) }))
    }),
    ("a construction line", |_| (Common::default(), EntityKind::XLine(RayLine { base: Vec3::new(-50.0, 5.0, 0.0), dir: Vec3::new(1.0, 0.1, 0.0) }))),
];

#[test]
fn what_draws_past_its_box_into_the_window_plots() {
    // Each object on its own, then in a block and in a block of that block.
    for (what, object) in OVERHANGING {
        for depth in 0..3 {
            // Both drawings are set up alike, so that only the object itself can differ.
            let page = |shown: bool| {
                let mut d = drawing();
                let (mut common, mut kind) = object(&mut d);
                for level in 0..depth {
                    let name = format!("LEVEL{level}");
                    let mut blk = Block::new(&name);
                    blk.entities.push(Entity { handle: Handle(1), common, kind });
                    d.blocks.insert(name.clone(), std::sync::Arc::new(blk));
                    (common, kind) = (Common::default(), EntityKind::Insert(reference(&name, 0.0)));
                }
                if shown {
                    d.add(&Space::Model, common, kind).unwrap();
                }
                window_pdf(&d)
            };
            assert_ne!(page(true), page(false), "{what}, {depth} blocks deep");
        }
    }
}
