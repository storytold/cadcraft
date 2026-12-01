//! The plot stamp (PLOT's `stamp` option): one line of text plotted at the lower-left corner of
//! the printable area, as a record of what was plotted where. The text is given; `{layout}`,
//! `{paper}` and `{scale}` in it become each sheet's own, so a plot of several sheets stamps
//! every sheet with its name.

use cadcraft_color::Color;
use cadcraft_doc::{Common, Drawing, Entity, EntityKind, Handle, Text};
use cadcraft_geom::{Vec2, Vec3};
use serde_json::Value;

/// Height of the stamp's characters on paper (mm).
pub const STAMP_HEIGHT_MM: f64 = 2.0;
/// Gap between the printable area's corner and the stamp (mm).
const STAMP_GAP_MM: f64 = 1.0;
/// Most characters of a stamp, as it is drawn.
pub const MAX_STAMP: usize = 300;
/// Most characters of the `stamp` option read: the command fills in names before the plotter
/// does, writing each `{` in them as `{{`, so the text read can be longer than what is drawn.
/// [`fill`] limits the drawn text to [`MAX_STAMP`].
const MAX_STAMP_INPUT: usize = 16 * MAX_STAMP;
/// A text style no drawing is expected to have, so the stamp is always in CADCraft's own
/// stroke font (a missing style plots with the default one).
const STAMP_STYLE: &str = "CADCraft plot stamp";

