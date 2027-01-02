//! Paper sizes and the layout sheet (paper rectangle, printable area) for paper space.
//!
//! Paper-space units follow a layout's explicit page-setup choice (millimetres or inches), and
//! otherwise `MEASUREMENT` (millimetres when 1, inches otherwise). The sheet's lower-left corner is the paper-space origin.
//! Model-space plots have no stored page setup, so they take their units from the paper itself
//! ([`model_page`], [`model_unit_mm`]).

use cadcraft_doc::{Drawing, PageSetup};
use cadcraft_geom::{Bounds2, Vec2};

/// Maximum model-space plot offset accepted by the PLOT command, in millimetres.
pub const MAX_PLOT_OFFSET_MM: f64 = 100_000.0;

/// Maximum per-side variation treated as the same paper for a saved PDF half-turn.
const SAME_PAPER_TOLERANCE_MM: f64 = 0.5;

/// Whether the file's opposite plot direction still describes the current paper. Saving the
/// drawing uses the same rule as plotting it, so the direction a plot uses survives reopening.
pub fn saved_half_turn_fits(page: &PageSetup, (w, h, rotation): (f64, f64, i64)) -> bool {
    matches!(rotation, 2 | 3)
        && (w.min(h) - page.width_mm.min(page.height_mm)).abs() <= SAME_PAPER_TOLERANCE_MM
        && (w.max(h) - page.width_mm.max(page.height_mm)).abs() <= SAME_PAPER_TOLERANCE_MM
        && (matches!(rotation, 1 | 3) != (w > h)) == page.landscape
}

/// Paper size (groups 44, 45) and plot rotation (group 73) for a LAYOUT object. Page setups
/// keep a portrait size and a landscape flag. The values read from the file are written back
/// as they were while they still describe that size and orientation, whatever convention the
/// program that wrote them follows. Otherwise a media whose name makes it wider than tall,
/// such as `ISO_full_bleed_A3_(420.00_x_297.00_MM)`, gets its size in that order and the
/// rotation relative to it, so readers that take the media's size from its name agree with
/// groups 44 and 45 (#1463). Other media are written as before.
pub fn plot_paper(page: &PageSetup) -> (f64, f64, i64) {
    if let Some(kept) = page.file_paper.and_then(|kept| file_paper_for_page(page, kept)) {
        return kept;
    }
    if media_is_landscape(&page.paper) {
        let (short, long) = (page.width_mm.min(page.height_mm), page.width_mm.max(page.height_mm));
        (long, short, i64::from(!page.landscape))
    } else {
        (page.width_mm, page.height_mm, i64::from(page.landscape))
    }
}

/// Keep a paper size and rotation as the file stored them (groups 44, 45, 73) when they still
/// describe the page. For a saved half-turn, also accept the plotter's paper tolerance, but
/// write the current size in the file's dimension order rather than restoring the old size.
pub fn file_paper_for_page(page: &PageSetup, (w, h, rotation): (f64, f64, i64)) -> Option<(f64, f64, i64)> {
    let same = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let landscape = matches!(rotation, 1 | 3) != (w > h);
    if same(w.min(h), page.width_mm) && same(w.max(h), page.height_mm) && landscape == page.landscape {
        Some((w, h, rotation))
    } else if saved_half_turn_fits(page, (w, h, rotation)) {
        let (short, long) = (page.width_mm.min(page.height_mm), page.width_mm.max(page.height_mm));
        if short == long {
            // Equal sides cannot carry the old dimension order: encode the orientation in
            // the rotation itself, keeping the half-turn.
            return Some((short, long, if page.landscape { 3 } else { 2 }));
        }
        Some(if w > h { (long, short, rotation) } else { (short, long, rotation) })
    } else {
        None
    }
}

/// Whether a media name ends in a size wider than tall, like `… (420.00 x 297.00 MM)`.
fn media_is_landscape(paper: &str) -> bool {
    let name = paper.replace('_', " ");
    let Some(open) = name.rfind('(') else { return false };
    let mut sides = name[open + 1..].splitn(2, ['x', 'X', '×']);
    let num = |s: Option<&str>| {
        let s = s?.trim_start();
        let end = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
        s[..end].parse::<f64>().ok()
    };
    matches!((num(sides.next()), num(sides.next())), (Some(w), Some(h)) if w > h)
}

/// Whole-sheet displacement in paper units, using the paper and orientation of this print.
/// DXF PLOTSETTINGS 46/47 are in mm.
pub fn layout_offset(page: &PageSetup, unit_mm: f64) -> Vec2 {
    let [x, y] = page.plot_offset;
    if !page.plot_area.eq_ignore_ascii_case("layout") || [x, y] == [0.0; 2] || ![x, y].iter().all(|v| v.abs() <= MAX_PLOT_OFFSET_MM) {
        return Vec2::ZERO;
    }
    let rotation = plot_paper(page).2;
    // Device axes swap on quarter turns (truedxf layout notes, d03820cf).
    let mm = if matches!(rotation, 1 | 3) { Vec2::new(y, x) } else { Vec2::new(x, y) };
    mm / unit_mm
}

/// A standard paper size (portrait: `width_mm <= height_mm`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaperSize {
    /// Canonical media name, as shown in page setup.
    pub name: &'static str,
    /// Short names accepted by commands (`A4`, `Letter`, `ANSI B`…).
    pub aliases: &'static [&'static str],
    pub width_mm: f64,
    pub height_mm: f64,
    /// Inch-based (ANSI/ARCH) rather than ISO.
    pub imperial: bool,
}

