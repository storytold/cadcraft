//! The true colours of a dimension style, and of the overrides of a dimension and a leader, survive
//! a save: their groups only hold the nearest index, so CADCraft xdata holds the colour.

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::{Common, DimKind, DimStyle, Dimension, Drawing, EntityKind, Leader, Space};
use cadcraft_geom::Vec3;
use cadcraft_io::{SaveOptions, Version, read, read_dxf, write_dxf, write_with};

const LINE: Color = Color::True(Rgb(12, 34, 56));
const FILL: Color = Color::True(Rgb(200, 210, 190));

fn style() -> DimStyle {
    DimStyle { name: "Site".into(), dim_line_color: LINE, text_fill: 2, text_fill_color: FILL, ..DimStyle::default() }
}

/// A drawing whose current dimension style is [`style`], with a dimension and a leader that
/// override the text and the dimension line colour of Standard.
fn drawing() -> Drawing {
    let mut d = Drawing::new_metric();
    d.dim_styles.push(style());
    d.header.set_str("DIMSTYLE", "Site");
    let overrides = |field: &str| serde_json::Map::from_iter([(field.to_string(), serde_json::to_value(LINE).unwrap())]);
    let dimension = Dimension {
        kind: DimKind::Linear { rotation: 0.0 },
        defpt: Vec3::new(0.0, 3.0, 0.0),
        text_mid: Vec3::ZERO,
        p13: Vec3::ZERO,
        p14: Vec3::new(10.0, 0.0, 0.0),
        p15: Vec3::ZERO,
        p16: Vec3::ZERO,
        text: String::new(),
        style: "Standard".into(),
        measurement: 0.0,
        text_rotation: 0.0,
        user_text_pos: false,
        block: None,
        overrides: overrides("textColor"),
        assoc: Vec::new(),
        marks: Default::default(),
        insertion_point: Vec3::ZERO,
    };
    let leader = Leader {
        vertices: vec![Vec3::ZERO, Vec3::new(4.0, 4.0, 0.0)],
        arrow: true,
        spline: false,
        style: "Standard".into(),
        overrides: overrides("dimLineColor"),
    };
    d.add(&Space::Model, Common::default(), EntityKind::Dimension(dimension)).unwrap();
    d.add(&Space::Model, Common::default(), EntityKind::Leader(leader)).unwrap();
    d
}

/// The overrides of the drawing's dimensions and leaders, in order.
fn overrides(d: &Drawing) -> Vec<serde_json::Map<String, serde_json::Value>> {
    d.model
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Dimension(x) => Some(x.overrides.clone()),
            EntityKind::Leader(x) => Some(x.overrides.clone()),
            _ => None,
        })
        .collect()
}

/// The files to try. The DWG bridge is unavailable on wasm and FreeBSD ARM64 (#2526).
fn files() -> Vec<(&'static str, Version)> {
    cadcraft_io::dwg_worker::allow_in_process();
    let mut files = vec![("t.dxf", Version::R2000), ("t.dxf", Version::R2018)];
    if cfg!(not(any(target_arch = "wasm32", all(target_os = "freebsd", target_arch = "aarch64")))) {
        files.extend([("t.dwg", Version::R2000), ("t.dwg", Version::R2018)]);
    }
    files
}

#[test]
fn true_colours_of_dimensions_survive_two_saves() {
    let d = drawing();
    for (file, version) in files() {
        let save = |d: &Drawing| read(&write_with(d, file, &SaveOptions { version: Some(version), binary: false }).unwrap(), file).unwrap();
        let once = save(&d);
        for back in [&once, &save(&once)] {
            let st = back.dim_style("Site").unwrap();
            assert_eq!((st.dim_line_color, st.text_fill_color), (LINE, FILL), "{file} {version:?}");
            assert_eq!(overrides(back), overrides(&d), "{file} {version:?}");
            // The header's index of the current style's colour is not an override of it.
            let current = back.dim_overrides();
            assert!(!current.contains_key("dimLineColor") && !current.contains_key("textFillColor"), "{file} {version:?}: {current:?}");
        }
    }
}

/// A colour set for new dimensions stays, also when it is the index the style's own true colour is
/// written as, and when an earlier style has the name with another case of a letter outside ASCII.
#[test]
fn an_override_with_the_index_of_the_true_colour_stays() {
    for (name, other) in [("Site", "Plan"), ("ZOÉ", "Zoé")] {
        let mut d = drawing();
        d.dim_styles.retain(|s| s.name != "Site");
        d.dim_styles.push(DimStyle { name: other.into(), ..DimStyle::default() });
        d.dim_styles.push(DimStyle { name: name.into(), ..style() });
        d.header.set_str("DIMSTYLE", name);
        d.header.set_i64("DIMCLRD", i64::from(LINE.to_aci()));
        let set = d.dim_overrides().get("dimLineColor").cloned();
        assert!(set.is_some());
        for (file, version) in files() {
            let mut back = d.clone();
            for _ in 0..2 {
                back = read(&write_with(&back, file, &SaveOptions { version: Some(version), binary: false }).unwrap(), file).unwrap();
                assert_eq!(back.dim_overrides().get("dimLineColor"), set.as_ref(), "{name} {file} {version:?}");
                assert_eq!(back.dim_style(name).unwrap().dim_line_color, LINE, "{name} {file} {version:?}");
            }
        }
    }
}

/// Another program changed the colour but kept the xdata: the change wins.
#[test]
fn a_colour_changed_since_replaces_the_true_colour() {
    let index = |c: Color| format!("\n176\r\n{}\r\n", c.to_aci());
    let text = write_dxf(&drawing());
    let plain = text.replace(" 176\r\n", "176\r\n");
    assert!(plain.contains(&index(LINE)), "the style's group 176");
    let back = read_dxf(plain.replace(&index(LINE), &index(Color::Index(3))).as_bytes()).unwrap();
    assert_eq!(back.dim_style("Site").unwrap().dim_line_color, Color::Index(3));
    assert_eq!(back.dim_style("Site").unwrap().text_fill_color, FILL);
}
