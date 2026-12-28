//! Paper sizes and the layout sheet (paper rectangle, printable area) for paper space.
//!
//! Paper-space units follow a layout's explicit page-setup choice (millimetres or inches), and
//! otherwise `MEASUREMENT` (millimetres when 1, inches otherwise). The sheet's lower-left corner is the paper-space origin.
//! Model-space plots have no stored page setup, so they take their units from the paper itself
//! ([`model_page`], [`model_unit_mm`]).

use cadcraft_doc::{Drawing, PageSetup, Space};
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

/// The page a model-space plot starts from: ISO A4 in a drawing whose length unit is metric,
/// ANSI A otherwise, with the plot style table Model remembers. Model space keeps no other page
/// settings, so the plot takes its sheet (and its units) from here unless the caller picks
/// another paper.
pub fn model_page(d: &Drawing) -> PageSetup {
    let mut page =
        PageSetup { plot_style_table: d.model_page.as_ref().map(|m| m.plot_style_table.clone()).unwrap_or_default(), ..PageSetup::default() };
    if let Some(p) = paper_size(if metric_length_unit(d) { "A4" } else { "ANSI A" }) {
        page.paper = p.name.into();
        page.width_mm = p.width_mm;
        page.height_mm = p.height_mm;
    }
    apply_model_paper_units(&mut page);
    page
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
        // Margins: left, bottom, right, top (DXF group codes 40..43).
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
    let window = page.plot_area.eq_ignore_ascii_case("window").then(|| window_from_array(page.plot_window).ok()).flatten();
    let framed = window.is_some() || page.plot_area.eq_ignore_ascii_case("extents") || page.plot_area.eq_ignore_ascii_case("display");
    let (fit, scale, center) = saved_placement(page, framed);
    let extents = window.is_none() && page.plot_area.eq_ignore_ascii_case("extents");
    SavedPlot { window, fit, scale, center, extents }
}

/// The placement a page setup asks for a `framed` plot (a window, the extents or the display).
/// A whole layout sheet is not framed: its stored scale applies, and "scale to fit" does not.
fn saved_placement(page: &PageSetup, framed: bool) -> (bool, Option<f64>, bool) {
    let fit = page.scale_to_fit && framed;
    let scale = Some(page.scale).filter(|s| !page.scale_to_fit && s.is_finite() && *s > 0.0 && (*s - 1.0).abs() > 1e-9);
    (fit, scale, page.center)
}

/// Which part of a space a plot covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlotArea {
    /// The whole sheet of a layout.
    Layout,
    /// Everything the space draws.
    Extents,
    /// A rectangle the user picked.
    Window,
    /// The current view of the space.
    Display,
    /// The drawing limits (model space only).
    Limits,
}

impl PlotArea {
    /// Parse a `plotArea` value (case-insensitive).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "layout" => Some(Self::Layout),
            "extents" => Some(Self::Extents),
            "window" => Some(Self::Window),
            "display" => Some(Self::Display),
            "limits" => Some(Self::Limits),
            _ => None,
        }
    }

    /// The plot area a layout's stored `plot_area` resolves to: unsupported stored values
    /// (such as `"limits"` or DXF named `"view"`, group 74 = 3) fall back to the whole sheet.
    pub fn for_layout(s: &str) -> Self {
        match Self::parse(s) {
            Some(Self::Limits) | None => Self::Layout,
            Some(a) => a,
        }
    }

    /// The command and page-setup spelling of this area.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Layout => "layout",
            Self::Extents => "extents",
            Self::Window => "window",
            Self::Display => "display",
            Self::Limits => "limits",
        }
    }
}

/// A resolved plot: the rectangle to plot, and the page setup's placement for it.
///
/// Why: the GUI, preview, PDF, PNG, SVG and the CLI must agree on what "Extents", "Window" and
/// "Display" mean; keeping this in one function stops a second formula in the engine or a dialog.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlotFrame {
    pub area: PlotArea,
    /// The rectangle in the space's units; `None` means the whole sheet (a layout) or the
    /// caller's drawn bounds (the extents, which a plotter measures after building the list).
    pub window: Option<Bounds2>,
    /// Fit the frame to the printable area. A whole layout sheet keeps its stored scale.
    pub fit: bool,
    /// Paper units per drawing unit when not fitting.
    pub scale: Option<f64>,
    /// Centre the plot on the printable area.
    pub center: bool,
}

