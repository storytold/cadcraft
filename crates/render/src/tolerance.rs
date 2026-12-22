//! TOLERANCE: feature control frames. The layout lives in `cadcraft_doc::gdt`; here the text is
//! measured with the dimension style's font and everything is drawn: the boxes with DIMCLRD,
//! symbols and text with DIMCLRT (ByBlock = the entity's own colour, as for dimensions).

use cadcraft_color::Color;
use cadcraft_doc::{Drawing, Entity, GdtLayout, GdtPrim, GdtText, Tolerance};
use cadcraft_geom::{Arc as GArc, Bounds2, Circle as GCircle, Segment, Vec2};

use crate::{Builder, Ctx, DimText, Ink, ink};

/// The frame laid out with the font and text parameters it draws with: the one source for [`draw`]
/// and the complete-content scan ([`ink_boxes`]), so the geometry the two report cannot diverge.
pub(crate) struct GdtDraw {
    pub style: cadcraft_doc::DimStyle,
    pub layout: GdtLayout,
    pub text: DimText,
}

/// Lay the frame out with its dimension style's text font, width factor and oblique — the numbers
/// [`draw`] and the content scan both shape with. The dimension style is the layout's own copy: the
/// frame names it, but the drawing owns its strings.
pub(crate) fn layout_for(d: &Drawing, t: &Tolerance) -> GdtDraw {
    #[cfg(test)]
    TOLERANCE_LAYOUTS.with(|n| n.set(n.get().saturating_add(1)));
    let style = d.dim_style(&t.style).cloned().unwrap_or_default();
    let text = crate::dim_text(d, &style);
    let layout = t.layout(d, &|s, h| cadcraft_fonts::text_width(&text.font, s, h, text.width_factor));
    GdtDraw { style, layout, text }
}

/// The frame laid out with the font of its dimension style's text style.
pub fn tolerance_in(d: &Drawing, t: &Tolerance) -> GdtLayout {
    layout_for(d, t).layout
}

/// Points of a frame primitive, tessellated at `tol` (a fill's triangle as is).
pub fn gdt_points(p: &GdtPrim, tol: f64) -> Vec<Vec2> {
    let mut pts = Vec::new();
    match p {
        GdtPrim::Line(v) => pts.clone_from(v),
        GdtPrim::Circle { center, radius } => GCircle::new(*center, *radius).tessellate(tol, &mut pts),
        GdtPrim::Arc { center, radius, start, end } => {
            Segment::Arc { arc: GArc::new(*center, *radius, *start, *end), ccw: true }.tessellate(tol, &mut pts)
        }
        GdtPrim::Fill(t) => pts.extend_from_slice(t),
    }
    pts
}

/// The parameters one laid-out run draws with: the frame's rotation, the style's width factor and
/// oblique, at the run's own position and height. A run is drawn upright whatever the text style's
/// backwards/upside-down flags say (`draw` does not apply them for a frame), so neither does this.
fn run_params(dt: &DimText, tx: &GdtText) -> cadcraft_fonts::TextParams {
    cadcraft_fonts::TextParams {
        rotation: tx.rotation,
        width_factor: dt.width_factor,
        oblique: dt.oblique,
        ..cadcraft_fonts::TextParams::new(tx.pos, tx.height)
    }
}

