//! The plot hook the apps install ([`plot`]): PDF, PNG, JPEG or SVG output of a plotter configuration (`output`), on
//! the device's paper (`width`/`height`, `margins` in mm) at its `resolution`.
//!
//! PDF goes to [`crate::pdf`]. PNG and JPEG draw the sheet on white paper at the device resolution
//! (capped at [`MAX_PNG_PIXELS`]), with the plot style table and lineweights as PDF uses them.
//! SVG shows the whole layout sheet. A saved window is placed on the printable area and clipped
//! to the window and the printable area. In model space, SVG shows the extents or the window given.
//! The `background: white|transparent` option sets the page background (default white). PDF,
//! PNG and JPEG plots draw the plot stamp (`stamp`, [`crate::stamp`]); SVG doesn't.

use std::sync::Arc;

use cadcraft_color::Rgb;
use cadcraft_doc::{Drawing, Space};
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::{Sheet, paper, raster};
use serde_json::Value;

use crate::{IoError, PdfOptions, Result, pdf};

/// Largest PNG or JPEG plot (pixels); larger sheets are drawn at a lower resolution.
pub const MAX_PNG_PIXELS: f64 = 40.0e6;

/// Longest side of a PNG or JPEG plot (pixels); longer sheets are drawn at a lower resolution.
const MAX_PNG_SIDE: u32 = 16384;

/// Plot `space` with JSON options (the engine's `plot` hook): PDF unless `output` is `png`,
/// `jpg` or `svg`. `margins: [l, b, r, t]` (mm) bound the printable area of this plot (model space or a
/// layout).
pub fn plot(d: &Drawing, space: &Space, opts: &Value) -> Result<Vec<u8>> {
    plot_noted(d, space, opts).map(|(bytes, _)| bytes)
}