/// A plot window from two corners, whichever order they were picked in: finite, ordered and
/// non-empty. Returns `Err` for degenerate (width or height <= 1e-9) or non-finite boxes; a
/// valid window with no intersection with the printable area yields `Bounds2::EMPTY` in
/// [`plot_area`] and plots a blank sheet.
pub fn window_from_corners(a: Vec2, b: Vec2) -> Result<Bounds2, String> {
    if !a.is_finite() || !b.is_finite() {
        return Err("the plot window needs four finite coordinates".into());
    }
    let min = Vec2::new(a.x.min(b.x), a.y.min(b.y));
    let max = Vec2::new(a.x.max(b.x), a.y.max(b.y));
    // Why: finite corners can still span past f64::MAX to infinity; a saturating width would then
    // fit a smaller window than the one asked for.
    if !(max.x - min.x).is_finite() || !(max.y - min.y).is_finite() {
        return Err("the plot window is too large: its width and height must be finite".into());
    }
    if max.x - min.x <= 1e-9 || max.y - min.y <= 1e-9 {
        return Err("the plot window needs a width and a height greater than 1e-9".into());
    }
    Ok(Bounds2::new(min, max))
}

/// [`window_from_corners`] for a page setup's `[x1, y1, x2, y2]` corners.
pub fn window_from_array(window: [f64; 4]) -> Result<Bounds2, String> {
    window_from_corners(Vec2::new(window[0], window[1]), Vec2::new(window[2], window[3]))
}

/// A page setup's plot window, validated; `Err` when the file stored none or a degenerate one.
pub fn page_window(page: &PageSetup) -> Result<Bounds2, String> {
    window_from_array(page.plot_window)
}