#[cfg(test)]
std::thread_local! {
    /// How many frame layouts the renderer started (the test witness for a refusal that must
    /// precede the layout).
    pub(crate) static TOLERANCE_LAYOUTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many frame primitives the exact draw prepared before drawing them.
    pub(crate) static TOLERANCE_POINTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn points_prepared() -> usize {
    TOLERANCE_POINTS.with(std::cell::Cell::get)
}

/// The work a frame primitive may cost to turn into its points, charged before [`gdt_points`]
/// tessellates it. A circle or arc is the expensive case; a line or fill only copies its points.
fn preparation_work(p: &GdtPrim) -> usize {
    match p {
        GdtPrim::Line(v) => v.len().saturating_add(8),
        GdtPrim::Fill(t) => t.len().saturating_add(8),
        GdtPrim::Circle { .. } | GdtPrim::Arc { .. } => SYMBOL_WORK,
    }
}

fn prepare_points(b: &mut Builder, p: &GdtPrim, tol: f64) -> Option<Vec<Vec2>> {
    if b.work.is_some() && !b.spend_work(preparation_work(p)) {
        return None;
    }
    #[cfg(test)]
    TOLERANCE_POINTS.with(|n| n.set(n.get().saturating_add(1)));
    Some(gdt_points(p, tol))
}

pub(crate) fn draw(b: &mut Builder, ctx: &Ctx, e: &Entity, t: &Tolerance, lw: f32, tol: f64) {
    let d = ctx.d;
    // The frame's runs are measured and shaped by the layout, and its dimension style and text
    // font are copied: charge them before either, including a frame that draws no glyph.
    if b.entity_layout_payload(e).is_none() {
        return;
    }
    // The layout's drawing-owned styles and its parse/measure of the frame string are charged
    // before [`layout_for`] copies or runs them, with the same accounting [`ink_boxes`] uses. An
    // ordinary build has no allowance and evaluates no estimate here.
    if let Some(work) = b.work {
        let mut dim_paid = work.dim_styles_paid.get();
        let mut text_paid = work.text_styles_paid.get();
        let ok = charge_layout(d, t, &mut dim_paid, &mut text_paid, |n| b.spend_work(n));
        work.dim_styles_paid.set(dim_paid);
        work.text_styles_paid.set(text_paid);
        if !ok {
            b.list.truncated = true;
            return;
        }
    }
    let GdtDraw { style: st, layout: g, text: dt } = layout_for(d, t);
    let layer_name = if e.common.layer == "0" { ctx.block_layer.as_deref().unwrap_or("0") } else { e.common.layer.as_str() };
    let layer_color = ctx.layer_color(layer_name).unwrap_or(Color::Index(7));
    let own = match e.common.color {
        Color::ByLayer => layer_color,
        Color::ByBlock => ctx.block_color,
        c => c,
    };
    let frame_rgb: Ink = ink(st.dim_line_color, layer_color, own);
    let text_rgb: Ink = ink(st.text_color, layer_color, own);
    for p in &g.frame {
        // A selection along a fence takes a straight frame edge, not a curve's chord.
        if !b.straight || matches!(p, GdtPrim::Line(_)) {
            if b.work.is_some_and(|w| w.left() == 0) {
                b.list.truncated = true;
                return;
            }
            let Some(pts) = prepare_points(b, p, tol) else { return };
            b.polyline(ctx, frame_rgb, lw, &pts);
        }
    }
    if !b.opts.text {
        return;
    }
    for p in &g.symbols {
        if b.work.is_some_and(|w| w.left() == 0) {
            b.list.truncated = true;
            return;
        }
        // A symbol's tessellation is charged before it runs; a refused charge stops the exact
        // draw instead of tessellating every remaining symbol.
        let Some(pts) = prepare_points(b, p, tol) else { return };
        if matches!(p, GdtPrim::Fill(_)) {
            b.tris(ctx, text_rgb, &pts);
        } else {
            b.polyline(ctx, text_rgb, lw, &pts);
        }
    }
    for tx in &g.texts {
        if b.work.is_some_and(|w| w.left() == 0) {
            b.list.truncated = true;
            return;
        }
        if b.work.is_some() && !b.spend_work(tx.value.len().saturating_add(super::blocks::shape_work(&tx.value)).saturating_add(96)) {
            return;
        }
        let p = run_params(&dt, tx);
        let (sh, _) = cadcraft_fonts::place(&dt.font, &tx.value, &p);
        b.shaped(ctx, text_rgb, lw, &sh);
    }
}

/// How much one character of the frame string may cost while it is parsed into runs and measured,
/// in the bytes unit of [`super::blocks::MAX_ATTRIBUTE_WORK`]: parsing pushes a run per character
/// and the layout measures every run with the text font.
const FRAME_PER_CHAR: usize = 96;

/// What one symbol's geometry and the box reported for it may cost. A symbol is at most a handful
/// of primitives, and the box is placed with the frame.
const SYMBOL_WORK: usize = 512;

/// Charge what laying a frame out copies from the drawing and measures from the frame text, before
/// [`layout_for`] runs: the dimension style and its text style, and the parse/measure of the frame
/// string. [`ink_boxes`] and [`draw`] share it, so the content scan and the renderer agree. False
/// when the frame string is oversized or the allowance is spent: nothing is laid out.
fn charge_layout(d: &Drawing, t: &Tolerance, dim_table_paid: &mut bool, text_table_paid: &mut bool, mut charge: impl FnMut(usize) -> bool) -> bool {
    // The frame string is parsed run by run; refuse an oversized one before an estimator walks it.
    if t.text.len() > super::blocks::MAX_ATTRIBUTE_WORK {
        return false;
    }
    let Some(style) = super::blocks::charged_dim_style(d, &t.style, dim_table_paid, &mut charge) else {
        return false;
    };
    let dim_payload = style.map_or(512, super::blocks::dim_style_payload);
    let text_style = style.map_or("Standard", |st| st.text_style.as_str());
    // The style is the drawing's: its clone and its text style's strings are charged before the
    // layout copies them. Both layout_for and Tolerance::text_size take a copy.
    charge(dim_payload.saturating_mul(2))
        && super::text_entity::charge_text_style(d, text_style, text_table_paid, &mut charge)
        && charge(t.text.len().saturating_mul(FRAME_PER_CHAR).saturating_add(512))
}

/// The frame's own ink, as [`draw`] lays it out: every region it draws in the text colour — each
/// symbol's geometry and each text run's placed box — in the frame's coordinates and orientation,
/// reduced once by the caller around its container transform. The hit build draws the frame alone
/// (`text: false`), so a whole-object proof that used only that geometry could enclose the frame
/// while excluding real ink: a symbol or an oblique run past the frame's own bounds would then be
/// no part of the reference.
///
/// `charge` is called with the bytes of each step **before** it runs or allocates: the dimension
/// style and its text style, the parse and measure of the frame string, every shaping and symbol,
/// and each box reported. `None` when it refuses, so a caller never certifies a partial set. A run
/// or symbol that draws no ink supplies no region.
pub(crate) fn ink_boxes(
    d: &Drawing,
    t: &Tolerance,
    dim_table_paid: &mut bool,
    text_table_paid: &mut bool,
    mut charge: impl FnMut(usize) -> bool,
) -> Option<Vec<[Vec2; 4]>> {
    // The frame string is parsed run by run; refuse an oversized one before an estimator walks it.
    if !charge_layout(d, t, dim_table_paid, text_table_paid, &mut charge) {
        return None;
    }
    let g = layout_for(d, t);
    let mut out = Vec::new();
    // Symbols are measured along the frame and turned back, so their regions keep the frame's
    // orientation, as the runs' do, and the caller's transform reduces each region only once.
    let rotation = t.rotation();
    for p in &g.layout.symbols {
        if !charge(SYMBOL_WORK) {
            return None;
        }
        let b = prim_bounds(p, rotation);
        if b.is_empty() || !(b.min.is_finite() && b.max.is_finite()) {
            continue;
        }
        if out.len() >= super::blocks::MAX_ATTRIBUTE_BOXES {
            return None;
        }
        out.push(b.corners().map(|q| q.rotate(rotation)));
    }
    for tx in &g.layout.texts {
        // The run's own bytes and the shaping of its characters, charged before the font runs.
        if !charge(tx.value.len().saturating_add(super::blocks::shape_work(&tx.value)).saturating_add(96)) {
            return None;
        }
        let (sh, _, corners) = cadcraft_fonts::place_with_box(&g.text.font, &tx.value, &run_params(&g.text, tx));
        // Whitespace and formatting alone shape no ink: the renderer emits no polylines or fills for
        // it, so it cannot supply a target. `place_with_box`'s rectangle is the run's placed box
        // (nominal extent and actual ink, descent included), in the run's own orientation.
        let drawn = sh.strokes.iter().any(|path| !path.is_empty()) || sh.glyphs.iter().flatten().any(|path| !path.is_empty());
        if !drawn || corners.iter().any(|q| !q.is_finite()) {
            continue;
        }
        if out.len() >= super::blocks::MAX_ATTRIBUTE_BOXES {
            return None;
        }
        out.push(corners);
    }
    Some(out)
}

/// The ink of one symbol primitive in coordinates turned back by `rotation`: its own points, or the
/// whole circle or arc it draws. A stroke lies inside that circle, so the box never depends on how
/// finely it is tessellated, and an arc's box keeps only the part of the circle the sweep covers.
fn prim_bounds(p: &GdtPrim, rotation: f64) -> Bounds2 {
    let local = |q: Vec2| q.rotate(-rotation);
    match p {
        GdtPrim::Line(v) => Bounds2::from_points(v.iter().map(|q| local(*q))),
        GdtPrim::Fill(t) => Bounds2::from_points(t.iter().map(|q| local(*q))),
        GdtPrim::Circle { center, radius } => {
            let c = local(*center);
            Bounds2::new(c - Vec2::new(*radius, *radius), c + Vec2::new(*radius, *radius))
        }
        GdtPrim::Arc { center, radius, start, end } => arc_bounds(local(*center), *radius, *start - rotation, *end - rotation),
    }
}

/// The box of the counter-clockwise arc from `start` to `end`: its two ends and every axis extreme
/// the sweep crosses.
fn arc_bounds(center: Vec2, radius: f64, start: f64, end: f64) -> Bounds2 {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let at = |a: f64| center + Vec2::from_angle(a) * radius;
    let mut pts = vec![at(start), at(end)];
    let sweep = (end - start).rem_euclid(TAU);
    for angle in [0.0, FRAC_PI_2, PI, 3.0 * FRAC_PI_2] {
        // An extreme on the arc's own end still bounds the same ink the endpoint does.
        if (angle - start).rem_euclid(TAU) <= sweep {
            pts.push(at(angle));
        }
    }
    Bounds2::from_points(pts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::{DimStyle, Drawing, TextStyle};
    use cadcraft_geom::Vec3;

    /// A drawing with the probes' dimension and text style: text height 1, gap 0.25, and a 45°
    /// oblique stroke font, whose run ink leaves the frame's own nominal box.
    fn framed(text: &str) -> (Drawing, Tolerance) {
        let mut d = Drawing::new_metric();
        d.text_styles.push(TextStyle { name: "TOLTEXT".into(), oblique: std::f64::consts::FRAC_PI_4, ..Default::default() });
        d.dim_styles.push(DimStyle {
            name: "TOLDIM".into(),
            text_style: "TOLTEXT".into(),
            text_height: 1.0,
            text_gap: 0.25,
            scale: 1.0,
            ..Default::default()
        });
        let t = Tolerance { insert: Vec3::ZERO, dir: Vec3::new(1.0, 0.0, 0.0), style: "TOLDIM".into(), text: text.into() };
        (d, t)
    }

    #[test]
    fn a_run_reports_the_ink_its_frame_does_not_hold() {
        let (d, t) = framed("E");
        let g = layout_for(&d, &t);
        let boxes = ink_boxes(&d, &t, &mut false, &mut false, |_| true).expect("the full allowance covers a small frame");
        assert_eq!(boxes.len(), 1, "one run and no symbol");
        let run = Bounds2::from_points(boxes[0]);
        assert!(
            run.max.x > g.layout.bounds.max.x + 0.1,
            "the oblique run's placed box passes the frame ({} vs {})",
            run.max.x,
            g.layout.bounds.max.x
        );
        // The renderer's own shaping reaches into that region, through the same parameters `draw`
        // shapes with.
        let tx = g.layout.texts.first().expect("the run");
        let (sh, _) = cadcraft_fonts::place(&g.text.font, &tx.value, &run_params(&g.text, tx));
        let ink = Bounds2::from_points(sh.strokes.iter().flatten().chain(sh.glyphs.iter().flatten().flatten()).copied());
        assert!(run.contains_box(&ink), "the reported region holds the drawn ink");
    }

    #[test]
    fn a_symbol_reports_the_geometry_it_draws() {
        let (d, t) = framed(r"{\Fgdt;j}");
        let g = layout_for(&d, &t);
        let boxes = ink_boxes(&d, &t, &mut false, &mut false, |_| true).expect("the full allowance covers a small frame");
        assert!(!boxes.is_empty(), "the position symbol is a region");
        assert!(g.layout.texts.is_empty(), "the frame has no run");
        for p in &g.layout.symbols {
            let ink = Bounds2::from_points(gdt_points(p, 1e-4));
            assert!(!ink.is_empty(), "the symbol draws a stroke");
            assert!(boxes.iter().any(|c| Bounds2::from_points(*c).contains_box(&ink)), "a reported region holds each drawn symbol stroke");
        }
    }

    /// A symbol's region is measured along the frame, as a run's is, so the container transform
    /// that follows reduces it once. A box taken along the block's axes would be reduced twice.
    #[test]
    fn a_symbol_region_keeps_the_frame_orientation() {
        // Circularity is one circle of radius 0.45 text heights.
        let (d, mut t) = framed(r"{\Fgdt;e}");
        t.dir = Vec3::new(1.0, 1.0, 0.0);
        let boxes = ink_boxes(&d, &t, &mut false, &mut false, |_| true).expect("the full allowance covers a small frame");
        assert_eq!(boxes.len(), 1, "one symbol and no run");
        let [a, b, c, _] = boxes[0];
        let along = Vec2::from_angle(t.rotation());
        assert!((b - a).normalized().dot(along).abs() > 1.0 - 1e-9, "the region's first edge runs along the frame");
        assert!((a.dist(b) - 0.9).abs() < 1e-9 && (b.dist(c) - 0.9).abs() < 1e-9, "the region is the circle's own square");
    }

    /// Every symbol, arcs and filled arrowheads included, stays inside a reported region when the
    /// frame is turned off the axes.
    #[test]
    fn every_turned_symbol_stays_inside_its_region() {
        for code in "jrifbagceudkhtnmlsp".chars() {
            let (d, mut t) = framed(&format!(r"{{\Fgdt;{code}}}"));
            t.dir = Vec3::new(0.8, -0.6, 0.0);
            let g = layout_for(&d, &t);
            let boxes = ink_boxes(&d, &t, &mut false, &mut false, |_| true).expect("the full allowance covers a small frame");
            let turn = -t.rotation();
            assert!(!g.layout.symbols.is_empty(), "{code} draws a symbol");
            for p in &g.layout.symbols {
                let ink = Bounds2::from_points(gdt_points(p, 1e-4).into_iter().map(|q| q.rotate(turn)));
                assert!(
                    boxes.iter().any(|c| Bounds2::from_points(c.map(|q| q.rotate(turn))).expand(1e-9).contains_box(&ink)),
                    "{code}: a region holds the turned stroke"
                );
            }
        }
    }

    #[test]
    fn a_frame_that_draws_no_ink_reports_no_region() {
        let (d, t) = framed("");
        assert!(ink_boxes(&d, &t, &mut false, &mut false, |_| true).is_some_and(|boxes| boxes.is_empty()), "an empty frame supplies no region");
        // A run of whitespace draws no ink either: the renderer emits no stroke or fill for it.
        let (d, t) = framed(" ");
        assert!(ink_boxes(&d, &t, &mut false, &mut false, |_| true).is_some_and(|boxes| boxes.is_empty()), "a blank run supplies no region");
    }

    #[test]
    fn a_low_allowance_refuses_the_frame_and_the_full_one_is_unchanged() {
        let (d, t) = framed("E");
        let mut needed = 0usize;
        let full = ink_boxes(&d, &t, &mut false, &mut false, |n| {
            needed = needed.saturating_add(n);
            true
        })
        .expect("the full allowance covers a small frame");
        // The exact allowance the walk asked for is enough; one unit less stops the walk at its
        // last charge, before the work that charge stands for.
        let mut spent = 0usize;
        let exact = ink_boxes(&d, &t, &mut false, &mut false, |n| {
            spent = spent.saturating_add(n);
            spent <= needed
        });
        assert_eq!(exact.as_ref(), Some(&full), "the same regions at the full allowance");
        let mut spent = 0usize;
        let short = ink_boxes(&d, &t, &mut false, &mut false, |n| {
            spent = spent.saturating_add(n);
            spent <= needed.saturating_sub(1)
        });
        assert_eq!(short, None, "a refused charge stops the walk instead of certifying a partial set");
        assert!(needed > 0 && spent <= needed, "the walk never spends more than the allowance ({spent} <= {needed})");
    }

    #[test]
    fn an_oversized_frame_string_is_refused_before_it_is_estimated() {
        let (d, mut t) = framed("");
        t.text = "X".repeat(crate::blocks::MAX_ATTRIBUTE_WORK + 1);
        assert_eq!(ink_boxes(&d, &t, &mut false, &mut false, |_| true), None, "the length refusal precedes the parser");
    }
    fn frame_style_charge(d: &Drawing, name: &str, paid: &mut bool) -> usize {
        let (_, mut t) = framed("E");
        t.style = name.into();
        let mut total = 0;
        assert!(charge_layout(d, &t, paid, &mut true, |n| {
            total += n;
            true
        }));
        total
    }

    /// The matching style is the first entry, so a charge that stopped at it would let the layout
    /// reach its by-name lookup. The whole table is charged instead.
    /// One scan pays the dimension-style table whole once. The first frame's lookup pays every
    /// name; a later frame's lookup pays only its own names.
    #[test]
    fn one_scan_pays_one_dimension_style_table_charge() {
        let mut d = Drawing::new_metric();
        for i in 0..200 {
            d.dim_styles.push(cadcraft_doc::DimStyle { name: format!("D{i:03}"), ..Default::default() });
        }
        let mut paid = false;
        let first = frame_style_charge(&d, "D000", &mut paid);
        let second = frame_style_charge(&d, "D001", &mut paid);
        let table: usize = d.dim_styles.iter().map(|st| (st.name.len() + "D000".len() + 1) * 2).sum();
        assert!(first >= table, "the first frame pays the whole table: {first} < {table}");
        assert!(second < table, "the second frame does not pay it again: {second} >= {table}");
    }

    #[test]
    fn a_frame_charges_its_whole_dimension_style_table() {
        let mut d = Drawing::new_metric();
        for i in 0..500 {
            d.dim_styles.push(DimStyle { name: format!("D{i:03}"), ..Default::default() });
        }
        let table: usize = d.dim_styles.iter().map(|st| (st.name.len() + "D000".len() + 1) * 2).sum();
        assert!(frame_style_charge(&d, "D000", &mut false) >= table, "the whole table's names are charged");
    }
}
