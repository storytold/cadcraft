//! The plot hook the apps install ([`plot`]): PDF, PNG or SVG output of a plotter configuration (`output`), on the
//! device's paper (`width`/`height`, `margins` in mm) at its `resolution`.
//!
//! PDF goes to [`crate::pdf`]. PNG draws the sheet on white paper at the device resolution
//! (capped at [`MAX_PNG_PIXELS`]), with the plot style table and lineweights as PDF uses them.
//! SVG shows the sheet of a layout or the model-space extents. PDF and PNG plots draw the plot
//! stamp (`stamp`, [`crate::stamp`]); SVG doesn't.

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
    if matches!(space, Space::Model)
        && opts.get("output").and_then(Value::as_str).is_some_and(|output| output.eq_ignore_ascii_case("svg"))
        && opts.get("center").and_then(Value::as_bool) == Some(false)
    {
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
    let (bytes, undashed) = match opts.get("output").and_then(Value::as_str).map(str::to_ascii_lowercase).as_deref() {
        None | Some("pdf") => pdf::plot_noted(d, space, opts)?,
        Some("png") => png(d, space, opts)?,
        Some("svg") => svg(d, space, opts)?,
        Some(other) => return Err(IoError::Unsupported(other.to_string())),
    };
    Ok((bytes, crate::undashed_note(undashed).into_iter().collect()))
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
    let est = if fit {
        fit_scale(&window.unwrap_or_else(|| d.extents(space)), &sheet, &o)
    } else {
        pdf::plot_scale(&Bounds2::EMPTY, &sheet, false, o.scale)
    };
    // Chord tolerance: a fifth of a pixel.
    let tolerance = (0.2 / (k * est)).max(1e-9);
    let transparency = o.plot_transparency.unwrap_or(page.plot_transparency);
    let ropts = cadcraft_render::Options { tolerance, lineweights, plot_style_table: table, transparency, ..cadcraft_render::Options::default() };
    let mut list = cadcraft_render::build_plot(d, space, &ropts);
    // The paper point at the image centre (the sheet's centre, or the middle of the crop; the
    // sheet's origin is its lower-left corner and the crop's is its top-left).
    let half = match crop {
        Some(c) => Vec2::new((c[0] + c[2]) / 2.0 * sheet.size.x, (1.0 - (c[1] + c[3]) / 2.0) * sheet.size.y),
        None => Vec2::new(f64::from(width), f64::from(height)) / (2.0 * k),
    };
    let b = window.unwrap_or(list.bounds);
    let s = if fit { fit_scale(&b, &sheet, &o) } else { est };
    // A window plots only what is inside it, as PDF does.
    if let Some(w) = window {
        list.retain_within(&pdf::window_margin(&w, s, sheet.unit_mm));
    }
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
    let view = raster::View { center, scale: k * s, width, height };
    let px_per_mm = if lineweights { (k / sheet.unit_mm) as f32 } else { 0.0 };
    let ro = raster::RasterOptions { background: Rgb(255, 255, 255), hairline: 1.0, px_per_mm, antialias: true };
    let mut pm = raster::render(&list, &view, &ro).ok_or_else(|| IoError::Format("render failed".into()))?;
    if placed {
        // PDF clips a placed plot to the printable area, and a window plot to the window too:
        // blank the rest. Corners go through the view, so a crop is blanked in the same place.
        let to_world = |q: Vec2| (q - to) / s + from;
        let printable = Bounds2::new(to_world(sheet.printable.min), to_world(sheet.printable.max));
        let keep = match window {
            Some(w) => w.intersection(&printable),
            None => printable,
        };
        if keep.is_empty() {
            raster::blank_outside_pixels(&mut pm, (0.0, 0.0), (0.0, 0.0));
        } else {
            let (x0, y1) = view.to_screen(keep.min);
            let (x1, y0) = view.to_screen(keep.max);
            raster::blank_outside_pixels(&mut pm, (f64::from(x0), f64::from(y0)), (f64::from(x1), f64::from(y1)));
        }
    }
    if let Some(text) = &o.stamp {
        let text = crate::stamp::fill(text, space.tab_name(), &page.paper, &crate::stamp::scale_label(s));
        let to_world = |p: Vec2| (p - to) / s + from;
        let stamp = crate::stamp::display_list(d, &text, sheet.printable.min, sheet.unit_mm, to_world, 1.0 / s, &ropts);
        // Only the stamp is cut to the printable area: marks the sheet already has in its
        // margins (a layout not placed keeps them, as in PDF) stay.
        let (x0, y1) = view.to_screen(to_world(sheet.printable.min));
        let (x1, y0) = view.to_screen(to_world(sheet.printable.max));
        raster::render_within(&stamp, &view, &ro, &mut pm, (x0, y0), (x1, y1)).ok_or_else(|| IoError::Format("render failed".into()))?;
    }
    let png = raster::encode_png(&pm).ok_or_else(|| IoError::Format("render failed".into()))?;
    Ok((png, list.undashed))
}

/// The SVG plot and the dashed runs it drew continuous because of a dash limit.
fn svg(d: &Drawing, space: &Space, opts: &Value) -> Result<(Vec<u8>, usize)> {
    let o = PdfOptions::from_json(opts);
    let Space::Model = space else {
        let (sheet, page) = sheet(d, space, &o)?;
        let transparency = o.plot_transparency.unwrap_or(page.plot_transparency);
        let (svg, undashed) = crate::svg::export_noted(d, space, Some(sheet.bounds()), transparency);
        return Ok((svg.into_bytes(), undashed));
    };
    // Model space as plotted: the plot style table, lineweights, and the table's ends, joins and
    // fills at the scale that fits the window (or the extents) on the device's paper.
    let (sheet, page) = sheet(d, space, &o)?;
    let window = o.window.filter(|w| !w.is_empty());
    let table = cadcraft_doc::plot_style_table(d, &page.plot_style_table).map(Arc::new);
    let lineweights = o.lineweights.unwrap_or(true);
    let est = fit_scale(&window.unwrap_or_else(|| d.extents(space)), &sheet, &o);
    // Chord tolerance: about 0.05 mm on paper.
    let tolerance = (0.05 / (sheet.unit_mm * est)).max(1e-9);
    let tolerance = if tolerance.is_finite() { tolerance } else { cadcraft_render::Options::default().tolerance };
    let transparency = o.plot_transparency.unwrap_or(page.plot_transparency);
    let ropts = cadcraft_render::Options { tolerance, lineweights, plot_style_table: table, transparency, ..cadcraft_render::Options::default() };
    let mut list = cadcraft_render::build_plot(d, space, &ropts);
    let s = fit_scale(&window.unwrap_or(list.bounds), &sheet, &o);
    if let Some(w) = window {
        list.retain_within(&pdf::window_margin(&w, s, sheet.unit_mm));
    }
    cadcraft_render::pen::apply(&mut list, s * sheet.unit_mm);
    Ok((crate::svg::export_list(&list, window).into_bytes(), list.undashed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_doc::{Common, EntityKind, Line};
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
