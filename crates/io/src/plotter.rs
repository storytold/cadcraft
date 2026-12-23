//! The plot hook the apps install ([`plot`]): PDF, PNG or SVG output of a plotter configuration (`output`), on the
//! device's paper (`width`/`height`, `margins` in mm) at its `resolution`.
//!
//! PDF goes to [`crate::pdf`]. PNG draws the sheet on white paper at the device resolution
//! (capped at [`MAX_PNG_PIXELS`]), with the plot style table and lineweights as PDF uses them.
//! SVG shows the sheet of a layout or the model-space extents; `background: white|transparent`
//! sets its page background (default white). PDF and PNG plots draw the plot stamp (`stamp`,
//! [`crate::stamp`]); SVG doesn't.

use std::sync::Arc;

use cadcraft_color::Rgb;
use cadcraft_doc::{Drawing, Space};
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::{Sheet, paper, raster};
use serde_json::Value;

use crate::{IoError, PdfOptions, Result, pdf};

/// Largest PNG plot (pixels); larger sheets are drawn at a lower resolution.
pub const MAX_PNG_PIXELS: f64 = 40.0e6;

/// Plot `space` with JSON options (the engine's `plot` hook): PDF unless `output` is `png` or
/// `svg`. `margins: [l, b, r, t]` (mm) bound the printable area of this plot (model space or a
/// layout).
pub fn plot(d: &Drawing, space: &Space, opts: &Value) -> Result<Vec<u8>> {
    plot_noted(d, space, opts).map(|(bytes, _)| bytes)
}

/// [`plot`], also returning what the plot draws short of the drawing because of a render limit,
/// one note each ([`crate::undashed_note`]).
pub fn plot_noted(d: &Drawing, space: &Space, opts: &Value) -> Result<(Vec<u8>, Vec<String>)> {
    pdf::validate_plot_offset_json(opts)?;
    let output = opts.get("output").and_then(Value::as_str).map(str::to_ascii_lowercase);
    // Why: JSON `null` means absent, matching `EXPORT` and `svg_background`; do not reject a
    // non-SVG plot whose caller serialized an explicit null background.
    if opts.get("background").is_some_and(|v| !v.is_null()) && output.as_deref() != Some("svg") {
        return Err(IoError::Format("`background` applies to SVG plots only".into()));
    }
    let background = svg_background(opts)?;
    if matches!(space, Space::Model) && output.as_deref() == Some("svg") && opts.get("center").and_then(Value::as_bool) == Some(false) {
        return Err(IoError::Format("model-space plot offsets are not supported for SVG; choose PDF/PNG or center the plot".into()));
    }
    let margins = pdf::margins(opts.get("margins"));
    let with_margins;
    let d = match (space, margins) {
        (Space::Paper(n), Some(m)) => {
            let mut c = d.clone();
            if let Some(l) = c.layouts.by_name_mut(n) {
                l.page.margins_mm = m;
            }
            with_margins = c;
            &with_margins
        }
        _ => d,
    };
    let (bytes, undashed) = match output.as_deref() {
        None | Some("pdf") => pdf::plot_noted(d, space, opts)?,
        Some("png") => png(d, space, opts)?,
        Some("svg") => svg(d, space, opts, background)?,
        Some(other) => return Err(IoError::Unsupported(other.to_string())),
    };
    Ok((bytes, crate::undashed_note(undashed).into_iter().collect()))
}

/// The `background` option of an SVG plot (`white` by default).
fn svg_background(opts: &Value) -> Result<crate::svg::SvgBackground> {
    match opts.get("background") {
        None | Some(Value::Null) => Ok(crate::svg::SvgBackground::White),
        Some(Value::String(s)) => {
            crate::svg::SvgBackground::parse(s).ok_or_else(|| IoError::Format("`background` must be white or transparent".into()))
        }
        Some(_) => Err(IoError::Format("`background` must be white or transparent".into())),
    }
}

/// The sheet a plot draws on (a model-space plot's printable area inside the device margins).
fn sheet(d: &Drawing, space: &Space, o: &PdfOptions) -> Result<(Sheet, cadcraft_doc::PageSetup)> {
    let page = pdf::page_for(d, space, o)?;
    Ok((Sheet::from_page(&page, paper::page_unit_mm(d, &page)), page))
}

/// Paper units per drawing unit fitting `b` into the printable area; with `fit: false`, the
/// `scale` option or 1:1, as PDF plots it.
fn fit_scale(b: &Bounds2, sheet: &Sheet, o: &PdfOptions) -> f64 {
    pdf::plot_scale(b, sheet, o.fit != Some(false), o.scale)
}

/// The part of the sheet a PNG plot draws, from the `crop` option: `[x0, y0, x1, y1]` as fractions
/// of the sheet, measured from its top-left corner (so `[0, 0, 1, 1]` is the whole sheet). A preview
/// zoomed in on a detail asks for just that part at the resolution it needs.
fn crop(opts: &Value) -> Result<Option<[f64; 4]>> {
    let Some(raw) = opts.get("crop").filter(|v| !v.is_null()) else { return Ok(None) };
    let v: Vec<f64> = raw.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
    match v[..] {
        [x0, y0, x1, y1]
            if raw.as_array().is_some_and(|a| a.len() == 4)
                && [x0, y0, x1, y1].iter().all(|f| f.is_finite() && (0.0..=1.0).contains(f))
                && x1 - x0 >= 1e-6
                && y1 - y0 >= 1e-6 =>
        {
            Ok(Some([x0, y0, x1, y1]))
        }
        _ => Err(IoError::Format("`crop` must be [x0, y0, x1, y1]: fractions of the sheet from 0 to 1, with x0 < x1 and y0 < y1".into())),
    }
}