/// The `stamp` option's text: printable characters, at most [`MAX_STAMP_INPUT`] (the drawn
/// text is limited once [`fill`] has decoded it); `None` without one (or an empty one).
pub fn stamp_text(opts: &Value) -> Option<String> {
    let t: String = opts.get("stamp")?.as_str()?.chars().filter(|c| !c.is_control()).take(MAX_STAMP_INPUT).collect();
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// A plot scale as people write it: `1:100`, `2:1`, `1:1`.
pub fn scale_label(paper_per_drawing: f64) -> String {
    if !(paper_per_drawing.is_finite() && paper_per_drawing > 0.0) {
        return "1:1".into();
    }
    let trim = |v: f64| {
        let s = format!("{v:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    if paper_per_drawing >= 1.0 { format!("{}:1", trim(paper_per_drawing)) } else { format!("1:{}", trim(1.0 / paper_per_drawing)) }
}

/// The stamp with `{layout}`, `{paper}` and `{scale}` filled in for one sheet, in one pass (a
/// layout named `Detail {paper}` is copied as it is), `{{` as a literal brace.
pub fn fill(text: &str, layout: &str, paper: &str, scale: &str) -> String {
    cadcraft_doc::fill_stamp(text, &[("layout", layout), ("paper", paper), ("scale", scale)], true).chars().take(MAX_STAMP).collect()
}

/// What the stamp draws on a sheet whose printable area starts at `corner` (paper units, `unit_mm`
/// millimetres each): `to_world` maps a paper point to the coordinates the sheet is built in, where
/// one paper unit is `world_per_paper` units. The stamp is not a part of the drawing: it is built
/// against an empty drawing, so no layer, style or setting of the plotted one (layer 0 turned off
/// or frozen) hides or changes it.
pub fn display_list(
    text: &str,
    corner: Vec2,
    unit_mm: f64,
    to_world: impl Fn(Vec2) -> Vec2,
    world_per_paper: f64,
    opts: &cadcraft_render::Options,
) -> cadcraft_render::DisplayList {
    let unit = if unit_mm.is_finite() && unit_mm > 0.0 { unit_mm } else { 1.0 };
    let gap = STAMP_GAP_MM / unit;
    let at = to_world(corner + Vec2::new(gap, gap));
    let height = STAMP_HEIGHT_MM / unit * world_per_paper;
    if !(at.x.is_finite() && at.y.is_finite() && height.is_finite() && height > 0.0) {
        return cadcraft_render::DisplayList::default();
    }
    let t = Text {
        insert: Vec3::new(at.x, at.y, 0.0),
        align_pt: None,
        height,
        value: text.to_string(),
        rotation: 0.0,
        width_factor: 1.0,
        oblique: 0.0,
        style: STAMP_STYLE.into(),
        halign: Default::default(),
        valign: Default::default(),
        backwards: false,
        upside_down: false,
    };
    let e = Entity { handle: Handle(0), common: Common { color: Color::Index(7), ..Common::default() }, kind: EntityKind::Text(t) };
    cadcraft_render::build_entities(&Drawing::default(), [&e], opts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The stamp's text is trimmed, capped and filled in, and scales read as AutoCAD writes them.
    #[test]
    fn stamp_text_scale_and_placeholders() {
        assert_eq!(stamp_text(&json!({ "stamp": "  Plan\u{7}.dwg  " })).as_deref(), Some("Plan.dwg"));
        assert_eq!(stamp_text(&json!({ "stamp": "   " })), None);
        assert_eq!(stamp_text(&json!({ "stamp": true })), None);
        // Capped as drawn: the limit applies once the plotter has filled the text in.
        assert_eq!(stamp_text(&json!({ "stamp": "x".repeat(1000) })).map(|s| fill(&s, "", "", "").len()), Some(MAX_STAMP));
        assert_eq!(scale_label(0.01), "1:100");
        assert_eq!(scale_label(2.0), "2:1");
        assert_eq!(scale_label(1.0), "1:1");
        assert_eq!(scale_label(1.0 / 66.6667), "1:66.667");
        assert_eq!(scale_label(f64::NAN), "1:1");
        assert_eq!(fill("{layout} · {paper} · {scale}", "Sheet 1", "A3", "1:50"), "Sheet 1 · A3 · 1:50");
        // A sheet name that looks like a field is copied, not filled (#2171 review).
        assert_eq!(fill("{layout} · {paper}", "Detail {paper}", "A4", "1:1"), "Detail {paper} · A4");
    }

    /// The stamp is drawn just inside the printable area's lower-left corner, about 2 mm high.
    #[test]
    fn the_stamp_draws_text_at_the_corner() {
        let opts = cadcraft_render::Options { text: true, fill: true, ..cadcraft_render::Options::default() };
        let list = display_list("Plan.dwg", Vec2::new(10.0, 20.0), 1.0, |p| p, 1.0, &opts);
        assert!(!list.prims.is_empty(), "the stamp's characters are drawn");
        // Just inside the printable area's lower-left corner, about 2 mm high.
        assert!(list.bounds.min.x >= 10.0 && list.bounds.min.y >= 20.0, "{:?}", list.bounds);
        assert!(list.bounds.max.y < 20.0 + STAMP_GAP_MM + STAMP_HEIGHT_MM * 1.5, "{:?}", list.bounds);
        // A mapping that goes nowhere draws nothing rather than failing.
        assert!(display_list("x", Vec2::ZERO, 1.0, |_| Vec2::new(f64::NAN, 0.0), 1.0, &opts).prims.is_empty());
    }

    /// PDF and PNG plots draw the stamp; without one they are as before.
    #[test]
    fn pdf_and_png_plots_carry_the_stamp() {
        let mut d = Drawing::default();
        let line = cadcraft_doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) };
        d.add(&cadcraft_doc::Space::Model, Common::default(), EntityKind::Line(line)).unwrap();
        let plot = |extra: Value| {
            let mut o = json!({ "paper": "A4", "compress": false });
            if let (Some(o), Some(e)) = (o.as_object_mut(), extra.as_object()) {
                o.extend(e.clone());
            }
            crate::plotter::plot(&d, &cadcraft_doc::Space::Model, &o).unwrap()
        };
        let pdf_plain = plot(json!({}));
        let pdf_stamped = plot(json!({ "stamp": "Plan.dwg {layout} {paper} {scale}" }));
        assert!(pdf_stamped.len() > pdf_plain.len() + 200, "{} vs {}", pdf_stamped.len(), pdf_plain.len());
        let png_plain = plot(json!({ "output": "png", "resolution": 100 }));
        let png_stamped = plot(json!({ "output": "png", "resolution": 100, "stamp": "Plan.dwg {layout}" }));
        assert_ne!(png_plain, png_stamped);
        // An empty stamp is no stamp.
        assert_eq!(plot(json!({ "output": "png", "resolution": 100, "stamp": " " })), png_plain);
    }
}

#[cfg(test)]
mod window_stamp_regressions {
    use super::*;
    use cadcraft_doc::Space;
    use serde_json::json;

    #[test]
    fn a_centered_narrow_window_does_not_erase_the_png_stamp() {
        let d = Drawing::new_metric();
        let mut opts = json!({ "output": "png", "resolution": 100, "paper": "A4", "landscape": false, "fit": true, "window": [[0, 0], [1, 100]] });
        let plain = crate::plotter::plot(&d, &Space::Model, &opts).unwrap();
        opts["stamp"] = json!("Checked");
        let stamped = crate::plotter::plot(&d, &Space::Model, &opts).unwrap();
        assert_ne!(plain, stamped, "the stamp remains visible outside the narrow drawing window");
    }
}

#[cfg(test)]
mod stamp_review_regressions {
    use super::*;
    use cadcraft_doc::Space;
    use serde_json::json;

    /// The drawn-text limit applies after `{{` is decoded: a name of 200 braces filled in by the
    /// command (as 400 characters) is drawn whole (#2171 review).
    #[test]
    fn the_limit_counts_the_decoded_text() {
        let encoded = "{{".repeat(200);
        let text = stamp_text(&json!({ "stamp": encoded })).unwrap_or_default();
        assert_eq!(fill(&text, "Model", "A4", "1:1"), "{".repeat(200));
        // Still bounded: a hostile text is cut before it is drawn.
        let long = fill(&stamp_text(&json!({ "stamp": "x".repeat(100_000) })).unwrap_or_default(), "", "", "");
        assert_eq!(long.chars().count(), MAX_STAMP);
    }

    /// Layer 0 off or frozen in the drawing hides none of the stamp (#2171 review).
    #[test]
    fn layer_0_off_or_frozen_keeps_the_stamp() {
        let opts = json!({ "output": "png", "resolution": 100, "paper": "A4", "landscape": false });
        for hide in [|l: &mut cadcraft_doc::Layer| l.on = false, |l: &mut cadcraft_doc::Layer| l.frozen = true] {
            let mut d = Drawing::new_metric();
            if let Some(l) = d.layer_mut("0") {
                hide(l);
            }
            let plain = crate::plotter::plot(&d, &Space::Model, &opts).unwrap();
            let mut with = opts.clone();
            with["stamp"] = json!("Checked");
            assert_ne!(crate::plotter::plot(&d, &Space::Model, &with).unwrap(), plain, "the stamp is drawn");
        }
    }
}