const fn iso(name: &'static str, aliases: &'static [&'static str], w: f64, h: f64) -> PaperSize {
    PaperSize { name, aliases, width_mm: w, height_mm: h, imperial: false }
}
const fn inch(name: &'static str, aliases: &'static [&'static str], w: f64, h: f64) -> PaperSize {
    PaperSize { name, aliases, width_mm: w * 25.4, height_mm: h * 25.4, imperial: true }
}

/// Common ISO (A0–A6, B0–B6), JIS (B4–B6), Japanese stationery and ANSI/ARCH sheet sizes
/// (ISO 216, JIS P 0138, ANSI/ASME Y14.1).
///
/// The bare names `B4`/`B5`/`B6` are the ISO sizes (250×353, 176×250 and 125×176 mm); the JIS
/// sheets (257×364, 182×257 and 128×182 mm) need explicit names (`JIS B4`, `B4 (JIS)`…).
pub const PAPER_SIZES: &[PaperSize] = &[
    iso("ISO A0 (841.00 x 1189.00 MM)", &["A0", "ISO A0"], 841.0, 1189.0),
    iso("ISO A1 (594.00 x 841.00 MM)", &["A1", "ISO A1"], 594.0, 841.0),
    iso("ISO A2 (420.00 x 594.00 MM)", &["A2", "ISO A2"], 420.0, 594.0),
    iso("ISO A3 (297.00 x 420.00 MM)", &["A3", "ISO A3"], 297.0, 420.0),
    iso("ISO A4 (210.00 x 297.00 MM)", &["A4", "ISO A4"], 210.0, 297.0),
    iso("ISO A5 (148.00 x 210.00 MM)", &["A5", "ISO A5"], 148.0, 210.0),
    iso("ISO A6 (105.00 x 148.00 MM)", &["A6", "ISO A6"], 105.0, 148.0),
    iso("ISO B0 (1000.00 x 1414.00 MM)", &["B0", "ISO B0"], 1000.0, 1414.0),
    iso("ISO B1 (707.00 x 1000.00 MM)", &["B1", "ISO B1"], 707.0, 1000.0),
    iso("ISO B2 (500.00 x 707.00 MM)", &["B2", "ISO B2"], 500.0, 707.0),
    iso("ISO B3 (353.00 x 500.00 MM)", &["B3", "ISO B3"], 353.0, 500.0),
    iso("ISO B4 (250.00 x 353.00 MM)", &["B4", "ISO B4", "B4 (ISO)"], 250.0, 353.0),
    iso("ISO B5 (176.00 x 250.00 MM)", &["B5", "ISO B5", "B5 (ISO)"], 176.0, 250.0),
    iso("ISO B6 (125.00 x 176.00 MM)", &["B6", "ISO B6", "B6 (ISO)"], 125.0, 176.0),
    // JIS B4–B6 (JIS P 0138): the sheets Japanese drafting and Excel call B4/B5/B6, a few
    // millimetres larger than the ISO ones. Explicit names only, so the bare names stay ISO.
    iso("JIS B4 (257.00 x 364.00 MM)", &["B4 (JIS)", "JIS B4"], 257.0, 364.0),
    iso("JIS B5 (182.00 x 257.00 MM)", &["B5 (JIS)", "JIS B5"], 182.0, 257.0),
    iso("JIS B6 (128.00 x 182.00 MM)", &["B6 (JIS)", "JIS B6"], 128.0, 182.0),
    // Japanese stationery: postcards, the long (chou) and square (kaku) envelopes and 四六判, the
    // 127×188 mm book/paper trade size. No bare `Postcard`: postcard sizes differ by country, so
    // the name (and はがき) say which one is meant.
    iso("Japanese Postcard (100.00 x 148.00 MM)", &["Japanese Postcard", "はがき"], 100.0, 148.0),
    iso("Japanese Double Postcard (148.00 x 200.00 MM)", &["Japanese Double Postcard", "往復はがき"], 148.0, 200.0),
    iso("Japanese Envelope #3 (120.00 x 235.00 MM)", &["Japanese Envelope #3", "Envelope #3", "長形3号"], 120.0, 235.0),
    iso("Japanese Envelope Kaku #2 (240.00 x 332.00 MM)", &["Japanese Envelope Kaku #2", "Kaku #2", "角形2号"], 240.0, 332.0),
    iso("Japanese Shirokuban (127.00 x 188.00 MM)", &["Shirokuban", "Yotsuro", "四六判"], 127.0, 188.0),
    inch("ANSI A (8.50 x 11.00 Inches)", &["ANSI A", "Letter", "A-size"], 8.5, 11.0),
    inch("Legal (8.50 x 14.00 Inches)", &["Legal"], 8.5, 14.0),
    inch("ANSI B (11.00 x 17.00 Inches)", &["ANSI B", "Tabloid", "Ledger", "B-size"], 11.0, 17.0),
    inch("ANSI C (17.00 x 22.00 Inches)", &["ANSI C", "C-size"], 17.0, 22.0),
    inch("ANSI D (22.00 x 34.00 Inches)", &["ANSI D", "D-size"], 22.0, 34.0),
    inch("ANSI E (34.00 x 44.00 Inches)", &["ANSI E", "E-size"], 34.0, 44.0),
    inch("ARCH A (9.00 x 12.00 Inches)", &["ARCH A"], 9.0, 12.0),
    inch("ARCH B (12.00 x 18.00 Inches)", &["ARCH B"], 12.0, 18.0),
    inch("ARCH C (18.00 x 24.00 Inches)", &["ARCH C"], 18.0, 24.0),
    inch("ARCH D (24.00 x 36.00 Inches)", &["ARCH D"], 24.0, 36.0),
    inch("ARCH E1 (30.00 x 42.00 Inches)", &["ARCH E1"], 30.0, 42.0),
    inch("ARCH E (36.00 x 48.00 Inches)", &["ARCH E"], 36.0, 48.0),
];

impl PaperSize {
    /// Margins (left, bottom, right, top; mm) of the printable area the built-in plot devices
    /// give this size: 5 mm on ISO sheets, a quarter inch on inch sheets.
    pub fn margins_mm(&self) -> [f64; 4] {
        if self.imperial { [6.35; 4] } else { [5.0; 4] }
    }
}

/// Look up a paper size by canonical name or alias (case-insensitive; spaces, underscores, hyphens
/// and parentheses are ignored, so `B5 (JIS)`, `b5-jis` and `b5jis` are one name).
pub fn paper_size(name: &str) -> Option<&'static PaperSize> {
    // Full-width forms are what a Japanese keyboard or IME produces (`Ｂ５ (ＪＩＳ)`), so fold them
    // to ASCII before the rest of the normalisation: U+FF01..U+FF5E are ASCII + 0xFEE0.
    let norm = |s: &str| {
        s.chars()
            .map(|c| match c {
                '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
                '\u{3000}' => ' ',
                _ => c,
            })
            .filter(|c| !c.is_whitespace() && !matches!(c, '_' | '-' | '(' | ')'))
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let n = norm(name);
    if n.is_empty() {
        return None;
    }
    PAPER_SIZES.iter().find(|p| norm(p.name) == n || p.aliases.iter().any(|a| norm(a) == n))
}

/// Millimetres per paper-space unit for a drawing (1 for metric, 25.4 for imperial).
pub fn paper_unit_mm(d: &Drawing) -> f64 {
    if d.header.i64("MEASUREMENT", 0) == 1 { 1.0 } else { 25.4 }
}

/// Whether the drawing's length unit is metric: `INSUNITS` millimetres to kilometres and
/// angstroms to parsecs (4..=7, 11..=20) are metric, inches to US survey units (1, 2, 3, 8, 9,
/// 10, 21, 22, 23, 24) imperial. A unitless drawing (`INSUNITS` 0, absent or unknown, as files
/// without `$INSUNITS` are read, #1209) falls back to `MEASUREMENT` = 1.
///
/// `MEASUREMENT` only chooses the imperial or ISO hatch and linetype libraries (#1649, #1826),
/// so it is not what says a drawing is metric: a drawing whose units are millimetres but whose
/// MEASUREMENT is 0 — what UNITS leaves when the user picks millimetres, and what AutoCAD writes
/// for many metric drawings — is metric by this test (#1828).
pub fn metric_length_unit(d: &Drawing) -> bool {
    match d.header.i64("INSUNITS", 0) {
        // Inches, feet, miles, microinches, mils, yards and US survey units.
        1 | 2 | 3 | 8 | 9 | 10 | 21 | 22 | 23 | 24 => false,
        // Millimetres, centimetres, metres, kilometres, angstroms, nanometres, microns,
        // decimetres to gigametres, astronomical units, light years and parsecs.
        4..=7 | 11..=20 => true,
        // Unitless: as MEASUREMENT says.
        _ => d.header.i64("MEASUREMENT", 0) == 1,
    }
}

/// Millimetres per paper unit of the paper named by `page`, from the paper itself: 1.0 for ISO
/// and user-defined millimetre sizes, 25.4 for the ANSI, ARCH and Legal sheets. A name that is
/// no known paper size is treated as a user millimetre size (1.0).
pub fn model_unit_mm(page: &PageSetup) -> f64 {
    match paper_size(&page.paper) {
        Some(p) if p.imperial => 25.4,
        _ => 1.0,
    }
}

/// The model-space plot areas a Model plot accepts (Model has no `layout` area, and a file's
/// `view` means nothing to PLOT).
const MODEL_PLOT_AREAS: [&str; 4] = ["extents", "display", "limits", "window"];

/// The page a model-space plot starts from: the saved Model page setup (Apply to Model, or a
/// file's Model layout) when one was chosen, else ISO A4 in a drawing whose length unit is
/// metric, ANSI A otherwise. A Model page that only carries the default sheet CADCraft writes (a
/// drawing saved without a saved Model setup) or the remembered plot style table is not a saved
/// setup: it still gets the default sheet with that table. An imported Model area PLOT cannot
/// use (`view`, `layout`) becomes the extents, so the Plot dialog never starts on an area a plot
/// refuses; paper units follow the paper.
pub fn model_page(d: &Drawing) -> PageSetup {
    let mut page = match &d.model_page {
        Some(saved) if model_page_saved(d, saved) => saved.clone(),
        saved => {
            let mut page = default_model_page(d);
            if let Some(t) = saved.as_ref().map(|p| p.plot_style_table.clone()) {
                page.plot_style_table = t;
            }
            page
        }
    };
    if !MODEL_PLOT_AREAS.iter().any(|a| page.plot_area.eq_ignore_ascii_case(a)) {
        page.plot_area = "extents".into();
    }
    apply_model_paper_units(&mut page);
    page
}

/// The page a model-space plot uses when the drawing has no saved Model page setup: ISO A4 in a
/// drawing whose length unit is metric, ANSI A otherwise, plotting the extents fitted to the
/// paper and centred (with no plot style table).
pub fn default_model_page(d: &Drawing) -> PageSetup {
    let mut page = PageSetup { plot_area: "extents".into(), scale_to_fit: true, center: true, ..PageSetup::default() };
    if let Some(p) = paper_size(if metric_length_unit(d) { "A4" } else { "ANSI A" }) {
        page.paper = p.name.into();
        page.width_mm = p.width_mm;
        page.height_mm = p.height_mm;
    }
    apply_model_paper_units(&mut page);
    page
}

/// The page an earlier CADCraft wrote when Model had no saved page setup and what `set_model_table`
/// gave Model before Apply to Model: the extents scaled to fit, not centred, on ANSI A. The DXF
/// reader turns it back into the default page (see [`is_legacy_default_model_page`]): on disk it
/// cannot be told from an explicit Apply to Model that only unticked Center on an inch drawing,
/// which keeps its paper units (`paper_mm`), while the old default wrote none.
fn legacy_default_model_page() -> PageSetup {
    PageSetup { plot_area: "extents".into(), scale_to_fit: true, ..PageSetup::default() }
}

/// Whether `page` is the legacy default Model page an earlier CADCraft wrote into saved drawings.
/// Only the DXF reader uses this, to drop that page when reading a file; in a drawing it is an
/// ordinary page setup (an Apply to Model that only unticked Center on an inch drawing).
pub fn is_legacy_default_model_page(page: &PageSetup) -> bool {
    same_plot_sheet(page, &legacy_default_model_page())
}

/// Whether `page` and `base` describe the same sheet and the same plot settings. The remembered
/// plot style table and the fields kept from a file (`file_*`, `paper_mm`, `image_origin`) are
/// left out: they do not choose a sheet.
fn same_plot_sheet(a: &PageSetup, b: &PageSetup) -> bool {
    const SAME_MM: f64 = 1e-6;
    let near = |x: f64, y: f64| (x - y).abs() <= SAME_MM;
    let device = |p: &PageSetup| {
        let d = p.device.trim();
        if d.is_empty() || d.eq_ignore_ascii_case("None") { String::new() } else { d.to_ascii_lowercase() }
    };
    device(a) == device(b)
        && a.paper == b.paper
        && near(a.width_mm, b.width_mm)
        && near(a.height_mm, b.height_mm)
        && a.margins_mm.iter().zip(b.margins_mm.iter()).all(|(x, y)| near(*x, *y))
        && a.landscape == b.landscape
        && a.plot_area.eq_ignore_ascii_case(&b.plot_area)
        && a.plot_window.iter().zip(b.plot_window.iter()).all(|(x, y)| near(*x, *y))
        && a.scale_to_fit == b.scale_to_fit
        && near(a.scale, b.scale)
        && a.center == b.center
        && a.lineweights == b.lineweights
        && a.show_plot_styles == b.show_plot_styles
        && a.plot_transparency == b.plot_transparency
}

/// Whether Model's saved page setup chooses anything beyond its remembered plot style table.
/// `false` for the default page CADCraft writes for Model when no setup was saved (so a saved
/// and reopened drawing plots as it did before saving), `true` for a page set with Apply to Model
/// or `modelpagesetup`. The legacy default page is not compared here: after reading an old file
/// the DXF reader replaces it with the default page, so an explicit Apply to Model with the same
/// sheet and settings (Center unticked on an inch drawing) is kept.
pub fn model_page_saved(d: &Drawing, page: &PageSetup) -> bool {
    !same_plot_sheet(page, &default_model_page(d))
}

/// Set a model-space plot's paper units once its paper is known: the paper's own units decide
/// (ISO and user millimetre sizes are millimetres, ANSI and ARCH sheets inches), as a model-space
/// page setup's "plot paper units" would. Layouts keep their stored page setup and go through
/// [`page_unit_mm`]; only model-space callers use this. The units are set explicitly either
/// way: an inch sheet left to follow `MEASUREMENT` would plot in millimetres in a drawing whose
/// `MEASUREMENT` is 1.
pub fn apply_model_paper_units(page: &mut PageSetup) {
    page.paper_mm = Some(model_unit_mm(page) == 1.0);
}

/// Millimetres per paper-space unit on a layout with page setup `page`: `1.0` when the page
/// chooses millimetres, `25.4` when it chooses inches, else as the drawing's `MEASUREMENT`
/// says. Drawings from AutoCAD often have `MEASUREMENT` 0 with layouts in millimetres (#1058).
pub fn page_unit_mm(d: &Drawing, page: &PageSetup) -> f64 {
    match page.paper_mm {
        Some(true) => 1.0,
        Some(false) => 25.4,
        None => paper_unit_mm(d),
    }
}

/// Millimetres per paper-space unit on the layout holding the paper-space entity `h` (the
/// drawing's when no layout holds it).
pub fn unit_mm_of(d: &Drawing, h: cadcraft_doc::Handle) -> f64 {
    d.layouts.iter().find(|l| l.entities.contains(h)).map_or_else(|| paper_unit_mm(d), |l| page_unit_mm(d, &l.page))
}

/// The paper sheet of a layout, in paper-space units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sheet {
    /// Sheet size (already rotated for landscape). The sheet spans `(0,0)..size`.
    pub size: Vec2,
    /// Printable area (inside the margins).
    pub printable: Bounds2,
    /// Millimetres per paper-space unit.
    pub unit_mm: f64,
}

impl Sheet {
    pub fn bounds(&self) -> Bounds2 {
        Bounds2::new(Vec2::ZERO, self.size)
    }
    /// The sheet for a page setup in a drawing whose paper units are `unit_mm` millimetres.
    pub fn from_page(page: &PageSetup, unit_mm: f64) -> Sheet {
        let sane = |v: f64, d: f64| if v.is_finite() && v > 0.0 { v.min(100_000.0) } else { d };
        let w = sane(page.width_mm, 215.9);
        let h = sane(page.height_mm, 279.4);
        let (w, h) = if page.landscape { (w.max(h), w.min(h)) } else { (w.min(h), w.max(h)) };
        let u = if unit_mm.is_finite() && unit_mm > 0.0 { unit_mm } else { 1.0 };
        let size = Vec2::new(w / u, h / u);
        let m = |i: usize| page.margins_mm.get(i).copied().filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0) / u;
        // Margins: left, bottom, right, top of the sheet as it lies (DXF groups 40..43 turned by 73).
        let (l, b, r, t) = (m(0), m(1), m(2), m(3));
        let printable = if l + r < size.x && b + t < size.y {
            Bounds2::new(Vec2::new(l, b), Vec2::new(size.x - r, size.y - t))
        } else {
            Bounds2::new(Vec2::ZERO, size)
        };
        Sheet { size, printable, unit_mm: u }
    }
}