/// A raster plot: the sheet at the asked resolution (capped in pixels), cropped when asked, with
/// the stamp; and the dashed runs it drew continuous because of a dash limit.
fn png(d: &Drawing, space: &Space, opts: &Value) -> Result<(Vec<u8>, usize)> {
    let o = pdf::with_saved_setup(d, space, &PdfOptions::from_json(opts));
    let (sheet, page) = sheet(d, space, &o)?;
    let crop = crop(opts)?;
    // The size of what is drawn, as fractions of the sheet.
    let (frac_x, frac_y) = crop.map_or((1.0, 1.0), |c| (c[2] - c[0], c[3] - c[1]));
    let dpi = opts.get("resolution").and_then(Value::as_f64).filter(|r| r.is_finite()).unwrap_or(300.0).clamp(50.0, 2400.0);
    // Pixels per paper unit, lowered so the image stays within the caps.
    let mut k = sheet.unit_mm / 25.4 * dpi;
    let (w, h) = (sheet.size.x * frac_x * k, sheet.size.y * frac_y * k);
    let shrink = (MAX_PNG_PIXELS / (w * h).max(1.0)).sqrt().min(16384.0 / w.max(h).max(1.0)).min(1.0);
    if !(shrink.is_finite() && shrink > 0.0) {
        return Err(IoError::Format("the sheet is too large to plot as an image".into()));
    }
    k *= shrink;
    let px = |v: f64| (v * k).round().clamp(1.0, 16384.0) as u32;
    let (width, height) = (px(sheet.size.x * frac_x), px(sheet.size.y * frac_y));
    let lineweights = o.lineweights.unwrap_or(if space.is_paper() { page.lineweights } else { true });
    let table = cadcraft_doc::plot_style_table(d, &page.plot_style_table).map(Arc::new);
    // Paper units per drawing unit: the fitted scale for model space or a fitted layout, else the
    // `scale` option or 1:1, as PDF plots it.
    let fit = matches!(space, Space::Model) || o.fit == Some(true);
    let window = o.window.filter(|w| !w.is_empty());
    // A layout over a saved window is placed like model space, the window on the printable area.
    let placed = fit || window.is_some();
    // A model plot shows the saved view, twist included, as AutoCAD plots it.
    let twist = if matches!(space, Space::Model) { pdf::plot_view_twist(d, &o) } else { None };
    let window_twist = pdf::window_turn(&o, twist);
    let window_bounds = window.map(|w| pdf::turned_bounds(w, window_twist));
    let est = if fit {
        // The scale is fitted to the turned bounds, so the estimate is too.
        fit_scale(&window_bounds.unwrap_or_else(|| pdf::turned_bounds(d.extents(space), twist)), &sheet, &o)
    } else {
        pdf::plot_scale(&Bounds2::EMPTY, &sheet, false, o.scale)
    };
    // Chord tolerance: a fifth of a pixel.
    let tolerance = (0.2 / (k * est)).max(1e-9);
    let transparency = o.plot_transparency.unwrap_or(page.plot_transparency);
    let mut ropts = cadcraft_render::Options { tolerance, lineweights, plot_style_table: table, transparency, ..cadcraft_render::Options::default() };
    if let Some((t, c)) = twist {
        ropts.view_twist = t;
        ropts.view_center = c;
    }
    let mut list = cadcraft_render::build_plot(d, space, &ropts);
    // The paper point at the image centre (the sheet's centre, or the middle of the crop; the
    // sheet's origin is its lower-left corner and the crop's is its top-left).
    let half = match crop {
        Some(c) => Vec2::new((c[0] + c[2]) / 2.0 * sheet.size.x, (1.0 - (c[1] + c[3]) / 2.0) * sheet.size.y),
        None => Vec2::new(f64::from(width), f64::from(height)) / (2.0 * k),
    };
    let b = window_bounds.unwrap_or(list.bounds);
    let s = if fit { fit_scale(&b, &sheet, &o) } else { est };
    // Plot style ends, joins and fill patterns at the plot scale, as PDF draws them (a layout's
    // are already drawn).
    cadcraft_render::pen::apply(&mut list, s * sheet.unit_mm);
    let (from, to) = if placed {
        // A window is placed like model space, whatever the space (as in PDF).
        pdf::placement(if window.is_some() { &Space::Model } else { space }, &b, fit, &sheet, &o)
    } else {
        (Vec2::ZERO, Vec2::ZERO)
    };
    // The world point at the image centre, mapped through the same paper origin as PDF.
    let center = from + (half - to) / s;
    // Render at twice the resolution and box-downscale: direct tiny-skia coverage
    // at final size differs measurably from a PDF rasteriser's analytic coverage
    // (same-content PDF-vs-PNG IoU 0.93); supersampling closes most of that gap.
    // Supersample only while the 2x pixmap (peak memory) stays within 10 MP;
    // larger plots render at 1x, at the final size.
    let ss: u32 = if u64::from(width) * 2 * u64::from(height) * 2 <= 10_000_000 && width <= 8192 && height <= 8192 { 2 } else { 1 };
    let view = raster::View { center, scale: k * s * f64::from(ss), width: width * ss, height: height * ss };
    let px_per_mm = if lineweights { (k * f64::from(ss) / sheet.unit_mm) as f32 } else { 0.0 };
    // Hairlines and point marks are device-pixel widths: at 2x they must be
    // 2 supersampled pixels to land at one final pixel after the box downscale.
    let ro = raster::RasterOptions { background: Rgb(255, 255, 255), hairline: ss as f32, point_scale: ss as f32, px_per_mm, antialias: true };
    let mut pm = raster::render(&list, &view, &ro).ok_or_else(|| IoError::Format("render failed".into()))?;
    if placed {
        // PDF clips a placed plot to the printable area, and a window plot to the window (#3087):
        // blank the rest of the sheet at the supersampled resolution. The bounds placed are the
        // window's (turned with the view when it is a world window).
        // Paper points go through the view, so a cropped plot is blanked in the same place.
        let px = |paper: Vec2| {
            let (x, y) = view.to_screen((paper - to) / s + from);
            (f64::from(x), f64::from(y))
        };
        let area = paper::plot_area(&sheet.printable, window_bounds.as_ref().map(|w| (w, from, s, to)));
        let ((x0, y1), (x1, y0)) = (px(area.min), px(area.max));
        raster::blank_outside_pixels(&mut pm, (x0, y0), (x1, y1));
        // Under a twist a world window is a parallelogram, not its bounding box:
        // blank past its slanted edges too, in device pixels at the supersampled scale.
        if let (Some((t, c)), Some(w)) = (window_twist, window) {
            // Corners go around the rectangle in order, as the polygon blanking requires.
            let poly: Vec<Vec2> = w
                .corners()
                .iter()
                .map(|p| {
                    let (x, y) = px((c + (*p - c).rotate(t) - from) * s + to);
                    Vec2::new(x, y)
                })
                .collect();
            raster::blank_outside_polygon(&mut pm, &poly);
        }
    }
    if let Some(text) = &o.stamp {
        let text = crate::stamp::fill(text, space.tab_name(), &page.paper, &crate::stamp::scale_label(s));
        let to_world = |p: Vec2| (p - to) / s + from;
        let stamp = crate::stamp::display_list(&text, sheet.printable.min, sheet.unit_mm, to_world, 1.0 / s, &ropts);
        // Only the stamp is cut to the printable area: marks the sheet already has in its
        // margins (a layout not placed keeps them, as in PDF) stay.
        let (x0, y1) = view.to_screen(to_world(sheet.printable.min));
        let (x1, y0) = view.to_screen(to_world(sheet.printable.max));
        raster::render_within(&stamp, &view, &ro, &mut pm, (x0, y0), (x1, y1)).ok_or_else(|| IoError::Format("render failed".into()))?;
    }
    if ss > 1 {
        pm = raster::downscale_box(&pm, width, height, ss);
    }
    let png = raster::encode_png(&pm).ok_or_else(|| IoError::Format("render failed".into()))?;
    Ok((png, list.undashed))
}

