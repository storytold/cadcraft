//! The scale rows of the Plot dialog and the Page Setup Manager (#3217, #1563): a list of scales,
//! and under it the scale as a length on paper and the drawing units it shows,
//! `1 mm = 50 drawing units`.

use cadcraft_doc::{AnnoScale, same_factor};

use crate::parametric::{named_expr_field, trim_num};

/// The reductions offered beside the drawing's own scale list: those ISO 5455 recommends, to
/// 1:5000 for site plans, and the usual 1:25 and 1:250.
const REDUCTIONS: [f64; 14] = [1.0, 2.0, 5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0, 1000.0, 2000.0, 5000.0];

/// Whether a sheet can be plotted at `paper` units of it for `units` of the drawing.
fn usable(paper: f64, units: f64) -> bool {
    AnnoScale::new("", paper, units).is_valid() && (paper / units).is_normal()
}

/// The scales the list offers: the drawing's (SCALELISTEDIT), in its order, and the
/// [`REDUCTIONS`] it lacks, each after the next smaller one named that way.
pub(super) fn offered(list: &[AnnoScale]) -> Vec<AnnoScale> {
    let mut all: Vec<AnnoScale> = list.iter().filter(|s| usable(s.paper_units, s.drawing_units)).cloned().collect();
    // By name: `1" = 1'-0"` is 1:12, and stands among the inch scales.
    let one_to = |s: &AnnoScale| s.name.strip_prefix("1:").and_then(|n| n.trim().parse::<f64>().ok());
    for n in REDUCTIONS {
        if all.iter().any(|s| one_to(s) == Some(n) || (s.paper_units, s.drawing_units) == (1.0, n)) {
            continue;
        }
        let smaller = all.iter().enumerate().filter_map(|(i, s)| one_to(s).filter(|have| *have < n).map(|have| (i, have)));
        let at = smaller.max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(i, _)| i + 1);
        all.insert(at, AnnoScale::new(&format!("1:{n}"), 1.0, n));
    }
    all
}

/// The length on paper and the drawing units that show `scale` (paper units per drawing unit):
/// the pair last typed or picked while it still is that scale, else one with a 1 in it.
fn pair_of(scale: f64, last: Option<(f64, f64)>) -> (f64, f64) {
    match last {
        Some((paper, units)) if same_factor(paper / units, scale) => (paper, units),
        // Read from a damaged file.
        _ if !(scale.is_normal() && scale > 0.0) => (1.0, 1.0),
        _ if scale < 1.0 => (1.0, 1.0 / scale),
        _ => (scale, 1.0),
    }
}

/// One of the two fields, and what a number typed in it is.
#[derive(Clone, Copy, PartialEq)]
enum Field {
    PaperMm,
    PaperInches,
    Units,
}

/// What typing `text` in `field` makes of the pair: a number changes that field, a ratio such as
/// `1:50` (or `1/50`) both. Inches on paper take a fraction, `1/4`. `None` for anything that is
/// no scale.
fn typed(text: &str, (paper, units): (f64, f64), field: Field) -> Option<(f64, f64)> {
    let number = |t: &str| t.trim().parse::<f64>().ok();
    let (paper, units) = match (text.split_once([':', '/']), field) {
        (Some((a, b)), Field::PaperInches) if text.contains('/') => (number(a)? / number(b)?, units),
        (Some((a, b)), _) => (number(a)?, number(b)?),
        (None, Field::Units) => (paper, number(text)?),
        (None, _) => (number(text)?, units),
    };
    usable(paper, units).then_some((paper, units))
}

/// `v` to six figures: `1/128"` is 0.0078125 in.
fn shown(v: f64) -> String {
    let before = v.log10().floor() as i32;
    trim_num(v, (5 - before).clamp(0, 12) as usize)
}