/// The sheet of a named layout (`None` if there is no such layout).
pub fn sheet(d: &Drawing, layout: &str) -> Option<Sheet> {
    let l = d.layouts.iter().find(|l| l.name == layout).or_else(|| d.layout(layout))?;
    Some(Sheet::from_page(&l.page, page_unit_mm(d, &l.page)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jis_and_japanese_paper_sizes() {
        // The bare names B4/B5/B6 are the ISO sizes, as they were before the JIS sheets arrived.
        for (name, w, h) in [
            ("B4", 250.0, 353.0),
            ("b4", 250.0, 353.0),
            ("ISO B4", 250.0, 353.0),
            ("B4 (ISO)", 250.0, 353.0),
            ("B5", 176.0, 250.0),
            ("b5-iso", 176.0, 250.0),
            ("B6", 125.0, 176.0),
            ("B6 (ISO)", 125.0, 176.0),
        ] {
            let p = paper_size(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!((p.width_mm, p.height_mm), (w, h), "{name}");
            assert!(!p.imperial, "{name} is a metric sheet");
        }
        assert_eq!(paper_size("B4").map(|p| p.name), Some("ISO B4 (250.00 x 353.00 MM)"));
        assert_eq!(paper_size("B6").map(|p| p.name), Some("ISO B6 (125.00 x 176.00 MM)"));
        // The JIS sizes (JIS P 0138) are reachable by their explicit names only.
        for (name, w, h) in [
            ("B4 (JIS)", 257.0, 364.0),
            ("b4-jis", 257.0, 364.0),
            ("JIS B4", 257.0, 364.0),
            ("B5 (JIS)", 182.0, 257.0),
            ("b5 (jis)", 182.0, 257.0),
            ("JIS B5", 182.0, 257.0),
            ("B6 (JIS)", 128.0, 182.0),
            ("b6jis", 128.0, 182.0),
            ("JIS B6", 128.0, 182.0),
        ] {
            let p = paper_size(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!((p.width_mm, p.height_mm), (w, h), "{name}");
            assert!(!p.imperial, "{name} is a metric sheet");
        }
        assert_eq!(paper_size("JIS B5").map(|p| p.name), Some("JIS B5 (182.00 x 257.00 MM)"));
        // A page setup stores the canonical name; the ISO and JIS names both keep resolving, so a
        // drawing keeps the sheet it stored.
        for name in ["ISO B4 (250.00 x 353.00 MM)", "JIS B4 (257.00 x 364.00 MM)"] {
            assert_eq!(paper_size(name).map(|p| p.name), Some(name), "{name}");
        }
        // Japanese postcards, envelopes and 四六判.
        for (name, w, h) in [
            ("Japanese Postcard", 100.0, 148.0),
            ("はがき", 100.0, 148.0),
            ("Japanese Double Postcard", 148.0, 200.0),
            ("往復はがき", 148.0, 200.0),
            ("Japanese Envelope #3", 120.0, 235.0),
            ("長形3号", 120.0, 235.0),
            ("Japanese Envelope Kaku #2", 240.0, 332.0),
            ("kaku #2", 240.0, 332.0),
            ("角形2号", 240.0, 332.0),
            ("Shirokuban", 127.0, 188.0),
            ("四六判", 127.0, 188.0),
        ] {
            let p = paper_size(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!((p.width_mm, p.height_mm), (w, h), "{name}");
        }
        // The bare postcard aliases are ambiguous and gone.
        assert!(paper_size("Postcard").is_none());
        assert!(paper_size("Double Postcard").is_none());
        // A6 was already an ISO sheet.
        assert_eq!(paper_size("A6").map(|p| (p.width_mm, p.height_mm)), Some((105.0, 148.0)));
        // Unknown names still fail.
        assert!(paper_size("Z9").is_none());
    }

    #[test]
    fn metric_length_unit_reads_the_length_unit() {
        // Metric units, whatever MEASUREMENT says.
        let mut d = Drawing::new_imperial();
        d.header.set_i64("MEASUREMENT", 0);
        for u in [4, 5, 6, 7, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20] {
            d.header.set_i64("INSUNITS", u);
            assert!(metric_length_unit(&d), "INSUNITS {u} is metric");
        }
        // Imperial units, even with MEASUREMENT 1.
        d.header.set_i64("MEASUREMENT", 1);
        for u in [1, 2, 3, 8, 9, 10, 21, 22, 23, 24] {
            d.header.set_i64("INSUNITS", u);
            assert!(!metric_length_unit(&d), "INSUNITS {u} is imperial");
        }
        // Unitless: as MEASUREMENT says.
        for u in [0, 25] {
            d.header.set_i64("INSUNITS", u);
            d.header.set_i64("MEASUREMENT", 1);
            assert!(metric_length_unit(&d), "unitless with MEASUREMENT 1 is metric");
            d.header.set_i64("MEASUREMENT", 0);
            assert!(!metric_length_unit(&d), "unitless with MEASUREMENT 0 is imperial");
        }
        d.header.vars.remove("INSUNITS");
        d.header.vars.remove("MEASUREMENT");
        assert!(!metric_length_unit(&d), "no units at all is imperial, as before");
    }

    #[test]
    fn paper_unit_mm_still_follows_measurement() {
        let mut m = Drawing::new_metric();
        assert_eq!(paper_unit_mm(&m), 1.0);
        m.header.set_i64("MEASUREMENT", 0);
        assert_eq!(paper_unit_mm(&m), 25.4, "layouts stay on MEASUREMENT (page setups in inches fit)");
        let mut i = Drawing::new_imperial();
        assert_eq!(paper_unit_mm(&i), 25.4);
        i.header.set_i64("INSUNITS", 4);
        assert_eq!(paper_unit_mm(&i), 25.4, "a metric length unit does not move layout paper units");
        i.header.set_i64("MEASUREMENT", 1);
        assert_eq!(paper_unit_mm(&i), 1.0);
    }

    #[test]
    fn model_unit_mm_reads_the_paper() {
        let page = |name: &str| PageSetup { paper: name.into(), ..PageSetup::default() };
        assert_eq!(model_unit_mm(&page("ISO A4")), 1.0);
        assert_eq!(model_unit_mm(&page("ISO A0")), 1.0);
        assert_eq!(model_unit_mm(&page("ANSI A")), 25.4);
        assert_eq!(model_unit_mm(&page("ARCH D")), 25.4);
        assert_eq!(model_unit_mm(&page("User (300.00 x 400.00 MM)")), 1.0);
        assert_eq!(model_unit_mm(&page("nope")), 1.0, "an unknown paper is a user millimetre size");
        assert_eq!(model_unit_mm(&PageSetup::default()), 25.4, "the default page is ANSI A");
    }

    #[test]
    fn model_page_is_a4_for_metric_drawings() {
        let mut d = Drawing::new_metric();
        let page = model_page(&d);
        assert_eq!(page.paper, "ISO A4 (210.00 x 297.00 MM)");
        assert_eq!((page.width_mm, page.height_mm), (210.0, 297.0));
        assert_eq!(page.paper_mm, Some(true), "A4 in a metric drawing is in millimetres");
        // The length unit decides, not MEASUREMENT.
        d.header.set_i64("MEASUREMENT", 0);
        assert_eq!(model_page(&d).paper, "ISO A4 (210.00 x 297.00 MM)");
        // An imperial drawing starts on ANSI A.
        let page = model_page(&Drawing::new_imperial());
        assert_eq!(page.paper, "ANSI A (8.50 x 11.00 Inches)");
        assert!((page.width_mm - 215.9).abs() < 1e-9 && (page.height_mm - 279.4).abs() < 1e-9);
        assert_eq!(page.paper_mm, Some(false), "ANSI A in an imperial drawing is in inches");
    }

    /// The default Model page CADCraft writes for a drawing with no saved setup is not a saved
    /// page setup; a chosen sheet or setting is.
    #[test]
    fn the_written_default_model_page_is_not_a_saved_setup() {
        let d = Drawing::new_imperial();
        let default = default_model_page(&d);
        assert!(!model_page_saved(&d, &default));
        // On an inch drawing, unticking Center only gives the legacy default page's shape: it is
        // a saved choice (the DXF reader handles the old default written into files).
        let uncentred = PageSetup { center: false, ..default.clone() };
        assert!(is_legacy_default_model_page(&uncentred), "same shape as the old default");
        assert!(model_page_saved(&d, &uncentred), "an explicit Center unticked is kept");
        let mut picked = d.clone();
        picked.model_page = Some(uncentred);
        assert!(!model_page(&picked).center, "Model starts from the saved centring");
        // A remembered plot style table alone does not make the default page a saved setup.
        let styled = PageSetup { plot_style_table: "monochrome.ctb".into(), ..default.clone() };
        assert!(!model_page_saved(&d, &styled));
        let mut with_table = d.clone();
        with_table.model_page = Some(styled);
        let page = model_page(&with_table);
        assert_eq!(page.plot_style_table, "monochrome.ctb", "the table is kept");
        assert!(page.center, "the sheet is the default one");
        // Any chosen setting makes it a saved Model page setup.
        let m = Drawing::new_metric();
        let dm = default_model_page(&m);
        for chosen in [
            PageSetup { paper: "ISO A3 (297.00 x 420.00 MM)".into(), width_mm: 297.0, height_mm: 420.0, ..dm.clone() },
            PageSetup { lineweights: false, ..dm.clone() },
            PageSetup { center: false, ..dm.clone() },
            PageSetup { scale_to_fit: false, scale: 0.5, ..dm.clone() },
            PageSetup { plot_area: "window".into(), plot_window: [0.0, 0.0, 10.0, 10.0], ..dm.clone() },
            PageSetup { plot_transparency: true, ..dm.clone() },
            PageSetup { device: "CADCraft PNG".into(), ..dm.clone() },
            PageSetup { margins_mm: [0.0; 4], ..dm.clone() },
        ] {
            assert!(model_page_saved(&m, &chosen), "a chosen setup is saved: {chosen:?}");
        }
        // A saved page setup is what model_page starts from.
        let mut s = m.clone();
        s.model_page = Some(PageSetup { paper: "ISO A3 (297.00 x 420.00 MM)".into(), width_mm: 297.0, height_mm: 420.0, ..dm });
        assert_eq!(model_page(&s).paper, "ISO A3 (297.00 x 420.00 MM)");
    }

    #[test]
    fn model_paper_units_follow_the_chosen_paper() {
        // The sheet decides, whatever the drawing's length unit is.
        let mut a4 = PageSetup { paper: "ISO A4 (210.00 x 297.00 MM)".into(), ..PageSetup::default() };
        apply_model_paper_units(&mut a4);
        assert_eq!(a4.paper_mm, Some(true), "ISO A4 is a millimetre sheet");
        let mut ansi = PageSetup { paper: "ANSI A (8.50 x 11.00 Inches)".into(), ..PageSetup::default() };
        apply_model_paper_units(&mut ansi);
        assert_eq!(ansi.paper_mm, Some(false), "ANSI A is an inch sheet");
        // A user size in millimetres is one to one.
        let mut user = PageSetup { paper: "User (300.00 x 400.00 MM)".into(), ..PageSetup::default() };
        apply_model_paper_units(&mut user);
        assert_eq!(user.paper_mm, Some(true));
    }

    #[test]
    fn lookup_and_sheet() {
        assert_eq!(paper_size("a4").map(|p| p.width_mm), Some(210.0));
        assert_eq!(paper_size("ansi b").map(|p| p.height_mm), Some(17.0 * 25.4));
        assert_eq!(paper_size("Letter").map(|p| p.name), Some("ANSI A (8.50 x 11.00 Inches)"));
        assert!(paper_size("").is_none());
        assert!(paper_size("nope").is_none());
        let page = PageSetup { width_mm: 210.0, height_mm: 297.0, margins_mm: [5.0; 4], landscape: true, ..PageSetup::default() };
        let s = Sheet::from_page(&page, 1.0);
        assert_eq!(s.size, Vec2::new(297.0, 210.0));
        assert_eq!(s.printable, Bounds2::new(Vec2::new(5.0, 5.0), Vec2::new(292.0, 205.0)));
        let hostile = PageSetup { width_mm: f64::NAN, height_mm: -1.0, margins_mm: [1e9; 4], ..PageSetup::default() };
        let s = Sheet::from_page(&hostile, 0.0);
        assert!(s.size.x > 0.0 && s.printable == s.bounds());
    }

    #[test]
    fn page_unit_mm_honours_explicit_choice_and_falls_back_to_measurement() {
        let mut imperial = Drawing::new_imperial();
        imperial.header.set_i64("MEASUREMENT", 0);
        let mut metric = Drawing::new_metric();
        metric.header.set_i64("MEASUREMENT", 1);
        let unset = PageSetup::default();
        let mm = PageSetup { paper_mm: Some(true), ..PageSetup::default() };
        let inches = PageSetup { paper_mm: Some(false), ..PageSetup::default() };
        assert_eq!(page_unit_mm(&imperial, &unset), 25.4);
        assert_eq!(page_unit_mm(&imperial, &mm), 1.0);
        assert_eq!(page_unit_mm(&imperial, &inches), 25.4);
        assert_eq!(page_unit_mm(&metric, &unset), 1.0);
        assert_eq!(page_unit_mm(&metric, &mm), 1.0);
        assert_eq!(page_unit_mm(&metric, &inches), 25.4);
    }
}

/// What a layout's saved page setup says about how to plot it, for a plot that was not given the
/// matching options (#2493): the plot window, whether to scale to fit, the saved scale, and
/// centring.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SavedPlot {
    /// The saved plot window, when the plot area is "window" and its corners are a real box.
    pub window: Option<Bounds2>,
    /// Scale to fit the window (or the extents) on the printable area.
    pub fit: bool,
    /// The saved plot scale, paper units per drawing unit, when it isn't scale to fit or 1:1.
    pub scale: Option<f64>,
    /// Centre the plot on the printable area.
    pub center: bool,
    /// The plot area is "extents" (and not a window): a layout's extents are placed on the
    /// printable area like model space, centred or at the plot offset (#3821).
    pub extents: bool,
}

impl SavedPlot {
    /// Paper units per drawing unit a layout plots at on `sheet`: the saved scale, or the one that
    /// fits its plot window on the printable area. Fitted to its extents, which a page setup does
    /// not say, it counts as 1:1.
    pub fn scale_on(&self, sheet: &Sheet) -> f64 {
        let (true, Some(w)) = (self.fit, &self.window) else { return self.scale.unwrap_or(1.0) };
        let p = &sheet.printable;
        let s = (p.width() / w.width().max(1e-12)).min(p.height() / w.height().max(1e-12));
        if s.is_finite() && s > 0.0 { s } else { 1.0 }
    }
}

/// The saved plot settings of `page`. A layout plotted over its whole sheet ("layout" plot area)
/// has nothing to fit, so scale to fit only counts for a window or the extents.
pub fn saved_plot(page: &PageSetup) -> SavedPlot {
    let [x1, y1, x2, y2] = page.plot_window;
    let window = (page.plot_area.eq_ignore_ascii_case("window") && [x1, y1, x2, y2].iter().all(|v| v.is_finite()))
        .then(|| Bounds2::new(Vec2::new(x1, y1), Vec2::new(x2, y2)))
        .filter(|w| w.width() > 0.0 && w.height() > 0.0);
    let fit = page.scale_to_fit && (window.is_some() || page.plot_area.eq_ignore_ascii_case("extents"));
    let scale = Some(page.scale).filter(|s| !page.scale_to_fit && s.is_finite() && *s > 0.0 && (*s - 1.0).abs() > 1e-9);
    let extents = window.is_none() && page.plot_area.eq_ignore_ascii_case("extents");
    SavedPlot { window, fit, scale, center: page.center, extents }
}

/// The area a placed plot shows, in paper units: the printable area, cut to the plot window when
/// there is one (`window`, then the mapping `p' = (p - from) * s + to`). A window plot is clipped
/// to the window, so what lies outside it never reaches the sheet even when the window's shape
/// leaves paper to spare (#3087). A window placed off the printable area gives an empty area, and
/// so does a mapping that puts a window corner at a point that is not finite.
/// The PDF plot, the PNG plot and the preview all take their clip from here.
pub fn plot_area(printable: &Bounds2, window: Option<(&Bounds2, Vec2, f64, Vec2)>) -> Bounds2 {
    let Some((w, from, s, to)) = window else { return *printable };
    let (a, b) = ((w.min - from) * s + to, (w.max - from) * s + to);
    // A corner that is not finite: an empty area at the printable corner. Asked of the corners
    // before they are cut to the printable area, because `min` and `max` drop a NaN and would
    // leave the whole printable area.
    if !(a.is_finite() && b.is_finite()) {
        return Bounds2 { min: printable.min, max: printable.min };
    }
    let min = a.min(b).max(printable.min);
    let max = a.max(b).min(printable.max);
    // No overlap: `max` falls below `min` on an axis; raised to `min`, it leaves an empty area
    // there. Either way nothing is drawn.
    Bounds2 { min, max: max.max(min) }
}

#[cfg(test)]
mod plot_area_tests {
    use super::*;

    fn printable() -> Bounds2 {
        Bounds2 { min: Vec2::new(10.0, 10.0), max: Vec2::new(287.0, 200.0) }
    }

    /// The plot area of the window from `min` to `max`, placed at scale `s` with no offset.
    fn area(min: (f64, f64), max: (f64, f64), s: f64) -> Bounds2 {
        let w = Bounds2 { min: Vec2::new(min.0, min.1), max: Vec2::new(max.0, max.1) };
        plot_area(&printable(), Some((&w, Vec2::ZERO, s, Vec2::ZERO)))
    }

    #[test]
    fn a_window_cuts_the_printable_area_to_its_part_of_it() {
        let p = printable();
        assert_eq!(plot_area(&p, None), p, "no window: the printable area");
        let inside = area((50.0, 50.0), (100.0, 80.0), 1.0);
        assert_eq!(inside, Bounds2 { min: Vec2::new(50.0, 50.0), max: Vec2::new(100.0, 80.0) }, "a window on the printable area: the window");
        let partly = area((-50.0, 50.0), (100.0, 500.0), 1.0);
        assert!(p.contains_box(&partly), "a window partly off it stays on the printable area: {partly:?}");
        assert!(partly.width() > 0.0 && partly.width() < p.width(), "cut on the left: {partly:?}");
        assert!(partly.height() > 0.0 && partly.height() < p.height(), "cut at the top: {partly:?}");
    }

    #[test]
    fn nothing_is_shown_for_a_window_off_the_sheet_or_a_scale_that_is_not_finite() {
        for (min, max, s) in
            [((300.0, 50.0), (400.0, 80.0), 1.0), ((50.0, 50.0), (100.0, 80.0), f64::NAN), ((50.0, 50.0), (100.0, 80.0), f64::INFINITY)]
        {
            let a = area(min, max, s);
            assert!(a.min.is_finite() && a.max.is_finite(), "window {min:?}..{max:?} at scale {s}: {a:?}");
            assert!(a.width() == 0.0 || a.height() == 0.0, "window {min:?}..{max:?} at scale {s} shows {a:?}");
        }
    }
}

#[cfg(test)]
mod wide_name_tests {
    use super::*;

    /// A name typed on a Japanese keyboard arrives in full-width forms (`Ｂ５ (ＪＩＳ)`); it must
    /// resolve to the same sheet as `B5 (JIS)`.
    #[test]
    fn full_width_names_resolve_like_their_ascii_forms() {
        for (wide, ascii) in [("Ｂ５ (ＪＩＳ)", "B5 (JIS)"), ("Ａ４", "A4"), ("Ｂ４", "B4")] {
            let w = paper_size(wide).unwrap_or_else(|| panic!("{wide}"));
            let a = paper_size(ascii).unwrap_or_else(|| panic!("{ascii}"));
            assert_eq!(w.name, a.name, "{wide} vs {ascii}");
        }
        // The Japanese spellings still work, and the ideographic space is a separator.
        assert_eq!(paper_size("はがき").map(|p| p.name), paper_size("Japanese Postcard").map(|p| p.name));
        assert_eq!(paper_size("　Ｂ５　").map(|p| p.name), Some(paper_size("B5").unwrap().name));
    }
}
