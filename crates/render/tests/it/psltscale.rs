//! PSLTSCALE: model-space linetypes seen through a layout viewport (issue #257). MSLTSCALE: those on
//! the model tab.

use cadcraft_doc::{Common, Drawing, EntityKind, Line, Space, Viewport, library};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_render::{Kind, Options, VIEWPORT_CONTENT, build, build_entities_in, build_plot};

/// A metric drawing with a 1000-unit DASHED line (pattern 0.5 on, 0.25 off) in model space,
/// seen through a 1:100 viewport on Layout1.
fn drawing(psltscale: i64) -> Drawing {
    let mut d = Drawing::new_metric();
    d.header.set_i64("PSLTSCALE", psltscale);
    d.linetypes.extend(library::standard_linetypes().into_iter().filter(|l| l.name == "DASHED"));
    let dashed = Common { linetype: "DASHED".into(), ..Default::default() };
    d.add(&Space::Model, dashed, EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(1000.0, 0.0, 0.0) })).unwrap();
    // 190 x 90 paper units showing a model window 9000 high: scale 1:100.
    let vp = Viewport {
        center: Vec3::new(105.0, 55.0, 0.0),
        width: 190.0,
        height: 90.0,
        view_center: Vec2::new(500.0, 0.0),
        view_height: 9000.0,
        id: 2,
        locked: false,
        frozen_layers: Vec::new(),
        layer_colors: Vec::new(),
        clip: None,
        on: true,
        ucs: None,
        ucs_per_viewport: false,
        from_below: false,
        extra: Vec::new(),
        twist: 0.0,
    };
    d.add(&Space::Paper("Layout1".into()), Common::default(), EntityKind::Viewport(vp)).unwrap();
    d
}

/// Lengths (paper units) of the dashes drawn inside the viewport.
fn dash_lengths(d: &Drawing) -> Vec<f64> {
    let l = build(d, &Space::Paper("Layout1".into()), &Options::default());
    l.prims
        .iter()
        .filter(|p| p.handle == VIEWPORT_CONTENT && p.kind == Kind::Polyline)
        .map(|p| l.points(p).windows(2).map(|w| w[0].dist(w[1])).sum())
        .collect()
}

#[test]
fn psltscale_on_keeps_paper_dash_length() {
    let dashes = dash_lengths(&drawing(1));
    // 1000 model units = 10 paper units; 0.75-unit pattern on paper → about 13 dashes of 0.5
    // (centred on the line: the first and last may be shorter).
    assert!((12..=15).contains(&dashes.len()), "{} dashes", dashes.len());
    assert!(dashes.iter().skip(1).take(dashes.len() - 2).all(|l| (l - 0.5).abs() < 1e-6), "{dashes:?}");
}

#[test]
fn psltscale_off_scales_dashes_with_the_viewport() {
    let dashes = dash_lengths(&drawing(0));
    // Model-space dash length 0.5, shrunk 100x by the viewport.
    assert!(dashes.len() > 1000, "{} dashes", dashes.len());
    assert!(dashes.iter().skip(1).take(dashes.len() - 2).all(|l| (l - 0.005).abs() < 1e-6));
}

#[test]
fn model_space_ignores_psltscale() {
    let d = drawing(1);
    let l = build(&d, &Space::Model, &Options::default());
    // The second dash (the first is cut where the centred pattern meets the line's start).
    let second = l.prims.iter().filter(|p| p.kind == Kind::Polyline).nth(1).map(|p| l.points(p).to_vec()).unwrap();
    assert!((second[0].dist(second[1]) - 0.5).abs() < 1e-9);
}

/// [`drawing`] at an annotation scale of 1:50 with MSLTSCALE `on`, and `more` copies of its line.
fn at_1_50(on: i64, more: usize) -> Drawing {
    let mut d = drawing(1);
    d.header.set_str("CANNOSCALE", "1:50");
    d.header.set_i64("MSLTSCALE", on);
    let line = d.model.iter().next().unwrap().as_ref().clone();
    for _ in 0..more {
        d.add(&Space::Model, line.common.clone(), line.kind.clone()).unwrap();
    }
    d
}

/// The longest dash of a list.
fn longest(l: &cadcraft_render::DisplayList) -> f64 {
    let dashes = l.prims.iter().filter(|p| p.kind == Kind::Polyline);
    dashes.map(|p| l.points(p).windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).fold(0.0, f64::max)
}

/// With MSLTSCALE on, a line's dashes on the model tab are 50 times as long at 1:50: drawn alone,
/// among enough lines for the build on all cores, plotted, and as a preview while it is dragged.
#[test]
fn msltscale_scales_every_picture_of_model_space_alike() {
    let opts = Options::default();
    for (on, dash) in [(1, 25.0), (0, 0.5)] {
        let d = at_1_50(on, 0);
        let ents = || d.model.iter().map(|e| e.as_ref());
        let pictures = [
            ("on screen", build(&d, &Space::Model, &opts)),
            ("on all cores", build(&at_1_50(on, 600), &Space::Model, &opts)),
            ("plotted", build_plot(&d, &Space::Model, &opts)),
            ("dragged", build_entities_in(&d, &Space::Model, ents(), &opts)),
        ];
        for (what, l) in pictures {
            assert!((longest(&l) - dash).abs() < 1e-6, "MSLTSCALE {on}, {what}: {}", longest(&l));
        }
        // On a layout the annotation scale has no part in it.
        assert!((longest(&build_entities_in(&d, &Space::Paper("Layout1".into()), ents(), &opts)) - 0.5).abs() < 1e-6);
    }
}

#[test]
fn msltscale_leaves_the_view_through_a_viewport_to_psltscale() {
    assert_eq!(dash_lengths(&at_1_50(1, 0)), dash_lengths(&at_1_50(0, 0)));
}