/// The two rows, in a two-column grid. `scale` is in paper units of `unit_mm` millimetres per
/// drawing unit; `enabled` is off while the plot is fitted to the paper. Returns the scale the
/// user chose. With `force`, picking the scale already shown is a choice too.
pub(super) fn rows(ui: &mut egui::Ui, salt: egui::Id, (scale, unit_mm): (f64, f64), scales: &[AnnoScale], enabled: bool, force: bool) -> Option<f64> {
    let last = salt.with("scale_pair");
    let mut pair = pair_of(scale, ui.data(|d| d.get_temp(last)));
    let mut picked: Option<(f64, f64)> = None;
    // Two names can be one ratio (`1:4` and `3" = 1'-0"`): the one picked is the one shown.
    let named = |s: &&AnnoScale| (s.paper_units, s.drawing_units) == pair;
    let current = scales.iter().find(named).or_else(|| scales.iter().find(|s| same_factor(1.0 / s.factor(), scale)));
    let label = ui.label(crate::tl!("Scale"));
    ui.add_enabled_ui(enabled, |ui| {
        let shown = current.map_or(crate::tl!("Custom"), |s| s.name.as_str());
        let list = egui::ComboBox::from_id_salt(salt.with("scales")).selected_text(shown).width(190.0).height(360.0).show_ui(ui, |ui| {
            for s in scales {
                let on = current == Some(s);
                if ui.selectable_label(on, &s.name).clicked() && (force || !on) {
                    picked = Some((s.paper_units, s.drawing_units));
                }
            }
        });
        list.response.labelled_by(label.id);
    });
    ui.end_row();
    ui.label("");
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            let (field, name, unit) = if unit_mm == 1.0 {
                (Field::PaperMm, crate::tl!("Scale: mm on paper"), crate::tl!("mm ="))
            } else {
                (Field::PaperInches, crate::tl!("Scale: in on paper"), crate::tl!("in ="))
            };
            let id = salt.with("scale_paper");
            if let Some(new) = named_expr_field(ui, id, &shown(pair.0), name, 60.0).and_then(|t| typed(&t, pair, field)) {
                // Shown at once: Tab moves to the other field in this frame, which then keeps its text.
                pair = new;
                picked = Some(new);
            }
            ui.label(unit);
            let units = named_expr_field(ui, salt.with("scale_units"), &shown(pair.1), crate::tl!("Scale: drawing units"), 60.0);
            if let Some(new) = units.and_then(|t| typed(&t, pair, Field::Units)) {
                picked = Some(new);
                // The first field, if the click that left this one is in it, keeps no old text.
                ui.data_mut(|d| d.remove::<String>(id));
            }
            ui.label(crate::tl!("drawing units"));
        });
    })
    .response
    .on_hover_text(crate::tl!("How many drawing units a length on paper shows. A ratio such as 1:50 typed in either field sets both."));
    ui.end_row();
    let (paper, units) = picked?;
    ui.data_mut(|d| d.insert_temp(last, (paper, units)));
    Some(paper / units)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(scales: &[AnnoScale]) -> Vec<&str> {
        scales.iter().map(|s| s.name.as_str()).collect()
    }

    /// The drawing's list keeps its order and names; the missing reductions stand where a reader
    /// looks for them, and a scale the drawing has is not offered twice.
    #[test]
    fn the_list_is_the_drawings_with_the_missing_reductions_in_place() {
        let mut list = cadcraft_doc::metric_scales();
        list.push(AnnoScale::new("1:75", 1.0, 75.0));
        let all = offered(&list);
        let at = |n: &str| all.iter().position(|s| s.name == n).unwrap_or_else(|| panic!("{n} in {:?}", names(&all)));
        assert!(at("1:20") < at("1:25") && at("1:25") < at("1:30"));
        assert!(at("1:100") < at("1:200") && at("1:200") < at("1:500") && at("1:500") < at("2:1"));
        assert_eq!(all.iter().filter(|s| same_factor(s.factor(), 50.0)).count(), 1);
        let own: Vec<&str> = names(&all).into_iter().filter(|n| list.iter().any(|s| s.name == *n)).collect();
        assert_eq!(own, names(&list), "the drawing's own scales, in the drawing's order");
        // A list emptied, or read broken from a file, still offers the reductions.
        let damaged = [AnnoScale::new("bad", 0.0, f64::NAN), AnnoScale::new("tiny", 1.0, 1e-310)];
        assert_eq!(names(&offered(&damaged)), names(&offered(&[])));
        // Inch scales stay together, and a scale named 1:50 for metres is the only one of that name.
        let inch: Vec<AnnoScale> = cadcraft_doc::imperial_scales().into_iter().filter(|s| s.name.contains('"')).collect();
        assert!(names(&offered(&inch)).ends_with(&names(&inch)));
        assert_eq!(offered(&[AnnoScale::new("1:50", 1000.0, 50.0)]).iter().filter(|s| s.name == "1:50").count(), 1);
    }

    /// What is typed stays as typed while it is the scale; a scale set elsewhere shows with a 1.
    #[test]
    fn a_scale_shows_as_the_pair_typed_or_with_a_one() {
        assert_eq!(pair_of(0.02, None), (1.0, 50.0));
        assert_eq!(pair_of(20.0, None), (20.0, 1.0));
        assert_eq!(pair_of(20.0, Some((1000.0, 50.0))), (1000.0, 50.0));
        assert_eq!(pair_of(0.01, Some((1000.0, 50.0))), (1.0, 100.0));
        assert_eq!(pair_of(f64::INFINITY, None), (1.0, 1.0));
        assert_eq!((shown(1.0 / 128.0), shown(1.0 / (0.25 / 12.0)), shown(5000.0)), ("0.0078125".into(), "48".into(), "5000".into()));
    }

    #[test]
    fn a_ratio_sets_both_fields_and_no_scale_changes_nothing() {
        assert_eq!(typed("1000", (1.0, 50.0), Field::PaperMm), Some((1000.0, 50.0)));
        assert_eq!(typed("200", (1.0, 50.0), Field::Units), Some((1.0, 200.0)));
        assert_eq!(typed(" 1 : 25 ", (3.0, 50.0), Field::Units), Some((1.0, 25.0)));
        assert_eq!(typed("1/100", (1.0, 50.0), Field::PaperMm), Some((1.0, 100.0)));
        assert_eq!(typed("1/4", (1.0, 12.0), Field::PaperInches), Some((0.25, 12.0)), "a quarter of an inch");
        for bad in ["0", "-1", "1:0", "nan", "inf", "1:2:3", "", "x", "1e308:1e-308", "1e308:0.1"] {
            assert_eq!(typed(bad, (1.0, 50.0), Field::PaperMm), None, "{bad}");
        }
    }
}
