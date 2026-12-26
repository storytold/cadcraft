//! The doc extents' stroke advance bounds are the stroke table's extremes:
//! `STROKE_ADV_MIN`/`STROKE_ADV_MAX` in cadcraft-doc are pinned against the
//! glyphs here, so a table change that moves an extreme fails loudly instead
//! of silently mis-bounding aligned text.

use cadcraft_doc::{STROKE_ADV_MAX, STROKE_ADV_MIN};
use cadcraft_fonts::char_advance;
use cadcraft_geom::wrap_advance;

/// Per-cap-height advance (advance + gap, in cap heights) for a doc bound.
fn footprint(adv: f64) -> f64 {
    (adv + 1.6) / 6.0
}

#[test]
fn doc_stroke_bounds_are_the_table_extremes() {
    // The maximum advance in the table is 'm' alone.
    assert_eq!(char_advance('m'), footprint(STROKE_ADV_MAX), "'m' is not the widest glyph");
    // The doc bounds are exactly the extremes of the table's advances
    // (fallback advances for glyphs the table lacks sit inside them).
    let mut lo = f64::MAX;
    let mut hi = 0.0f64;
    for c in (0x20u32..=0x2FFF).filter_map(char::from_u32) {
        let a = char_advance(c);
        lo = lo.min(a);
        hi = hi.max(a);
        assert!(a >= footprint(STROKE_ADV_MIN) && a <= footprint(STROKE_ADV_MAX), "{c:?} advance {a} outside the doc bounds");
    }
    assert_eq!(lo, footprint(STROKE_ADV_MIN), "the narrowest table advance moved");
    assert_eq!(hi, footprint(STROKE_ADV_MAX), "the widest table advance moved");
}

/// A wrapped MTEXT's box counts its lines by [`wrap_advance`]: a character it takes for narrower than
/// the stroke font draws it would put the last lines outside the box.
#[test]
fn wrap_advances_cover_the_stroke_font() {
    let short: String = (0x20u32..=0x2FFF).filter_map(char::from_u32).filter(|&c| wrap_advance(c).is_some_and(|a| a < char_advance(c))).collect();
    assert!(short.is_empty(), "narrower than drawn: {short:?}");
}