/// [`plot`], also returning what the plot draws short of what was asked because of a limit, one
/// note each: an image's lower resolution ([`resolution_note`]) and dashed runs drawn continuous
/// ([`crate::undashed_note`]).
pub fn plot_noted(d: &Drawing, space: &Space, opts: &Value) -> Result<(Vec<u8>, Vec<String>)> {
    pdf::validate_plot_offset_json(opts)?;
    let output = opts.get("output").and_then(Value::as_str).map(str::to_ascii_lowercase);
    // Why: JSON `null` means absent, matching `EXPORT` and `svg_background`; do not reject a
    // non-SVG plot whose caller serialized an explicit null background.
    if opts.get("background").is_some_and(|v| !v.is_null()) && output.as_deref() != Some("svg") {
        return Err(IoError::Format("`background` applies to SVG plots only".into()));
    }
    let background = svg_background(opts)?;
    let of_svg = previews_svg(space, output.as_deref(), opts)?;
    if matches!(space, Space::Model) && output.as_deref() == Some("svg") && opts.get("center").and_then(Value::as_bool) == Some(false) {
        return Err(IoError::Format("model-space plot offsets are not supported for SVG; choose PDF/PNG/JPEG or center the plot".into()));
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
    let mut resolution = None;
    let (bytes, undashed) = match output.as_deref() {
        None | Some("pdf") => pdf::plot_noted(d, space, opts)?,
        Some(o @ ("png" | "jpg" | "jpeg")) => {
            let (bytes, undashed, note) = image(d, space, opts, o != "png", of_svg)?;
            resolution = note;
            (bytes, undashed)
        }
        Some("svg") => svg(d, space, opts, background)?,
        Some(other) => return Err(IoError::Unsupported(other.to_string())),
    };
    Ok((bytes, resolution.into_iter().chain(crate::undashed_note(undashed)).collect()))
}

/// The note for a PNG or JPEG plot (`format`) of `width` x `height` pixels drawn at `used` dpi because
/// `asked` dpi is past the size limits ([`MAX_PNG_PIXELS`], [`MAX_PNG_SIDE`]).
fn resolution_note(format: &str, asked: f64, used: f64, width: u32, height: u32) -> String {
    // Rounded down, so a slightly lowered resolution never reads as the one asked for.
    format!(
        "{format} plotted at {} dpi instead of {} ({width} x {height} pixels): a {format} plot is limited to {} megapixels and {MAX_PNG_SIDE} pixels a side; plot to PDF for the full resolution",
        used.floor(),
        asked.ceil(),
        MAX_PNG_PIXELS / 1.0e6
    )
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

/// Whether the options ask for the image of a layout's SVG plot (`previewOf: "svg"`), which shows
/// the sheet where the SVG file has it.
fn previews_svg(space: &Space, output: Option<&str>, opts: &Value) -> Result<bool> {
    match opts.get("previewOf") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("svg") && space.is_paper() && output == Some("png") => Ok(true),
        Some(_) => Err(IoError::Format("`previewOf` must be svg, for a PNG plot of a layout".into())),
    }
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

/// The PNG (or JPEG) plot (cropped when asked, with the stamp), the dashed runs it drew continuous because of a dash limit, and the note
/// for a resolution lowered to fit the size limits. With `of_svg` it shows a layout as [`svg`] plots it.
fn image(d: &Drawing, space: &Space, opts: &Value, jpeg: bool, of_svg: bool) -> Result<(Vec<u8>, usize, Option<String>)> {
    let mut o = pdf::with_saved_setup(d, space, &PdfOptions::from_json(opts));
    let (sheet, mut page) = sheet(d, space, &o)?;
    if of_svg && o.window.is_none_or(|w| w.is_empty()) {
        // Without a window, SVG draws the whole sheet in place: no scale, centring or offset.
        (o.fit, o.scale, o.extents) = (None, None, false);
        page.plot_offset = [0.0; 2];
    }
    if of_svg {
        // SVG draws no stamp.
        o.stamp = None;
    }
    let crop = crop(opts)?;
    // The size of what is drawn, as fractions of the sheet.
    let (frac_x, frac_y) = crop.map_or((1.0, 1.0), |c| (c[2] - c[0], c[3] - c[1]));
    let dpi = opts.get("resolution").and_then(Value::as_f64).filter(|r| r.is_finite()).unwrap_or(300.0).clamp(50.0, 2400.0);
    // Pixels per paper unit, lowered so the image stays within the caps.
    let mut k = sheet.unit_mm / 25.4 * dpi;
    let (w, h) = (sheet.size.x * frac_x * k, sheet.size.y * frac_y * k);
    let shrink = (MAX_PNG_PIXELS / (w * h).max(1.0)).sqrt().min(f64::from(MAX_PNG_SIDE) / w.max(h).max(1.0)).min(1.0);
    if !(shrink.is_finite() && shrink > 0.0) {
        return Err(IoError::Format("the sheet is too large to plot as an image".into()));
    }
    k *= shrink;
    let mut used = dpi * shrink;
    if jpeg && used >= 1.0 {
        // JPEG records whole dots per inch: at a fraction the image would not measure the paper.
        used = (used + 1e-6).floor();
        k = used * sheet.unit_mm / 25.4;
    }
    let px = |v: f64| (v * k).round().clamp(1.0, f64::from(MAX_PNG_SIDE)) as u32;
    let (width, height) = (px(sheet.size.x * frac_x), px(sheet.size.y * frac_y));
    let note = (shrink < 1.0).then(|| resolution_note(if jpeg { "JPEG" } else { "PNG" }, dpi, used, width, height));
    let lineweights = o.lineweights.unwrap_or(if space.is_paper() { page.lineweights } else { true });
    // A layout's SVG follows "Display plot styles".
    let styled = !of_svg || page.show_plot_styles;
    let table = if styled { cadcraft_doc::plot_style_table(d, &page.plot_style_table).map(Arc::new) } else { None };
    // Paper units per drawing unit: the fitted scale for model space or a fitted layout, else the
    // `scale` option or 1:1, as PDF plots it.
    let fit = matches!(space, Space::Model) || o.fit == Some(true);
    let window = o.window.filter(|w| !w.is_empty());
    // A layout over a saved window is placed like model space, the window on the printable area.
    // So is a layout's extents (a saved "extents" plot area), centred or at the plot offset (#3821).
    let placed = fit || window.is_some() || o.extents;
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
    let tolerance_at = |scale: f64| (0.2 / (k * scale)).max(1e-9);
    let tolerance = tolerance_at(est);
    let transparency = o.plot_transparency.unwrap_or(page.plot_transparency);
    let mut ropts = cadcraft_render::Options {
        tolerance,
        lineweights,
        plot_style_table: table,
        // Fitted to the extents, the scale is only known once the list is built: pens stay 1:1,
        // as they do in an SVG.
        plot_scale: if of_svg || (fit && window.is_none()) { 1.0 } else { est },
        // Relative point sizes follow the window in an SVG.
        view_height: window.filter(|_| of_svg).map_or(0.0, |w| w.height()),
        transparency,
        ..cadcraft_render::Options::default()
    };
    if let Some((t, c)) = twist {
        ropts.view_twist = t;
        ropts.view_center = c;
    }
    let scale_of = |plotted: &Bounds2| if fit { fit_scale(&window_bounds.unwrap_or(*plotted), &sheet, &o) } else { est };
    let mut list = pdf::build_to_scale(d, space, ropts.clone(), |plotted| tolerance_at(scale_of(plotted)));
    // The paper point at the image centre (the sheet's centre, or the middle of the crop; the
    // sheet's origin is its lower-left corner and the crop's is its top-left).
    let half = match crop {
        Some(c) => Vec2::new((c[0] + c[2]) / 2.0 * sheet.size.x, (1.0 - (c[1] + c[3]) / 2.0) * sheet.size.y),
        None => Vec2::new(f64::from(width), f64::from(height)) / (2.0 * k),
    };
    let b = window_bounds.unwrap_or(list.bounds);
    let s = scale_of(&list.bounds);
    // Plot style ends, joins and fill patterns at the plot scale, as PDF draws them (a layout's
    // are already drawn).
    cadcraft_render::pen::apply(&mut list, s * sheet.unit_mm);
    let (from, to) = if placed {
        // A window is placed like model space, whatever the space (as in PDF).
        pdf::placement(if window.is_some() || o.extents { &Space::Model } else { space }, &b, fit, &sheet, &o)
    } else {
        (Vec2::ZERO, paper::layout_offset(&page, sheet.unit_mm))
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
    let bytes = if jpeg { raster::encode_jpeg(&pm, Some(used)) } else { raster::encode_png(&pm) };
    Ok((bytes.ok_or_else(|| IoError::Format("render failed".into()))?, list.undashed, note))
}

/// The SVG plot and the dashed runs it drew continuous because of a dash limit.
fn svg(d: &Drawing, space: &Space, opts: &Value, background: crate::svg::SvgBackground) -> Result<(Vec<u8>, usize)> {
    let o = pdf::with_saved_setup(d, space, &PdfOptions::from_json(opts));
    let (sheet, page) = sheet(d, space, &o)?;
    let window = o.window.filter(|w| !w.is_empty());
    let transparency = o.plot_transparency.unwrap_or(page.plot_transparency);
    // A layout's SVG follows "Display plot styles", over its sheet or a window.
    let styled = !space.is_paper() || page.show_plot_styles;
    let table = if styled { cadcraft_doc::plot_style_table(d, &page.plot_style_table).map(Arc::new) } else { None };
    let lineweights = o.lineweights.unwrap_or(if space.is_paper() { page.lineweights } else { true });
    // Without a window, a layout plots in sheet coordinates.
    if space.is_paper() && window.is_none() {
        let ropts = cadcraft_render::Options { transparency, lineweights, plot_style_table: table, ..Default::default() };
        // Plot the layout with the same frame visibility as PDF and PNG.
        let list = cadcraft_render::build_plot(d, space, &ropts);
        let svg = crate::svg::export_plot_list(&list, Some(sheet.bounds()), None, background, lineweights.then_some(sheet.unit_mm));
        return Ok((svg.into_bytes(), list.undashed));
    }
    // Model space, or a layout's window, as plotted: the plot style table, lineweights, and the table's ends, joins and
    // fills at the plot scale on the device's paper (a layout's are already drawn).
    // A layout fits only when its setup or the options say so, as PNG plots it.
    let fit = if space.is_paper() { o.fit == Some(true) } else { o.fit != Some(false) };
    // A model plot shows the saved view, twist included, as in PDF/PNG.
    let twist = if space.is_paper() { None } else { pdf::plot_view_twist(d, &o) };
    let window_twist = pdf::window_turn(&o, twist);
    let window_bounds = window.map(|w| pdf::turned_bounds(w, window_twist));
    // The scale is fitted to the turned bounds, so the estimate is too.
    let estimate_bounds = window_bounds.unwrap_or_else(|| pdf::turned_bounds(d.extents(space), twist));
    let est = pdf::plot_scale(&estimate_bounds, &sheet, fit, o.scale);
    // Chord tolerance: about 0.05 mm on paper.
    let tolerance = (0.05 / (sheet.unit_mm * est)).max(1e-9);
    let tolerance = if tolerance.is_finite() { tolerance } else { cadcraft_render::Options::default().tolerance };
    // Relative point sizes follow the plotted window (else the extents), as in PDF.
    let view_height = window.map_or(0.0, |w| w.height());
    let mut ropts = cadcraft_render::Options {
        tolerance,
        view_height,
        lineweights,
        plot_style_table: table,
        transparency,
        ..cadcraft_render::Options::default()
    };
    if let Some((t, c)) = twist {
        ropts.view_twist = t;
        ropts.view_center = c;
    }
    let mut list = cadcraft_render::build_plot(d, space, &ropts);
    let b = window_bounds.unwrap_or(list.bounds);
    let s = pdf::plot_scale(&b, &sheet, fit, o.scale);
    let mm_per_unit = s * sheet.unit_mm;
    cadcraft_render::pen::apply(&mut list, mm_per_unit);
    if let (Space::Paper(_), Some(window)) = (space, window) {
        // Use PDF/PNG placement, then map the sheet and clip into the display list's coordinates.
        let (from, to) = pdf::placement(&Space::Model, &window, fit, &sheet, &o);
        let to_drawing = |q: Vec2| (q - to) / s + from;
        let (min, max) = (to_drawing(Vec2::ZERO), to_drawing(sheet.size));
        let span = max - min;
        // The writer takes the sheet's size from the two rounded corners. Far from the origin they
        // round to the spacing of the coordinates, and the sheet's shape drifts: refuse that.
        let want = sheet.size / s;
        let true_to_size = (span.x - want.x).abs() <= 1e-4 * want.x && (span.y - want.y).abs() <= 1e-4 * want.y;
        // The SVG writer needs finite coordinates and clamps spans smaller than 1e-9.
        if !(s.is_finite() && s > 0.0 && span.is_finite() && span.x > 1e-9 && span.y > 1e-9 && true_to_size) {
            return Err(IoError::Format("the plot scale cannot represent the sheet in SVG".into()));
        }
        let area = paper::plot_area(&sheet.printable, Some((&window, from, s, to)));
        let polygon = if area.width() > 0.0 && area.height() > 0.0 {
            Some(area.corners().map(to_drawing))
        } else {
            list.prims.clear();
            None
        };
        let svg = crate::svg::export_plot_list(
            &list,
            Some(Bounds2 { min, max }),
            polygon.as_ref().map(|p| p.as_slice()),
            background,
            lineweights.then_some(mm_per_unit),
        );
        return Ok((svg.into_bytes(), list.undashed));
    }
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

    /// A frame with round letters of the stroke font in it, too small on the sheet for all their points.
    fn lettered() -> Drawing {
        let mut d = Drawing::new_metric();
        let frame = [(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (0.0, 60.0), (0.0, 0.0)].map(|(x, y)| Vec3::new(x, y, 0.0));
        for (a, b) in frame.iter().zip(frame.iter().skip(1)) {
            d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: *a, b: *b })).unwrap();
        }
        d.text_styles.push(cadcraft_doc::TextStyle { name: "STROKE".into(), font: "CADCraft Stroke".into(), ..Default::default() });
        let text = cadcraft_doc::Text {
            insert: Vec3::new(50.0, 30.0, 0.0),
            align_pt: None,
            height: 2.5,
            value: "O8S".into(),
            rotation: 0.0,
            width_factor: 1.0,
            oblique: 0.0,
            style: "STROKE".into(),
            halign: Default::default(),
            valign: Default::default(),
            backwards: false,
            upside_down: false,
        };
        d.add(&Space::Model, Common::default(), EntityKind::Text(text)).unwrap();
        d
    }

    /// Review of #5170: the drawing's extents count a layer that is off, the sheet is fitted without
    /// it. A line far away on such a layer made the tolerance so coarse that letters became one line.
    #[test]
    fn a_far_object_that_does_not_plot_leaves_the_text_as_it_was() {
        let near = lettered();
        let mut far = near.clone();
        far.layers.push(cadcraft_doc::Layer { name: "FAR".into(), on: false, ..Default::default() });
        let line = Line { a: Vec3::new(1.0e6, 0.0, 0.0), b: Vec3::new(1.0e6, 1.0, 0.0) };
        far.add(&Space::Model, Common { layer: "FAR".into(), ..Default::default() }, EntityKind::Line(line)).unwrap();
        for device in ["pdf", "png"] {
            let bytes = |d: &Drawing| plot(d, &Space::Model, &json!({ "output": device, "resolution": 100 })).unwrap();
            assert!(bytes(&far) == bytes(&near), "{device}: the far line changed the plot");
        }
    }

    /// Review of #5170: the second build gave curves more points too, so a plot that was complete
    /// could reach the point limit and lose objects. Only the text needs the finer tolerance.
    #[test]
    fn the_second_build_of_a_plot_refines_its_text_and_leaves_curves_as_they_were() {
        let text = lettered();
        let mut both = text.clone();
        let circle = cadcraft_doc::Circle { center: Vec3::new(20.0, 20.0, 0.0), radius: 5.0 };
        both.add(&Space::Model, Common::default(), EntityKind::Circle(circle)).unwrap();
        let opts = |tolerance| cadcraft_render::Options { tolerance, thin_text: Some(tolerance), ..Default::default() };
        let points = |l: &cadcraft_render::DisplayList| l.prims.iter().map(|p| l.points(p).len()).collect::<Vec<_>>();
        let once = |d: &Drawing, tolerance| points(&cadcraft_render::build_plot(d, &Space::Model, &opts(tolerance)));
        let (coarse, fine) = (0.5, 0.005);
        let twice = points(&pdf::build_to_scale(&both, &Space::Model, opts(coarse), |_| fine));
        let (circle, letters) = twice.split_last().unwrap();
        assert_eq!(Some(circle), once(&both, coarse).last(), "the circle took other points than in the first build");
        assert_eq!(letters, once(&text, fine), "the letters are not drawn at the finer tolerance");
        assert_ne!(letters, once(&text, coarse), "the finer tolerance makes no difference to these letters");
    }

    /// An SVG is drawn as large as its viewer shows it, whatever scale the plot asks for: at 1:100
    /// its letters keep the points they have at 100:1.
    #[test]
    fn an_svg_plot_keeps_the_points_of_text_at_any_scale() {
        let at =
            |scale: f64| plot(&lettered(), &Space::Model, &json!({ "output": "svg", "lineweights": false, "fit": false, "scale": scale })).unwrap();
        assert!(at(0.01) == at(100.0), "the scale changed the letters");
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

    /// A JPEG plot is the PNG's picture, thin coloured lines included, and measures the paper to the
    /// pixel at the resolution it records, also on a sheet drawn below the resolution asked for.
    #[test]
    fn a_jpeg_plot_is_the_png_picture_at_the_papers_size() {
        let mut d = Drawing::new_metric();
        let red = Common { color: cadcraft_color::Color::Index(1), ..Common::default() };
        d.add(&Space::Model, red, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(100.0, 50.0, 0.0) })).unwrap();
        for (resolution, width, height) in [(100.0, 210.0, 297.0), (600.0, 841.0, 1189.0)] {
            let image = |output: &str, resolution: f32| {
                let o =
                    json!({"output": output, "resolution": resolution, "width": width, "height": height, "landscape": false, "lineweights": false});
                craft_image_codecs::decode(&plot(&d, &Space::Model, &o).unwrap()).unwrap()
            };
            let jpeg = image("jpg", resolution);
            let (dpi, _) = jpeg.meta.dpi.expect("the resolution is recorded");
            let across = f64::from(jpeg.width()) / f64::from(dpi) * 25.4;
            assert!((across - width).abs() < 25.4 / f64::from(dpi), "{across} mm of {width}");
            let png = image("png", dpi);
            assert_eq!((jpeg.width(), jpeg.height()), (png.width(), png.height()));
            // Every pixel keeps the PNG's colour, within what the compression loses.
            let (png, jpeg) = (png.to_rgba8(), jpeg.to_rgba8());
            let off = png.iter().zip(&jpeg).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(off < 64, "a pixel is off by {off}");
        }
    }

    /// A sheet past the size limits is drawn at a lower resolution, and the plot says so.
    #[test]
    fn a_png_plotted_below_the_asked_resolution_says_so() {
        let d = drawing();
        let notes = |resolution: u32, width: u32, height: u32| {
            let opts = json!({"output": "png", "resolution": resolution, "width": width, "height": height, "landscape": false});
            let (png, notes) = plot_noted(&d, &Space::Model, &opts).unwrap();
            (png_size(&png), notes)
        };
        // An A1 sheet at 300 dpi would be 70 megapixels.
        let ((w, h), n) = notes(300, 594, 841);
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(n[0].starts_with("PNG plotted at 227 dpi instead of 300 "), "{n:?}");
        assert!(n[0].contains(&format!("({w} x {h} pixels)")), "{n:?}");
        // A long strip is limited by its side, not by its area.
        let ((_, h), n) = notes(300, 100, 3000);
        assert_eq!(h, 16384);
        assert!(n.len() == 1 && n[0].starts_with("PNG plotted at 138 dpi instead of 300 "), "{n:?}");
        // A sheet within the limits keeps its resolution and has no note.
        let (size, n) = notes(300, 210, 297);
        assert_eq!((size, n), ((2480, 3508), Vec::new()));
        // A JPEG has the same limits, and names the resolution it records.
        let opts = |resolution: u32| json!({"output": "jpg", "resolution": resolution, "width": 594, "height": 841, "landscape": false});
        let (jpeg, n) = plot_noted(&d, &Space::Model, &opts(300)).unwrap();
        let (dpi, _) = craft_image_codecs::decode(&jpeg).unwrap().meta.dpi.expect("the resolution is recorded");
        assert!(n.len() == 1 && n[0].starts_with(&format!("JPEG plotted at {dpi} dpi instead of 300 ")), "{n:?}");
        assert_eq!(plot_noted(&d, &Space::Model, &opts(100)).unwrap().1, Vec::<String>::new());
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
    fn svg_plot_honors_lineweights_in_a_layouts_saved_window() {
        let sp = Space::Paper("L1".into());
        // The 100 x 60 window at a set scale, and fitted to the 277 x 190 mm printable area.
        for (scale, fit, mm_per_unit) in [(1.5, false, 1.5), (4.0, false, 4.0), (1.0, true, 2.77)] {
            let mut d = saved_drawing([0.0, 0.0, 100.0, 60.0], scale, fit);
            for (y, weight) in [(20.0, 35), (40.0, 70)] {
                let common = Common { lineweight: cadcraft_doc::Lineweight::Mm100(weight), ..Default::default() };
                let line = Line { a: Vec3::new(10.0, y, 0.0), b: Vec3::new(90.0, y, 0.0) };
                d.add(&sp, common, EntityKind::Line(line)).unwrap();
            }
            let widths = |on: bool| svg_polyline_widths(&d, &sp, &json!({"output": "svg", "lineweights": on}));
            let (on, off) = (widths(true), widths(false));
            for mm in [0.35, 0.70] {
                assert!(on.iter().any(|w| (w * mm_per_unit - mm).abs() < 1e-5), "scale {scale}, fit {fit}: no {mm} mm line in {on:?}");
            }
            assert!(off.len() >= 2 && off.iter().all(|w| *w == off[0]), "lineweights off keeps a common hairline: {off:?}");
        }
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

    /// A layout's SVG plot leaves out what does not plot, as its PDF and PNG plots do.
    #[test]
    fn layout_svg_plot_leaves_out_dynamic_constraints() {
        let mut d = drawing();
        let layout = Space::Paper(d.layouts[0].name.clone());
        let options = json!({"output": "svg"});
        let without = plot(&d, &layout, &options).unwrap();
        d.ensure_layer("*LayerNameForDynamicConstraint");
        let on = Common { layer: "*LayerNameForDynamicConstraint".into(), ..Default::default() };
        d.add(&layout, on, EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(100.0, 50.0, 0.0) })).unwrap();
        assert_eq!(plot(&d, &layout, &options).unwrap(), without);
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

    /// The ink's bounding box in mm from the sheet's bottom-left corner, for failure messages.
    fn ink_box(png: &[u8]) -> String {
        let pm = tiny_skia::Pixmap::decode_png(png).unwrap();
        let k = f64::from(pm.width()) / 297.0;
        let (mut x0, mut x1, mut y0, mut y1) = (u32::MAX, 0, u32::MAX, 0);
        for y in 0..pm.height() {
            for x in 0..pm.width() {
                if pm.pixel(x, y).is_some_and(|p| p.red() < 200) {
                    (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
                }
            }
        }
        let h = f64::from(pm.height());
        format!("ink x {:.1}..{:.1} mm, y {:.1}..{:.1} mm", f64::from(x0) / k, f64::from(x1) / k, (h - f64::from(y1)) / k, (h - f64::from(y0)) / k)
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

    /// The saved layout of `layout_drawing` with its plot area changed to the extents (not a window).
    fn extents_layout(center: bool, offset: [f64; 2]) -> Drawing {
        let mut d = layout_drawing(false);
        let page = &mut d.layouts.iter_mut().find(|l| l.name == "L1").unwrap().page;
        page.plot_area = "extents".into();
        page.center = center;
        page.plot_offset = offset;
        d
    }

    /// A saved extents plot area honours "Center the plot" in a PNG (#3821): the extents (-3,0)-(100,60)
    /// are centred on the printable area, so the line at y = 30 (30 mm above the extents' bottom)
    /// crosses the sheet centre at 105 mm, not the origin corner.
    #[test]
    fn png_centres_the_saved_extents() {
        let d = extents_layout(true, [0.0; 2]);
        let png = plot(&d, &Space::Paper("L1".into()), &serde_json::from_str(LAYOUT_PNG).unwrap()).unwrap();
        assert!(inked(&png, 140.0, 160.0, 105.0), "the line sits at the sheet centre");
        assert!(!inked(&png, 20.0, 90.0, 30.0), "nothing is left in the corner at the origin");
    }

    /// Not centred, the extents' lower-left corner goes to the printable corner moved by the plot
    /// offset: (-3,0) at (10 + 20, 10 + 15) mm, so the line is 30 mm above 25 mm and spans 33 to 133 mm.
    #[test]
    fn png_places_the_saved_extents_at_the_plot_offset() {
        let d = extents_layout(false, [20.0, 15.0]);
        let png = plot(&d, &Space::Paper("L1".into()), &serde_json::from_str(LAYOUT_PNG).unwrap()).unwrap();
        assert!(inked(&png, 60.0, 100.0, 55.0), "the line is at the offset: {}", ink_box(&png));
        assert!(!inked(&png, 140.0, 160.0, 105.0), "and not at the centre");
        assert!(!inked(&png, 140.0, 280.0, 55.0), "it ends at 133 mm");
    }

    #[test]
    fn layout_offset_clips_the_frame_at_the_sheet_edge_without_fitting() {
        let mut d = Drawing::new_metric();
        let sp = Space::Paper("Layout1".into());
        let p = &mut d.layouts.iter_mut().find(|l| l.name == "Layout1").unwrap().page;
        p.landscape = true;
        p.paper = "A4".into();
        (p.width_mm, p.height_mm) = (210.0, 297.0);
        p.file_paper = Some((297.0, 210.0, 0));
        p.plot_offset = [17.0, 9.0];
        let corners = [(30.0, 20.0), (290.0, 20.0), (290.0, 160.0), (30.0, 160.0), (30.0, 20.0)];
        for pair in corners.windows(2) {
            let point = |(x, y)| Vec3::new(x, y, 0.0);
            d.add(&sp, Common::default(), EntityKind::Line(Line { a: point(pair[0]), b: point(pair[1]) })).unwrap();
        }
        let png = plot(&d, &sp, &json!({"output": "png", "resolution": 72})).unwrap();
        // Left side x=47, right side x=307 off the page. Both rails reach the edge.
        assert!(inked(&png, 46.0, 48.0, 90.0));
        for y in [29.0, 169.0] {
            assert!(inked(&png, 295.0, 296.0, y));
            assert!(!inked(&png, 0.0, 44.0, y));
        }
        assert!(!inked(&png, 48.0, 296.0, 90.0));
    }

    #[test]
    fn png_moves_the_layout_area_but_keeps_the_plain_extents_plot_at_the_origin() {
        let sp = Space::Paper("L1".into());
        let plain = plot(&extents_layout(true, [0.0; 2]), &sp, &json!({"output": "png", "resolution": 100, "fit": false})).unwrap();
        let mut by_area = extents_layout(true, [20.0, 15.0]);
        by_area.layouts.iter_mut().find(|l| l.name == "L1").unwrap().page.plot_area = "layout".into();
        let area = plot(&by_area, &sp, &serde_json::from_str(LAYOUT_PNG).unwrap()).unwrap();
        assert!(inked(&plain, 20.0, 90.0, 30.0), "the line is at the sheet origin: {}", ink_box(&plain));
        assert!(!inked(&plain, 140.0, 160.0, 105.0));
        assert!(inked(&area, 110., 114., 50.), "quarter turn moves the line by 15,20 mm");
        assert!(!inked(&area, 20., 90., 30.));
        assert!(!inked(&area, 140., 160., 105.));
    }

    /// The image of a layout's SVG plot shows the sheet where the SVG has it, whatever the fit,
    /// scale and saved placement a PNG plot applies (#5063); a saved window sits in both alike.
    #[test]
    fn an_svg_preview_shows_the_layout_where_the_svg_has_it() {
        let sp = Space::Paper("L1".into());
        let shown = |d: &Drawing, more: Value| {
            let mut o = json!({"output": "png", "resolution": 100, "previewOf": "svg"});
            o.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            plot(d, &sp, &o).unwrap()
        };
        let mut moved = extents_layout(true, [20.0, 15.0]);
        for d in [moved.clone(), {
            moved.layouts.iter_mut().find(|l| l.name == "L1").unwrap().page.plot_area = "layout".into();
            moved
        }] {
            // The same picture whatever the placement: the plain sheet, as the SVG writes it.
            let plain = plot(&extents_layout(true, [0.0; 2]), &sp, &json!({"output": "png", "resolution": 100, "fit": false})).unwrap();
            for more in [json!({}), json!({"fit": true}), json!({"fit": false}), json!({"scale": 0.5})] {
                let png = shown(&d, more.clone());
                assert!(png == plain, "{more}: {}", ink_box(&png));
                let svg = |o: &Value| plot(&d, &sp, o).unwrap();
                let mut o = more.clone();
                o["output"] = json!("svg");
                assert!(svg(&o) == svg(&json!({"output": "svg"})), "{more}: the SVG itself takes no placement");
            }
        }
        let window = layout_drawing(true);
        assert!(shown(&window, json!({})) == plot(&window, &sp, &serde_json::from_str(LAYOUT_PNG).unwrap()).unwrap());
        for bad in [json!({"output": "png", "previewOf": "pdf"}), json!({"output": "pdf", "previewOf": "svg"})] {
            assert!(plot(&window, &sp, &bad).is_err(), "{bad}");
        }
        assert!(plot(&window, &Space::Model, &json!({"output": "png", "previewOf": "svg"})).is_err());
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

    /// A plot style's pen keeps its width on paper whatever scale the layout's window is plotted
    /// at, for a line drawn on the layout and one seen through a viewport: both square-ended 1 mm
    /// lines are as thick at 2:1 as at 1:1, not twice as thick.
    #[test]
    fn a_layouts_pens_keep_their_paper_width_at_any_plot_scale() {
        use cadcraft_doc::{EndStyle, PlotStyle, PlotStyleTable, Viewport};
        let thickness_px = |scale: f64| {
            let mut d = saved_drawing([0.0, 0.0, 100.0, 60.0], scale, false);
            let pens = |i| (i == 1).then(|| PlotStyle { lineweight: Some(100), end: EndStyle::Square, ..PlotStyle::default() });
            d.plot_style_tables.push(PlotStyleTable::color_dependent("pens.ctb", "", pens));
            let page = &mut d.layouts.iter_mut().find(|l| l.name == "L1").unwrap().page;
            page.plot_style_table = "pens.ctb".into();
            page.lineweights = true;
            let sp = Space::Paper("L1".into());
            let red = || Common { color: cadcraft_color::Color::Index(1), ..Default::default() };
            let line = |y| EntityKind::Line(Line { a: Vec3::new(20.0, y, 0.0), b: Vec3::new(60.0, y, 0.0) });
            d.add(&sp, red(), line(10.0)).unwrap();
            // The model line shows 1:1 through a viewport over the top of the window.
            d.add(&Space::Model, red(), line(50.0)).unwrap();
            let vp = Viewport {
                center: Vec3::new(40.0, 50.0, 0.0),
                width: 60.0,
                height: 10.0,
                view_center: Vec2::new(40.0, 50.0),
                view_height: 10.0,
                id: 2,
                ..Viewport::default()
            };
            d.add(&sp, Common::default(), EntityKind::Viewport(vp)).unwrap();
            let png = plot(&d, &sp, &json!({"output": "png", "resolution": 300})).unwrap();
            let pm = tiny_skia::Pixmap::decode_png(&png).unwrap();
            let is_red = |c, r| pm.pixel(c, r).is_some_and(|p| p.red() > 200 && p.green() < 80);
            // Rows with red ink above and below the middle of the sheet: the viewport's line and the layout's.
            let rows = |from: u32, to: u32| (from..to).filter(|&r| (0..pm.width()).any(|c| is_red(c, r))).count();
            (rows(0, pm.height() / 2), rows(pm.height() / 2, pm.height()))
        };
        let (one, two) = (thickness_px(1.0), thickness_px(2.0));
        assert!(one.0 > 0 && one.1 > 0, "both lines are plotted: {one:?}");
        assert!(one.0.abs_diff(two.0) <= 2 && one.1.abs_diff(two.1) <= 2, "{one:?} px at 1:1, {two:?} px at 2:1");
    }

    #[test]
    fn svg_plots_a_layouts_saved_window() {
        let sp = Space::Paper("L1".into());
        let opts = json!({"output": "svg", "background": "transparent"});
        let (paper_w, paper_h, margin) = (297.0, 210.0, 10.0);
        let (print_w, print_h) = (paper_w - 2.0 * margin, paper_h - 2.0 * margin);
        let (win_w, win_h) = (100.0, 60.0);
        let fit_scale = f64::min(print_w / win_w, print_h / win_h);
        for (fit, scale, expected_scale) in [(true, 1.0, fit_scale), (false, 1.5, 1.5), (false, 4.0, 4.0)] {
            let mut d = saved_drawing([50.0, 20.0, 150.0, 80.0], scale, fit);
            d.add(&sp, Common::default(), EntityKind::Line(Line { a: Vec3::new(50.0, 20.0, 0.0), b: Vec3::new(150.0, 80.0, 0.0) })).unwrap();
            let svg = String::from_utf8(plot(&d, &sp, &opts).unwrap()).unwrap();
            let vb = view_box(&svg);
            assert!(
                (vb[2] / vb[3] - paper_w / paper_h).abs() < 1e-6,
                "the picture has the sheet's shape, got {} x {} (fit={fit}, scale={scale})",
                vb[2],
                vb[3]
            );
            let paper_points = |points: &str| -> Vec<Vec2> {
                points
                    .split_whitespace()
                    .map(|xy| {
                        let (x, y) = xy.split_once(',').unwrap();
                        Vec2::new(x.parse::<f64>().unwrap() * paper_w / vb[2], y.parse::<f64>().unwrap() * paper_h / vb[3])
                    })
                    .collect()
            };
            let close = |a: Vec2, b: Vec2| (a - b).len() < 1e-5;

            // The window is centred on the printable area. SVG Y increases down the page.
            let half = Vec2::new(win_w, win_h) * (expected_scale / 2.0);
            let center = Vec2::new(paper_w, paper_h) / 2.0;
            let (lo, hi) = (center - half, center + half);
            let diagonal = [Vec2::new(lo.x, hi.y), Vec2::new(hi.x, lo.y)];
            assert!(
                svg.split("<polyline").skip(1).any(|tag| {
                    let points = tag.split("points=\"").nth(1).unwrap().split('"').next().unwrap();
                    let actual = paper_points(points);
                    actual.len() == 2 && close(actual[0], diagonal[0]) && close(actual[1], diagonal[1])
                }),
                "the window's corners land at {diagonal:?} mm: {svg}"
            );

            let clipped_lo = lo.max(Vec2::new(margin, margin));
            let clipped_hi = hi.min(Vec2::new(paper_w - margin, paper_h - margin));
            let expected_clip = Bounds2::new(clipped_lo, clipped_hi).corners();
            let clip = svg.split("<clipPath").nth(1).unwrap().split("</clipPath>").next().unwrap();
            let points = clip.split("<polygon points=\"").nth(1).unwrap().split('"').next().unwrap();
            let actual_clip = paper_points(points);
            assert_eq!(actual_clip.len(), 4);
            assert!(expected_clip.iter().all(|p| actual_clip.iter().any(|q| close(*p, *q))), "expected {expected_clip:?}, got {actual_clip:?}");
            assert!(svg.contains("<g clip-path="), "the polygon clips the geometry: {svg}");
            assert!(!svg.contains(r#"width="100%" height="100%" fill="white""#), "the windowed SVG has no page background");

            let plain = String::from_utf8(plot(&d, &sp, &json!({"output": "svg", "fit": false})).unwrap()).unwrap();
            assert_eq!(view_box(&plain), [0.0, 0.0, paper_w, paper_h]);
            assert!(!plain.contains("<clipPath"));
        }
    }

    #[test]
    fn svg_plot_layout_window_outside_printable_area_draws_only_the_background() {
        let d = layout_drawing(false);
        let sp = Space::Paper("L1".into());
        let svg = String::from_utf8(plot(&d, &sp, &json!({"output": "svg", "center": false, "offset": [-1000.0, 0.0]})).unwrap()).unwrap();
        assert_eq!(view_box(&svg), [0.0, 0.0, 297.0, 210.0]);
        assert!(svg.contains(r#"width="100%" height="100%" fill="white""#));
        assert!(!svg.contains("<polyline"), "an empty clip draws no lines: {svg}");
    }

    /// Relative point sizes follow the plotted window, as in PDF, not the drawing outside it.
    #[test]
    fn svg_sizes_relative_points_by_the_window() {
        let sp = Space::Paper("L1".into());
        let mut d = saved_drawing([0.0, 0.0, 100.0, 60.0], 1.0, false);
        d.header.set_i64("PDMODE", 2);
        let point = EntityKind::Point(cadcraft_doc::Point { p: Vec3::new(50.0, 45.0, 0.0), angle: 0.0 });
        d.add(&sp, Common::default(), point).unwrap();
        // Far outside the window: it makes the extents 1000 high.
        d.add(&sp, Common::default(), EntityKind::Line(Line { a: Vec3::new(300.0, 0.0, 0.0), b: Vec3::new(300.0, 1000.0, 0.0) })).unwrap();
        let svg = String::from_utf8(plot(&d, &sp, &json!({"output": "svg"})).unwrap()).unwrap();
        let widths: Vec<f64> = svg
            .split("<polyline")
            .skip(1)
            .map(|tag| {
                let points = tag.split("points=\"").nth(1).unwrap().split('"').next().unwrap();
                let xs = points.split_whitespace().map(|p| p.split_once(',').unwrap().0.parse::<f64>().unwrap());
                let (lo, hi) = xs.fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
                hi - lo
            })
            .collect();
        assert!(widths.iter().any(|w| (w - 3.0).abs() < 1e-3), "the cross is 5 % of the 60 high window: {widths:?}");
    }

    /// Uneven margins, an offset from the printable corner, millimetre and inch sheets, and a turned
    /// model view (which turns no layout): the window's lower-left corner lands at the printable
    /// corner plus the offset, and the clip follows it.
    #[test]
    fn svg_places_an_offset_window_from_the_printable_corner() {
        let sp = Space::Paper("L1".into());
        for (inch, twist) in [(false, 0.0), (true, 0.0), (false, std::f64::consts::FRAC_PI_4)] {
            let unit = if inch { 25.4 } else { 1.0 };
            let mut d = if inch { Drawing::new_imperial() } else { Drawing::new_metric() };
            d.vports
                .push(VportConfig { name: VportConfig::ACTIVE.into(), tiles: vec![VportTile { twist, center: Vec2::ZERO, ..VportTile::default() }] });
            let mut l = layout_drawing(false).layouts.pop().unwrap();
            l.page.margins_mm = [20.0, 5.0, 12.0, 30.0];
            l.page.center = false;
            // 100 x 60 mm on paper at 1:1, away from the origin.
            l.page.plot_window = [500.0 / unit, 300.0 / unit, 600.0 / unit, 360.0 / unit];
            d.layouts.push(l);
            let (a, b) = (Vec3::new(500.0 / unit, 300.0 / unit, 0.0), Vec3::new(600.0 / unit, 360.0 / unit, 0.0));
            d.add(&sp, Common::default(), EntityKind::Line(Line { a, b })).unwrap();
            let opts = json!({"output": "svg", "center": false, "offset": [7.0, 11.0]});
            let svg = String::from_utf8(plot(&d, &sp, &opts).unwrap()).unwrap();
            let vb = view_box(&svg);
            assert!((vb[2] * unit - 297.0).abs() < 1e-3 && (vb[3] * unit - 210.0).abs() < 1e-3, "the A4 sheet, inch={inch}: {vb:?}");
            let points = |tag: &str| -> Vec<Vec2> {
                let list = svg.split(tag).nth(1).unwrap().split("points=\"").nth(1).unwrap().split('"').next().unwrap();
                list.split_whitespace()
                    .map(|p| p.split_once(',').unwrap())
                    .map(|(x, y)| Vec2::new(x.parse::<f64>().unwrap() * unit, 210.0 - y.parse::<f64>().unwrap() * unit))
                    .collect()
            };
            let (lo, hi) = (Vec2::new(20.0 + 7.0, 5.0 + 11.0), Vec2::new(20.0 + 107.0, 5.0 + 71.0));
            let near = |p: Vec2, q: Vec2| (p - q).len() < 1e-3;
            let line = points("<polyline");
            assert!(near(line[0], lo) && near(line[1], hi), "inch={inch}, twist={twist}: {line:?}");
            let clip = points("<clipPath");
            assert!(Bounds2::new(lo, hi).corners().iter().all(|c| clip.iter().any(|p| near(*p, *c))), "inch={inch}, twist={twist}: {clip:?}");
            let id = svg.split("<clipPath id=\"").nth(1).unwrap().split('"').next().unwrap();
            let group = svg.split(&format!("<g clip-path=\"url(#{id})\">")).nth(1).expect("a group uses the clip").split("</g>").next().unwrap();
            assert!(group.contains("<polyline"), "the line is inside the clipped group: {svg}");
        }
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
    /// to the plain plot: the setup resolves to no window or scale, and PDF, PNG and SVG still plot.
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
            assert!(plot(&d, &sp, &json!({"output": "svg"})).is_ok(), "{window:?}");
        }
        for scale in [0.0, -2.0, nan, inf] {
            let d = saved_drawing([0.0, 0.0, 100.0, 60.0], scale, false);
            let o = pdf::with_saved_setup(&d, &sp, &PdfOptions::from_json(&json!({})));
            assert!(o.scale.is_none(), "{scale}: an unusable saved scale is ignored");
            assert!(plot(&d, &sp, &json!({})).unwrap().starts_with(b"%PDF"), "{scale}");
            assert!(plot(&d, &sp, &serde_json::from_str(LAYOUT_PNG).unwrap()).is_ok(), "{scale}");
            assert!(plot(&d, &sp, &json!({"output": "svg"})).is_ok(), "{scale}");
        }
        // A window far from everything drawn is plotted (an empty sheet), not an error.
        let d = saved_drawing([1e9, 1e9, 1e9 + 10.0, 1e9 + 10.0], 1.0, true);
        assert!(plot(&d, &sp, &json!({})).unwrap().starts_with(b"%PDF"));
        assert!(plot(&d, &sp, &serde_json::from_str(LAYOUT_PNG).unwrap()).is_ok());
        assert!(plot(&d, &sp, &json!({"output": "svg"})).is_ok());
        // An SVG cannot hold a sheet this small in drawing units: an error, not a distorted picture.
        let d = saved_drawing([0.0, 0.0, 100.0, 60.0], 1e12, false);
        assert!(plot(&d, &sp, &json!({"output": "svg"})).is_err());
        // Nor one whose corners round to the spacing of huge coordinates: the sheet's shape would drift.
        let d = saved_drawing([1e18, 1e18, 1e18 + 128.0, 1e18 + 128.0], 1.0, true);
        assert!(plot(&d, &sp, &json!({"output": "svg"})).is_err());
        // A sheet of huge span still has a finite picture height.
        let d = saved_drawing([0.0, 0.0, 100.0, 60.0], 1e-305, false);
        if let Ok(svg) = plot(&d, &sp, &json!({"output": "svg"})) {
            assert!(!String::from_utf8(svg).unwrap().contains("inf"));
        }
    }

    /// An infinite line in a sheet near the limit of f64 keeps its direction: its extension is
    /// kept finite, and never written as zeros.
    #[test]
    fn svg_keeps_an_infinite_line_in_a_huge_sheet_off_the_origin() {
        let sp = Space::Paper("L1".into());
        let mut d = saved_drawing([-1e307, -1e307, 1e307, 1e307], 5e-306, false);
        let base = Vec3::new(0.0, 100.0, 0.0);
        d.add(&sp, Common::default(), EntityKind::XLine(cadcraft_doc::RayLine { base, dir: Vec3::new(1.0, 0.0, 0.0) })).unwrap();
        if let Ok(svg) = plot(&d, &sp, &json!({"output": "svg"})) {
            let svg = String::from_utf8(svg).unwrap();
            assert!(svg.contains("<line"), "the infinite line is drawn");
            for tag in svg.split("<line").skip(1) {
                let attr = |name: &str| -> f64 { tag.split(&format!("{name}=\"")).nth(1).unwrap().split('"').next().unwrap().parse().unwrap() };
                assert!(attr("x1").is_finite() && attr("x2").is_finite() && attr("x1") != attr("x2"), "{tag}");
            }
        }
    }

    /// An infinite line in a sheet near the limit of f64 is cut to the picture without overflow:
    /// its ends are never written as zeros, and it reaches the far edge of the picture.
    #[test]
    fn svg_cuts_an_infinite_line_in_a_huge_sheet_to_the_picture() {
        let sp = Space::Paper("L1".into());
        // (window, scale, base x, ray): a window near the origin, a ray in the far half of a sheet
        // 1.485e308 across, and a line on the left edge of a window 8e307 wide.
        let cases = [
            ([-1e307, -1e307, 1e307, 1e307], 5e-306, 0.0, false),
            ([5.9e307, -5e306, 6.9e307, 5e306], 2e-306, 1.3e308, true),
            ([-4e307, -4e307, 4e307, 4e307], 2e-306, -4e307, true),
            ([-4e307, -4e307, 4e307, 4e307], 2e-306, -4e307, false),
        ];
        for (window, scale, x, ray) in cases {
            let mut d = saved_drawing(window, scale, false);
            let line = cadcraft_doc::RayLine { base: Vec3::new(x, 0.0, 0.0), dir: Vec3::new(1.0, 0.0, 0.0) };
            let kind = if ray { EntityKind::Ray(line) } else { EntityKind::XLine(line) };
            d.add(&sp, Common::default(), kind).unwrap();
            let svg = String::from_utf8(plot(&d, &sp, &json!({"output": "svg"})).unwrap()).unwrap();
            let width = view_box(&svg)[2];
            let tag = svg.split("<line").nth(1).expect("the infinite line is drawn");
            let attr = |name: &str| -> f64 { tag.split(&format!("{name}=\"")).nth(1).unwrap().split('"').next().unwrap().parse().unwrap() };
            let (x1, x2) = (attr("x1"), attr("x2"));
            assert!(x1.is_finite() && x2.is_finite() && x1 < x2, "{window:?} {x}: {x1} to {x2}");
            assert!(x2 >= width, "{window:?} {x}: the line reaches the picture's far edge ({x2} of {width})");
            assert!(ray || x1 <= 0.0, "{window:?} {x}: a full line reaches the near edge ({x1})");
        }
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