/// The SVG plot and the dashed runs it drew continuous because of a dash limit.
fn svg(d: &Drawing, space: &Space, opts: &Value, background: crate::svg::SvgBackground) -> Result<(Vec<u8>, usize)> {
    let o = PdfOptions::from_json(opts);
    let Space::Model = space else {
        let (sheet, page) = sheet(d, space, &o)?;
        let transparency = o.plot_transparency.unwrap_or(page.plot_transparency);
        let table = if page.show_plot_styles { cadcraft_doc::plot_style_table(d, &page.plot_style_table).map(Arc::new) } else { None };
        let lineweights = o.lineweights.unwrap_or(page.lineweights);
        let ropts = cadcraft_render::Options { transparency, lineweights, plot_style_table: table, ..Default::default() };
        // Plot the layout with the same frame visibility as PDF and PNG.
        let list = cadcraft_render::build_plot(d, space, &ropts);
        let svg = crate::svg::export_plot_list(&list, Some(sheet.bounds()), None, background, lineweights.then_some(sheet.unit_mm));
        return Ok((svg.into_bytes(), list.undashed));
    };
    // Model space as plotted: the plot style table, lineweights, and the table's ends, joins and
    // fills at the scale that fits the window (or the extents) on the device's paper.
    let (sheet, page) = sheet(d, space, &o)?;
    let window = o.window.filter(|w| !w.is_empty());
    let table = cadcraft_doc::plot_style_table(d, &page.plot_style_table).map(Arc::new);
    let lineweights = o.lineweights.unwrap_or(true);
    // A model plot shows the saved view, twist included, as in PDF/PNG.
    let twist = pdf::plot_view_twist(d, &o);
    let window_twist = pdf::window_turn(&o, twist);
    let window_bounds = window.map(|w| pdf::turned_bounds(w, window_twist));
    // The scale is fitted to the turned bounds, so the estimate is too.
    let est = fit_scale(&window_bounds.unwrap_or_else(|| pdf::turned_bounds(d.extents(space), twist)), &sheet, &o);
    // Chord tolerance: about 0.05 mm on paper.
    let tolerance = (0.05 / (sheet.unit_mm * est)).max(1e-9);
    let tolerance = if tolerance.is_finite() { tolerance } else { cadcraft_render::Options::default().tolerance };
    let transparency = o.plot_transparency.unwrap_or(page.plot_transparency);
    let mut ropts = cadcraft_render::Options { tolerance, lineweights, plot_style_table: table, transparency, ..cadcraft_render::Options::default() };
    if let Some((t, c)) = twist {
        ropts.view_twist = t;
        ropts.view_center = c;
    }
    let mut list = cadcraft_render::build_plot(d, space, &ropts);
    let b = window_bounds.unwrap_or(list.bounds);
    let s = fit_scale(&b, &sheet, &o);
    let mm_per_unit = s * sheet.unit_mm;
    cadcraft_render::pen::apply(&mut list, mm_per_unit);
    // Under a twist a world window is a parallelogram in list coordinates: clip to
    // it with an SVG clipPath, not just the viewBox rectangle.
    let clip_poly: Option<Vec<Vec2>> = match (window_twist, window) {
        (Some((t, c)), Some(w)) => Some(w.corners().iter().map(|p| c + (*p - c).rotate(t)).collect()),
        _ => None,
    };
    let svg = crate::svg::export_plot_list(&list, window_bounds, clip_poly.as_deref(), background, lineweights.then_some(mm_per_unit));
    Ok((svg.into_bytes(), list.undashed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::{Common, EntityKind, Line, VportConfig, VportTile};
    use cadcraft_geom::{Bounds2, Vec2, Vec3};
    use serde_json::json;

    /// Width and height from a PNG's header.
    fn png_size(b: &[u8]) -> (u32, u32) {
        let be = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        (be(16), be(20))
    }

    /// A drawing with one line, enough for a plot to have something on the sheet.
    fn drawing() -> Drawing {
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(100.0, 50.0, 0.0) })).unwrap();
        d
    }

    /// A PNG plot decoded.
    fn decode(bytes: &[u8]) -> tiny_skia::Pixmap {
        tiny_skia::Pixmap::decode_png(bytes).unwrap()
    }

    /// A PNG crop is that part of the sheet at the same scale.
    #[test]
    fn a_png_crop_is_that_part_of_the_sheet_at_the_same_scale() {
        let d = drawing();
        // 127 dpi is 5 pixels per mm: a 200 x 100 mm sheet is 1000 x 500 pixels, and a crop of its
        // middle half starts on whole pixels.
        let base = json!({"output": "png", "resolution": 127, "width": 100, "height": 200, "landscape": true, "margins": [0, 0, 0, 0]});
        let full = decode(&plot(&d, &Space::Model, &base).unwrap());
        assert_eq!((full.width(), full.height()), (1000, 500));
        let mut cropped = base.clone();
        cropped["crop"] = json!([0.25, 0.25, 0.75, 0.75]);
        let part = decode(&plot(&d, &Space::Model, &cropped).unwrap());
        assert_eq!((part.width(), part.height()), (500, 250), "half the sheet each way");
        let mut drawn = 0;
        for y in 0..part.height() {
            for x in 0..part.width() {
                let (a, b) = (part.pixel(x, y).unwrap(), full.pixel(x + 250, y + 125).unwrap());
                let close = |p: u8, q: u8| p.abs_diff(q) <= 2;
                assert!(close(a.red(), b.red()) && close(a.green(), b.green()) && close(a.blue(), b.blue()), "pixel {x},{y}");
                drawn += usize::from(a.red() < 128);
            }
        }
        assert!(drawn > 100, "the crop shows part of the drawing ({drawn} dark pixels)");
        // A layout is cropped the same way.
        let layout = Space::Paper(d.layouts[0].name.clone());
        let lay = json!({"output": "png", "resolution": 127, "width": 100, "height": 200, "landscape": true, "margins": [0, 0, 0, 0]});
        let l_full = decode(&plot(&d, &layout, &lay).unwrap());
        let mut l_crop = lay.clone();
        l_crop["crop"] = json!([0.0, 0.5, 0.5, 1.0]);
        let l_part = decode(&plot(&d, &layout, &l_crop).unwrap());
        assert_eq!((l_part.width(), l_part.height()), (l_full.width() / 2, l_full.height() / 2));
    }

    /// The plot stamp is cut to the printable area on its own: a layout's marks in the sheet
    /// margins (kept when the layout is not placed) stay where a stamp is drawn (#2171 review).
    #[test]
    fn the_stamp_keeps_a_layouts_marks_in_the_margins() {
        let mut d = Drawing::new_metric();
        let layout = Space::Paper(d.layouts[0].name.clone());
        let line = |a: Vec3, b: Vec3| EntityKind::Line(Line { a, b });
        d.add(&layout, Common::default(), line(Vec3::new(-500.0, 30.0, 0.0), Vec3::new(500.0, 30.0, 0.0))).unwrap();
        d.add(&layout, Common::default(), line(Vec3::new(30.0, -500.0, 0.0), Vec3::new(30.0, 500.0, 0.0))).unwrap();
        // 5 pixels per mm on a 200 x 100 mm sheet with 20 mm margins: the printable area is
        // pixels 100..900 across and 100..400 down.
        let opts =
            json!({"output": "png", "resolution": 127, "width": 100, "height": 200, "landscape": true, "margins": [20, 20, 20, 20], "fit": false});
        let plain = decode(&plot(&d, &layout, &opts).unwrap());
        let mut with_stamp = opts.clone();
        with_stamp["stamp"] = json!("STAMP {layout}");
        let stamped = decode(&plot(&d, &layout, &with_stamp).unwrap());
        assert_eq!((plain.width(), plain.height()), (1000, 500));
        let (mut margin_ink, mut changed) = (0, 0);
        for y in 0..plain.height() {
            for x in 0..plain.width() {
                let (a, b) = (plain.pixel(x, y).unwrap(), stamped.pixel(x, y).unwrap());
                changed += usize::from(a != b);
                if !(98..902).contains(&x) || !(98..402).contains(&y) {
                    assert_eq!(a, b, "pixel {x},{y} in the margin");
                    margin_ink += usize::from(a.red() < 128);
                }
            }
        }
        assert!(margin_ink > 0, "the layout draws in the margins");
        assert!(changed > 0, "the stamp is drawn");
    }

    /// Bad crops are errors; no crop, or the whole sheet, is fine.
    #[test]
    fn a_bad_png_crop_is_an_error() {
        let d = drawing();
        for crop in [
            json!([0.5, 0.0, 0.5, 1.0]),
            json!([0.0, 0.8, 1.0, 0.2]),
            json!([0, 0, 1]),
            json!([0, 0, 1, 2]),
            json!([-0.1, 0, 1, 1]),
            json!("all"),
            json!([0, 0, 1, f64::NAN]),
        ] {
            assert!(plot(&d, &Space::Model, &json!({"output": "png", "resolution": 50, "crop": crop})).is_err(), "{crop}");
        }
        assert!(plot(&d, &Space::Model, &json!({"output": "png", "resolution": 50, "crop": null})).is_ok(), "no crop is the whole sheet");
        assert!(plot(&d, &Space::Model, &json!({"output": "png", "resolution": 50, "crop": [0, 0, 1, 1]})).is_ok());
    }

    /// A drawing with a short line inside the window [0,0]-[10,10], a line outside it to the
    /// right (inside the sheet once the square window is fitted on a landscape page), and many
    /// circles far away.
    fn windowed_drawing() -> Drawing {
        let mut d = Drawing::new_metric();
        let line = |a: Vec3, b: Vec3| EntityKind::Line(Line { a, b });
        d.add(&Space::Model, Common::default(), line(Vec3::new(2.0, 5.0, 0.0), Vec3::new(8.0, 5.0, 0.0))).unwrap();
        d.add(&Space::Model, Common::default(), line(Vec3::new(12.0, 1.0, 0.0), Vec3::new(12.0, 9.0, 0.0))).unwrap();
        for i in 0..2000 {
            let c =
                cadcraft_doc::Circle { center: Vec3::new(1000.0 + f64::from(i % 50) * 10.0, 1000.0 + f64::from(i / 50) * 10.0, 0.0), radius: 4.0 };
            d.add(&Space::Model, Common::default(), EntityKind::Circle(c)).unwrap();
        }
        d
    }

    /// A window plots only what is inside it (#window): the PNG is blank outside the window even
    /// where the sheet goes on, and the PDF leaves out what lies outside instead of carrying it.
    #[test]
    fn a_window_plots_only_what_is_inside_it() {
        let d = windowed_drawing();
        let opts = json!({"output": "png", "resolution": 50, "width": 210, "height": 297, "landscape": true, "plotArea": "window", "window": [[0, 0], [10, 10]], "fit": true});
        let png = decode(&plot(&d, &Space::Model, &opts).unwrap());
        let dark = |x0: u32, x1: u32| {
            (x0..x1).flat_map(|x| (0..png.height()).map(move |y| (x, y))).filter(|(x, y)| png.pixel(*x, *y).is_some_and(|p| p.red() < 128)).count()
        };
        let (w, h) = (png.width(), png.height());
        // The square window fills the page's height, centred: its right edge is at w/2 + h/2.
        let right_edge = w / 2 + h / 2;
        assert!(dark(w / 2 - h / 4, w / 2 + h / 4) > 10, "the line inside the window is drawn");
        assert_eq!(dark(right_edge + 2, w), 0, "nothing outside the window is drawn");
        let mut pdf_opts = opts.clone();
        pdf_opts["output"] = json!("pdf");
        let windowed = plot(&d, &Space::Model, &pdf_opts).unwrap();
        let mut all = pdf_opts.clone();
        all["plotArea"] = json!("extents");
        all.as_object_mut().unwrap().remove("window");
        let whole = plot(&d, &Space::Model, &all).unwrap();
        assert!(windowed.len() * 5 < whole.len(), "the window's PDF leaves out the far circles ({} vs {} bytes)", windowed.len(), whole.len());
    }

    /// #3401: a window in a turned view (`twist`, degrees) plots the drawing turned with the view:
    /// a line along the turned X axis comes out level; without the twist it does not.
    #[test]
    fn a_turned_window_plots_the_drawing_as_the_view_shows_it() {
        let end = Vec2::new(100.0, 0.0).rotate(-30f64.to_radians());
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(end.x, end.y, 0.0) })).unwrap();
        let ys = |twist: f64| -> Vec<f64> {
            let opts = json!({"output": "svg", "twist": twist, "window": [[-10, -60], [110, 10]]});
            let svg = String::from_utf8(plot(&d, &Space::Model, &opts).unwrap()).unwrap();
            let pts = svg.split("points=\"").nth(1).unwrap().split('"').next().unwrap();
            pts.split_whitespace().map(|xy| xy.split(',').nth(1).unwrap().parse().unwrap()).collect()
        };
        let level = ys(30.0);
        assert!(level.len() == 2 && (level[0] - level[1]).abs() < 1e-6, "{level:?}");
        let plain = ys(0.0);
        assert!((plain[0] - plain[1]).abs() > 1.0, "{plain:?}");
    }

    #[test]
    fn png_and_svg_devices() {
        let d = drawing();
        let a4 = json!({"output": "png", "resolution": 100, "width": 210, "height": 297, "landscape": true, "margins": [5, 5, 5, 5]});
        let png = plot(&d, &Space::Model, &a4).unwrap();
        assert_eq!(png_size(&png), (1169, 827), "A4 landscape at 100 dpi");
        // Huge sheets at a high resolution are capped.
        let big = json!({"output": "png", "resolution": 2400, "width": 841, "height": 1189});
        let (w, h) = png_size(&plot(&d, &Space::Model, &big).unwrap());
        assert!(f64::from(w) * f64::from(h) <= MAX_PNG_PIXELS * 1.01 && w <= 16384 && h <= 16384);
        let layout = Space::Paper(d.layouts[0].name.clone());
        let svg = String::from_utf8(plot(&d, &layout, &json!({"output": "svg"})).unwrap()).unwrap();
        assert!(svg.starts_with("<svg"));
        assert!(plot(&d, &layout, &json!({"output": "png", "resolution": f64::NAN, "margins": [1, 2, 3]})).is_ok());
        assert!(plot(&d, &Space::Model, &json!({"output": "dwf"})).is_err());
        assert!(plot(&d, &Space::Model, &json!({})).unwrap().starts_with(b"%PDF"));
    }

    #[test]
    fn model_plot_shows_the_saved_view_twist() {
        // AutoCAD plots model space in its current view: a 90-degree twist turns a
        // horizontal line vertical on the sheet.
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(100.0, 0.0, 0.0) })).unwrap();
        let a4 = json!({"output": "png", "resolution": 100, "width": 210, "height": 297, "landscape": true, "margins": [5, 5, 5, 5]});
        let plain = plot(&d, &Space::Model, &a4).unwrap();
        assert!(inked(&plain, 60.0, 240.0, 105.0), "unrotated: horizontal line through the centre row");
        assert!(!inked(&plain, 140.0, 160.0, 60.0), "unrotated: nothing on the centre column above");
        d.vports.push(VportConfig {
            name: VportConfig::ACTIVE.into(),
            tiles: vec![VportTile { twist: std::f64::consts::FRAC_PI_2, center: Vec2::ZERO, ..VportTile::default() }],
        });
        let twisted = plot(&d, &Space::Model, &a4).unwrap();
        assert!(inked(&twisted, 140.0, 160.0, 60.0), "twisted 90 degrees: vertical line on the centre column");
        assert!(!inked(&twisted, 60.0, 90.0, 105.0), "twisted 90 degrees: nothing on the centre row left of centre");
        // An explicit live Model view overrides the drawing's saved `*Active` tile: the
        // tiled Model tab's current tile lives in the session, so its untwisted view
        // must plot untwisted even while the saved first tile is turned.
        let mut live_plain = a4.clone();
        live_plain["modelView"] = json!({"twist": 0.0, "center": [0.0, 0.0]});
        let live = plot(&d, &Space::Model, &live_plain).unwrap();
        assert!(inked(&live, 60.0, 240.0, 105.0), "live untwisted view overrides the saved twist");
        assert!(!inked(&live, 140.0, 160.0, 60.0), "live untwisted view is not turned by the saved tile");
        // And an explicit twist turns a drawing whose saved tile is untwisted.
        let mut flat = Drawing::new_metric();
        flat.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(100.0, 0.0, 0.0) })).unwrap();
        let mut live_turned = a4.clone();
        live_turned["modelView"] = json!({"twist": std::f64::consts::FRAC_PI_2, "center": [0.0, 0.0]});
        let turned = plot(&flat, &Space::Model, &live_turned).unwrap();
        assert!(inked(&turned, 140.0, 160.0, 60.0), "live twisted view turns an untwisted saved tile");
        // SVG turns with the saved view too: its viewBox is the turned line's box
        // (tall, not wide).
        let svg =
            plot(&d, &Space::Model, &json!({"output": "svg", "width": 210, "height": 297, "landscape": true, "margins": [5, 5, 5, 5]})).unwrap();
        let vb = view_box(&String::from_utf8(svg).unwrap());
        assert!(vb.len() == 4 && vb[3] > vb[2] * 10.0, "twisted SVG viewBox {vb:?}");
        // SVG follows the live Model view the same way.
        let mut svg_plain = json!({"output": "svg", "width": 210, "height": 297, "landscape": true, "margins": [5, 5, 5, 5]});
        svg_plain["modelView"] = json!({"twist": 0.0, "center": [0.0, 0.0]});
        let vb = view_box(&String::from_utf8(plot(&d, &Space::Model, &svg_plain).unwrap()).unwrap());
        assert!(vb.len() == 4 && vb[2] > vb[3] * 10.0, "live untwisted SVG viewBox {vb:?}");
    }

    fn view_box(svg: &str) -> Vec<f64> {
        svg.split("viewBox=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .map(|s| s.split_whitespace().filter_map(|n| n.parse().ok()).collect())
            .unwrap_or_default()
    }

    /// A window plot under a 45-degree twist clips to the rotated window, not its bounding
    /// box: the short line past the window's right edge lands inside the rotated bounds
    /// but outside the window, so it must not reach the sheet.
    #[test]
    fn twisted_window_plot_clips_to_the_rotated_window() {
        let mut d = Drawing::new_metric();
        for (a, b) in [((0.0, 0.0), (100.0, 100.0)), ((108.0, 48.0), (112.0, 52.0))] {
            d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })).unwrap();
        }
        d.vports.push(VportConfig {
            name: VportConfig::ACTIVE.into(),
            tiles: vec![VportTile { twist: std::f64::consts::FRAC_PI_4, center: Vec2::ZERO, ..VportTile::default() }],
        });
        let o = json!({"output": "png", "resolution": 100, "width": 210, "height": 297, "landscape": true, "margins": [5, 5, 5, 5], "window": [[0, 0], [100, 100]]});
        let png = plot(&d, &Space::Model, &o).unwrap();
        assert!(inked(&png, 145.0, 152.0, 105.0), "the window's diagonal is drawn");
        assert!(!inked(&png, 204.0, 213.0, 161.0), "the line past the window's edge is clipped away");
        // SVG clips to the same rotated polygon via a clipPath.
        let svg = plot(
            &d,
            &Space::Model,
            &json!({"output": "svg", "width": 210, "height": 297, "landscape": true, "margins": [5, 5, 5, 5], "window": [[0, 0], [100, 100]]}),
        )
        .unwrap();
        let svg = String::from_utf8(svg).unwrap();
        assert!(svg.contains("clipPath") && svg.contains("url(#twist-window)"), "SVG carries the polygon clip: {svg}");

        let display = json!({"output": "svg", "plotArea": "Display", "window": [[-40, -5], [60, 45]]});
        let svg = String::from_utf8(plot(&d, &Space::Model, &display).unwrap()).unwrap();
        assert_eq!(view_box(&svg), [0.0, 0.0, 100.0, 50.0], "Display keeps the SVG view rectangle");
        assert!(!svg.contains("twist-window"), "Display has no slanted clip");
    }

    fn svg_stroke_widths(space: &Space, lineweights: bool, scale: f64) -> Vec<f64> {
        let mut d = Drawing::new_metric();
        for (y, weight) in [(20.0, 25), (40.0, 70)] {
            let common = Common { lineweight: cadcraft_doc::Lineweight::Mm100(weight), ..Default::default() };
            let line = Line { a: Vec3::new(20.0, y, 0.0), b: Vec3::new(120.0, y, 0.0) };
            d.add(space, common, EntityKind::Line(line)).unwrap();
        }
        let opts = json!({"output": "svg", "lineweights": lineweights, "fit": false, "scale": scale});
        svg_polyline_widths(&d, space, &opts)
    }

    fn svg_polyline_widths(d: &Drawing, space: &Space, opts: &Value) -> Vec<f64> {
        let svg = String::from_utf8(plot(d, space, opts).unwrap()).unwrap();
        svg.match_indices("<polyline")
            .map(|(i, _)| {
                let (tag, _) = svg[i..].split_once('>').unwrap();
                let (_, value) = tag.split_once("stroke-width=\"").unwrap();
                value.split_once('"').unwrap().0.parse().unwrap()
            })
            .collect()
    }

    fn assert_svg_lineweights(space: &Space, mm_per_unit: f64) {
        let hairlines = svg_stroke_widths(space, false, 0.5);
        assert_eq!(hairlines.len(), 2, "both ordinary lines must be written");
        assert!(hairlines[0] > 0.0 && hairlines[0] == hairlines[1], "lineweights off keeps a common hairline: {hairlines:?}");
        let weights = svg_stroke_widths(space, true, 0.5);
        assert_eq!(weights.len(), 2, "both ordinary lines must be written");
        for (width, expected_mm) in weights.into_iter().zip([0.25, 0.70]) {
            assert!((width * mm_per_unit - expected_mm).abs() < 1e-5, "{space:?}: expected {expected_mm} mm, got SVG width {width}");
        }
    }

    #[test]
    fn svg_plot_honors_model_lineweights() {
        // At 1:2, one metric drawing unit is half a millimetre on paper.
        assert_svg_lineweights(&Space::Model, 0.5);
    }

    #[test]
    fn svg_plot_preserves_tiny_scaled_lineweights() {
        // Exercise both fixed-decimal and exponent formatting.
        for scale in [1e6, 1e10] {
            let widths = svg_stroke_widths(&Space::Model, true, scale);
            assert_eq!(widths.len(), 2, "both ordinary lines must be written");
            for (width, expected_mm) in widths.into_iter().zip([0.25, 0.70]) {
                assert!((width * scale - expected_mm).abs() < 1e-5, "scale {scale}: expected {expected_mm} mm, got SVG width {width}");
            }
        }
    }

    #[test]
    fn svg_plot_honors_layout_lineweights() {
        // Layout marks are already in paper units (millimetres here).
        assert_svg_lineweights(&Space::Paper("Layout1".into()), 1.0);
    }

    #[test]
    fn svg_plot_zero_lineweight_stays_thinner_on_a0() {
        let mut d = Drawing::new_metric();
        let space = Space::Paper("Layout1".into());
        for (y, weight) in [(20.0, 0), (40.0, 25)] {
            let common = Common { lineweight: cadcraft_doc::Lineweight::Mm100(weight), ..Default::default() };
            let line = Line { a: Vec3::new(20.0, y, 0.0), b: Vec3::new(120.0, y, 0.0) };
            d.add(&space, common, EntityKind::Line(line)).unwrap();
        }
        let widths = svg_polyline_widths(&d, &space, &json!({"output": "svg", "paper": "A0", "lineweights": true}));
        assert_eq!(widths.len(), 2);
        assert!((widths[1] - 0.25).abs() < 1e-5, "the weighted line must be 0.25 mm: {widths:?}");
        assert!(widths[0] > 0.0 && widths[0] < widths[1], "zero lineweight must be visible and thinner: {widths:?}");
    }

    #[test]
    fn svg_plot_disabled_lineweights_keep_table_borders_at_the_hairline() {
        use cadcraft_doc::{CellStyle, Lineweight, Table, TableCell, TableStyle};
        let mut d = Drawing::new_metric();
        let space = Space::Paper("Layout1".into());
        let mut cell = CellStyle::default();
        for border in cell.borders.as_array_mut() {
            border.lineweight = Lineweight::Mm100(70);
        }
        let mut style = TableStyle { name: "Wide borders".into(), ..TableStyle::metric() };
        style.set_cell_style(cell);
        let table = Table {
            insert: Vec3::new(20.0, 40.0, 0.0),
            col_widths: vec![40.0],
            row_heights: vec![10.0],
            cells: vec![vec![TableCell::default()]],
            style: style.name.clone(),
            ..Default::default()
        };
        d.table_styles.push(style);
        let line = Line { a: Vec3::new(20.0, 10.0, 0.0), b: Vec3::new(60.0, 10.0, 0.0) };
        d.add(&space, Common::default(), EntityKind::Line(line)).unwrap();
        let off = json!({"output": "svg", "lineweights": false});
        let hairline = svg_polyline_widths(&d, &space, &off)[0];
        d.add(&space, Common::default(), EntityKind::Table(table)).unwrap();
        let on_widths = svg_polyline_widths(&d, &space, &json!({"output": "svg", "lineweights": true}));
        assert!(on_widths.iter().any(|w| (w - 0.70).abs() < 1e-5), "fixture must plot the weighted border: {on_widths:?}");
        let off_widths = svg_polyline_widths(&d, &space, &off);
        assert!(off_widths.len() > 1 && hairline > 0.0);
        assert!(off_widths.iter().all(|&w| w == hairline), "all strokes must use the same hairline: {off_widths:?}");
    }

    #[test]
    fn svg_plot_background_option() {
        const RECT: &str = r#"width="100%" height="100%" fill="white""#;
        let d = drawing();
        let default = String::from_utf8(plot(&d, &Space::Model, &json!({"output": "svg"})).unwrap()).unwrap();
        assert!(default.contains(RECT));
        let clear = String::from_utf8(plot(&d, &Space::Model, &json!({"output": "svg", "background": "transparent"})).unwrap()).unwrap();
        assert!(!clear.contains(RECT) && clear.contains("<polyline"));
        // A layout (paper space) has no hidden white background either: only the page rectangle is
        // background, and transparent removes it while keeping the drawing.
        let layout = Space::Paper(d.layouts[0].name.clone());
        let mut d = d;
        d.add(&layout, Common::default(), EntityKind::Line(Line { a: Vec3::new(10.0, 10.0, 0.0), b: Vec3::new(50.0, 40.0, 0.0) })).unwrap();
        let layout_white = String::from_utf8(plot(&d, &layout, &json!({"output": "svg"})).unwrap()).unwrap();
        assert!(layout_white.contains(RECT));
        let layout_clear = String::from_utf8(plot(&d, &layout, &json!({"output": "svg", "background": "transparent"})).unwrap()).unwrap();
        assert!(!layout_clear.contains("<rect"), "no white frame in a transparent layout SVG: {layout_clear}");
        assert!(layout_clear.contains("<polyline"), "layout drawing is kept");
        assert!(plot(&d, &Space::Model, &json!({"output": "svg", "background": "none"})).is_err());
        assert!(plot(&d, &Space::Model, &json!({"output": "png", "background": "transparent"})).is_err());
        assert!(plot(&d, &Space::Model, &json!({"background": "transparent"})).is_err(), "PDF is not SVG");
        // JSON null is absent: a PNG plot with an explicit null background succeeds, and an SVG
        // plot treats null as the default white.
        assert!(plot(&d, &Space::Model, &json!({"output": "png", "background": null})).is_ok(), "PNG + null background");
        let svg_null = String::from_utf8(plot(&d, &Space::Model, &json!({"output": "svg", "background": null})).unwrap()).unwrap();
        assert!(svg_null.contains(RECT), "SVG + null background keeps the default white page");
    }

    #[test]
    fn model_plot_placement_preserves_centering_and_applies_mm_offsets() {
        let model = Space::Model;
        let bounds = Bounds2::new(Vec2::new(10.0, 20.0), Vec2::new(110.0, 70.0));
        let metric = drawing();
        let metric_sheet = Sheet::from_page(&pdf::page_for(&metric, &model, &PdfOptions::default()).unwrap(), 1.0);
        let centered = PdfOptions::from_json(&json!({"center": true}));
        assert_eq!(pdf::placement(&model, &bounds, true, &metric_sheet, &PdfOptions::default()), (bounds.center(), metric_sheet.printable.center()));
        assert_eq!(pdf::placement(&model, &bounds, true, &metric_sheet, &centered), (bounds.center(), metric_sheet.printable.center()));
        let moved = PdfOptions::from_json(&json!({"center": false, "offset": [10.0, 20.0]}));
        assert_eq!(pdf::placement(&model, &bounds, true, &metric_sheet, &moved), (bounds.min, metric_sheet.printable.min + Vec2::new(10.0, 20.0)));
        let origin = PdfOptions::from_json(&json!({"center": false}));
        assert_eq!(pdf::placement(&model, &bounds, true, &metric_sheet, &origin), (bounds.min, metric_sheet.printable.min));
        let negative = PdfOptions::from_json(&json!({"center": false, "offset": [-10.0, -20.0]}));
        assert_eq!(pdf::placement(&model, &bounds, true, &metric_sheet, &negative), (bounds.min, metric_sheet.printable.min - Vec2::new(10.0, 20.0)));

        let imperial = Drawing::new_imperial();
        let imperial_sheet = Sheet::from_page(&pdf::page_for(&imperial, &model, &PdfOptions::default()).unwrap(), 25.4);
        assert_eq!(
            pdf::placement(&model, &bounds, true, &imperial_sheet, &moved),
            (bounds.min, imperial_sheet.printable.min + Vec2::new(10.0 / 25.4, 20.0 / 25.4))
        );
        assert_eq!(
            pdf::placement(&model, &bounds, true, &imperial_sheet, &negative),
            (bounds.min, imperial_sheet.printable.min - Vec2::new(10.0 / 25.4, 20.0 / 25.4))
        );
    }

    #[test]
    fn plot_offsets_keep_default_bytes_and_match_across_pdf_and_png() {
        let d = drawing();
        let model = Space::Model;
        let pdf_default = plot(&d, &model, &json!({})).unwrap();
        let pdf_centered = plot(&d, &model, &json!({"center": true})).unwrap();
        assert_eq!(pdf_default, pdf_centered, "explicit center preserves legacy PDF bytes");

        let png_options = json!({"output": "png", "resolution": 100, "width": 210, "height": 297, "landscape": true, "margins": [5, 5, 5, 5]});
        let png_default = plot(&d, &model, &png_options).unwrap();
        let mut centered_png = png_options.clone();
        centered_png["center"] = json!(true);
        assert_eq!(png_default, plot(&d, &model, &centered_png).unwrap(), "explicit center preserves legacy PNG bytes");

        let mut pdf_moved = json!({"center": false, "offset": [10.0, 20.0]});
        let moved_pdf = plot(&d, &model, &pdf_moved).unwrap();
        assert_ne!(pdf_default, moved_pdf);
        pdf_moved["output"] = json!("png");
        pdf_moved["resolution"] = json!(100);
        pdf_moved["width"] = json!(210);
        pdf_moved["height"] = json!(297);
        pdf_moved["landscape"] = json!(true);
        pdf_moved["margins"] = json!([5, 5, 5, 5]);
        let moved_png = plot(&d, &model, &pdf_moved).unwrap();
        assert_ne!(png_default, moved_png);

        let layout = Space::Paper(d.layouts[0].name.clone());
        assert_eq!(plot(&d, &layout, &json!({})).unwrap(), plot(&d, &layout, &json!({"center": false, "offset": [10.0, 20.0]})).unwrap());
    }

    #[test]
    fn invalid_and_unsupported_plot_offsets_are_reported() {
        let d = drawing();
        let model = Space::Model;
        for offset in [json!([1]), json!([1, 2, 3]), json!([1, "2"]), json!([f64::NAN, 2]), json!([100_001, 0])] {
            assert!(plot(&d, &model, &json!({"offset": offset})).is_err());
        }
        let err = plot(&d, &model, &json!({"output": "svg", "center": false, "offset": [0, 0]})).unwrap_err();
        assert!(err.to_string().contains("not supported for SVG"));
        assert!(plot(&d, &model, &json!({"output": "svg", "center": true})).unwrap().starts_with(b"<svg"));
    }

    /// A layout whose saved page setup plots the window (0,0)-(100,60): an A4 landscape sheet with
    /// 10 mm margins. A line crosses the window at y = 30 and a vertical one lies 3 units left of it.
    fn layout_drawing(scale_to_fit: bool) -> Drawing {
        let mut d = Drawing::new_metric();
        let mut l = cadcraft_doc::Layout::new("L1", 3);
        l.page = cadcraft_doc::PageSetup {
            width_mm: 297.0,
            height_mm: 210.0,
            landscape: true,
            margins_mm: [10.0; 4],
            plot_area: "window".into(),
            plot_window: [0.0, 0.0, 100.0, 60.0],
            scale_to_fit,
            scale: 1.0,
            center: true,
            ..cadcraft_doc::PageSetup::default()
        };
        d.layouts.push(l);
        let sp = Space::Paper("L1".into());
        let mut line = |a: (f64, f64), b: (f64, f64)| {
            d.add(&sp, Common::default(), EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })).unwrap();
        };
        line((0.0, 30.0), (100.0, 30.0));
        line((-3.0, 0.0), (-3.0, 60.0));
        d
    }

    /// Whether any pixel of the PNG in the column range `x0..=x1` (mm from the sheet's left edge)
    /// at the row of `y_mm` (from the sheet's bottom edge, give or take 2 px) is not white.
    fn inked(png: &[u8], x0_mm: f64, x1_mm: f64, y_mm: f64) -> bool {
        let pm = tiny_skia::Pixmap::decode_png(png).unwrap();
        let px_per_mm = f64::from(pm.width()) / 297.0;
        let row = (f64::from(pm.height()) - y_mm * px_per_mm).round() as i64;
        let (c0, c1) = ((x0_mm * px_per_mm).round() as i64, (x1_mm * px_per_mm).round() as i64);
        (row - 2..=row + 2).any(|r| (c0..=c1).any(|c| pm.pixel(c as u32, r as u32).is_some_and(|p| p.red() < 200)))
    }

    const LAYOUT_PNG: &str = r#"{"output": "png", "resolution": 100}"#;

    /// Without scale to fit, a saved window is still placed (centred on the printable area, 1:1) as PDF
    /// places it, not left at the sheet origin.
    #[test]
    fn png_places_the_saved_window_when_fit_is_off() {
        let d = layout_drawing(false);
        let png = plot(&d, &Space::Paper("L1".into()), &serde_json::from_str(LAYOUT_PNG).unwrap()).unwrap();
        // The 100 mm line is centred on the sheet: 98.5 to 198.5 mm. At the origin it would end at 100 mm.
        assert!(inked(&png, 140.0, 160.0, 105.0), "the window's line crosses the sheet centre");
        assert!(!inked(&png, 10.0, 90.0, 105.0), "nothing at the sheet origin");
    }

    /// An explicit scale overrides a saved scale to fit, and the PNG uses it.
    #[test]
    fn png_explicit_scale_beats_saved_fit() {
        let d = layout_drawing(true);
        let sp = Space::Paper("L1".into());
        let fitted = plot(&d, &sp, &serde_json::from_str(LAYOUT_PNG).unwrap()).unwrap();
        assert!(inked(&fitted, 200.0, 280.0, 105.0), "fitted, the 100 unit line is 277 mm wide");
        let half = plot(&d, &sp, &json!({"output": "png", "resolution": 100, "scale": 0.5})).unwrap();
        assert!(inked(&half, 130.0, 170.0, 105.0));
        assert!(!inked(&half, 200.0, 280.0, 105.0), "at 0.5 the line is 50 mm wide, centred");
    }

    /// A placed window shows only inside the printable area, as PDF clips it.
    #[test]
    fn png_clips_a_placed_window_to_the_printable_area() {
        let d = layout_drawing(true);
        let png = plot(&d, &Space::Paper("L1".into()), &serde_json::from_str(LAYOUT_PNG).unwrap()).unwrap();
        // The line 3 units left of the window lands about 1.7 mm from the sheet edge, in the margin.
        assert!(!inked(&png, 0.0, 9.0, 105.0), "the margin stays blank");
    }

    /// A model-space window plot shows only what lies inside the window, even where the window's
    /// shape leaves paper to spare beside it (#3087). The window (0,0)-(60,100) fitted on A4
    /// landscape with 10 mm margins is 190 mm tall and 114 mm wide, from x = 91.5 to 205.5 mm; a
    /// line 10 units left of it would land at x = 72.5 mm, inside the printable area.
    #[test]
    fn png_clips_a_model_window_plot_to_the_window() {
        let mut d = Drawing::new_metric();
        let mut line = |a: (f64, f64), b: (f64, f64)| {
            d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) })).unwrap();
        };
        line((0.0, 50.0), (60.0, 50.0));
        line((-10.0, 0.0), (-10.0, 100.0));
        let o = json!({"output": "png", "resolution": 100, "width": 210, "height": 297, "landscape": true, "margins": [10, 10, 10, 10],
            "window": [[0, 0], [60, 100]]});
        let png = plot(&d, &Space::Model, &o).unwrap();
        assert!(inked(&png, 100.0, 200.0, 105.0), "the line inside the window is drawn");
        assert!(!inked(&png, 69.0, 76.0, 105.0), "the line outside the window is clipped away");
    }

    /// At a fixed scale, with fit to paper off, a window plot also shows only the window (#3858):
    /// the window (0,0)-(100,20) at 1:1 is 100 x 20 mm in the middle of the sheet (98.5 to
    /// 198.5 mm across), with printable paper on every side of it.
    #[test]
    fn png_clips_a_window_plot_at_a_fixed_scale_to_the_window() {
        let mut d = Drawing::new_metric();
        // One line through the window and beyond it on both sides, one 30 units above it.
        for y in [10.0, 40.0] {
            d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(-100.0, y, 0.0), b: Vec3::new(200.0, y, 0.0) })).unwrap();
        }
        let o = json!({"output": "png", "resolution": 100, "width": 210, "height": 297, "landscape": true, "margins": [5, 5, 5, 5],
            "window": [[0, 0], [100, 20]], "fit": false, "scale": 1.0});
        let png = plot(&d, &Space::Model, &o).unwrap();
        assert!(inked(&png, 120.0, 180.0, 105.0), "the line across the window is drawn");
        assert!(!inked(&png, 20.0, 90.0, 105.0), "its part left of the window is clipped away");
        assert!(!inked(&png, 205.0, 280.0, 105.0), "its part right of the window is clipped away");
        assert!(!inked(&png, 120.0, 180.0, 135.0), "the line above the window is clipped away");
    }

    /// A layout with `window`/`scale` saved (any values, hostile ones included).
    fn saved_drawing(window: [f64; 4], scale: f64, fit: bool) -> Drawing {
        let mut d = layout_drawing(fit);
        let page = &mut d.layouts.iter_mut().find(|l| l.name == "L1").unwrap().page;
        page.plot_window = window;
        page.scale = scale;
        d
    }

    /// Degenerate windows, a window off the drawing, and a saved scale of 0 or not finite fall back
    /// to the plain plot: the setup resolves to no window or scale, and PDF and PNG still plot.
    #[test]
    fn hostile_saved_setups_fall_back_and_never_panic() {
        let sp = Space::Paper("L1".into());
        let nan = f64::NAN;
        let inf = f64::INFINITY;
        for window in [[5.0, 5.0, 5.0, 40.0], [5.0, 5.0, 40.0, 5.0], [nan, 0.0, 10.0, 10.0], [0.0, 0.0, inf, 10.0]] {
            let d = saved_drawing(window, 1.0, true);
            let o = pdf::with_saved_setup(&d, &sp, &PdfOptions::from_json(&json!({})));
            assert!(o.window.is_none(), "{window:?}: a degenerate window is dropped, got {:?}", o.window);
            assert!(plot(&d, &sp, &json!({})).unwrap().starts_with(b"%PDF"), "{window:?}");
            assert!(plot(&d, &sp, &serde_json::from_str(LAYOUT_PNG).unwrap()).is_ok(), "{window:?}");
        }
        for scale in [0.0, -2.0, nan, inf] {
            let d = saved_drawing([0.0, 0.0, 100.0, 60.0], scale, false);
            let o = pdf::with_saved_setup(&d, &sp, &PdfOptions::from_json(&json!({})));
            assert!(o.scale.is_none(), "{scale}: an unusable saved scale is ignored");
            assert!(plot(&d, &sp, &json!({})).unwrap().starts_with(b"%PDF"), "{scale}");
            assert!(plot(&d, &sp, &serde_json::from_str(LAYOUT_PNG).unwrap()).is_ok(), "{scale}");
        }
        // A window far from everything drawn is plotted (an empty sheet), not an error.
        let d = saved_drawing([1e9, 1e9, 1e9 + 10.0, 1e9 + 10.0], 1.0, true);
        assert!(plot(&d, &sp, &json!({})).unwrap().starts_with(b"%PDF"));
        assert!(plot(&d, &sp, &serde_json::from_str(LAYOUT_PNG).unwrap()).is_ok());
    }

    /// A layout with no saved setup (`PageSetup::default()`) plots as the options say: nothing is
    /// filled in from it.
    #[test]
    fn a_layout_without_saved_setup_changes_nothing() {
        let mut d = Drawing::new_metric();
        d.layouts.push(cadcraft_doc::Layout::new("L1", 3));
        let sp = Space::Paper("L1".into());
        let given = PdfOptions::from_json(&json!({"scale": 0.5}));
        let o = pdf::with_saved_setup(&d, &sp, &given);
        assert_eq!((o.window, o.fit, o.scale, o.center), (None, None, Some(0.5), None));
        let o = pdf::with_saved_setup(&d, &sp, &PdfOptions::from_json(&json!({})));
        assert_eq!((o.window, o.fit, o.scale, o.center), (None, None, None, None));
    }
}