/// Resolve what a plot of `space` covers: `asked` (or the page setup's area), an explicit
/// `window` for a window plot, and `display` for the live view the engine has. Model space has no
/// stored page setup, so its default is the extents; a layout defaults to its whole sheet.
pub fn resolve_plot_frame(
    d: &Drawing,
    space: &Space,
    page: &PageSetup,
    asked: Option<PlotArea>,
    window: Option<Bounds2>,
    display: Option<Bounds2>,
) -> Result<PlotFrame, String> {
    let model = matches!(space, Space::Model);
    let explicit_window = asked == Some(PlotArea::Window) || window.is_some();
    // Why: model space has no stored page setup; its default is the drawn extents, never the
    // layout-only "layout" in the page object the caller passes.
    let mut area = match asked {
        Some(a) => a,
        // Why: an explicit rectangle is a window plot even when the caller named no area (EXPORT
        // --window, write_framed), as it was before areas were resolved here.
        None if window.is_some() => PlotArea::Window,
        None if model => PlotArea::Extents,
        // Why: a legacy or cloned paper setup may store "limits" or DXF named "view" (group 74 = 3);
        // it plots the whole sheet, while an explicit limits request on paper space is still refused below.
        None => PlotArea::for_layout(&page.plot_area),
    };
    let window = match area {
        PlotArea::Layout => {
            if model {
                return Err("a model-space plot has no layout sheet; use extents, display, limits or window".into());
            }
            None
        }
        // Why: the extents are measured after the display list is built (off layers and viewport
        // clips change them), so the caller uses its drawn bounds rather than a document box.
        PlotArea::Extents => None,
        PlotArea::Window => match window {
            Some(w) => Some(window_from_corners(w.min, w.max)?),
            None => match page_window(page) {
                Ok(w) => Some(w),
                Err(e) if explicit_window => return Err(e),
                // Why: a file-stored setup with plot_area = "window" and a degenerate or
                // non-finite saved window (e.g. a DXF reader clamping non-finite corners to 0)
                // falls back to the whole sheet when the caller did not explicitly ask for a
                // window plot.
                Err(_) => {
                    area = PlotArea::Layout;
                    None
                }
            },
        },
        PlotArea::Display => match display {
            Some(w) => Some(window_from_corners(w.min, w.max)?),
            // Why: a saved "display" page setup has no view in the file; the extents are the stable
            // fallback for a headless plot, while the engine passes the live view when it has one.
            None => None,
        },
        PlotArea::Limits => {
            if !model {
                return Err("limits is a model-space plot area, not a layout one".into());
            }
            let lo = d.header.point("LIMMIN").map(|p| p.xy()).unwrap_or(Vec2::ZERO);
            let hi = d.header.point("LIMMAX").map(|p| p.xy()).unwrap_or(Vec2::new(12.0, 9.0));
            Some(window_from_corners(lo, hi)?)
        }
    };
    let framed = matches!(area, PlotArea::Extents | PlotArea::Window | PlotArea::Display);
    // Why: model space has no stored page setup; its placement is the caller's (fit on, centred),
    // not the layout defaults in `page`.
    let (fit, scale, center) = if model { (true, None, true) } else { saved_placement(page, framed) };
    Ok(PlotFrame { area, window, fit, scale, center })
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

#[cfg(test)]
mod plot_frame_tests {
    use super::*;
    use cadcraft_doc::{Drawing, HVal};
    use cadcraft_geom::Vec3;

    fn paper(d: &Drawing) -> Space {
        Space::Paper(d.layouts[0].name.clone())
    }

    #[test]
    fn a_model_plot_defaults_to_its_drawn_extents_and_has_no_layout_sheet() {
        let d = Drawing::new_metric();
        let frame = resolve_plot_frame(&d, &Space::Model, &model_page(&d), None, None, None).unwrap();
        assert_eq!(frame.area, PlotArea::Extents);
        assert_eq!(frame.window, None);
        assert!(frame.fit && frame.center, "model space fits and centres by default");
        assert!(resolve_plot_frame(&d, &Space::Model, &model_page(&d), Some(PlotArea::Layout), None, None).is_err());
    }

    #[test]
    fn a_whole_layout_keeps_its_saved_scale_instead_of_being_forced_to_one_to_one() {
        let d = Drawing::new_metric();
        let mut page = d.layouts[0].page.clone();
        (page.plot_area, page.scale_to_fit, page.scale) = ("layout".into(), false, 0.02);
        let frame = resolve_plot_frame(&d, &paper(&d), &page, None, None, None).unwrap();
        assert_eq!((frame.area, frame.window, frame.fit, frame.scale), (PlotArea::Layout, None, false, Some(0.02)));
    }

    #[test]
    fn layout_extents_fit_only_when_the_page_setup_asks() {
        let d = Drawing::new_metric();
        let mut page = d.layouts[0].page.clone();
        (page.plot_area, page.scale_to_fit) = ("extents".into(), true);
        let frame = resolve_plot_frame(&d, &paper(&d), &page, None, None, None).unwrap();
        assert_eq!((frame.area, frame.window, frame.fit), (PlotArea::Extents, None, true));
    }

    #[test]
    fn a_window_is_ordered_and_never_blank() {
        let d = Drawing::new_metric();
        let mut page = d.layouts[0].page.clone();
        page.plot_area = "window".into();
        page.plot_window = [100.0, 50.0, 0.0, 0.0]; // picked bottom-right to top-left
        let frame = resolve_plot_frame(&d, &paper(&d), &page, None, None, None).unwrap();
        let w = frame.window.expect("the saved window");
        assert_eq!((w.min, w.max), (Vec2::ZERO, Vec2::new(100.0, 50.0)));
        // An explicit window replaces the saved one, in either corner order.
        let explicit =
            resolve_plot_frame(&d, &paper(&d), &page, Some(PlotArea::Window), Some(Bounds2::new(Vec2::new(5.0, 7.0), Vec2::new(1.0, 2.0))), None)
                .unwrap();
        assert_eq!(explicit.window.unwrap().min, Vec2::new(1.0, 2.0));
        // A stored degenerate or non-finite window falls back to the whole sheet when the caller
        // did not ask for a window explicitly; an explicit window request still returns an error.
        page.plot_window = [0.0, 0.0, 0.0, 0.0];
        let fallback = resolve_plot_frame(&d, &paper(&d), &page, None, None, None).unwrap();
        assert_eq!((fallback.area, fallback.window, fallback.fit), (PlotArea::Layout, None, false));
        assert!(resolve_plot_frame(&d, &paper(&d), &page, Some(PlotArea::Window), None, None).is_err());
        page.plot_window = [0.0, 0.0, f64::NAN, 1.0];
        let fallback = resolve_plot_frame(&d, &paper(&d), &page, None, None, None).unwrap();
        assert_eq!((fallback.area, fallback.window, fallback.fit), (PlotArea::Layout, None, false));
        assert!(resolve_plot_frame(&d, &paper(&d), &page, Some(PlotArea::Window), None, None).is_err());
        assert!(resolve_plot_frame(&d, &paper(&d), &page, Some(PlotArea::Window), Some(Bounds2::new(Vec2::ZERO, Vec2::ZERO)), None).is_err());
        assert!(window_from_corners(Vec2::ZERO, Vec2::new(1e-10, 1.0)).is_err());
        // Finite corners whose span overflows to infinity are refused, not fitted as a narrower box.
        assert!(window_from_corners(Vec2::new(-1e308, 0.0), Vec2::new(1e308, 10.0)).is_err());
        assert!(window_from_corners(Vec2::new(-8e307, 0.0), Vec2::new(8e307, 10.0)).is_ok(), "a finite span is still a window");
    }

    #[test]
    fn display_uses_the_live_view_and_falls_back_to_extents() {
        let d = Drawing::new_metric();
        let mut page = d.layouts[0].page.clone();
        page.plot_area = "display".into();
        let view = Bounds2::new(Vec2::new(10.0, 20.0), Vec2::new(30.0, 60.0));
        let frame = resolve_plot_frame(&d, &paper(&d), &page, None, None, Some(view)).unwrap();
        assert_eq!(frame.window, Some(view));
        // A headless caller with no view falls back to the drawn extents, not a guess.
        assert_eq!(resolve_plot_frame(&d, &paper(&d), &page, None, None, None).unwrap().window, None);
    }

    #[test]
    fn a_stored_limits_area_on_a_layout_falls_back_to_its_sheet() {
        let d = Drawing::new_metric();
        let mut page = d.layouts[0].page.clone();
        page.plot_area = "limits".into();
        let frame = resolve_plot_frame(&d, &paper(&d), &page, None, None, None).unwrap();
        assert_eq!((frame.area, frame.window), (PlotArea::Layout, None), "a legacy area prints the sheet");
        // An explicit limits request on paper space is still refused.
        assert!(resolve_plot_frame(&d, &paper(&d), &page, Some(PlotArea::Limits), None, None).is_err());
    }

    #[test]
    fn limits_are_model_only() {
        let mut d = Drawing::new_metric();
        d.header.set("LIMMIN", HVal::Point(Vec3::new(-1.0, -2.0, 0.0)));
        d.header.set("LIMMAX", HVal::Point(Vec3::new(11.0, 8.0, 0.0)));
        let frame = resolve_plot_frame(&d, &Space::Model, &model_page(&d), Some(PlotArea::Limits), None, None).unwrap();
        assert_eq!(frame.window.unwrap().min, Vec2::new(-1.0, -2.0));
        assert!(resolve_plot_frame(&d, &paper(&d), &d.layouts[0].page, Some(PlotArea::Limits), None, None).is_err());
    }

    #[test]
    fn stored_view_is_distinct_from_display_and_falls_back_to_layout_sheet() {
        assert_eq!(PlotArea::parse("view"), None);
        assert_eq!(PlotArea::parse("display"), Some(PlotArea::Display));

        let d = Drawing::new_metric();
        let mut page = d.layouts[0].page.clone();
        let live_view = Bounds2::new(Vec2::new(10.0, 20.0), Vec2::new(30.0, 60.0));

        page.plot_area = "view".into();
        let frame = resolve_plot_frame(&d, &paper(&d), &page, None, None, Some(live_view)).unwrap();
        assert_eq!((frame.area, frame.window), (PlotArea::Layout, None));

        page.plot_area = "display".into();
        let frame = resolve_plot_frame(&d, &paper(&d), &page, None, None, Some(live_view)).unwrap();
        assert_eq!((frame.area, frame.window), (PlotArea::Display, Some(live_view)));
    }
}
