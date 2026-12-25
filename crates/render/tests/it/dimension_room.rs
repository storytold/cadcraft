//! The room a dimension's box keeps for its text and arrows, against what is drawn of it.

use cadcraft_doc::{Common, DimKind, Dimension, Drawing, EntityKind, Space, entity_bounds};
use cadcraft_geom::{Bounds2, Vec3};
use cadcraft_render::{Options, build};

/// A drawing with one 4 m dimension as Revit writes them: the text 125 high by its text style
/// (`fixed`; 0 leaves it to DIMTXT), DIMTXT about as high, DIMASZ 0.52 and DIMSCALE 304.8.
fn drawing(fixed: f64) -> Drawing {
    let mut d = Drawing::new_metric();
    d.text_styles[0].height = fixed;
    let mut style = d.dim_style("Standard").unwrap().clone();
    style.text_style = d.text_styles[0].name.clone();
    style.text_height = if fixed > 0.0 { 127.9 } else { 125.0 / 304.8 };
    (style.arrow_size, style.scale) = (0.52, 304.8);
    let standard = d.dim_styles.iter().position(|s| s.name == "Standard").unwrap();
    d.dim_styles[standard] = style;
    let dimension = Dimension {
        kind: DimKind::Aligned,
        defpt: Vec3::new(4000.0, 700.0, 0.0),
        text_mid: Vec3::new(2000.0, 700.0, 0.0),
        p13: Vec3::ZERO,
        p14: Vec3::new(4000.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 4000.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        insertion_point: Vec3::ZERO,
        overrides: Default::default(),
        assoc: Vec::new(),
        marks: Default::default(),
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dimension)).unwrap();
    d
}

fn boxes(d: &Drawing) -> (Bounds2, Bounds2) {
    let e = d.model.iter().next().unwrap();
    (entity_bounds(d, e, 0), build(d, &Space::Model, &Options::default()).bounds)
}

/// A text style that fixes the height of the text fixes it in the box too. Scaled by DIMSCALE as
/// DIMTXT is, the box of a dimension was 195 m wide: every pick and crossing window in a
/// plan of them tested every dimension, and ZOOM Extents showed the plan small.
#[test]
fn a_fixed_text_height_is_not_scaled_in_the_box_of_a_dimension() {
    let (kept, drawn) = boxes(&drawing(125.0));
    assert!(kept.contains_box(&drawn), "{kept:?} holds {drawn:?}");
    assert!(kept.width() < 6000.0 && kept.height() < 2000.0, "{kept:?}");
}

/// Without one the box is what it was: DIMTXT times DIMSCALE.
#[test]
fn a_height_from_the_dimension_style_is_scaled() {
    let (kept, drawn) = boxes(&drawing(0.0));
    assert!(kept.contains_box(&drawn), "{kept:?} holds {drawn:?}");
    assert!((kept.width() - (4000.0 + 2.0 * 2.5 * 125.0)).abs() < 1e-6, "{kept:?}");
}

/// Extension lines that reach far past the dimension line are in the box, so ZOOM Extents shows
/// them.
#[test]
fn long_extension_lines_are_in_the_box_with_a_fixed_text_height() {
    let mut d = drawing(125.0);
    d.dim_styles.iter_mut().for_each(|s| s.ext_extend = 10.0);
    let (kept, drawn) = boxes(&d);
    assert!(drawn.max.y > 3700.0, "{drawn:?}");
    assert!(kept.contains_box(&drawn), "{kept:?} holds {drawn:?}");
}
