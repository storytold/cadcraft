//! What is drawn for a dimension with a negative DIMLFAC (#4148): on a layout its number is scaled
//! by the absolute value; in model space, and so in a layout's viewport, it is not scaled.

use cadcraft_doc::{Common, DimKind, DimStyle, Dimension, Drawing, EntityKind, Space, Viewport};
use cadcraft_geom::{Vec2, Vec3};
use cadcraft_render::{Options, VIEWPORT_CONTENT, build, build_plot};

fn layout() -> Space {
    Space::Paper("Layout1".into())
}

/// A drawing with one 3 unit long dimension in `space`, its style's DIMLFAC `factor`, and a
/// viewport on Layout1 that shows it at 1:1 when it is in model space.
fn drawing(space: &Space, factor: f64) -> Drawing {
    let mut d = Drawing::new_imperial();
    d.dim_styles.push(DimStyle { name: "Scaled".into(), linear_factor: factor, ..DimStyle::default() });
    let dimension = Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(0.0, 1.0, 0.0),
        text_mid: Vec3::ZERO,
        p13: Vec3::ZERO,
        p14: Vec3::new(3.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Scaled".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    };
    d.add(space, Common::default(), EntityKind::Dimension(dimension)).unwrap();
    let viewport = Viewport {
        center: Vec3::new(5.0, 4.0, 0.0),
        width: 8.0,
        height: 6.0,
        view_center: Vec2::new(1.5, 0.5),
        view_height: 6.0,
        id: 2,
        locked: false,
        frozen_layers: Vec::new(),
        layer_colors: Vec::new(),
        clip: None,
        on: true,
        ucs: None,
        ucs_per_viewport: false,
        extra: Vec::new(),
        twist: 0.0,
        view_dir: cadcraft_geom::PLAN_DIR,
    };
    d.add(&layout(), Common::default(), EntityKind::Viewport(viewport)).unwrap();
    d
}

/// Every point drawn for the dimension (`in_viewport`: what the viewport shows, else the layout's
/// or model space's own objects) when `shown` is drawn, on screen and in a plot.
fn drawn(d: &Drawing, shown: &Space, in_viewport: bool) -> [Vec<Vec2>; 2] {
    [build(d, shown, &Options::default()), build_plot(d, shown, &Options::default())].map(|list| {
        let prims = list.prims.iter().filter(|p| (p.handle == VIEWPORT_CONTENT) == in_viewport);
        prims.flat_map(|p| list.points(p).to_vec()).collect()
    })
}

#[test]
fn a_layout_draws_the_number_scaled_by_the_absolute_dimlfac() {
    let points = |factor: f64| drawn(&drawing(&layout(), factor), &layout(), false);
    let (negative, scaled, unscaled) = (points(-25.0), points(25.0), points(1.0));
    assert!(!negative[0].is_empty() && !negative[1].is_empty());
    assert_ne!(scaled, unscaled, "75 and 3 are drawn differently");
    assert_eq!(negative, scaled, "DIMLFAC -25 reads 75 in paper space, as 25 does");
}

#[test]
fn model_space_and_a_viewport_draw_the_number_unscaled() {
    for (shown, in_viewport) in [(Space::Model, false), (layout(), true)] {
        let points = |factor: f64| drawn(&drawing(&Space::Model, factor), &shown, in_viewport);
        let (negative, scaled, unscaled) = (points(-25.0), points(25.0), points(1.0));
        assert!(!negative[0].is_empty() && !negative[1].is_empty(), "{shown:?}");
        assert_ne!(scaled, unscaled, "75 and 3 are drawn differently: {shown:?}");
        assert_eq!(negative, unscaled, "DIMLFAC -25 reads 3 in model space: {shown:?}");
    }
}
