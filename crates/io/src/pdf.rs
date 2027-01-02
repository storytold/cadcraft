//! Vector PDF plotting (PLOT / EXPORTPDF), written with craft-pdf's PDF writer (krilla; pure
//! Rust, no file access, so it runs on the web too).
//!
//! One page per sheet: model-space extents fitted to a sheet, or a layout at 1:1 (or the given
//! `scale`) on its paper (paper units are millimetres in metric drawings, inches otherwise).
//! Lines are stroked paths, fills are filled paths, colours are RGB with colour 7 printing
//! black on white paper, and line widths come from lineweights when enabled. The page setup's
//! plot style table (or the `plotStyleTable` option) sets the printed colours, linetypes and
//! lineweights.
//!
//! Several sheets go into one file ([`pdf_sheets`], the `layouts` option), each page labelled
//! with its layout name. Drawing layers become PDF layers (optional content groups) that a PDF
//! viewer can switch on and off, and entity hyperlinks become link annotations.

use std::fmt::Write as _;

use cadcraft_color::Rgb;
use cadcraft_doc::{Drawing, Handle, PageSetup, Space};
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::{DPrim, Kind, Sheet, clip, paper};
use serde_json::Value;

use craft_pdf::write::backend as kr;
use craft_pdf::write::{self, Metadata, WriteError, Writer};
use kr::action::LinkAction;
use kr::annotation::{Annotation, LinkAnnotation, Target};
use kr::error::KrillaError;
use kr::geom::{Path, PathBuilder, Point, Rect, Size, Transform};
use kr::image::Image as KrillaImage;
use kr::num::NormalizedF32;
use kr::optional_content::OcgId;
use kr::page::{PageLabel, PageSettings};
use kr::paint::{Fill, FillRule, LineCap, LineJoin, Stroke};
use kr::surface::Surface;
use kr::text::{GlyphId, KrillaGlyph};

use crate::{IoError, PlotLoss, Result};

mod fonts;
mod outline;

#[cfg(test)]
#[path = "../../fonts/tests/support/sfnt.rs"]
mod sfnt;

/// PDF points per millimetre.
const PT_PER_MM: f64 = 72.0 / 25.4;
/// Widest stroke the PDF writer draws, in points: wider ones are clamped to it in [`stroke_width_pt`].
const MAX_STROKE_PT: f64 = 100.0;
/// Widest pen-generated fill a drawing can carry, in millimetres: `Lineweight::Mm100` holds
/// hundredths of a millimetre in a `u16`, so pen-style strokes turned into fills can reach this
/// far even though PDF strokes are clamped at `MAX_STROKE_PT`. Keeps the hatch-generation margin
/// bounded by the lineweight representation instead of the PDF stroke cap.
const MAX_PEN_LINEWEIGHT_MM: f64 = 655.35;
/// Room kept beyond a stroke's width for its joins, in points.
const STROKE_MARGIN_PT: f64 = 1.0;
/// Chord tolerance on paper (mm), finer than a dot of a 2400 dpi plotter, so a small arc shows no flats.
const TOLERANCE_MM: f64 = 0.005;
/// How much flatter the arcs of a hatch with thousands of round loops may be, so that it is still
/// filled: at most a dot of a 500 dpi plotter.
const COARSER_HATCHES: &[f64] = &[3.0, 10.0];
/// Largest sheet side we accept, in millimetres (PDF viewers cap pages at 200 inches anyway).
const MAX_SHEET_MM: f64 = 5080.0;
/// Most sheets (pages) in one file.
pub const MAX_PAGES: usize = 256;
/// Most PDF layers in one file; objects on further layers print without one.
const MAX_LAYERS: usize = 4096;
/// Longest PDF layer name, in characters.
const MAX_LAYER_NAME: usize = 1000;
/// Most link annotations in one file, and the longest link target (bytes).
const MAX_LINKS: usize = 10_000;
const MAX_URL: usize = 2048;
/// The most link annotations in one PDF, over all pages (a page holds at most [`MAX_LINKS`]).
const MAX_FILE_ANNOTATIONS: usize = 100_000;
/// Longest title and page label written (characters).
const MAX_TEXT: usize = 1000;

/// The part of a layout one plot covers, whatever its page setup stores ([`PdfOptions::layout_area`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayoutArea {
    /// The whole sheet.
    Sheet,
    /// Everything drawn on the sheet, placed on the printable area.
    Extents,
    /// A rectangle of the sheet, in paper units, placed on the printable area.
    Window(Bounds2),
}

impl LayoutArea {
    /// `"layout"`, `"extents"` or a window's two corners.
    fn from_json(v: &Value) -> Option<LayoutArea> {
        match v.as_str() {
            Some(a) if a.eq_ignore_ascii_case("layout") => Some(LayoutArea::Sheet),
            Some(a) if a.eq_ignore_ascii_case("extents") => Some(LayoutArea::Extents),
            Some(_) => None,
            None => window(Some(v)).map(LayoutArea::Window),
        }
    }

    /// Make `page` the page setup that stores this area.
    fn store(self, page: &mut PageSetup) {
        match self {
            // Also over an area that plots the sheet (display, limits): only Layout takes the plot offset.
            LayoutArea::Sheet => page.plot_area = "layout".into(),
            LayoutArea::Extents => page.plot_area = "extents".into(),
            LayoutArea::Window(w) => {
                page.plot_area = "window".into();
                page.plot_window = [w.min.x, w.min.y, w.max.x, w.max.y];
            }
        }
    }
}

/// Plot settings. `None` fields fall back to the layout's page setup (or sensible defaults for
/// model space).
#[derive(Clone, Debug)]
pub struct PdfOptions {
    /// Plot style table name, replacing the page setup's (`"None"` plots without one).
    pub plot_style_table: Option<String>,
    /// Paper name from [`cadcraft_render::PAPER_SIZES`] (`"A4"`, `"Letter"`, `"ANSI B"`, `"B4 (JIS)"`,
    /// `"Japanese Postcard"`…).
    pub paper: Option<String>,
    /// Custom paper size in millimetres (portrait width, height).
    pub paper_mm: Option<(f64, f64)>,
    /// Device media name for a layout plotted with the device's resolved `paper_mm`.
    pub device_paper: Option<String>,
    pub landscape: Option<bool>,
    /// Fit the drawing to the printable area. Default: on for model space, off for layouts (1:1).
    pub fit: Option<bool>,
    /// Plot scale in paper units per drawing unit (when not fitting).
    pub scale: Option<f64>,
    /// Plot placement, for model space and for a layout's saved window or extents. `None` keeps the
    /// legacy centered behavior (a layout: its saved centring, or the offset when one is given).
    pub center: Option<bool>,
    /// X/Y plot offset in millimetres from the printable area's lower-left corner, used when not centred.
    pub offset: Option<[f64; 2]>,
    /// Plot object lineweights. Default: the sheet's page setup (a layout's, or Model's saved setup).
    pub lineweights: Option<bool>,
    /// Flate-compress the content stream.
    pub compress: bool,
    pub title: String,
    /// Model space only: plot this rectangle (drawing units), fitted to the printable area,
    /// instead of the extents. Ignored for layouts.
    pub window: Option<Bounds2>,
    /// Model space, with [`PdfOptions::window`]: the twist (radians, as VIEWTWIST) of the view the
    /// window was picked in (#3401). The window is then square to that view (drawing coordinates
    /// turned by it about the origin) and the plot turns by it instead of by the current view, so
    /// `Some(0.0)` plots unturned. `None`: a window in drawing coordinates, turned with the view.
    pub twist: Option<f64>,
    /// The PLOT Display rectangle is already in the turned view's coordinates.
    /// Other windows without a [`PdfOptions::twist`] are in world coordinates and turn with the drawing.
    pub window_in_view: bool,
    /// Model space only: the plot area the options name (`extents`, `display`, `limits` or
    /// `window`), when the caller gave one. An explicit area is kept as chosen: saved defaults
    /// (a saved Model window) only fill in a plot that omits the area.
    pub plot_area: Option<String>,
    /// Drawing layers become PDF layers (optional content groups). Default on.
    pub layers: bool,
    /// With `layers`: objects on layers that are off are plotted on PDF layers that start
    /// hidden (frozen layers are never plotted). Default off: they aren't plotted.
    pub include_off_layers: bool,
    /// Hyperlinks: an entity's handle and its link target (a URL). The area the entity covers
    /// on the sheet becomes a link annotation.
    pub links: Vec<(Handle, String)>,
    /// Write text in installed TrueType fonts as filled outlines instead of as text in an
    /// embedded font subset (like AutoCAD's PDFSHX for its own fonts). Stroke-font text is
    /// always geometry.
    pub text_as_geometry: bool,
    /// Margins (left, bottom, right, top; mm) of the plot device's paper, bounding the printable
    /// area of a model-space plot. `None` keeps the page setup's (none for model space).
    pub margins: Option<[f64; 4]>,
    /// Entity hyperlinks read from a drawing file (`PE_URL` extended data) become link
    /// annotations too, after [`PdfOptions::links`]. Default on.
    pub hyperlinks: bool,
    /// Landscape pages on portrait media: the sheet turned a quarter turn on a page of the
    /// paper's portrait size (for printers, which feed portrait sheets and may not turn a
    /// landscape page themselves). Link annotations are left out of turned pages.
    pub portrait_media: bool,
    /// Plot objects with their transparency (PDF alpha). `None` = the page setup's "Plot
    /// transparency" (off for model space).
    pub plot_transparency: Option<bool>,
    /// Layouts only: the layout's extents are placed on the printable area like model space, at
    /// the centre or at `offset` (a saved "extents" plot area, #3821). Filled in from the page
    /// setup, not read from JSON.
    pub extents: bool,
    /// Layouts only: plot this area instead of the one the page setup stores, as if it stored it.
    pub layout_area: Option<LayoutArea>,
    /// The live Model tab view `(twist in radians, centre)` overriding the drawing's saved
    /// `*Active` VPORT tile. The engine supplies it: on a tiled Model tab the current tile's view
    /// lives in the session, and the drawing's saved tiles stay at their first tile's view.
    pub model_view: Option<(f64, Vec2)>,
}

impl Default for PdfOptions {
    fn default() -> Self {
        PdfOptions {
            plot_style_table: None,
            paper: None,
            paper_mm: None,
            device_paper: None,
            landscape: None,
            fit: None,
            scale: None,
            center: None,
            offset: None,
            lineweights: None,
            compress: false,
            title: String::new(),
            window: None,
            twist: None,
            window_in_view: false,
            plot_area: None,
            layers: true,
            include_off_layers: false,
            links: Vec::new(),
            text_as_geometry: false,
            margins: None,
            hyperlinks: true,
            portrait_media: false,
            plot_transparency: None,
            extents: false,
            layout_area: None,
            model_view: None,
        }
    }
}

impl PdfOptions {
    /// Parse `{paper?, width?, height?, landscape?, fit?, scale?, center?, offset?: [x,y] mm,
    /// lineweights?, compress?, title?, window?: [[x1, y1], [x2, y2]], twist?: degrees (with a
    /// window, the view it is square to), plotArea?: display (window already in view coordinates),
    /// margins?: [l, b, r, t] (mm), hyperlinks?: bool, plotTransparency?: bool,
    /// layoutArea?: "layout" | "extents" | [[x1, y1], [x2, y2]], modelView?: {twist: radians, center: [x, y]}}`.
    pub fn from_json(v: &Value) -> PdfOptions {
        let num = |k: &str| v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
        let paper_mm = match (num("width"), num("height")) {
            (Some(w), Some(h)) if w > 0.0 && h > 0.0 => Some((w, h)),
            _ => None,
        };
        PdfOptions {
            // `layers?` (default on), `offLayers?`, `links?: [{handle, url}]`, `text?: "text" |
            // "geometry"`.
            text_as_geometry: v.get("text").and_then(Value::as_str).is_some_and(|t| t.eq_ignore_ascii_case("geometry")),
            layers: v.get("layers").and_then(Value::as_bool).unwrap_or(true),
            include_off_layers: v.get("offLayers").and_then(Value::as_bool).unwrap_or(false),
            links: links_json(v.get("links")),
            plot_style_table: v.get("plotStyleTable").and_then(Value::as_str).map(|s| s.chars().take(260).collect()),
            paper: v.get("paper").and_then(Value::as_str).map(str::to_string),
            paper_mm,
            device_paper: v.get("devicePaper").and_then(Value::as_str).map(str::to_string),
            landscape: v.get("landscape").and_then(Value::as_bool),
            fit: v.get("fit").and_then(Value::as_bool),
            scale: num("scale").filter(|s| *s > 0.0),
            center: v.get("center").and_then(Value::as_bool),
            offset: offset(v.get("offset")),
            lineweights: v.get("lineweights").and_then(Value::as_bool),
            compress: v.get("compress").and_then(Value::as_bool).unwrap_or(true),
            title: v.get("title").and_then(Value::as_str).unwrap_or("").to_string(),
            window: window(v.get("window")),
            twist: num("twist").map(f64::to_radians),
            window_in_view: v.get("plotArea").and_then(Value::as_str).is_some_and(|area| area.eq_ignore_ascii_case("display")),
            plot_area: v.get("plotArea").and_then(Value::as_str).map(str::to_string),
            margins: margins(v.get("margins")),
            hyperlinks: v.get("hyperlinks").and_then(Value::as_bool).unwrap_or(true),
            portrait_media: v.get("portraitMedia").and_then(Value::as_bool).unwrap_or(false),
            plot_transparency: v.get("plotTransparency").and_then(Value::as_bool),
            extents: false,
            layout_area: v.get("layoutArea").and_then(LayoutArea::from_json),
            model_view: model_view(v.get("modelView")),
        }
    }
}

/// `{twist: radians, center: [x, y]}` → the live Model tab view, when all values are finite.
fn model_view(v: Option<&Value>) -> Option<(f64, Vec2)> {
    let v = v?;
    let twist = v.get("twist")?.as_f64()?;
    let c = v.get("center")?.as_array()?;
    let center = Vec2::new(c.first()?.as_f64()?, c.get(1)?.as_f64()?);
    (c.len() == 2 && twist.is_finite() && center.is_finite()).then_some((twist, center))
}

fn offset(v: Option<&Value>) -> Option<[f64; 2]> {
    let a = v?.as_array()?;
    if a.len() != 2 {
        return None;
    }
    let x = a.first()?.as_f64()?;
    let y = a.get(1)?.as_f64()?;
    valid_plot_offset([x, y]).then_some([x, y])
}

pub(crate) fn valid_plot_offset(offset: [f64; 2]) -> bool {
    offset.iter().all(|v| v.is_finite() && v.abs() <= paper::MAX_PLOT_OFFSET_MM)
}

/// Reject malformed offsets at the JSON plotting boundary, before a permissive option parser
/// could treat them as absent.
pub(crate) fn validate_plot_offset_json(v: &Value) -> Result<()> {
    if let Some(raw) = v.get("offset")
        && offset(Some(raw)).is_none()
    {
        return Err(IoError::Format(format!(
            "plot offset must contain exactly two finite values from -{} to {} mm",
            paper::MAX_PLOT_OFFSET_MM,
            paper::MAX_PLOT_OFFSET_MM
        )));
    }
    Ok(())
}

/// `[l, b, r, t]` margins in mm (finite, 0–1000), else `None`.
pub(crate) fn margins(v: Option<&Value>) -> Option<[f64; 4]> {
    let a: Vec<f64> = v?.as_array()?.iter().take(5).filter_map(Value::as_f64).collect();
    match a[..] {
        [l, b, r, t] if a.iter().all(|x| x.is_finite() && (0.0..=1000.0).contains(x)) => Some([l, b, r, t]),
        _ => None,
    }
}

/// A plot window from `[[x1, y1], [x2, y2]]`: finite corners and a positive size, else `None`.
fn window(v: Option<&Value>) -> Option<Bounds2> {
    let corner = |i: usize| {
        let c = v?.get(i)?;
        let p = Vec2::new(c.get(0)?.as_f64()?, c.get(1)?.as_f64()?);
        p.is_finite().then_some(p)
    };
    let (a, b) = (corner(0)?, corner(1)?);
    let w = Bounds2::new(a, b);
    (w.width() > 0.0 && w.height() > 0.0).then_some(w)
}

/// Plot with JSON options (the engine's `plot` hook).
pub fn plot(d: &Drawing, space: &Space, opts: &Value) -> Result<Vec<u8>> {
    plot_noted(d, space, opts).map(|(bytes, _)| bytes)
}

/// [`plot`], also returning what its pages left out because of a render limit or drew continuous
/// because of a dash limit (a [`crate::PlotLoss`]).
pub fn plot_noted(d: &Drawing, space: &Space, opts: &Value) -> Result<(Vec<u8>, PlotLoss)> {
    validate_plot_offset_json(opts)?;
    // `layouts: [name | "Model"] | "all"` plots those sheets into one file, one page each,
    // instead of `space`; "all" = Model if it has objects, then the layouts in tab order.
    let o = PdfOptions::from_json(opts);
    // `pages: [{window: [[x1,y1],[x2,y2]], paper?, landscape?, scale?}]` plots model space once
    // per window, one page each (a book of sheet frames), instead of `space`.
    if let Some(pages) = opts.get("pages") {
        let list = pages.as_array().ok_or_else(|| IoError::Format("`pages` must be a list of {window, paper?, landscape?}".into()))?;
        if list.len() > MAX_PAGES {
            return Err(IoError::Format(format!("at most {MAX_PAGES} sheets fit in one PDF")));
        }
        let items = list
            .iter()
            .map(|pg| {
                let w = window(pg.get("window")).ok_or_else(|| IoError::Format("each page needs a `window` with two corners".into()))?;
                let mut po = PdfOptions::from_json(&serde_json::json!({
                    "paper": pg.get("paper"), "width": pg.get("width"), "height": pg.get("height"),
                    "landscape": pg.get("landscape"), "scale": pg.get("scale"),
                    "plotStyleTable": opts.get("plotStyleTable"), "lineweights": opts.get("lineweights"),
                    "margins": opts.get("margins"), "text": opts.get("text"),
                }));
                po.window = Some(w);
                po.fit = Some(true);
                // Each page of a book is its frame centred on its paper, whatever Model's saved setup.
                po.center = Some(true);
                po.compress = o.compress;
                // Sheet frames are world-aligned: plot each in plan, so neither the live Model
                // view nor the saved tile turns the page (an explicit zero twist is no twist).
                po.model_view = Some((0.0, Vec2::ZERO));
                Ok((Space::Model, po))
            })
            .collect::<Result<Vec<_>>>()?;
        return pdf_items_noted(d, &items, &o);
    }
    match opts.get("layouts") {
        Some(Value::String(a)) if a.eq_ignore_ascii_case("all") => {
            let mut layouts: Vec<_> = d.layouts.iter().collect();
            layouts.sort_by_key(|l| l.tab_order);
            let model = (!d.model.is_empty()).then_some(Space::Model);
            let spaces: Vec<Space> = model.into_iter().chain(layouts.iter().map(|l| Space::Paper(l.name.clone()))).collect();
            pdf_items_noted(d, &sheet_items(&spaces, &o), &o)
        }
        Some(v) => {
            let names = v.as_array().ok_or_else(|| IoError::Format("`layouts` must be a list of layout names".into()))?;
            if names.len() > MAX_PAGES {
                return Err(IoError::Format(format!("at most {MAX_PAGES} sheets fit in one PDF")));
            }
            let spaces = names
                .iter()
                .map(|n| match n.as_str() {
                    Some(n) if n.eq_ignore_ascii_case("model") => Ok(Space::Model),
                    Some(n) => d.layout(n).map(|l| Space::Paper(l.name.clone())).ok_or_else(|| IoError::Format(format!("no layout `{n}`"))),
                    None => Err(IoError::Format("`layouts` must be a list of layout names".into())),
                })
                .collect::<Result<Vec<_>>>()?;
            pdf_items_noted(d, &sheet_items(&spaces, &o), &o)
        }
        None => pdf_noted(d, space, &o),
    }
}

/// `[{handle: "1A" | 26, url}]` → (handle, url) pairs; malformed entries are skipped.
fn links_json(v: Option<&Value>) -> Vec<(Handle, String)> {
    let Some(a) = v.and_then(Value::as_array) else { return Vec::new() };
    a.iter()
        .take(MAX_LINKS)
        .filter_map(|l| {
            let h = l.get("handle")?;
            let h = h.as_str().and_then(Handle::parse_hex).or_else(|| h.as_u64().map(Handle))?;
            let url = l.get("url")?.as_str()?.trim();
            (!url.is_empty()).then(|| (h, url.to_string()))
        })
        .collect()
}

/// The page setup a plot of `space` uses, with overrides applied.
pub fn page_for(d: &Drawing, space: &Space, o: &PdfOptions) -> Result<PageSetup> {
    let mut page = match space.layout() {
        Some(n) => d.layout(n).map(|l| l.page.clone()).ok_or_else(|| IoError::Format(format!("no layout `{n}`")))?,
        // Model space has no stored page setup: ISO A4 in a metric drawing, ANSI A otherwise.
        None => paper::model_page(d),
    };
    if let (true, Some(area)) = (space.is_paper(), o.layout_area) {
        area.store(&mut page);
    }
    if let Some(name) = &o.paper {
        let ps = paper::paper_size(name).ok_or_else(|| IoError::Format(format!("unknown paper size `{name}`")))?;
        page.paper = ps.name.into();
        page.width_mm = ps.width_mm;
        page.height_mm = ps.height_mm;
    }
    if let Some((w, h)) = o.paper_mm {
        // A size that comes with a standard paper's name of that size keeps the paper's name (and
        // with it the paper's units: inches on ANSI and ARCH sheets); a size alone is a User sheet.
        // A layout that was sent the device media's sizes without its name keeps that media name,
        // so its saved plot offset turns with the media (#5019); with no media name, its own
        // sheet name stays while the sizes are its own.
        let standard = o.paper.as_deref().and_then(paper::paper_size);
        let (short, long) = (w.min(h), w.max(h));
        let named = standard.is_some_and(|ps| (short - ps.width_mm).abs() <= 0.5 && (long - ps.height_mm).abs() <= 0.5);
        let same_sheet = (w, h) == (page.width_mm, page.height_mm);
        page.width_mm = w.min(MAX_SHEET_MM);
        page.height_mm = h.min(MAX_SHEET_MM);
        if !named {
            if space.is_paper()
                && let Some(name) = &o.device_paper
            {
                page.paper.clone_from(name);
            } else if !space.is_paper() || !same_sheet {
                page.paper = format!("User ({w:.2} x {h:.2} MM)");
            }
        }
    }
    if let Some(l) = o.landscape {
        page.landscape = l;
    }
    if let Some(t) = &o.plot_style_table {
        page.plot_style_table = t.clone();
    }
    // The plot device's margins bound a model-space plot (a layout's come with its page setup).
    if let (Space::Model, Some(m)) = (space, o.margins) {
        page.margins_mm = m;
    }
    // A model-space plot takes its units from the paper it was given; a layout keeps its page setup's.
    if matches!(space, Space::Model) {
        paper::apply_model_paper_units(&mut page);
    }
    page.width_mm = page.width_mm.clamp(1.0, MAX_SHEET_MM);
    page.height_mm = page.height_mm.clamp(1.0, MAX_SHEET_MM);
    Ok(page)
}

/// World → paper-unit mapping: `p' = (p - from) * s + to`.
#[derive(Clone, Copy)]
struct Map {
    from: Vec2,
    s: f64,
    to: Vec2,
    /// Points per paper unit.
    k: f64,
}

impl Map {
    fn pt(&self, p: Vec2) -> Vec2 {
        ((p - self.from) * self.s + self.to) * self.k
    }
}

/// Write a one-page vector PDF of a space.
pub fn pdf(d: &Drawing, space: &Space, o: &PdfOptions) -> Result<Vec<u8>> {
    pdf_sheets(d, std::slice::from_ref(space), o)
}

/// [`pdf`], also returning what it left out because of a render limit or drew continuous because
/// of a dash limit (a [`crate::PlotLoss`]).
pub fn pdf_noted(d: &Drawing, space: &Space, o: &PdfOptions) -> Result<(Vec<u8>, PlotLoss)> {
    pdf_items_noted(d, &sheet_items(std::slice::from_ref(space), o), o)
}

/// The name of a sheet: `Model` or the layout's.
fn sheet_name(space: &Space) -> String {
    space.tab_name().to_string()
}

/// Write a vector PDF with one page per space (at most [`MAX_PAGES`]), each labelled with its
/// layout name. The options apply to every sheet; layouts use their own page setups.
pub fn pdf_sheets(d: &Drawing, spaces: &[Space], o: &PdfOptions) -> Result<Vec<u8>> {
    pdf_items(d, &sheet_items(spaces, o), o)
}

/// The items [`pdf_sheets`] plots: each space with `o`, at most one past [`MAX_PAGES`].
fn sheet_items(spaces: &[Space], o: &PdfOptions) -> Vec<(Space, PdfOptions)> {
    // Links are file-wide (`pdf_items` reads them from `o`), so a sheet's own options carry none:
    // a copy of the list per sheet multiplied it by the sheet count.
    let sheet = PdfOptions { links: Vec::new(), ..o.clone() };
    spaces.iter().take(MAX_PAGES + 1).map(|s| (s.clone(), sheet.clone())).collect()
}

/// Write a vector PDF with one page per `(space, options)` item (at most [`MAX_PAGES`]): each
/// page plots with its own options (window, paper, orientation); `o` supplies the file-wide
/// ones (compression, title, layers, links).
pub fn pdf_items(d: &Drawing, items: &[(Space, PdfOptions)], o: &PdfOptions) -> Result<Vec<u8>> {
    pdf_items_noted(d, items, o).map(|(bytes, _)| bytes)
}

/// [`pdf_items`], also returning what its pages left out because of a render limit or drew
/// continuous because of a dash limit (a [`crate::PlotLoss`]).
pub fn pdf_items_noted(d: &Drawing, items: &[(Space, PdfOptions)], o: &PdfOptions) -> Result<(Vec<u8>, PlotLoss)> {
    if items.iter().any(|(_, io)| io.offset.is_some_and(|offset| !valid_plot_offset(offset))) {
        return Err(IoError::Format("plot offset must contain two finite values within ±100000 mm".into()));
    }
    if items.is_empty() {
        return Err(IoError::Format("there are no sheets to plot".into()));
    }
    if items.len() > MAX_PAGES {
        return Err(IoError::Format(format!("at most {MAX_PAGES} sheets fit in one PDF")));
    }
    match write_pdf(d, items, o, o.text_as_geometry) {
        // A font the PDF writer can't embed after all, or one that makes it fail internally:
        // plot the text as outlines instead. Outlines embed no font, so this runs at most once.
        Err(Failure::Write(e)) if !o.text_as_geometry && font_failure(&e) => write_pdf(d, items, o, true).map_err(Failure::into_io),
        r => r.map_err(Failure::into_io),
    }
}

/// Whether a writer failure may come from embedding a font: a font the writer refused, or a
/// panic inside the writer (caught by `guard`), which a malformed font can cause.
fn font_failure(e: &WriteError) -> bool {
    match e {
        WriteError::Serialization(e) => matches!(**e, kr::error::KrillaError::Font(..)),
        WriteError::BackendPanic(_) => true,
        _ => false,
    }
}

/// Why writing failed: our own error, or the PDF writer's.
enum Failure {
    Io(IoError),
    Write(WriteError),
}

impl From<IoError> for Failure {
    fn from(e: IoError) -> Self {
        Failure::Io(e)
    }
}

impl From<WriteError> for Failure {
    fn from(e: WriteError) -> Self {
        Failure::Write(e)
    }
}

impl Failure {
    fn into_io(self) -> IoError {
        match self {
            Failure::Io(e) => e,
            Failure::Write(e) => IoError::Format(format!("PDF export failed: {e}")),
        }
    }
}

/// Write the file, one sheet at a time: each sheet's display list is built, written as its page
/// and dropped before the next. Also what the pages left out or drew continuous (a [`crate::PlotLoss`]).
fn write_pdf(
    d: &Drawing,
    items: &[(Space, PdfOptions)],
    o: &PdfOptions,
    text_as_geometry: bool,
) -> std::result::Result<(Vec<u8>, PlotLoss), Failure> {
    write::guard(|| {
        // Layers that are off plot on PDF layers that start hidden: draw them from a copy with
        // them on.
        let with_off;
        let drawn = if o.layers && o.include_off_layers && d.layers.iter().any(|l| !l.on && !l.frozen) {
            let mut c = d.clone();
            for l in c.layers.iter_mut().filter(|l| !l.frozen) {
                l.on = true;
            }
            with_off = c;
            &with_off
        } else {
            d
        };
        let links = all_links(d, o);
        let title = if o.title.is_empty() { items.first().map(|(s, _)| sheet_name(s)).unwrap_or_default() } else { o.title.clone() };
        let metadata = Metadata {
            creator: "CADCraft".into(),
            producer: "CADCraft".into(),
            title: Some(title.chars().take(MAX_TEXT).collect()),
            ..Metadata::default()
        };
        let settings = kr::SerializeSettings {
            compress_content_streams: o.compress,
            xmp_metadata: false,
            enable_tagging: false,
            ..kr::SerializeSettings::default()
        };
        let mut writer = Writer::new(settings, metadata);
        let mut fonts = fonts::Fonts::new(!text_as_geometry);
        let mut groups = Groups::default();
        let mut images: ImageCache = std::collections::HashMap::new();
        // Link annotations of the whole file: each page keeps its own copy of the targets, so the
        // pages times the links must not multiply without a bound.
        let mut annotations_left = MAX_FILE_ANNOTATIONS;
        let mut loss = PlotLoss::default();
        for (s, po) in items {
            let mut page = sheet(drawn, s, po)?;
            // Why: a page with PDF layers off (`po.layers`) in a file that draws its off layers
            // still gives those layers a hidden group, as the first page that uses them would: the
            // marks then start hidden whatever page reaches the layer first, or are left out at the
            // layer cap, never written ungrouped (#4293). Other layers it uses keep the groups
            // earlier pages made.
            let off_only;
            let planned = if o.layers && o.include_off_layers && !po.layers {
                off_only = PdfOptions { layers: true, ..po.clone() };
                &off_only
            } else {
                po
            };
            let only_off = !std::ptr::eq(planned, po);
            let keep_off = |page: &mut SheetPage| {
                if only_off {
                    page.layers.retain(|l| d.layers.get(*l as usize).is_some_and(|layer| !layer.on));
                }
            };
            page.plan(drawn, planned, &fonts, &std::collections::HashSet::new());
            keep_off(&mut page);
            let doc = writer.document_mut();
            // Groups are added to the document, so they must exist before the page starts.
            groups.add(doc, d, &page.layers);
            // Why: when the layer cap is spent, a layer that starts hidden and gets no group is
            // skipped by `marks`; planning must know that so it does not spend the probe's font
            // budget on glyphs the writer will skip (#4293).
            let skipped_layers: std::collections::HashSet<u32> = if groups.ids.len() >= MAX_LAYERS {
                d.layers
                    .iter()
                    .enumerate()
                    .filter_map(|(i, l)| {
                        let id = u32::try_from(i).ok()?;
                        (!l.on && !groups.ids.contains_key(&id)).then_some(id)
                    })
                    .collect()
            } else {
                std::collections::HashSet::new()
            };
            if !skipped_layers.is_empty() {
                page.plan(drawn, planned, &fonts, &skipped_layers);
                keep_off(&mut page);
                // Planning may reveal new visible layers; give them groups before writing too.
                groups.add(doc, d, &page.layers);
            }
            // Link areas come from marks that actually emit inside the window: a culled mark
            // must not leave an invisible clickable rectangle (its 2 pt padding would otherwise
            // reach into the plot area). Once the budget is spent no link is built for later pages,
            // nor for a page `write_page` turns onto portrait media: it writes no annotations, so
            // they must not spend the file's budget.
            if annotations_left > 0 && !turned_page(page.media, o.portrait_media) {
                // A mark on a layer that starts hidden shows nothing at open, so it leaves no
                // clickable area either: the annotation sits outside optional content.
                let shown: Vec<bool> = page
                    .visible
                    .iter()
                    .enumerate()
                    .map(|(i, v)| *v && !page.list.prim_layers.get(i).is_some_and(|l| groups.hidden.contains(l)))
                    .collect();
                page.links = link_annotations(&page.list, &page.map, &page.clip_pt, page.clip_poly.as_deref(), &links, &shown);
                // Only targets `write_page` accepts count against the budget.
                page.links.retain(|(_, url)| uri(url).is_some());
                page.links.truncate(annotations_left);
                annotations_left -= page.links.len();
            }
            write_page(doc, &page, &groups, &mut fonts, &mut images, o.portrait_media)?;
            loss = loss.plus(PlotLoss::of(&page.list));
        }
        if items.len() == 1 && !groups.ids.is_empty() {
            writer.document_mut().set_optional_content_page_mode(true);
        }
        Ok((writer.finish()?, loss))
    })
}

/// The PDF layers (optional content groups) of a file: one per drawing layer used, shared by
/// all pages, at most [`MAX_LAYERS`].
#[derive(Default)]
struct Groups {
    ids: std::collections::HashMap<u32, OcgId>,
    /// Drawing layers that are off in the original drawing: their marks must start hidden, so
    /// they may not be written without a group when the layer cap is spent.
    hidden: std::collections::HashSet<u32>,
}

impl Groups {
    /// Add groups for the drawing layers in `layers` that don't have one yet, named after the
    /// layer and visible when the layer is on in `d`, the drawing as given (not the copy that
    /// turns layers that are off on to plot them).
    fn add(&mut self, doc: &mut kr::Document, d: &Drawing, layers: &[u32]) {
        let mut pending: Vec<u32> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for &l in layers {
            let Some(layer) = d.layers.get(l as usize) else { continue };
            if !layer.on {
                self.hidden.insert(l);
            }
            if !self.ids.contains_key(&l) && seen.insert(l) {
                pending.push(l);
            }
        }
        // Past the cap, register layers that start hidden first: dropping one would leave its
        // marks unmarked and so visible by default, breaking the hidden-at-open promise (#4293).
        if self.ids.len().saturating_add(pending.len()) > MAX_LAYERS {
            pending.sort_by_key(|&l| d.layers.get(l as usize).is_some_and(|layer| layer.on));
        }
        for l in pending {
            if self.ids.len() >= MAX_LAYERS {
                break;
            }
            let Some(layer) = d.layers.get(l as usize) else { continue };
            let name: String = layer.name.chars().take(MAX_LAYER_NAME).collect();
            let id = doc.add_optional_content_group(name, layer.on);
            self.ids.insert(l, id);
        }
    }
}

/// One plotted sheet, ready to be written as a page.
struct SheetPage {
    /// Page size in points.
    media: Vec2,
    /// The saved rotation is opposite the ordinary orientation for this sheet size.
    half_turn: bool,
    /// What it draws, the mapping to points and the plot area (points).
    list: cadcraft_render::DisplayList,
    map: Map,
    clip_pt: Bounds2,
    /// The rotated window polygon (points) when a window is plotted under a
    /// twist: the rectangle clip alone would keep what lies past the slanted
    /// edges, so the page clip intersects this polygon with the printable area.
    clip_poly: Option<Vec<Vec2>>,
    /// The plot area is a picked window: marks are cut to it, not only hidden by the page clip.
    windowed: bool,
    /// For each primitive, whether it can draw inside `clip_pt`: the rest is hidden by the page
    /// clip, and writing it would only grow the PDF (#4293).
    visible: Vec<bool>,
    /// The drawing layers (indices in the layer table) drawn on, in order of first use: the
    /// candidates for PDF layers.
    layers: Vec<u32>,
    /// Link annotations: rectangle in points and target.
    links: Vec<(Bounds2, String)>,
    /// Page label: the layout name.
    label: String,
}

/// `o` with the sheet's saved page setup filled in where the options don't say: a layout's
/// plot window, scale to fit or saved scale, and centring (#2493), and the saved Model page
/// setup (Apply to Model, or a file's Model layout) for model space. Explicit options win.
pub(crate) fn with_saved_setup(d: &Drawing, space: &Space, o: &PdfOptions) -> PdfOptions {
    let mut o = o.clone();
    let page = match space.layout() {
        Some(n) => d.layout(n).map(|l| &l.page),
        // The default Model page CADCraft writes for a drawing with no saved setup is no setup.
        None => d.model_page.as_ref().filter(|p| paper::model_page_saved(d, p)),
    };
    let Some(page) = page else { return o };
    // Layouts only: an area asked for with `layoutArea` is plotted as if the page setup stored it.
    let area_page;
    let page = if space.is_paper()
        && let Some(area) = o.layout_area
    {
        let mut p = page.clone();
        area.store(&mut p);
        // An area asked for is placed at a scale, also when none is given: the page setup's.
        if area != LayoutArea::Sheet && o.fit == Some(false) && o.scale.is_none() {
            o.scale = Some(Some(p.scale).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0));
        }
        area_page = p;
        &area_page
    } else {
        page
    };
    let saved = paper::saved_plot(page);
    // An explicit `fit: false` without a `scale` asks for the plain 1:1 sheet. Its Layout offset applies in `sheet` and PNG.
    // A paper-space layout is plotted over its own sheet, not a window; a Model window the
    // caller passed is kept, and a Model plot that omitted its area inherits the saved window.
    if o.fit == Some(false) && o.scale.is_none() {
        if space.is_paper() {
            o.window = None;
        } else if o.window.is_none() && o.plot_area.is_none() {
            o.window = saved.window;
        }
        return o;
    }
    if space.is_paper() {
        // A layout is plotted over its own sheet: only its page setup's window or `layout_area` applies, not a model window.
        o.window = saved.window;
        // An explicit scale beats a saved scale to fit (the scale is ignored while fitting).
        if o.fit.is_none() && o.scale.is_none() && saved.fit {
            o.fit = Some(true);
        }
        if o.scale.is_none() {
            o.scale = saved.scale;
        }
        // A layout's extents are placed on the printable area like model space (#3821): centred or
        // at the saved plot offset. A whole-sheet plot stays unplaced whatever the flags say.
        o.extents = saved.extents;
        if saved.window.is_some() || saved.extents {
            // An explicit offset without a `center` is placed there: it wins over the saved centring.
            if o.center.is_none() {
                o.center = Some(saved.center && o.offset.is_none());
            }
            // The saved plot offset is in millimetres, as the options' offset is.
            if o.offset.is_none() && o.center == Some(false) {
                o.offset = Some(page.plot_offset).filter(|v| valid_plot_offset(*v));
            }
        }
        return o;
    }
    // Model space: the saved Model page setup fills what the options don't say. Its
    // scale-to-fit / fixed scale decides the fit, since model space otherwise always fits.
    // The saved window is a default only: an explicit plot area (e.g. Extents) keeps its own
    // area instead of being clipped to the saved window.
    if o.window.is_none() && o.plot_area.is_none() {
        o.window = saved.window;
    }
    if o.fit.is_none() && o.scale.is_none() {
        o.fit = Some(page.scale_to_fit);
    }
    if o.scale.is_none() {
        o.scale = saved.scale;
    }
    // Model space always places its plot, so the saved centring and plot offset follow the same
    // rule as a layout's saved window or extents: an explicit offset without a `center` is
    // placed there, and the saved offset is in millimetres.
    if o.center.is_none() {
        o.center = Some(saved.center && o.offset.is_none());
    }
    if o.offset.is_none() && o.center == Some(false) {
        o.offset = Some(page.plot_offset).filter(|v| valid_plot_offset(*v));
    }
    o
}

/// The one twist (and its centre) a model-space plot turns by: that of the view its window was
/// picked in ([`PdfOptions::twist`]), else the live Model tab view [`PdfOptions::model_view`] when
/// the engine supplied one, else the drawing's saved `*Active` viewport tile.
pub(crate) fn plot_view_twist(d: &Drawing, o: &PdfOptions) -> Option<(f64, Vec2)> {
    match (o.window.and(o.twist), o.model_view) {
        (Some(twist), _) => Drawing::model_plot_twist(twist, Vec2::ZERO),
        (None, Some((twist, center))) => Drawing::model_plot_twist(twist, center),
        (None, None) => d.active_model_view_twist(),
    }
}

/// How a plot turned by `twist` turns its window on the sheet: with the drawing, except a window
/// already square to the turned view ([`PdfOptions::window_in_view`], or its own [`PdfOptions::twist`]).
pub(crate) fn window_turn(o: &PdfOptions, twist: Option<(f64, Vec2)>) -> Option<(f64, Vec2)> {
    twist.filter(|_| !o.window_in_view && o.twist.is_none())
}

/// The bounds of `b` turned by a plot's view twist about its centre (`b` itself without one).
pub(crate) fn turned_bounds(b: Bounds2, twist: Option<(f64, Vec2)>) -> Bounds2 {
    match twist {
        Some((t, c)) => Bounds2::from_points(b.corners().map(|p| c + (p - c).rotate(t))),
        None => b,
    }
}

/// Build a plot whose chord tolerance was chosen from the drawing's extents, for its text too.
/// Those count objects on layers that don't plot: with one far away, the sheet is fitted to much
/// less, drawn much larger, and small letters lose their shape. `needed` is the tolerance for the
/// bounds of what plots; when that is much finer, the plot is built once more with it for the text.
/// Curves keep the first one: with more points each, they could reach the point limit and objects
/// the first list had would be left out.
pub(crate) fn build_to_scale(
    d: &Drawing,
    space: &Space,
    mut opts: cadcraft_render::Options,
    needed: impl Fn(&Bounds2) -> f64,
) -> cadcraft_render::DisplayList {
    opts.thin_text = Some(opts.tolerance);
    let list = cadcraft_render::build_plot(d, space, &opts);
    let fine = needed(&list.bounds);
    if !(list.thinned && fine > 0.0 && opts.tolerance > 2.0 * fine) {
        return list;
    }
    // Two lists of a large drawing may not fit in memory.
    drop(list);
    opts.thin_text = Some(fine);
    cadcraft_render::build_plot(d, space, &opts)
}

/// Plot one space.
fn sheet(d: &Drawing, space: &Space, o: &PdfOptions) -> Result<SheetPage> {
    let saved = with_saved_setup(d, space, o);
    let o = &saved;
    let page = page_for(d, space, o)?;
    // The landscape flag accounts for the quarter-turn parity, but loses which of the two
    // opposite directions the file requested. Match the short and long sides independently of
    // dimension order, allowing small device-reported size differences but not a change of
    // paper or orientation.
    let half_turn = page.file_paper.is_some_and(|kept| paper::saved_half_turn_fits(&page, kept));
    let unit_mm = paper::page_unit_mm(d, &page);
    let sheet = Sheet::from_page(&page, unit_mm);
    let lineweights = o.lineweights.unwrap_or(page.lineweights);
    let plot_style_table = cadcraft_doc::plot_style_table(d, &page.plot_style_table).map(std::sync::Arc::new);
    let window = o.window.filter(|w| !w.is_empty());
    let windowed = window.is_some();
    let k = unit_mm * PT_PER_MM;
    let fit = o.fit.unwrap_or(matches!(space, Space::Model));
    // A model plot shows the saved view, twist included, as AutoCAD plots it.
    let twist = if matches!(space, Space::Model) { plot_view_twist(d, o) } else { None };
    let window_twist = window_turn(o, twist);
    let window_bounds = window.map(|w| turned_bounds(w, window_twist));
    // Why: a window plot shows only the window, so hatches are generated there instead of
    // over the whole space (a dense hatch fills gigabytes of PDF paths outside it, #4293).
    // The view is wider than the window by the furthest a stroke this plot can have reaches
    // into it, so thick hatch lines just outside the window are still generated for the clip.
    let max_lineweight_mm = if windowed { max_plotted_lineweight_mm(d, lineweights, plot_style_table.as_deref()) } else { 0.0 };
    let gen_view = window.map(|w| {
        // The builder's `view` is in drawing coordinates, before `view_twist` turns the list:
        // a window already in the turned view's coordinates (PLOT Display, or one picked with
        // its own twist) is turned back so hatch generation covers the right drawing area.
        let gen_window = if window_twist.is_none() { turned_bounds(w, twist.map(|(t, c)| (-t, c))) } else { w };
        // A twisted window is fitted by its turned bounds, so divide the stroke reach by the
        // scale the sheet actually uses for that turned window.
        let pt_per_unit = plot_scale(&window_bounds.unwrap_or(w), &sheet, fit, o.scale) * k;
        if !(pt_per_unit.is_finite() && pt_per_unit > 0.0) {
            return gen_window;
        }
        // PDF strokes keep their paper-point width independent of the plot mapping, and layout
        // pens are laid out at the same plot scale (`Options::plot_scale`, #3944): both reach
        // `max_lineweight_mm * PT_PER_MM / pt_per_unit` into the generation view.
        let reach = max_lineweight_mm * PT_PER_MM / pt_per_unit + STROKE_MARGIN_PT / pt_per_unit;
        gen_window.expand(reach)
    });
    let mut ropts = cadcraft_render::Options {
        transparency: o.plot_transparency.unwrap_or(page.plot_transparency),
        tolerance: 0.001,
        coarser_hatches: COARSER_HATCHES,
        min_dash: 0.0,
        text: true,
        linetypes: true,
        curves: false,
        fill: true,
        lineweights,
        view_height: 0.0,
        plot_style_table,
        plot_scale: 1.0,
        view: gen_view,
        on_screen: false,
        skip_viewport: None,
        cancel: None,
        clip_frames: false,
        view_twist: 0.0,
        view_center: Vec2::ZERO,
        thin_text: None,
    };
    if let Some((t, c)) = twist {
        ropts.view_twist = t;
        ropts.view_center = c;
    }
    // The scale is fitted to the turned bounds, so the estimate is too.
    let estimate_bounds = window_bounds.unwrap_or_else(|| turned_bounds(d.extents(space), twist));
    let est = plot_scale(&estimate_bounds, &sheet, fit, o.scale);
    let tolerance_at = |scale: f64| TOLERANCE_MM / unit_mm / scale.max(1e-300);
    let tol = tolerance_at(est);
    let tolerance = if tol.is_finite() && tol > 0.0 { tol } else { ropts.tolerance };
    // Relative point sizes follow the plotted window (else the extents).
    let view_height = window.map(|w| w.height()).unwrap_or(0.0);
    // Fitted to the extents, the scale is only known once the list is built: a layout's pens stay 1:1.
    let pen_scale = if fit && window.is_none() { 1.0 } else { est };
    let ropts = cadcraft_render::Options { tolerance, view_height, plot_scale: pen_scale, ..ropts };
    let scale_of = |plotted: &Bounds2| plot_scale(&window_bounds.unwrap_or(*plotted), &sheet, fit, o.scale);
    let list = build_to_scale(d, space, ropts, |plotted| tolerance_at(scale_of(plotted)));
    let b = window_bounds.unwrap_or(list.bounds);
    let s = scale_of(&list.bounds);
    // A layout plotted over a window is placed like model space: the window on the printable area.
    // So is a layout's extents (a saved "extents" plot area), centred or at the plot offset (#3821).
    let placed = fit || window.is_some() || o.extents || matches!(space, Space::Model);
    let map = if placed {
        let by = if window.is_some() || o.extents { &Space::Model } else { space };
        let (from, to) = placement(by, &b, fit, &sheet, o);
        Map { from, s, to, k }
    } else {
        Map { from: Vec2::ZERO, s, to: paper::layout_offset(&page, unit_mm), k }
    };
    // Plot style ends, joins and fill patterns at the plot scale (a layout's are already drawn).
    let mut list = list;
    cadcraft_render::pen::apply(&mut list, map.s * unit_mm);
    let media = sheet.size * k;
    let clip_pt = match window_bounds {
        // Clip to the placed window (#3087). A turned world window also gets a polygon clip below.
        Some(w) => {
            let c = paper::plot_area(&sheet.printable, Some((&w, map.from, map.s, map.to)));
            Bounds2::new(c.min * k, c.max * k)
        }
        None if placed => Bounds2::new(sheet.printable.min * k, sheet.printable.max * k),
        None => Bounds2::new(Vec2::ZERO, media),
    };
    // Under a twist the window on the sheet is a parallelogram: clip to it
    // (intersected with the printable area), as PNG blanks to it.
    let clip_poly = match (window_twist, window) {
        (Some((t, c)), Some(w)) => {
            let poly: Vec<Vec2> = w.corners().iter().map(|p| (c + (*p - c).rotate(t) - map.from) * map.s + map.to).collect();
            let clipped = clip_polygon_rect(poly, &sheet.printable);
            Some(if clipped.is_empty() { vec![sheet.printable.min * k; 3] } else { clipped.iter().map(|p| *p * k).collect() })
        }
        _ => None,
    };
    Ok(SheetPage {
        media,
        half_turn,
        list,
        map,
        clip_pt,
        clip_poly,
        windowed,
        visible: Vec::new(),
        layers: Vec::new(),
        links: Vec::new(),
        label: sheet_name(space),
    })
}

impl SheetPage {
    /// Decide which primitives write ink inside `clip_pt` (and the twisted window polygon, when
    /// there is one) and which drawing layers are used, using `fonts`' current embedding state
    /// (through a shallow clone probe: faces and fonts hold `Arc` buffers and the cache is
    /// bounded by `MAX_FONTS`) so text glyphs follow the exact path [`marks`] will write. The
    /// probe consumes font budget in the same order `marks` calls `fonts.font` for visible text
    /// primitives, so budget exhaustion gives the same fallback glyph by glyph. Layers in
    /// `skip_layers` will have no OCG group: `marks` skips them, so they are not visible and do
    /// not consume the probe's budget. Non-window plots keep every primitive as before.
    fn plan(&mut self, d: &Drawing, o: &PdfOptions, fonts: &fonts::Fonts, skip_layers: &std::collections::HashSet<u32>) {
        let texts = fonts::texts(&self.list);
        let mut probe = fonts.clone();
        let mut visible = Vec::with_capacity(self.list.prims.len());
        // The turned window polygon lies inside `clip_pt`: a mark that only reaches the
        // rectangle's corner shows nothing on the page.
        let poly = self.clip_poly.as_deref().and_then(clip::PolyClip::new);
        for (i, prim) in self.list.prims.iter().enumerate() {
            let skipped = self.list.prim_layers.get(i).is_some_and(|l| skip_layers.contains(l));
            let vis = if skipped {
                false
            } else if !self.windowed {
                true
            } else if let Kind::Image { index } = prim.kind {
                self.list.images.get(index as usize).is_some_and(|img| image_emits(img, &self.map, &self.clip_pt, poly.as_ref()))
            } else {
                let raw = self.list.points(prim);
                if raw.iter().any(|q| !q.is_finite()) {
                    false
                } else {
                    let text = u32::try_from(i).ok().and_then(|k| texts.get(&k).copied());
                    match text {
                        Some(t) if probe.would_embed(&t.glyph.face) => {
                            let vis = glyph_placement(t, &self.map, &self.clip_pt).is_some()
                                && (!triangle_faces(&clipped_tris(raw, &self.map, &self.clip_pt, true)).is_empty()
                                    || glyph_ink_meets_clip(t, &self.map, &self.clip_pt))
                                && poly.as_ref().is_none_or(|poly| glyph_ink_meets_poly(t, &self.map, poly));
                            if vis {
                                let _ = probe.font(&t.glyph.face);
                            }
                            vis
                        }
                        other => {
                            let vis = emits(prim, raw, &self.map, &self.clip_pt, true)
                                && poly.as_ref().is_none_or(|poly| emits_in_poly(prim, raw, &self.map, &self.clip_pt, poly));
                            if vis && let Some(t) = other {
                                let _ = probe.font(&t.glyph.face);
                            }
                            vis
                        }
                    }
                }
            };
            visible.push(vis);
        }
        self.visible = visible;
        let mut layers = Vec::new();
        if o.layers {
            let mut seen = std::collections::HashSet::new();
            for (i, l) in self.list.prim_layers.iter().enumerate() {
                if self.visible.get(i).copied().unwrap_or(true) && (*l as usize) < d.layers.len() && seen.insert(*l) {
                    layers.push(*l);
                }
            }
        }
        self.layers = layers;
    }
}

/// Source and destination origins for the shared model-space PDF/PNG placement behavior.
pub(crate) fn placement(space: &Space, bounds: &Bounds2, fit: bool, sheet: &Sheet, o: &PdfOptions) -> (Vec2, Vec2) {
    if matches!(space, Space::Model) {
        let from = if bounds.is_empty() {
            Vec2::ZERO
        } else if o.center.unwrap_or(true) {
            bounds.center()
        } else {
            bounds.min
        };
        let to = if o.center.unwrap_or(true) {
            sheet.printable.center()
        } else {
            let offset = o.offset.unwrap_or([0.0, 0.0]);
            sheet.printable.min + Vec2::new(offset[0] / sheet.unit_mm, offset[1] / sheet.unit_mm)
        };
        (from, to)
    } else if fit {
        (if bounds.is_empty() { Vec2::ZERO } else { bounds.center() }, sheet.printable.center())
    } else {
        (Vec2::ZERO, Vec2::ZERO)
    }
}

/// The hyperlinks to plot: the options' own, then (with [`PdfOptions::hyperlinks`]) those the
/// drawing file gave its entities as `PE_URL` extended data, at most [`MAX_LINKS`] in all.
fn all_links(d: &Drawing, o: &PdfOptions) -> Vec<(Handle, String)> {
    // A target past MAX_URL is refused at the annotation anyway; it is left out before it is copied.
    let mut out: Vec<(Handle, String)> = o.links.iter().filter(|(_, u)| u.len() <= MAX_URL).take(MAX_LINKS).cloned().collect();
    if !o.hyperlinks {
        return out;
    }
    let given: std::collections::HashSet<Handle> = out.iter().map(|(h, _)| *h).collect();
    let mut read: Vec<(Handle, String)> = std::iter::once(&d.model)
        .chain(d.layouts.iter().map(|l| &l.entities))
        .chain(d.blocks.values().map(|b| &b.entities))
        .flat_map(|s| s.iter())
        .filter(|e| !given.contains(&e.handle))
        .filter_map(|e| Some((e.handle, pe_url(&e.common.xdata)?)))
        .collect();
    read.sort_by_key(|(h, _)| *h);
    read.dedup_by_key(|(h, _)| *h);
    out.extend(read.into_iter().take(MAX_LINKS.saturating_sub(out.len())));
    out
}

/// The link target of `PE_URL` extended data: the first string (group 1000) after
/// `1001 PE_URL`, before the next application's data.
fn pe_url(xdata: &[cadcraft_doc::RawTag]) -> Option<String> {
    let start = xdata.iter().position(|t| t.code == 1001 && t.value.trim().eq_ignore_ascii_case("PE_URL"))?;
    let url = xdata.get(start + 1..)?.iter().take_while(|t| t.code != 1001).find(|t| t.code == 1000)?.value.trim();
    (!url.is_empty() && url.len() <= MAX_URL).then(|| url.to_string())
}

/// Link annotation rectangles: the area (in points) each linked entity covers on the sheet,
/// clipped to the plot area, from the marks that emit there (`visible`: not culled, and on a layer
/// that is shown at open); under a twisted window
/// also dropped when it lies outside the window's rotated polygon (`clip_poly`).
fn link_annotations(
    list: &cadcraft_render::DisplayList,
    map: &Map,
    clip_pt: &Bounds2,
    clip_poly: Option<&[Vec2]>,
    links: &[(Handle, String)],
    visible: &[bool],
) -> Vec<(Bounds2, String)> {
    if links.is_empty() {
        return Vec::new();
    }
    // Membership by handle, built once, so scanning primitives is O(primitives) rather than
    // O(primitives × links): otherwise the two counts multiply into excessive work (CWE-407).
    let linked: std::collections::HashSet<Handle> = links.iter().map(|(h, _)| *h).collect();
    let mut areas: std::collections::HashMap<Handle, Bounds2> = std::collections::HashMap::new();
    for (i, p) in list.prims.iter().enumerate() {
        if !visible.get(i).copied().unwrap_or(true) || matches!(p.kind, Kind::Infinite { .. }) || !linked.contains(&p.handle) {
            continue;
        }
        let b = areas.entry(p.handle).or_insert(Bounds2::EMPTY);
        for q in list.points(p) {
            let q = map.pt(*q);
            if q.is_finite() {
                b.add(q);
            }
        }
    }
    let mut out = Vec::new();
    for (h, url) in links {
        let Some(b) = areas.get(h).filter(|b| !b.is_empty()) else { continue };
        // A little slack so thin lines are easy to click.
        let b = b.expand(2.0);
        let r = Bounds2 { min: b.min.max(clip_pt.min), max: b.max.min(clip_pt.max) };
        // A twisted window's annotations are clipped by the page polygon, not
        // announced: skip areas with no intersection with it.
        let in_poly = clip_poly.is_none_or(|poly| rect_poly_intersect(&r, poly));
        if in_poly && r.min.x < r.max.x && r.min.y < r.max.y {
            out.push((r, url.clone()));
        }
    }
    out
}

/// Paper units per drawing unit for a plot.
pub(crate) fn plot_scale(b: &Bounds2, sheet: &Sheet, fit: bool, scale: Option<f64>) -> f64 {
    if let Some(s) = scale.filter(|s| s.is_finite() && *s > 0.0)
        && !fit
    {
        return s;
    }
    if !fit || b.is_empty() {
        return 1.0;
    }
    let pw = sheet.printable.width();
    let ph = sheet.printable.height();
    let s = (pw / b.width().max(1e-12)).min(ph / b.height().max(1e-12));
    if s.is_finite() && s > 0.0 { s } else { 1.0 }
}

/// Largest coordinate written (points); a primitive reaching further is clipped to the plot
/// area first. The PDF writer's geometry is `f32`.
const MAX_COORD: f64 = 1.0e7;

/// A point in points as the writer's `f32`, or `None` when it is not finite or out of range.
fn coord(p: Vec2) -> Option<(f32, f32)> {
    let ok = |v: f64| v.is_finite() && v.abs() <= MAX_COORD;
    (ok(p.x) && ok(p.y)).then_some((p.x as f32, p.y as f32))
}

/// Clip a polygon to an axis-aligned rectangle (Sutherland–Hodgman against
/// the four half-planes), preserving vertex order.
fn clip_polygon_rect(poly: Vec<Vec2>, rect: &Bounds2) -> Vec<Vec2> {
    // Counter-clockwise edges; the interior is left of each edge.
    let cross = |u: Vec2, v: Vec2| u.x * v.y - u.y * v.x;
    let mut out = poly;
    let edges: [(Vec2, Vec2); 4] = [
        (rect.min, Vec2::new(rect.max.x, rect.min.y)),
        (Vec2::new(rect.max.x, rect.min.y), rect.max),
        (rect.max, Vec2::new(rect.min.x, rect.max.y)),
        (Vec2::new(rect.min.x, rect.max.y), rect.min),
    ];
    for (a, b) in edges {
        let edge = b - a;
        let inside = |p: Vec2| cross(edge, p - a) >= 0.0;
        let mut input = std::mem::take(&mut out);
        let Some(&last) = input.last() else {
            break;
        };
        let mut prev = last;
        let mut prev_in = inside(prev);
        for cur in input.drain(..) {
            let cur_in = inside(cur);
            if cur_in != prev_in {
                let denom = cross(edge, cur - prev);
                let t = if denom != 0.0 { -cross(edge, prev - a) / denom } else { 0.0 };
                out.push(prev + (cur - prev) * t);
            }
            if cur_in {
                out.push(cur);
            }
            prev = cur;
            prev_in = cur_in;
        }
    }
    out
}

/// Whether an axis-aligned rectangle and a polygon overlap: a polygon vertex
/// in the rect, a rect corner in the polygon, or any edges crossing.
fn rect_poly_intersect(r: &Bounds2, poly: &[Vec2]) -> bool {
    if poly.iter().any(|p| r.min.x <= p.x && p.x <= r.max.x && r.min.y <= p.y && p.y <= r.max.y) {
        return true;
    }
    let corners = [r.min, Vec2::new(r.max.x, r.min.y), r.max, Vec2::new(r.min.x, r.max.y)];
    if corners.iter().any(|c| cadcraft_geom::point_in_polygon(poly, *c)) {
        return true;
    }
    let orient = |a: Vec2, b: Vec2, c: Vec2| (b - a).x * (c - a).y - (b - a).y * (c - a).x;
    let crosses = |a: Vec2, b: Vec2, c: Vec2, d: Vec2| {
        let d1 = orient(c, d, a);
        let d2 = orient(c, d, b);
        let d3 = orient(a, b, c);
        let d4 = orient(a, b, d);
        ((d1 > 0.0) != (d2 > 0.0)) && ((d3 > 0.0) != (d4 > 0.0))
    };
    poly.iter().enumerate().any(|(i, p)| {
        let q = poly[(i + 1) % poly.len()];
        corners.iter().enumerate().any(|(j, c)| crosses(*p, q, *c, corners[(j + 1) % 4]))
    })
}

/// A closed polygon path through points (points), if it has at least three.
fn polygon_path(points: &[Vec2]) -> Option<Path> {
    if points.len() < 3 {
        return None;
    }
    let mut pb = PathBuilder::new();
    for (i, p) in points.iter().enumerate() {
        let (x, y) = coord(*p)?;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    pb.finish()
}

/// A rectangle path between two corners (points), if it has an area.
fn rect_path(min: Vec2, max: Vec2) -> Option<Path> {
    let (x0, y0) = coord(min)?;
    let (x1, y1) = coord(max)?;
    let mut pb = PathBuilder::new();
    pb.push_rect(Rect::from_ltrb(x0, y0, x1, y1)?);
    pb.finish()
}

/// Diameter (points) of the dot a zero-length hairline plots: a hairline has no width of its
/// own, and this is about the thinnest mark that still prints.
const HAIRLINE_DOT_PT: f32 = 0.25;

/// A circle path (points) around `(x, y)`: four cubic arcs.
fn circle_path(x: f32, y: f32, r: f32) -> Option<Path> {
    // Control-point distance of a quarter-circle cubic, as a fraction of the radius.
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.cubic_to(x + r, y + k, x + k, y + r, x, y + r);
    pb.cubic_to(x - k, y + r, x - r, y + k, x - r, y);
    pb.cubic_to(x - r, y - k, x - k, y - r, x, y - r);
    pb.cubic_to(x + k, y - r, x + r, y - k, x + r, y);
    pb.close();
    pb.finish()
}

/// Whether a sheet of `media` size (points) goes on a turned page: a landscape sheet on
/// `portrait_media`. The page is written in `f32`, so the sides compare as the writer sees them.
fn turned_page(media: Vec2, portrait_media: bool) -> bool {
    portrait_media && media.x as f32 > media.y as f32
}

/// Write one sheet as a page: its size, label, link annotations and marks. With
/// `portrait_media`, a landscape sheet goes on a page of the paper's portrait size, turned a
/// quarter turn counterclockwise (the sheet's bottom edge up the page's right edge), for
/// printers that feed portrait sheets; a turned page has no link annotations.
fn write_page(
    doc: &mut kr::Document,
    p: &SheetPage,
    groups: &Groups,
    fonts: &mut fonts::Fonts,
    images: &mut ImageCache,
    portrait_media: bool,
) -> std::result::Result<(), Failure> {
    // A twisted window clips further to its rotated polygon (as PNG blanks to it).
    // Build it before starting the page or pushing any clip: a polygon that cannot
    // be built is an error, not a silent fallback to the rectangle alone, and no
    // early return may leave an empty page or an unbalanced surface clip stack.
    let poly = match p.clip_poly.as_deref() {
        Some(points) => Some(polygon_path(points).ok_or_else(|| IoError::Format("the window clip polygon cannot be built".into()))?),
        None => None,
    };
    let (w, h) = (p.media.x as f32, p.media.y as f32);
    let turned = turned_page(p.media, portrait_media);
    let (pw, ph) = if turned { (h, w) } else { (w, h) };
    let label = PageLabel::new(None, Some(p.label.chars().take(MAX_TEXT).collect()), None);
    let settings = PageSettings::from_wh(pw, ph).ok_or_else(|| IoError::Format("the sheet has no area".into()))?.with_page_label(label);
    let mut page = doc.start_page_with(settings);
    for (r, url) in p.links.iter().filter(|_| !turned) {
        let Some(uri) = uri(url) else { continue };
        // Annotation rectangles are given top-down, like the writer's page surface.
        let (left, top, right, bottom) = if p.half_turn {
            (w - r.max.x as f32, r.min.y as f32, w - r.min.x as f32, r.max.y as f32)
        } else {
            (r.min.x as f32, h - r.max.y as f32, r.max.x as f32, h - r.min.y as f32)
        };
        let Some(rect) = Rect::from_ltrb(left, top, right, bottom) else { continue };
        let link = LinkAnnotation::new(rect, Target::Action(LinkAction::new(uri).into()));
        page.add_annotation(Annotation::new_link(link, None));
    }
    let mut surface = page.surface();
    // The surface's y axis points down; flip it so we draw in PDF points (y up). Turned: the
    // sheet's (x, y) lands at (h - y, x) on the page, y up.
    // The saved half-turn moves both the marks and their clip around the sheet's centre,
    // without changing the media box. On portrait printer media combine it with the quarter turn.
    let to_page = match (turned, p.half_turn) {
        (false, false) => Transform::from_row(1.0, 0.0, 0.0, -1.0, 0.0, h),
        (false, true) => Transform::from_row(-1.0, 0.0, 0.0, 1.0, w, 0.0),
        (true, false) => Transform::from_row(0.0, -1.0, -1.0, 0.0, h, w),
        (true, true) => Transform::from_row(0.0, 1.0, 1.0, 0.0, 0.0, 0.0),
    };
    surface.push_transform(&to_page);
    // Clip to the plot area.
    let mut drawn = Ok(());
    if let Some(clip) = rect_path(p.clip_pt.min, p.clip_pt.max) {
        surface.push_clip_path(&clip, &FillRule::NonZero);
        if let Some(poly) = poly.as_ref() {
            surface.push_clip_path(poly, &FillRule::NonZero);
            drawn = marks(&mut surface, p, groups, fonts, images);
            surface.pop();
        } else {
            drawn = marks(&mut surface, p, groups, fonts, images);
        }
        surface.pop();
    }
    surface.pop();
    surface.finish();
    page.finish();
    drawn
}

/// What consecutive strokes share to be painted as one path: colour, width (points) and
/// transparency (percent).
#[derive(Clone, Copy, PartialEq)]
struct StrokeStyle {
    rgb: Rgb,
    width: f32,
    transparency: u8,
}

/// Encode a raster as PNG so the PDF preserves exact `(width, height)` in `IHDR` (avoiding
/// `KrillaImage::from_rgba8`'s dimension-blind pixel hash) and omits `/SMask` for opaque images.
pub(crate) fn encode_png(r: &cadcraft_doc::Raster, tone: cadcraft_render::Tone) -> Option<Vec<u8>> {
    use craft_image_codecs::{ChannelLayout, EncodeOptions, Image as CodecImage, PngRows};
    let (w, h) = (r.width(), r.height());
    let stride = usize::try_from(w).ok()?.checked_mul(4).filter(|n| *n > 0)?;
    let expected = stride.checked_mul(usize::try_from(h).ok()?)?;
    if h == 0 || r.rgba().len() != expected {
        return None;
    }
    let opaque = r.opaque();
    let layout = if opaque { ChannelLayout::Rgb } else { ChannelLayout::Rgba };
    let mut rows = r.rgba().chunks_exact(stride);
    let table = tone.table();
    let make_row = |rgba_row: &[u8]| -> Option<CodecImage> {
        let channels = if opaque { 3 } else { 4 };
        let mut bytes = Vec::with_capacity(usize::try_from(w).ok()?.checked_mul(channels)?);
        for px in rgba_row.as_chunks::<4>().0 {
            let mut px = *px;
            if let Some(t) = &table {
                for v in &mut px[..3] {
                    *v = t[usize::from(*v)];
                }
            }
            bytes.extend_from_slice(&px[..channels]);
        }
        CodecImage::from_u8(w, 1, layout, bytes).ok()
    };
    let first = make_row(rows.next()?)?;
    let mut out = Vec::new();
    let mut encoder = PngRows::new(&mut out, &first, h, &EncodeOptions::default()).ok()?;
    encoder.push(&first).ok()?;
    for row in rows {
        encoder.push(&make_row(row)?).ok()?;
    }
    encoder.finish().ok()?;
    Some(out)
}

/// The images written so far, by their pixels, size and tone: one picture placed twice is stored
/// once, unless its brightness or contrast differ.
type ImageCache = std::collections::HashMap<(usize, u32, u32, cadcraft_render::Tone), KrillaImage>;

fn krilla_image(r: &std::sync::Arc<cadcraft_doc::Raster>, tone: cadcraft_render::Tone, cache: &mut ImageCache) -> KrillaImage {
    let key = (std::sync::Arc::as_ptr(r) as usize, r.width(), r.height(), tone);
    if let Some(existing) = cache.get(&key) {
        return existing.clone();
    }
    let img = if let Some(png) = encode_png(r, tone)
        && let Ok(kimg) = KrillaImage::from_png(png.into(), true)
    {
        kimg
    } else {
        let mut rgba = r.rgba().to_vec();
        tone.apply(&mut rgba);
        KrillaImage::from_rgba8(rgba, r.width(), r.height())
    };
    cache.insert(key, img.clone());
    img
}

/// Draw a raster image onto the Y-up PDF surface, respecting its world-to-page transform,
/// clip outlines and fade/transparency.
fn draw_raster_image(s: &mut Surface<'_>, p: &SheetPage, img: &cadcraft_render::DImage, t: u8, cache: &mut ImageCache) {
    let (w, h) = (img.raster.width(), img.raster.height());
    if w == 0 || h == 0 {
        return;
    }
    let Some(size) = Size::from_wh(w as f32, h as f32) else { return };
    let scale = p.map.s * p.map.k;
    let Some((ox, oy)) = coord(p.map.pt(img.origin)) else { return };
    let Some((rx, ry)) = coord(img.right * scale) else { return };
    let Some((dx, dy)) = coord(img.down * scale) else { return };
    let det = rx * dy - ry * dx;
    if !det.is_finite() || det == 0.0 {
        return;
    }
    let mut clip_paths = Vec::with_capacity(img.clips.len());
    for outline in &img.clips {
        let mut pb = PathBuilder::new();
        let mut count = 0usize;
        for &q in outline {
            let Some((x, y)) = coord(p.map.pt(q)) else { return };
            if count == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
            count += 1;
        }
        if count < 3 {
            return;
        }
        pb.close();
        let Some(path) = pb.finish() else { return };
        clip_paths.push(path);
    }
    let k_img = krilla_image(&img.raster, img.tone, cache);
    let clips_pushed = clip_paths.len();
    for path in &clip_paths {
        s.push_clip_path(path, &FillRule::EvenOdd);
    }
    s.push_transform(&Transform::from_row(rx, ry, dx, dy, ox, oy));
    let op = opacity(t).get() * (1.0 - f32::from(img.fade.min(100)) / 100.0);
    let pushed_opacity = if op < 1.0 {
        s.push_opacity(NormalizedF32::new(op.max(0.0)).unwrap_or(NormalizedF32::ONE));
        true
    } else {
        false
    };
    s.draw_image(k_img, size);
    if pushed_opacity {
        s.pop();
    }
    s.pop();
    for _ in 0..clips_pushed {
        s.pop();
    }
}

/// Opacity of a transparency in percent.
fn opacity(t: u8) -> NormalizedF32 {
    NormalizedF32::new(f32::from(100 - t.min(cadcraft_render::MAX_TRANSPARENCY)) / 100.0).unwrap_or(NormalizedF32::ONE)
}

fn paint(c: Rgb) -> kr::paint::Paint {
    kr::color::rgb::Color::new(c.0, c.1, c.2).into()
}

fn fill_path(s: &mut Surface<'_>, path: &Path, rgb: Rgb, t: u8) {
    s.set_stroke(None);
    s.set_fill(Some(Fill { paint: paint(rgb), opacity: opacity(t), rule: FillRule::NonZero }));
    s.draw_path(path);
}

/// Paint the strokes collected so far as one path.
fn flush(s: &mut Surface<'_>, batch: &mut Option<(StrokeStyle, PathBuilder)>) {
    let Some((style, pb)) = batch.take() else { return };
    let Some(path) = pb.finish() else { return };
    s.set_fill(None);
    s.set_stroke(Some(Stroke {
        paint: paint(style.rgb),
        width: style.width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        opacity: opacity(style.transparency),
        ..Stroke::default()
    }));
    s.draw_path(&path);
}

/// The PDF layer of the following marks changed from `from` to `to` (`None`: no layer): end
/// the old one's marked content and start the new one's.
fn layer_changed(s: &mut Surface<'_>, from: Option<OcgId>, to: Option<OcgId>) -> std::result::Result<(), Failure> {
    if from.is_some() {
        s.end_optional_content().map_err(krilla_failure)?;
    }
    if let Some(id) = to {
        s.start_optional_content(id).map_err(krilla_failure)?;
    }
    Ok(())
}

fn krilla_failure(e: KrillaError) -> Failure {
    Failure::Io(IoError::Format(format!("PDF export failed: {e}")))
}

/// The widest lineweight (mm) anything in `d` or `table` can plot with, bounded by the
/// lineweight representation ([`MAX_PEN_LINEWEIGHT_MM`]). Entities, attributes, layers, the lineweights
/// layout viewports set for layers, styles and `LWDEFAULT` are all scanned, so the view margin follows the drawing's own lineweights rather
/// than one fixed width; pen-style fills use this full width even though PDF strokes are clamped
/// separately by [`stroke_width_pt`] at [`MAX_STROKE_PT`].
fn max_plotted_lineweight_mm(d: &Drawing, lineweights: bool, table: Option<&cadcraft_doc::PlotStyleTable>) -> f64 {
    if !lineweights {
        return 0.0;
    }
    let default = match d.header.i64("LWDEFAULT", 25) {
        v @ 0..=211 => v as f64 / 100.0,
        _ => 0.25,
    };
    let mut max = default;
    for l in d.layers.iter() {
        if let cadcraft_doc::Lineweight::Mm100(v) = l.lineweight {
            max = max.max(f64::from(v) / 100.0);
        }
    }
    // A layout viewport can give a layer a lineweight of its own, wider than the layer's.
    if let Some(w) = cadcraft_doc::vp_layers::widest_lineweight_override(d) {
        max = max.max(f64::from(w) / 100.0);
    }
    if let Some(t) = table {
        for s in &t.styles {
            if let Some(w) = s.lineweight {
                max = max.max(f64::from(w) / 100.0);
            }
        }
    }
    let scan = |store: &cadcraft_doc::EntityStore, max: &mut f64| {
        for e in store.iter() {
            if let cadcraft_doc::Lineweight::Mm100(v) = e.common.lineweight {
                *max = max.max(f64::from(v) / 100.0);
            }
            // An attribute can have a lineweight of its own.
            if let cadcraft_doc::EntityKind::Insert(ins) = &e.kind {
                for a in &ins.attribs {
                    if let Some(cadcraft_doc::Lineweight::Mm100(v)) = a.props.lineweight {
                        *max = max.max(f64::from(v) / 100.0);
                    }
                }
            }
        }
    };
    scan(&d.model, &mut max);
    for l in d.layouts.iter() {
        scan(&l.entities, &mut max);
    }
    for b in d.blocks.values() {
        scan(&b.entities, &mut max);
    }
    max.min(MAX_PEN_LINEWEIGHT_MM)
}

/// Stroke width of a primitive in points, clamped to what the writer accepts.
fn stroke_width_pt(prim: &DPrim) -> f64 {
    let w = f64::from(prim.lw) * PT_PER_MM;
    if w.is_finite() && w > 0.0 { w.min(MAX_STROKE_PT) } else { 0.0 }
}

/// How far a stroke `w` points wide can draw beyond its centre line, with a point of margin
/// for joins: the area a polyline is clipped to and culled against.
fn stroke_reach(clip: &Bounds2, w: f64) -> Bounds2 {
    clip.expand(w + STROKE_MARGIN_PT)
}

/// The page-space runs a polyline primitive writes, clipped to `clip_pt` widened by its stroke:
/// empty when nothing of it draws inside the plot area.
fn polyline_runs(prim: &DPrim, raw: &[Vec2], map: &Map, clip_pt: &Bounds2, windowed: bool, w: f64) -> Vec<Vec<Vec2>> {
    let reach = stroke_reach(clip_pt, w);
    let Some(pts) = polyline_points(prim, raw, map, &reach) else { return Vec::new() };
    if pts.len() < 2 {
        return Vec::new();
    }
    let inside = pts.iter().all(|q| coord(*q).is_some() && (!windowed || reach.contains(*q)));
    if inside { vec![pts] } else { clip::clip_polyline(&pts, &reach) }
}

/// Distance from `p` to the axis-aligned rectangle `r` (0 when inside).
fn point_rect_distance(p: Vec2, r: &Bounds2) -> f64 {
    let dx = (r.min.x - p.x).max(0.0).max(p.x - r.max.x);
    let dy = (r.min.y - p.y).max(0.0).max(p.y - r.max.y);
    (dx * dx + dy * dy).sqrt()
}

/// Distance from `p` to the segment `a`-`b`.
fn point_segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = b - a;
    let len2 = ab.x * ab.x + ab.y * ab.y;
    if !len2.is_finite() || len2 <= 1e-24 {
        return p.dist(a);
    }
    let t = (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / len2).clamp(0.0, 1.0);
    p.dist(a + ab * t)
}

/// Whether a round-capped and round-joined stroke of half-width `radius` on `a`-`b` meets `r`.
fn segment_meets_rect(a: Vec2, b: Vec2, r: &Bounds2, radius: f64) -> bool {
    if clip::clip_segment(a, b, r).is_some() {
        return true;
    }
    if radius <= 0.0 {
        return false;
    }
    // For a segment and a convex rectangle, the closest pair is either a segment end to the
    // rectangle or a rectangle corner to the segment.
    point_rect_distance(a, r) <= radius
        || point_rect_distance(b, r) <= radius
        || r.corners().iter().any(|&c| point_segment_distance(c, a, b) <= radius)
}

/// Whether a run from [`polyline_runs`] puts stroke ink inside `clip_pt`: its round-capped and
/// round-joined stroke of `w` points overlaps the plot area, or its zero-length dot does. A run
/// only inside the wider clipping reach does not count (#4293).
fn run_emits(run: &[Vec2], clip: &Bounds2, w: f64) -> bool {
    if run.is_empty() || run.iter().any(|q| coord(*q).is_none()) {
        return false;
    }
    let first = run[0];
    if run.iter().all(|q| q.dist(first) <= 1e-12) {
        let d = if w > 0.0 { w } else { f64::from(HAIRLINE_DOT_PT) };
        return point_rect_distance(first, clip) <= d / 2.0;
    }
    // A zero-width stroke is a hairline whose device width is viewer-dependent; keep the
    // conservative margin so an edge just beside the plot area is not culled.
    let radius = if w > 0.0 { w / 2.0 } else { STROKE_MARGIN_PT };
    run.windows(2).any(|seg| match (seg.first(), seg.get(1)) {
        (Some(a), Some(b)) => segment_meets_rect(*a, *b, clip, radius),
        _ => false,
    })
}

/// Triangles of a filled primitive mapped to page points and clipped to `clip_pt`.
fn clipped_tris(raw: &[Vec2], map: &Map, clip_pt: &Bounds2, windowed: bool) -> Vec<Vec2> {
    let mapped: Vec<Vec2> = raw.iter().map(|q| map.pt(*q)).collect();
    let inside = mapped.iter().all(|q| coord(*q).is_some() && (!windowed || clip_pt.contains(*q)));
    if inside { mapped } else { clip::clip_triangles(&mapped, clip_pt) }
}

/// The drawable, non-zero-area triangle corners of a clipped fill.
fn triangle_faces(tris: &[Vec2]) -> Vec<[outline::Pt; 3]> {
    tris.as_chunks::<3>()
        .0
        .iter()
        .filter_map(|[a, b, c]| {
            let area = (*b - *a).cross(*c - *a);
            if !area.is_finite() || area.abs() <= 1e-12 {
                return None;
            }
            Some([coord(*a)?, coord(*b)?, coord(*c)?])
        })
        .collect()
}

/// The area of a closed polygon (points squared), 0 when it has fewer than three vertices.
fn polygon_area(poly: &[Vec2]) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut twice = 0.0;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        twice += a.x * b.y - b.x * a.y;
    }
    twice * 0.5
}

/// Total area of a triangle list (three points per triangle).
fn triangle_area(tris: &[Vec2]) -> f64 {
    tris.as_chunks::<3>().0.iter().map(|[a, b, c]| (*b - *a).cross(*c - *a).abs() * 0.5).sum()
}

/// Whether `img`'s placed raster actually shows any area inside `clip_pt` (points), with the
/// same range, transform and clip validity checks [`draw_raster_image`] applies. The rotated
/// image quad is intersected with the plot window, with `poly` (the twisted window polygon)
/// when there is one, and with every even-odd clip outline (all of them apply), not just the
/// quad's axis-aligned bounding box.
fn image_emits(img: &cadcraft_render::DImage, map: &Map, clip_pt: &Bounds2, poly: Option<&clip::PolyClip>) -> bool {
    let (w, h) = (f64::from(img.raster.width()), f64::from(img.raster.height()));
    if w == 0.0 || h == 0.0 {
        return false;
    }
    let scale = map.s * map.k;
    let (Some((ox, oy)), Some((rx, ry)), Some((dx, dy))) = (coord(map.pt(img.origin)), coord(img.right * scale), coord(img.down * scale)) else {
        return false;
    };
    let det = rx * dy - ry * dx;
    if !det.is_finite() || det == 0.0 {
        return false;
    }
    let origin = Vec2::new(f64::from(ox), f64::from(oy));
    let right = Vec2::new(f64::from(rx), f64::from(ry));
    let down = Vec2::new(f64::from(dx), f64::from(dy));
    let corners = [origin, origin + right * w, origin + right * w + down * h, origin + down * h];
    if !corners.iter().all(|q| q.is_finite()) {
        return false;
    }
    // The image quad and the plot window are convex: clipping them gives a convex polygon.
    let visible = clip::clip_polygon(&corners, clip_pt);
    if polygon_area(&visible).abs() <= 1e-12 {
        return false;
    }
    let mut tris = Vec::with_capacity(visible.len().saturating_sub(2) * 3);
    let first = visible[0];
    for pair in visible[1..].windows(2) {
        tris.extend([first, pair[0], pair[1]]);
    }
    if let Some(poly) = poly {
        // A hostile polygon whose triangulation stopped short cannot prove the image gone.
        if !poly.may_leave_out(&tris) {
            tris = poly.clip_triangles(&tris);
            if triangle_area(&tris) <= 1e-12 {
                return false;
            }
        }
    }
    for outline in &img.clips {
        if outline.len() < 3 {
            return false;
        }
        let mut pts = Vec::with_capacity(outline.len());
        for &q in outline {
            let Some((x, y)) = coord(map.pt(q)) else { return false };
            pts.push(Vec2::new(f64::from(x), f64::from(y)));
        }
        let Some(region) = clip::PolyClip::new(&pts) else { return false };
        // A hostile outline whose triangulation stopped short cannot prove the image gone.
        if region.may_leave_out(&tris) {
            return true;
        }
        tris = region.clip_triangles(&tris);
        if triangle_area(&tris) <= 1e-12 {
            return false;
        }
    }
    true
}

/// Whether a point primitive paints its marker where it meets `clip_pt`.
fn point_draws(raw: &[Vec2], map: &Map, clip_pt: &Bounds2, w: f64) -> bool {
    let Some(q) = raw.first() else { return false };
    let half = w.max(0.5) / 2.0;
    let c = map.pt(*q);
    clip_pt.expand(half).contains(c) && rect_path(c - Vec2::new(half, half), c + Vec2::new(half, half)).is_some()
}

/// Whether `prim` writes any ink inside `clip_pt` after clipping. Decided from the clipped
/// geometry the writer draws, not from a bounding-box guess, so a primitive whose box overlaps
/// a window corner while lying outside it opens no empty PDF layer (#4293).
fn emits(prim: &DPrim, raw: &[Vec2], map: &Map, clip_pt: &Bounds2, windowed: bool) -> bool {
    if raw.iter().any(|q| !q.is_finite()) {
        return false;
    }
    match prim.kind {
        Kind::Infinite { .. } | Kind::Polyline => {
            let w = stroke_width_pt(prim);
            polyline_runs(prim, raw, map, clip_pt, windowed, w).iter().any(|run| run_emits(run, clip_pt, w))
        }
        Kind::Point => point_draws(raw, map, clip_pt, stroke_width_pt(prim)),
        Kind::Tris | Kind::Mask => !triangle_faces(&clipped_tris(raw, map, clip_pt, windowed)).is_empty(),
        // Placed from its own origin and axes, not from `raw`.
        Kind::Image { .. } => true,
    }
}

/// Whether `prim` can paint inside the twisted window polygon `poly` (page points), given that
/// [`emits`] already found it inside the plot rectangle `clip_pt` that bounds the polygon: a mark
/// that only reaches the rectangle's corner writes no ink (#4320). Strokes keep their reach, so a
/// stroke whose half-width meets the polygon is kept.
fn emits_in_poly(prim: &DPrim, raw: &[Vec2], map: &Map, clip_pt: &Bounds2, poly: &clip::PolyClip) -> bool {
    match prim.kind {
        Kind::Infinite { .. } | Kind::Polyline => {
            let w = stroke_width_pt(prim);
            let Some(pts) = polyline_points(prim, raw, map, &poly.bounds().expand(w + STROKE_MARGIN_PT)) else { return false };
            if pts.len() < 2 {
                return false;
            }
            if pts.iter().any(|q| poly.contains(*q)) {
                return true;
            }
            let radius = if w > 0.0 { w / 2.0 } else { STROKE_MARGIN_PT };
            pts.windows(2).any(|seg| segment_near_polygon(seg[0], seg[1], poly.polygon(), radius))
        }
        Kind::Point => {
            let Some(q) = raw.first() else { return false };
            let c = map.pt(*q);
            let half = stroke_width_pt(prim).max(0.5) / 2.0;
            poly.contains(c) || point_polygon_distance(c, poly.polygon()) <= half * std::f64::consts::SQRT_2
        }
        // A fill has no stroke reach: only its own area counts.
        Kind::Tris | Kind::Mask => {
            let tris = clipped_tris(raw, map, clip_pt, true);
            poly.may_leave_out(&tris) || !triangle_faces(&poly.clip_triangles(&tris)).is_empty()
        }
        // Planned from its own origin and axes by [`image_emits`].
        Kind::Image { .. } => true,
    }
}

/// Whether segments `a`-`b` and `c`-`d` meet. Collinear segments count even when they are far
/// apart: this test keeps a mark, so it errs towards true.
fn segments_cross(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    side(a, b, c) * side(a, b, d) <= 0.0 && side(c, d, a) * side(c, d, b) <= 0.0
}

/// The edges of the closed polygon `poly`.
fn polygon_edges(poly: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
    poly.iter().copied().zip(poly.iter().copied().cycle().skip(1))
}

/// Whether the segment `a`-`b` crosses the closed polygon `poly`.
fn segment_meets_polygon(a: Vec2, b: Vec2, poly: &[Vec2]) -> bool {
    poly.len() >= 3 && polygon_edges(poly).any(|(c, d)| segments_cross(a, b, c, d))
}

/// Whether the segment `a`-`b` comes within `radius` of the closed polygon `poly`.
fn segment_near_polygon(a: Vec2, b: Vec2, poly: &[Vec2], radius: f64) -> bool {
    if segment_meets_polygon(a, b, poly) {
        return true;
    }
    if !(radius.is_finite() && radius > 0.0) {
        return false;
    }
    // The closest pair between two segments is attained at an endpoint of one of them.
    polygon_edges(poly).any(|(c, d)| {
        point_segment_distance(a, c, d) <= radius
            || point_segment_distance(b, c, d) <= radius
            || point_segment_distance(c, a, b) <= radius
            || point_segment_distance(d, a, b) <= radius
    })
}

/// Distance from `p` to the closed polygon `poly`'s outline.
fn point_polygon_distance(p: Vec2, poly: &[Vec2]) -> f64 {
    polygon_edges(poly).map(|(a, b)| point_segment_distance(p, a, b)).fold(f64::INFINITY, f64::min)
}

/// The page's marks, clipped to the plot area by the caller. Those of primitives on a layer
/// with a PDF layer in `groups` are marked as its optional content.
///
/// Consecutive strokes with the same colour, width and transparency are one path; a
/// transparent primitive is stroked on its own (one path is painted once), so where
/// primitives overlap they build up, as in PNG plots and on screen. Block contents and
/// viewport contents share their reference's handle, so this goes by primitive, not by object.
/// Each filled primitive is one path: the outline of its triangles.
///
/// Primitives that stand for a glyph in an embeddable font (see [`fonts::Fonts`]) are written
/// as text instead: the glyph at font size 1 under its glyph matrix (the matrix axes are one
/// em).
fn marks(s: &mut Surface<'_>, p: &SheetPage, groups: &Groups, fonts: &mut fonts::Fonts, images: &mut ImageCache) -> std::result::Result<(), Failure> {
    let list = &p.list;
    let texts = fonts::texts(list);
    let white = Rgb(255, 255, 255);
    let mut batch: Option<(StrokeStyle, PathBuilder)> = None;
    let mut layer: Option<OcgId> = None;
    for (i, prim) in list.prims.iter().enumerate() {
        if !p.visible.get(i).copied().unwrap_or(true) {
            continue;
        }
        let want = list.prim_layers.get(i).and_then(|l| groups.ids.get(l)).copied();
        // A layer that starts hidden and missed the file's PDF-layer cap has no group: writing
        // its marks unmarked would make them visible by default, so leave them out (#4293).
        if want.is_none() && list.prim_layers.get(i).is_some_and(|l| groups.hidden.contains(l)) {
            continue;
        }
        if want != layer {
            flush(s, &mut batch);
            layer_changed(s, layer, want)?;
            layer = want;
        }
        let rgb = prim.display_rgb(white);
        let raw = list.points(prim);
        if raw.iter().any(|q| !q.is_finite()) {
            continue;
        }
        // A wipeout's mask hides what is under it, or fades it when the wipeout is transparent.
        let t = prim.transparency.min(cadcraft_render::MAX_TRANSPARENCY);
        let m = Mark { rgb, t, w: stroke_width_pt(prim) };
        match prim.kind {
            Kind::Polyline | Kind::Infinite { .. } => polyline(s, &mut batch, p, prim, raw, m),
            Kind::Tris | Kind::Mask => {
                flush(s, &mut batch);
                // A wipeout's mask is paper white.
                let m = if prim.kind == Kind::Mask { Mark { rgb: white, ..m } } else { m };
                let text_font =
                    u32::try_from(i).ok().and_then(|i| texts.get(&i).copied()).and_then(|text| fonts.font(&text.glyph.face).map(|font| (text, font)));
                match text_font {
                    Some((text, font)) => glyph(s, font, text, &p.map, &p.clip_pt, m.rgb, m.t),
                    None => fill_tris(s, p, raw, m.rgb, m.t),
                }
            }
            Kind::Point => point(s, &mut batch, &p.map, raw, m),
            Kind::Image { index } => {
                flush(s, &mut batch);
                if let Some(img) = list.images.get(index as usize) {
                    draw_raster_image(s, p, img, t, images);
                }
            }
        }
    }
    flush(s, &mut batch);
    layer_changed(s, layer, None)
}

/// How a primitive is painted: colour, transparency (percent) and lineweight (points).
#[derive(Clone, Copy)]
struct Mark {
    rgb: Rgb,
    t: u8,
    w: f64,
}

/// Stroke a polyline or infinite line, clipped to the plot area, into the open batch.
fn polyline(s: &mut Surface<'_>, batch: &mut Option<(StrokeStyle, PathBuilder)>, p: &SheetPage, prim: &DPrim, raw: &[Vec2], m: Mark) {
    // Centre lines are cut to the plot area widened by the stroke, so a wide stroke just outside
    // it still shows its edge; the page clip then cuts the stroke exactly. With a window, only
    // the pieces inside the widened area are kept (#4293).
    let runs = polyline_runs(prim, raw, &p.map, &p.clip_pt, p.windowed, m.w);
    let style = StrokeStyle { rgb: m.rgb, width: m.w as f32, transparency: m.t };
    if m.t > 0 || batch.as_ref().is_some_and(|(b, _)| *b != style) {
        flush(s, batch);
    }
    for run in runs {
        stroke_run(s, batch, &run, style, m);
    }
}

/// The page points of a polyline, or of an infinite line cut to `reach` (the plot area with room
/// for the stroke's width); `None` when there is nothing to draw.
fn polyline_points(prim: &DPrim, raw: &[Vec2], map: &Map, reach: &Bounds2) -> Option<Vec<Vec2>> {
    match prim.kind {
        Kind::Infinite { ray } => {
            let (Some(base), Some(dir)) = (raw.first(), raw.get(1)) else { return None };
            let a = map.pt(*base);
            let dir_pt = map.pt(*base + *dir) - a;
            let (x, y) = clip::clip_infinite(a, dir_pt, ray, reach)?;
            Some(vec![x, y])
        }
        _ => Some(raw.iter().map(|q| map.pt(*q)).collect()),
    }
}

/// Add one run of a polyline to the batch, or paint it as a dot when it has no extent.
fn stroke_run(s: &mut Surface<'_>, batch: &mut Option<(StrokeStyle, PathBuilder)>, run: &[Vec2], style: StrokeStyle, m: Mark) {
    let Some(pts) = run.iter().map(|q| coord(*q)).collect::<Option<Vec<_>>>() else { return };
    // The writer leaves out a path without extent, so a zero-length line is
    // painted as the round-cap dot its stroke would make.
    if let Some(&(x, y)) = pts.first()
        && pts.iter().all(|q| *q == (x, y))
    {
        flush(s, batch);
        let d = if m.w > 0.0 { m.w as f32 } else { HAIRLINE_DOT_PT };
        if let Some(path) = circle_path(x, y, d / 2.0) {
            fill_path(s, &path, m.rgb, m.t);
        }
        return;
    }
    let (_, pb) = batch.get_or_insert_with(|| (style, PathBuilder::new()));
    for (j, (x, y)) in pts.iter().enumerate() {
        if j == 0 {
            pb.move_to(*x, *y);
        } else {
            pb.line_to(*x, *y);
        }
    }
}

/// Fill a set of triangles, clipped to the plot area, as the loops of their outline (see
/// [`outline`]), which fill the same as the triangles with far less path data.
fn fill_tris(s: &mut Surface<'_>, p: &SheetPage, raw: &[Vec2], rgb: Rgb, t: u8) {
    // With a window, keep the parts inside the plot area: the page clip hides the rest, and
    // writing them only grows the PDF (#4293).
    let tris = triangle_faces(&clipped_tris(raw, &p.map, &p.clip_pt, p.windowed));
    let rings = outline::loops(&tris).unwrap_or_else(|| tris.iter().map(|t| t.to_vec()).collect());
    let mut pb = PathBuilder::new();
    for v in &rings {
        for (j, (x, y)) in v.iter().enumerate() {
            if j == 0 {
                pb.move_to(*x, *y);
            } else {
                pb.line_to(*x, *y);
            }
        }
        pb.close();
    }
    if let Some(path) = pb.finish() {
        fill_path(s, &path, rgb, t);
    }
}

/// Paint a point marker: a small square at the point.
fn point(s: &mut Surface<'_>, batch: &mut Option<(StrokeStyle, PathBuilder)>, map: &Map, raw: &[Vec2], m: Mark) {
    let Some(q) = raw.first() else { return };
    flush(s, batch);
    let half = (m.w.max(0.5)) / 2.0;
    let c = map.pt(*q);
    if let Some(path) = rect_path(c - Vec2::new(half, half), c + Vec2::new(half, half)) {
        fill_path(s, &path, m.rgb, m.t);
    }
}

/// Whether the filled glyph outline `t` (nonzero winding, with its counters as holes) has ink
/// inside `clip_pt`: an outline edge meets the clip, or the clip lies inside ink (not a counter).
/// Used only when the coarse bounds intersect and the flattened mesh produced no visible face.
fn glyph_ink_meets_clip(t: &cadcraft_render::PlotText, map: &Map, clip: &Bounds2) -> bool {
    if clip.is_empty() {
        return false;
    }
    let contours = cadcraft_fonts::ttf::glyph_contours(&t.glyph.face, t.glyph.gid);
    let g = &t.glyph;
    let page = |p: Vec2| map.pt(g.origin + g.x * (p.x / 1000.0) + g.y * (p.y / 1000.0));
    let mut rings = Vec::with_capacity(contours.len());
    for contour in contours.iter() {
        let pts: Vec<Vec2> = contour.iter().map(|&p| page(p)).collect();
        if pts.len() < 2 {
            continue;
        }
        if pts.windows(2).any(|seg| clip::clip_segment(seg[0], seg[1], clip).is_some()) {
            return true;
        }
        rings.push(pts);
    }
    !rings.is_empty() && winding_inside(&rings, clip.center())
}

/// Whether the filled glyph outline `t` has ink inside the twisted window polygon `poly`.
fn glyph_ink_meets_poly(t: &cadcraft_render::PlotText, map: &Map, poly: &clip::PolyClip) -> bool {
    let contours = cadcraft_fonts::ttf::glyph_contours(&t.glyph.face, t.glyph.gid);
    let g = &t.glyph;
    let page = |p: Vec2| map.pt(g.origin + g.x * (p.x / 1000.0) + g.y * (p.y / 1000.0));
    let mut rings = Vec::with_capacity(contours.len());
    for contour in contours.iter() {
        let pts: Vec<Vec2> = contour.iter().map(|&p| page(p)).collect();
        if pts.len() < 2 {
            continue;
        }
        if pts.iter().any(|q| poly.contains(*q)) || pts.windows(2).any(|seg| segment_meets_polygon(seg[0], seg[1], poly.polygon())) {
            return true;
        }
        rings.push(pts);
    }
    // No outline edge crosses the polygon: it lies in one region, so a point of it decides.
    let anchor = poly.bounds().center();
    !rings.is_empty() && (!poly.contains(anchor) || winding_inside(&rings, anchor))
}

/// Nonzero-winding point test over closed glyph contours.
fn winding_inside(rings: &[Vec<Vec2>], p: Vec2) -> bool {
    let mut winding = 0i32;
    for ring in rings {
        for seg in ring.windows(2) {
            let (a, b) = (seg[0], seg[1]);
            let side = (b - a).cross(p - a);
            if a.y <= p.y {
                if b.y > p.y && side > 0.0 {
                    winding += 1;
                }
            } else if b.y <= p.y && side < 0.0 {
                winding -= 1;
            }
        }
    }
    winding != 0
}

/// The glyph matrix `glyph` writes when the glyph's shaped bounds meet `clip_pt` and its em
/// matrix is in range and non-collapsed. Shared with the page's visibility plan so an embedded
/// glyph is kept exactly when the font path will write ink for it.
fn glyph_placement(t: &cadcraft_render::PlotText, map: &Map, clip_pt: &Bounds2) -> Option<(f32, f32, f32, f32, f32, f32)> {
    let k = map.s * map.k;
    let g = &t.glyph;
    let pt = map.pt(g.origin);
    // Why: cull against the shaped `PlotText::bounds` rather than `g.origin` so wide or rotated
    // glyphs whose origin sits just outside `clip_pt` are kept whenever their ink enters the clip.
    if t.bounds.is_empty() {
        if !clip_pt.contains(pt) {
            return None;
        }
    } else {
        let glyph_pt = Bounds2::from_points(t.bounds.corners().map(|c| map.pt(c)));
        if !clip_pt.intersects(&glyph_pt) {
            return None;
        }
    }
    let (Some((a, b)), Some((c, d)), Some((e, f))) = (coord(g.x * k), coord(g.y * k), coord(pt)) else { return None };
    let det = a * d - b * c;
    (det.is_finite() && det != 0.0).then_some((a, b, c, d, e, f))
}

/// Write one glyph as text in its embedded font: font size 1, placed by the glyph's matrix (one
/// em along each axis). A glyph whose matrix is out of range or collapses is left out.
fn glyph(s: &mut Surface<'_>, font: kr::text::Font, t: &cadcraft_render::PlotText, map: &Map, clip_pt: &Bounds2, rgb: Rgb, transparency: u8) {
    let Some((a, b, c, d, e, f)) = glyph_placement(t, map, clip_pt) else { return };
    let text = format!("{}{}", t.glyph.ch, t.joined);
    let glyphs = [KrillaGlyph::new(GlyphId::new(u32::from(t.glyph.gid)), 0.0, 0.0, 0.0, 0.0, 0..text.len(), None)];
    // The writer sets glyphs upright on a y-down surface: flip the em's y axis back.
    s.push_transform(&Transform::from_row(a, b, -c, -d, e, f));
    s.set_stroke(None);
    s.set_fill(Some(Fill { paint: paint(rgb), opacity: opacity(transparency), rule: FillRule::NonZero }));
    s.draw_glyphs(Point::from_xy(0.0, 0.0), &glyphs, font, &text, 1.0, false);
    s.pop();
}

/// A link target as a URI: 7-bit printable ASCII, other bytes percent-encoded. `None` unless
/// [`craft_pdf::safe_url`] accepts it (web links with a host, mail links with an address): a
/// plot doesn't link to files, network shares, scripts or other apps. A web address written
/// without a scheme (`www.example.com/plan`) links over `https://`; any other target without one
/// (`example.com:8080/x`, `sheet2.pdf`) and other schemes (`ftp:`, `tel:`) are left out.
fn uri(url: &str) -> Option<String> {
    let url = url.trim();
    let url = match url.get(..4) {
        Some(start) if start.eq_ignore_ascii_case("www.") => format!("https://{url}"),
        _ => url.to_owned(),
    };
    if url.is_empty() || url.len() > MAX_URL || !craft_pdf::safe_url(&url) {
        return None;
    }
    let mut out = String::with_capacity(url.len());
    for b in url.bytes() {
        match b {
            0x21..=0x7E => out.push(char::from(b)),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod saved_setup_tests {
    use super::*;
    use cadcraft_doc::{Common, EntityKind, Layout, Line, Lineweight};
    use cadcraft_geom::Vec3;
    use serde_json::json;

    /// A layout drawn in mm at A1 size (frame 20,5 - 836,589) whose page setup is A4 landscape
    /// plotting that window, as in #2493.
    fn drawing(scale_to_fit: bool, scale: f64) -> Drawing {
        let mut d = Drawing::new_metric();
        let mut l = Layout::new("L1", 3);
        l.page = PageSetup {
            width_mm: 297.0,
            height_mm: 210.0,
            landscape: true,
            margins_mm: [0.0; 4],
            plot_area: "window".into(),
            plot_window: [20.0, 5.0, 836.0, 589.0],
            scale_to_fit,
            scale,
            center: true,
            ..PageSetup::default()
        };
        d.layouts.push(l);
        let line = EntityKind::Line(Line { a: Vec3::new(20.0, 5.0, 0.0), b: Vec3::new(836.0, 589.0, 0.0) });
        d.add(&Space::Paper("L1".into()), Common::default(), line).unwrap();
        d
    }

    fn map(d: &Drawing, opts: serde_json::Value) -> Map {
        sheet(d, &Space::Paper("L1".into()), &PdfOptions::from_json(&opts)).unwrap().map
    }

    /// A layout plotted with no options uses its saved scale to fit and plot window, not 1:1.
    #[test]
    fn a_layout_plots_its_saved_window_scaled_to_fit_by_default() {
        let d = drawing(true, 1.0);
        let m = map(&d, json!({}));
        let want = (297.0_f64 / 816.0).min(210.0 / 584.0);
        assert!((m.s - want).abs() < 1e-9, "scale {} not {want}", m.s);
        assert!(m.from.dist(Vec2::new(428.0, 297.0)) < 1e-9, "window centre, got {:?}", m.from);
        assert!(m.to.dist(Vec2::new(148.5, 105.0)) < 1e-9, "page centre, got {:?}", m.to);
    }

    /// The options still win: `fit: false` is the plain 1:1 plot, and a `scale` is used as given.
    #[test]
    fn explicit_options_override_the_saved_setup() {
        let d = drawing(true, 1.0);
        let m = map(&d, json!({"fit": false}));
        assert_eq!((m.s, m.from, m.to), (1.0, Vec2::ZERO, Vec2::ZERO));
        let m = map(&d, json!({"fit": false, "scale": 0.25}));
        assert!((m.s - 0.25).abs() < 1e-12, "{}", m.s);
    }

    /// A saved scale (not scale to fit) is used by default, with the window centred on the page.
    #[test]
    fn a_layout_plots_at_its_saved_scale_by_default() {
        let d = drawing(false, 0.3394);
        let m = map(&d, json!({}));
        assert!((m.s - 0.3394).abs() < 1e-12, "{}", m.s);
        assert!(m.from.dist(Vec2::new(428.0, 297.0)) < 1e-9 && m.to.dist(Vec2::new(148.5, 105.0)) < 1e-9, "{:?} {:?}", m.from, m.to);
    }

    /// A page setup with nothing saved to fit plots as it always did.
    #[test]
    fn a_layout_without_a_saved_window_or_scale_is_unchanged() {
        let mut d = drawing(false, 1.0);
        d.layouts.iter_mut().find(|l| l.name == "L1").unwrap().page.plot_area = "layout".into();
        let m = map(&d, json!({}));
        assert_eq!((m.s, m.from, m.to), (1.0, Vec2::ZERO, Vec2::ZERO));
    }

    /// The live Model view in the options overrides the drawing's saved `*Active` tile
    /// for the sheet fit: a tiled Model tab's active tile is not the first saved tile.
    #[test]
    fn model_view_option_overrides_the_saved_tile_for_pdf() {
        let mut d = Drawing::new_metric();
        let line = EntityKind::Line(Line { a: Vec3::ZERO, b: Vec3::new(100.0, 50.0, 0.0) });
        d.add(&Space::Model, Common::default(), line).unwrap();
        let o = json!({"paper": "A4", "landscape": true, "margins": [10, 10, 10, 10]});
        // 277 x 190 mm printable: the 100 x 50 unrotated extents fit at 2.77 mm/unit.
        let plain = sheet(&d, &Space::Model, &PdfOptions::from_json(&o)).unwrap();
        assert!((plain.map.s - 2.77).abs() < 1e-9, "unrotated fit {}", plain.map.s);
        // A live 90-degree twist swaps the extents to 50 x 100, fitted by height at 1.9 mm/unit.
        let mut turned = o.clone();
        turned["modelView"] = json!({"twist": std::f64::consts::FRAC_PI_2, "center": [0.0, 0.0]});
        let live_turned = sheet(&d, &Space::Model, &PdfOptions::from_json(&turned)).unwrap();
        assert!((live_turned.map.s - 1.9).abs() < 1e-9, "live twisted fit {}", live_turned.map.s);
        // With the saved first tile twisted, an explicit live untwisted view wins over it.
        d.vports.push(cadcraft_doc::VportConfig {
            name: cadcraft_doc::VportConfig::ACTIVE.into(),
            tiles: vec![cadcraft_doc::VportTile { twist: std::f64::consts::FRAC_PI_2, center: Vec2::ZERO, ..Default::default() }],
        });
        let saved = sheet(&d, &Space::Model, &PdfOptions::from_json(&o)).unwrap();
        assert!((saved.map.s - 1.9).abs() < 1e-9, "saved twisted fit {}", saved.map.s);
        let mut live_plain = o.clone();
        live_plain["modelView"] = json!({"twist": 0.0, "center": [0.0, 0.0]});
        let live = sheet(&d, &Space::Model, &PdfOptions::from_json(&live_plain)).unwrap();
        assert!((live.map.s - 2.77).abs() < 1e-9, "live untwisted fit {}", live.map.s);
    }

    /// With a view twist and a window, the PDF fits the rotated window (as PNG
    /// does), not the whole rotated drawing: the same options give the same sheet.
    #[test]
    fn a_twisted_window_plot_fits_the_rotated_window() {
        let mut d = Drawing::new_metric();
        let mut handles = Vec::new();
        for (a, b) in [((0.0, 0.0), (100.0, 100.0)), ((1000.0, 1000.0), (1001.0, 1001.0)), ((108.0, 48.0), (112.0, 52.0))] {
            let line = EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) });
            handles.push(d.add(&Space::Model, Common::default(), line).unwrap());
        }
        d.vports.push(cadcraft_doc::VportConfig {
            name: cadcraft_doc::VportConfig::ACTIVE.into(),
            tiles: vec![cadcraft_doc::VportTile { twist: std::f64::consts::FRAC_PI_4, center: Vec2::ZERO, ..Default::default() }],
        });
        let o = json!({"paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": [[0, 0], [100, 100]]});
        let links_to = [(handles[0], "https://example.com/inside".to_string()), (handles[2], "https://example.com/outside".to_string())];
        let opts = PdfOptions::from_json(&o);
        let mut p = sheet(&d, &Space::Model, &opts).unwrap();
        p.plan(&d, &opts, &fonts::Fonts::new(true), &std::collections::HashSet::new());
        p.links = link_annotations(&p.list, &p.map, &p.clip_pt, p.clip_poly.as_deref(), &links_to, &p.visible);
        // The outside segment's annotation is excluded with its geometry.
        assert_eq!(p.links.len(), 1, "{:?}", p.links);
        assert_eq!(p.links[0].1, "https://example.com/inside");
        // Rotated window bounds are 141.42 x 141.42; printable 277 x 190 mm.
        let want = 190.0 / (100.0 * std::f64::consts::SQRT_2);
        assert!((p.map.s / want - 1.0).abs() < 1e-9, "scale {} not {want}", p.map.s);
        // The page clip is the rotated polygon: the window centre is inside it,
        // a point past the window's right edge (inside the bounding rectangle)
        // is outside it.
        let poly = p.clip_poly.as_deref().expect("twisted window clip polygon");
        assert!(poly.len() >= 4, "{poly:?}");
        let to_pt = |display: Vec2| (display - p.map.from) * p.map.s * p.map.k + p.map.to * p.map.k;
        let centre = to_pt(cadcraft_geom::Vec2::new(50.0, 50.0).rotate(std::f64::consts::FRAC_PI_4));
        assert!(cadcraft_geom::point_in_polygon(poly, centre), "window centre inside the polygon clip");
        let past_edge = to_pt(cadcraft_geom::Vec2::new(110.0, 50.0).rotate(std::f64::consts::FRAC_PI_4));
        assert!(!cadcraft_geom::point_in_polygon(poly, past_edge), "past the window edge is outside the polygon clip");
    }

    /// #3401: a window with the twist of the view it was picked in turns the sheet by that twist
    /// alone, not also by the live or the saved view's, and covers the same area in PNG and PDF.
    #[test]
    fn a_window_with_its_own_twist_turns_once_and_covers_the_same_area_as_png() {
        let t = 30f64.to_radians();
        let mut d = Drawing::new_metric();
        // A cross along the turned axes, through the window's centre and past its sides.
        for (a, b) in [((-100.0, 30.0), (200.0, 30.0)), ((50.0, -100.0), (50.0, 200.0))] {
            let at = |(x, y): (f64, f64)| {
                let p = Vec2::new(x, y).rotate(-t);
                Vec3::new(p.x, p.y, 0.0)
            };
            d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: at(a), b: at(b) })).unwrap();
        }
        let view = Vec2::new(60.0, -20.0);
        d.vports.push(cadcraft_doc::VportConfig {
            name: cadcraft_doc::VportConfig::ACTIVE.into(),
            tiles: vec![cadcraft_doc::VportTile { twist: t, center: view, ..Default::default() }],
        });
        let o = json!({"output": "png", "resolution": 100, "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10],
            "window": [[0, 0], [100, 60]], "twist": 30, "modelView": {"twist": 0.9, "center": [view.x, view.y]}});
        let p = sheet(&d, &Space::Model, &PdfOptions::from_json(&o)).unwrap();
        assert!((p.list.verts[0].y - p.list.verts[1].y).abs() < 1e-9, "the line is level: {:?}", p.list.verts);
        assert!(p.clip_poly.is_none(), "the window is square to the sheet");
        assert!((p.clip_pt.width() / p.clip_pt.height() - 100.0 / 60.0).abs() < 1e-9, "{:?}", p.clip_pt);
        // The cross reaches all four sides, so its ink spans the window.
        let pm = tiny_skia::Pixmap::decode_png(&crate::plotter::plot(&d, &Space::Model, &o).unwrap()).unwrap();
        let ink: Vec<Vec2> = (0..pm.height())
            .flat_map(|y| (0..pm.width()).map(move |x| (x, y)))
            .filter(|(x, y)| pm.pixel(*x, *y).is_some_and(|c| c.red() < 200))
            .map(|(x, y)| Vec2::new(f64::from(x) + 0.5, f64::from(pm.height() - y) - 0.5) * (72.0 / 100.0))
            .collect();
        let ink = Bounds2::from_points(ink);
        assert!((ink.min - p.clip_pt.min).len() < 2.0 && (ink.max - p.clip_pt.max).len() < 2.0, "PNG {ink:?}, PDF {:?}", p.clip_pt);
    }

    #[test]
    fn display_in_a_twisted_view_fits_and_clips_to_the_pdf_rectangle() {
        let d = Drawing::new_metric();
        let opts = json!({
            "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10],
            "modelView": {"twist": std::f64::consts::FRAC_PI_4, "center": [10, 20]},
            "plotArea": "display", "window": [[-40, -5], [60, 45]],
        });
        let p = sheet(&d, &Space::Model, &PdfOptions::from_json(&opts)).unwrap();
        // 100 x 50 in view coordinates fits the 277 mm printable width without any extra turn.
        assert!((p.map.s - 2.77).abs() < 1e-9, "scale {}", p.map.s);
        assert!((p.clip_pt.width() / p.map.k - 277.0).abs() < 1e-9, "{:?}", p.clip_pt);
        assert!((p.clip_pt.height() / p.map.k - 138.5).abs() < 1e-9, "{:?}", p.clip_pt);
        assert!(p.clip_poly.is_none(), "the Display rectangle needs no slanted clip");
    }

    /// A window clip polygon that cannot be built (a non-finite point, too few
    /// points or an out-of-range coordinate) fails the page instead of silently
    /// falling back to the rectangle clip alone.
    #[test]
    fn an_unbuildable_window_clip_polygon_fails_the_page() {
        let metadata = Metadata { creator: "CADCraft".into(), producer: "CADCraft".into(), ..Metadata::default() };
        let mut writer = Writer::new(kr::SerializeSettings::default(), metadata);
        let page = SheetPage {
            media: Vec2::new(595.0, 842.0),
            half_turn: false,
            list: cadcraft_render::DisplayList::default(),
            map: Map { from: Vec2::ZERO, s: 1.0, to: Vec2::ZERO, k: 1.0 },
            clip_pt: Bounds2::new(Vec2::new(10.0, 10.0), Vec2::new(500.0, 500.0)),
            clip_poly: Some(vec![Vec2::new(0.0, 0.0), Vec2::new(f64::NAN, 1.0), Vec2::new(5.0, 5.0)]),
            windowed: false,
            visible: Vec::new(),
            layers: Vec::new(),
            links: Vec::new(),
            label: "sheet".into(),
        };
        let mut fonts = fonts::Fonts::new(true);
        let mut images = std::collections::HashMap::new();
        match write_page(writer.document_mut(), &page, &Groups::default(), &mut fonts, &mut images, false) {
            Err(Failure::Io(IoError::Format(msg))) => assert!(msg.contains("window clip polygon cannot be built"), "{msg}"),
            Err(_) => panic!("expected a format error"),
            Ok(()) => panic!("the unbuildable window clip polygon must fail the page"),
        }
    }

    /// A window plot is clipped to the window placed on the sheet, not to the whole printable
    /// area, so objects beside the window never reach the page (#3087).
    #[test]
    fn a_window_plot_is_clipped_to_the_window() {
        let mut d = Drawing::new_metric();
        let line = |x0: f64, x1: f64| EntityKind::Line(Line { a: Vec3::new(x0, 50.0, 0.0), b: Vec3::new(x1, 50.0, 0.0) });
        d.add(&Space::Model, Common::default(), line(0.0, 60.0)).unwrap();
        d.add(&Space::Model, Common::default(), line(-30.0, -10.0)).unwrap();
        // A4 landscape, 10 mm margins: the window (0,0)-(60,100) fits 1.9 mm per unit, 114 mm wide,
        // centred at x = 148.5 mm.
        let o = json!({"paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": [[0, 0], [60, 100]]});
        let p = sheet(&d, &Space::Model, &PdfOptions::from_json(&o)).unwrap();
        let mm = |v: f64| v * PT_PER_MM;
        let want = Bounds2::new(Vec2::new(mm(91.5), mm(10.0)), Vec2::new(mm(205.5), mm(200.0)));
        assert!(p.clip_pt.min.dist(want.min) < 1e-6 && p.clip_pt.max.dist(want.max) < 1e-6, "clip {:?}, want {want:?}", p.clip_pt);
        // Without a window the plot area is still the whole printable area.
        let p = sheet(&d, &Space::Model, &PdfOptions::from_json(&json!({"paper": "A4", "landscape": true, "margins": [10, 10, 10, 10]}))).unwrap();
        let want = Bounds2::new(Vec2::new(mm(10.0), mm(10.0)), Vec2::new(mm(287.0), mm(200.0)));
        assert!(p.clip_pt.min.dist(want.min) < 1e-6 && p.clip_pt.max.dist(want.max) < 1e-6, "clip {:?}, want {want:?}", p.clip_pt);
    }

    /// A Model plot with no options starts from Model's saved page setup: its window, fixed
    /// scale and centring, and its lineweights (off when saved off).
    #[test]
    fn a_model_plot_uses_its_saved_page_setup_by_default() {
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) })).unwrap();
        d.model_page = Some(PageSetup {
            paper: "ISO A3 (297.00 x 420.00 MM)".into(),
            width_mm: 297.0,
            height_mm: 420.0,
            landscape: true,
            margins_mm: [0.0; 4],
            plot_area: "window".into(),
            plot_window: [0.0, 0.0, 100.0, 50.0],
            scale_to_fit: false,
            scale: 0.25,
            center: true,
            lineweights: false,
            ..PageSetup::default()
        });
        let sheet_of = |d: &Drawing, opts: serde_json::Value| sheet(d, &Space::Model, &PdfOptions::from_json(&opts)).unwrap();
        let saved = sheet_of(&d, json!({}));
        assert!((saved.map.s - 0.25).abs() < 1e-12, "the saved fixed scale: {}", saved.map.s);
        assert!(saved.map.from.dist(Vec2::new(50.0, 25.0)) < 1e-9, "the saved window centred: {:?}", saved.map.from);
        // Explicit options override the saved setup.
        let explicit = sheet_of(&d, json!({"scale": 0.5, "window": [[0.0, 0.0], [100.0, 50.0]], "fit": false}));
        assert!((explicit.map.s - 0.5).abs() < 1e-12, "an explicit scale wins: {}", explicit.map.s);
        // Saved lineweights off reach the plot, as asking for lineweights off explicitly does.
        let mut thick = d.clone();
        let wide = Common { lineweight: cadcraft_doc::Lineweight::Mm100(100), ..Common::default() };
        thick.add(&Space::Model, wide, EntityKind::Line(Line { a: Vec3::new(10.0, 10.0, 0.0), b: Vec3::new(90.0, 40.0, 0.0) })).unwrap();
        let with_saved = pdf(&thick, &Space::Model, &PdfOptions::from_json(&json!({}))).unwrap();
        let off = pdf(&thick, &Space::Model, &PdfOptions::from_json(&json!({"lineweights": false}))).unwrap();
        let on = pdf(&thick, &Space::Model, &PdfOptions::from_json(&json!({"lineweights": true}))).unwrap();
        assert_eq!(with_saved, off, "the saved lineweights: false applies");
        assert_ne!(on, off, "lineweights on draws the wide line differently");
    }

    /// A saved Model window is a default only: an explicit plot area (Extents) is kept instead
    /// of being clipped to the saved window, and an explicit Model window stays on the 1:1 path
    /// (`fit: false` without a `scale`).
    #[test]
    fn explicit_model_area_and_window_beat_the_saved_model_window() {
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(100.0, 50.0, 0.0) })).unwrap();
        d.model_page = Some(PageSetup {
            paper: "ISO A3 (297.00 x 420.00 MM)".into(),
            width_mm: 297.0,
            height_mm: 420.0,
            landscape: true,
            margins_mm: [0.0; 4],
            plot_area: "window".into(),
            plot_window: [0.0, 0.0, 20.0, 10.0],
            scale_to_fit: true,
            scale: 1.0,
            center: true,
            ..PageSetup::default()
        });
        let sheet_of = |opts: serde_json::Value| sheet(&d, &Space::Model, &PdfOptions::from_json(&opts)).unwrap();
        // Default call: the saved window is used and centred (10, 5).
        let saved = sheet_of(json!({}));
        assert!(saved.map.from.dist(Vec2::new(10.0, 5.0)) < 1e-9, "the saved window: {:?}", saved.map.from);
        // An explicit Extents choice plots the whole drawing (0,0)-(100,50), centred at (50,25).
        let extents = sheet_of(json!({"plotArea": "extents"}));
        assert!(extents.map.from.dist(Vec2::new(50.0, 25.0)) < 1e-9, "explicit extents: {:?}", extents.map.from);
        // An explicit window with fit off and no scale (the 1:1 override) keeps the window.
        let window = sheet_of(json!({"plotArea": "window", "window": [[40.0, 0.0], [60.0, 10.0]], "fit": false}));
        assert!(window.map.from.dist(Vec2::new(50.0, 5.0)) < 1e-9, "explicit window: {:?}", window.map.from);
        assert_eq!(window.map.s, 1.0, "1:1 as asked");
        // 1:1 with the area omitted still uses the saved Model window (the area was not overridden).
        let plain = sheet_of(json!({"fit": false}));
        assert!(plain.map.from.dist(Vec2::new(10.0, 5.0)) < 1e-9, "saved window at 1:1: {:?}", plain.map.from);
        assert_eq!(plain.map.s, 1.0, "1:1 as asked");
    }

    /// A book page on a fallback (custom, unnamed) paper takes the measured width and height
    /// through the per-page parser; a standard paper keeps its name.
    #[test]
    fn book_pages_keep_custom_dimensions_and_standard_paper_names() {
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(400.0, 80.0, 0.0) })).unwrap();
        let window = json!([[0.0, 0.0], [500.0, 100.0]]);
        let custom =
            plot(&d, &Space::Model, &json!({"width": 100.0, "height": 500.0, "landscape": true, "window": window, "margins": [0, 0, 0, 0]})).unwrap();
        let book = plot(
            &d,
            &Space::Model,
            &json!({"pages": [{"window": window, "width": 100.0, "height": 500.0, "landscape": true}], "margins": [0, 0, 0, 0]}),
        )
        .unwrap();
        assert_eq!(book, custom, "the custom page size reaches the page");
        let standard = plot(
            &d,
            &Space::Model,
            &json!({"pages": [{"window": window, "paper": "ISO A4 (210.00 x 297.00 MM)", "landscape": true}], "margins": [0, 0, 0, 0]}),
        )
        .unwrap();
        assert!(standard.starts_with(b"%PDF"), "a standard-paper page still resolves by name");
    }

    /// A window plot writes only what can reach the window: an object entirely beside it is
    /// dropped, while one crossing it from outside both ends is kept (#4293).
    #[test]
    fn a_window_plot_keeps_only_what_reaches_it() {
        let mut d = Drawing::new_metric();
        let line = |x0: f64, x1: f64, y: f64| EntityKind::Line(Line { a: Vec3::new(x0, y, 0.0), b: Vec3::new(x1, y, 0.0) });
        d.add(&Space::Model, Common::default(), line(0.0, 60.0, 50.0)).unwrap();
        d.add(&Space::Model, Common::default(), line(-100.0, 100.0, 20.0)).unwrap();
        d.add(&Space::Model, Common::default(), line(-3000.0, -2990.0, 50.0)).unwrap();
        let o = json!({"paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": [[0, 0], [60, 100]]});
        let opts = PdfOptions::from_json(&o);
        let mut p = sheet(&d, &Space::Model, &opts).unwrap();
        p.plan(&d, &opts, &fonts::Fonts::new(true), &std::collections::HashSet::new());
        let shown: Vec<&cadcraft_render::DPrim> = p.list.prims.iter().zip(&p.visible).filter(|(_, v)| **v).map(|(prim, _)| prim).collect();
        assert_eq!(shown.len(), 2, "the line beside the window is left out");
        let span = |prim: &cadcraft_render::DPrim| {
            let pts = p.list.points(prim);
            (pts.iter().map(|q| q.x).fold(f64::INFINITY, f64::min), pts.iter().map(|q| q.x).fold(f64::NEG_INFINITY, f64::max))
        };
        assert!(
            shown.iter().any(|prim| {
                let (lo, hi) = span(prim);
                lo < 0.0 && hi > 60.0
            }),
            "a line crossing the window is kept though its ends are outside"
        );
        assert!(shown.iter().all(|prim| span(prim).0 > -1000.0), "the far line is not written");
    }

    /// The widest plotted stroke comes from the drawing's lineweights (entities, layers,
    /// `LWDEFAULT`, plot styles), not a fixed standard value, and is capped at what the writer
    /// draws.
    #[test]
    fn the_widest_plotted_lineweight_follows_the_drawing() {
        let mut d = Drawing::new_metric();
        assert!((max_plotted_lineweight_mm(&d, true, None) - 0.25).abs() < 1e-12, "LWDEFAULT fallback");
        assert_eq!(max_plotted_lineweight_mm(&d, false, None), 0.0, "lineweights off");
        let line = EntityKind::Line(Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(1.0, 0.0, 0.0) });
        let common = |lineweight| Common { lineweight, ..Common::default() };
        d.add(&Space::Model, common(Lineweight::Mm100(140)), line.clone()).unwrap();
        assert!((max_plotted_lineweight_mm(&d, true, None) - 1.4).abs() < 1e-12);
        let table = cadcraft_doc::PlotStyleTable {
            styles: vec![cadcraft_doc::PlotStyle { lineweight: Some(211), ..Default::default() }],
            ..Default::default()
        };
        assert!((max_plotted_lineweight_mm(&d, true, Some(&table)) - 2.11).abs() < 1e-12);
        // Programmatic lineweights may exceed the standard table; the generation margin follows
        // the full lineweight (pen fills can use it) while PDF strokes stay clamped separately.
        d.add(&Space::Model, common(Lineweight::Mm100(500)), line).unwrap();
        assert!((max_plotted_lineweight_mm(&d, true, None) - 5.0).abs() < 1e-12);
        d.layers[0].lineweight = Lineweight::Mm100(10000);
        assert!((max_plotted_lineweight_mm(&d, true, None) - 100.0).abs() < 1e-12);
    }

    /// An attribute's own lineweight counts, on a reference in a block too.
    #[test]
    fn the_widest_plotted_lineweight_counts_attributes() {
        let mut d = Drawing::new_metric();
        let attribute = serde_json::json!({
            "tag": "A",
            "text": { "insert": [0.0, 0.0, 0.0], "height": 1.0, "value": "A" },
        });
        let mut attribute: cadcraft_doc::Attrib = serde_json::from_value(attribute).unwrap();
        attribute.props.lineweight = Some(Lineweight::Mm100(211));
        let reference = cadcraft_doc::Insert {
            block: "B".into(),
            insert: Vec3::ZERO,
            scale: Vec3::new(1.0, 1.0, 1.0),
            rotation: 0.0,
            attribs: vec![attribute],
            cols: 1,
            rows: 1,
            col_spacing: 0.0,
            row_spacing: 0.0,
            clip: None,
        };
        let mut blk = cadcraft_doc::Block::new("OUTER");
        blk.entities.push(cadcraft_doc::Entity::new(cadcraft_doc::Handle(1), EntityKind::Insert(reference)));
        d.blocks.insert("OUTER".into(), std::sync::Arc::new(blk));
        assert!((max_plotted_lineweight_mm(&d, true, None) - 2.11).abs() < 1e-12);
    }

    /// A layer lineweight a layout viewport overrides widens the hatch-generation margin too: the
    /// layer's own and the entities' lineweights alone would leave a thick line's edge ink out.
    #[test]
    fn the_widest_plotted_lineweight_counts_viewport_layer_overrides() {
        use cadcraft_doc::foreign::{ForeignExtra, ForeignObject};
        let mut d = Drawing::new_metric();
        let raw = |code, value: &str| cadcraft_doc::RawTag { code, value: value.into() };
        let [dictionary, record, owner, viewport] = std::array::from_fn(|_| d.new_handle());
        let kept = std::sync::Arc::make_mut(&mut d.foreign);
        let role = ("LAYER".to_string(), "0".to_string());
        kept.records.insert(role.clone(), ForeignExtra { xdict: Some(dictionary), ..ForeignExtra::default() });
        kept.targets.insert(owner, role);
        let tags = vec![raw(5, &dictionary.hex()), raw(3, "ADSK_XREC_LAYER_LINEWT_OVR"), raw(360, &record.hex())];
        kept.objects.push(ForeignObject { handle: dictionary, kind: "DICTIONARY".into(), tags });
        let tags = vec![raw(5, &record.hex()), raw(102, "{ADSK_LYR_LINEWT_OVERRIDE"), raw(335, &viewport.hex()), raw(91, "211"), raw(102, "}")];
        kept.objects.push(ForeignObject { handle: record, kind: "XRECORD".into(), tags });
        assert!((max_plotted_lineweight_mm(&d, true, None) - 2.11).abs() < 1e-12, "the viewport's wider lineweight");
        assert_eq!(max_plotted_lineweight_mm(&d, false, None), 0.0, "lineweights off");
    }

    /// An explicit `scale` beats a saved scale to fit, in the PDF as in the preview.
    #[test]
    fn an_explicit_scale_overrides_the_saved_scale_to_fit() {
        let d = drawing(true, 1.0);
        let m = map(&d, json!({"scale": 0.25}));
        assert!((m.s - 0.25).abs() < 1e-12, "{}", m.s);
        assert!(m.from.dist(Vec2::new(428.0, 297.0)) < 1e-9 && m.to.dist(Vec2::new(148.5, 105.0)) < 1e-9, "still placed: {:?} {:?}", m.from, m.to);
    }

    /// A polyline is kept only when its stroke ink meets the plot area, not merely when it lies
    /// inside the wider clipping reach (#4293).
    #[test]
    fn polyline_visibility_uses_stroke_ink_not_the_wider_clip_reach() {
        let clip = Bounds2::new(Vec2::ZERO, Vec2::new(10.0, 10.0));
        let w = 1.0 * PT_PER_MM;
        let line = |x: f64| [Vec2::new(x, 5.0), Vec2::new(x, 7.0)];
        assert!(!run_emits(&line(-3.0), &clip, w), "centre 3 pt outside is hidden by the page clip");
        assert!(run_emits(&line(-1.4), &clip, w), "stroke half-width enters the plot area");
        assert!(run_emits(&[Vec2::new(-0.5, -0.5), Vec2::new(-0.5, -0.4)], &clip, 2.0), "round cap meets the corner");
        assert!(!run_emits(&[Vec2::new(-0.5, -0.5), Vec2::new(-0.5, -0.4)], &clip, 0.5), "outside the rounded corner");
        assert!(run_emits(&[Vec2::new(5.0, 5.0), Vec2::new(5.0, 5.0)], &clip, 0.0), "zero-length hairline dot inside");
    }

    #[test]
    fn zero_area_clipped_faces_do_not_emit() {
        assert!(triangle_faces(&[Vec2::new(1.0, 1.0); 3]).is_empty(), "identical points are not a face");
        assert_eq!(triangle_faces(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(0.0, 2.0)]).len(), 1);
    }

    /// Pen-style fills use the full object lineweight, so hatch generation must include that
    /// reach even when the PDF stroke cap is smaller (#4293).
    #[test]
    fn a_pen_fill_with_a_huge_lineweight_still_generates_its_hatch() {
        let mut d = Drawing::new_metric();
        d.layers[0].lineweight = Lineweight::Mm100(10000);
        let table = cadcraft_doc::PlotStyleTable::color_dependent("wide.ctb", "", |_| {
            Some(cadcraft_doc::PlotStyle { end: cadcraft_doc::EndStyle::Butt, ..cadcraft_doc::PlotStyle::object("x") })
        });
        d.plot_style_tables.push(table);
        let square = [(0.0, 50.0), (10.0, 50.0), (10.0, 52.0), (0.0, 52.0)];
        let hatch = cadcraft_doc::Hatch {
            pattern: "_USER".into(),
            solid: false,
            loops: vec![cadcraft_doc::HatchLoop {
                vertices: square.iter().map(|&(x, y)| cadcraft_geom::PolyVertex::new(Vec2::new(x, y))).collect(),
                outer: true,
                boundary_flags: None,
                sources: Vec::new(),
            }],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: vec![cadcraft_doc::library::PatternLine {
                angle: 0.0,
                origin: (0.0, 51.0),
                delta: (0.0, 100.0),
                dashes: Vec::new(),
                file: None,
            }],
            pixel_size: None,
        };
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch)).unwrap();
        let o = json!({
            "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10],
            "fit": false, "scale": 1, "window": [[0, 0], [10, 10]], "plotStyleTable": "wide.ctb"
        });
        let opts = PdfOptions::from_json(&o);
        let mut p = sheet(&d, &Space::Model, &opts).unwrap();
        p.plan(&d, &opts, &fonts::Fonts::new(true), &std::collections::HashSet::new());
        assert!(
            p.list.prims.iter().zip(&p.visible).any(|(prim, visible)| *visible && prim.kind == Kind::Tris),
            "the 100 mm pen fill reaches the window and is visible ({} primitives)",
            p.list.prims.len()
        );
    }

    /// A pen fill on a layout is laid out at the plot scale (#3944): at 10:1 a 1 mm pen is 0.1
    /// layout units wide, so a hatch just outside the window still reaches it and is generated.
    #[test]
    fn a_layout_pen_fill_with_a_saved_scale_still_generates_its_hatch() {
        let mut d = Drawing::new_metric();
        let mut l = Layout::new("L1", 3);
        l.page = PageSetup {
            width_mm: 297.0,
            height_mm: 210.0,
            landscape: true,
            margins_mm: [0.0; 4],
            plot_area: "window".into(),
            plot_window: [0.0, 0.0, 10.0, 10.0],
            scale_to_fit: false,
            scale: 10.0,
            center: true,
            ..PageSetup::default()
        };
        d.layouts.push(l);
        let table = cadcraft_doc::PlotStyleTable::color_dependent("wide.ctb", "", |_| {
            Some(cadcraft_doc::PlotStyle { end: cadcraft_doc::EndStyle::Butt, ..cadcraft_doc::PlotStyle::object("x") })
        });
        d.plot_style_tables.push(table);
        d.layers[0].lineweight = Lineweight::Mm100(100);
        let square = [(0.0, 10.02), (10.0, 10.02), (10.0, 10.04), (0.0, 10.04)];
        let hatch = cadcraft_doc::Hatch {
            pattern: "_USER".into(),
            solid: false,
            loops: vec![cadcraft_doc::HatchLoop {
                vertices: square.iter().map(|&(x, y)| cadcraft_geom::PolyVertex::new(Vec2::new(x, y))).collect(),
                outer: true,
                boundary_flags: None,
                sources: Vec::new(),
            }],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: vec![cadcraft_doc::library::PatternLine {
                angle: 0.0,
                origin: (0.0, 10.03),
                delta: (0.0, 1000.0),
                dashes: Vec::new(),
                file: None,
            }],
            pixel_size: None,
        };
        let layout = Space::Paper("L1".into());
        d.add(&layout, Common::default(), EntityKind::Hatch(hatch)).unwrap();
        let opts = PdfOptions::from_json(&json!({"plotStyleTable": "wide.ctb"}));
        let mut p = sheet(&d, &layout, &opts).unwrap();
        p.plan(&d, &opts, &fonts::Fonts::new(true), &std::collections::HashSet::new());
        assert!(
            p.list.prims.iter().zip(&p.visible).any(|(prim, visible)| *visible && prim.kind == Kind::Tris),
            "the 1 mm layout pen fill reaches the window ({} primitives)",
            p.list.prims.len()
        );
    }

    /// On a downscaled layout, PDF strokes stay their paper-point width while the plot mapping
    /// shrinks geometry: the generation margin must cover the larger stroke reach too (#4293).
    #[test]
    fn a_downscaled_layout_keeps_ordinary_stroke_in_hatch_generation() {
        let mut d = Drawing::new_metric();
        let mut l = Layout::new("L1", 3);
        l.page = PageSetup {
            width_mm: 297.0,
            height_mm: 210.0,
            landscape: true,
            margins_mm: [0.0; 4],
            plot_area: "window".into(),
            plot_window: [0.0, 0.0, 10.0, 10.0],
            scale_to_fit: false,
            scale: 0.1,
            center: true,
            ..PageSetup::default()
        };
        d.layouts.push(l);
        d.layers[0].lineweight = Lineweight::Mm100(100);
        let square = [(0.0, 12.0), (10.0, 12.0), (10.0, 12.2), (0.0, 12.2)];
        let hatch = cadcraft_doc::Hatch {
            pattern: "_USER".into(),
            solid: false,
            loops: vec![cadcraft_doc::HatchLoop {
                vertices: square.iter().map(|&(x, y)| cadcraft_geom::PolyVertex::new(Vec2::new(x, y))).collect(),
                outer: true,
                boundary_flags: None,
                sources: Vec::new(),
            }],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: vec![cadcraft_doc::library::PatternLine {
                angle: 0.0,
                origin: (0.0, 12.1),
                delta: (0.0, 1000.0),
                dashes: Vec::new(),
                file: None,
            }],
            pixel_size: None,
        };
        let layout = Space::Paper("L1".into());
        d.add(&layout, Common::default(), EntityKind::Hatch(hatch)).unwrap();
        let opts = PdfOptions::default();
        let mut p = sheet(&d, &layout, &opts).unwrap();
        p.plan(&d, &opts, &fonts::Fonts::new(true), &std::collections::HashSet::new());
        assert!(
            p.list.prims.iter().zip(&p.visible).any(|(_, visible)| *visible),
            "the ordinary 1 mm hatch stroke reaches the downscaled window ({} primitives)",
            p.list.prims.len()
        );
    }

    /// A twisted window scaled to fit uses the turned window's scale; the hatch generation
    /// margin must be converted with that scale, not the untwisted window's smaller reach.
    #[test]
    fn a_twisted_window_uses_the_turned_fit_scale_for_hatch_generation() {
        let mut d = Drawing::new_metric();
        d.layers[0].lineweight = Lineweight::Mm100(100);
        let square = [(0.0, 100.8), (100.0, 100.8), (100.0, 100.9), (0.0, 100.9)];
        let hatch = cadcraft_doc::Hatch {
            pattern: "_USER".into(),
            solid: false,
            loops: vec![cadcraft_doc::HatchLoop {
                vertices: square.iter().map(|&(x, y)| cadcraft_geom::PolyVertex::new(Vec2::new(x, y))).collect(),
                outer: true,
                boundary_flags: None,
                sources: Vec::new(),
            }],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: vec![cadcraft_doc::library::PatternLine {
                angle: 0.0,
                origin: (0.0, 100.85),
                delta: (0.0, 1000.0),
                dashes: Vec::new(),
                file: None,
            }],
            pixel_size: None,
        };
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch)).unwrap();
        let base = json!({"paper": "A4", "landscape": true, "margins": [10, 10, 10, 10], "window": [[0, 0], [100, 100]]});
        let plain = sheet(&d, &Space::Model, &PdfOptions::from_json(&base)).unwrap();
        assert!(plain.list.prims.is_empty(), "sanity: at the untwisted fit scale the margin stays short");
        let mut turned = base;
        turned["modelView"] = json!({"twist": std::f64::consts::FRAC_PI_4, "center": [0.0, 0.0]});
        let p = sheet(&d, &Space::Model, &PdfOptions::from_json(&turned)).unwrap();
        assert!(
            p.list.prims.iter().any(|prim| prim.kind == Kind::Polyline),
            "the turned fit scale widens the hatch generation margin to the boundary ({} primitives)",
            p.list.prims.len()
        );
    }

    /// A PLOT Display window is already in the turned view's coordinates; hatch generation must
    /// use the window turned back into drawing coordinates and the scale of the displayed window.
    #[test]
    fn a_display_window_generates_hatch_for_the_turned_back_window() {
        let mut d = Drawing::new_metric();
        d.layers[0].lineweight = Lineweight::Mm100(100);
        let hatch = |y0: f64, y1: f64, line_y: f64| cadcraft_doc::Hatch {
            pattern: "_USER".into(),
            solid: false,
            loops: vec![cadcraft_doc::HatchLoop {
                vertices: [(110.0, y0), (140.0, y0), (140.0, y1), (110.0, y1)]
                    .iter()
                    .map(|&(x, y)| cadcraft_geom::PolyVertex::new(Vec2::new(x, y)))
                    .collect(),
                outer: true,
                boundary_flags: None,
                sources: Vec::new(),
            }],
            scale: 1.0,
            angle: 0.0,
            associative: false,
            style: 0,
            elevation: 0.0,
            gradient: None,
            origin: Vec2::ZERO,
            background: None,
            pattern_lines: vec![cadcraft_doc::library::PatternLine {
                angle: 0.0,
                origin: (0.0, line_y),
                delta: (0.0, 1000.0),
                dashes: Vec::new(),
                file: None,
            }],
            pixel_size: None,
        };
        // Twist +90° maps drawing (x, y) to display (-y, x). The Display window
        // [-50, 100]..[0, 200] is drawing [100, 200] x [0, 50]; the second hatch sits 0.6
        // units outside the turned-back edge, within the 1 mm stroke's generation margin at
        // the displayed fit scale (1.9 mm/unit, not the extra-turned 2.77).
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch(10.0, 20.0, 15.0))).unwrap();
        d.add(&Space::Model, Common::default(), EntityKind::Hatch(hatch(50.6, 50.8, 50.7))).unwrap();
        let opts = PdfOptions::from_json(&json!({
            "paper": "A4", "landscape": true, "margins": [10, 10, 10, 10],
            "modelView": {"twist": std::f64::consts::FRAC_PI_2, "center": [0.0, 0.0]},
            "plotArea": "display", "window": [[-50, 100], [0, 200]],
        }));
        let mut p = sheet(&d, &Space::Model, &opts).unwrap();
        let lines = p.list.prims.iter().filter(|prim| prim.kind == Kind::Polyline).count();
        assert_eq!(lines, 2, "both the inside hatch and the edge hatch are generated ({lines})");
        p.plan(&d, &opts, &fonts::Fonts::new(true), &std::collections::HashSet::new());
        let visible = p.list.prims.iter().zip(&p.visible).filter(|(prim, visible)| **visible && prim.kind == Kind::Polyline).count();
        assert_eq!(visible, 1, "the inside hatch is visible; the outside-edge hatch is culled");
    }

    #[test]
    fn an_image_outside_the_window_does_not_emit() {
        let raster = std::sync::Arc::new(cadcraft_doc::Raster::new(2, 2, vec![0u8; 16]).expect("raster"));
        let img = cadcraft_render::DImage {
            raster,
            origin: Vec2::ZERO,
            right: Vec2::new(1.0, 0.0),
            down: Vec2::new(0.0, 1.0),
            clips: Vec::new(),
            fade: 0,
            tone: cadcraft_render::Tone::default(),
            object: cadcraft_doc::Handle(0),
        };
        let map = Map { from: Vec2::ZERO, s: 1.0, to: Vec2::ZERO, k: 1.0 };
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Bounds2::new(Vec2::new(x0, y0), Vec2::new(x1, y1));
        assert!(image_emits(&img, &map, &rect(0.5, 0.5, 1.5, 1.5), None), "overlapping the image");
        assert!(image_emits(&img, &map, &rect(-1.0, -1.0, 0.5, 0.5), None), "touching the image corner");
        assert!(!image_emits(&img, &map, &rect(3.0, 3.0, 4.0, 4.0), None), "entirely outside the image");
    }

    #[test]
    fn planning_a_layer_without_a_group_skips_its_primitives() {
        let mut d = Drawing::new_metric();
        d.layers.push(cadcraft_doc::Layer { name: "L".into(), ..cadcraft_doc::Layer::default() });
        let line = EntityKind::Line(Line { a: Vec3::new(10.0, 10.0, 0.0), b: Vec3::new(40.0, 10.0, 0.0) });
        d.add(&Space::Model, Common { layer: "L".into(), ..Common::default() }, line).unwrap();
        let opts = PdfOptions::from_json(&json!({"window": [[0, 0], [60, 100]]}));
        let mut p = sheet(&d, &Space::Model, &opts).unwrap();
        p.plan(&d, &opts, &fonts::Fonts::new(true), &std::collections::HashSet::new());
        assert!(p.visible.iter().any(|v| *v));
        let skip: std::collections::HashSet<u32> = p.list.prim_layers.iter().copied().collect();
        assert!(!skip.is_empty());
        p.plan(&d, &opts, &fonts::Fonts::new(true), &skip);
        assert!(p.visible.iter().all(|v| !*v), "a layer with no group is skipped as marks skips it");
        assert!(p.layers.is_empty());
    }

    /// An embedded glyph's contour ink, not its bounding box, decides window visibility: a
    /// window inside an O counter has no ink, while one on the ring or crossing its edge does.
    #[test]
    fn a_glyph_counter_is_not_ink_inside_the_window() {
        let outer = vec![(100, 100), (900, 100), (900, 900), (100, 900)];
        let inner = vec![(300, 300), (300, 700), (700, 700), (700, 300)];
        let glyphs = [sfnt::notdef(), sfnt::glyph(&[outer, inner])];
        let cmap = [('O' as u16, 'O' as u16, 1i16.wrapping_sub('O' as i16))];
        let bytes = sfnt::bytes(&sfnt::Sfnt {
            glyphs: &glyphs,
            cmap: &cmap,
            advance: 1000,
            lsb: 0,
            metrics: 2,
            fs_type: 0,
            ink_box: [100, 100, 900, 900],
            family: None,
        });
        let face = cadcraft_fonts::ttf::Face::new(std::sync::Arc::new(bytes), 0).expect("synthetic face");
        let text = cadcraft_render::PlotText {
            prim: 0,
            verts: 0,
            bounds: Bounds2::new(Vec2::new(100.0, 100.0), Vec2::new(900.0, 900.0)),
            glyph: cadcraft_fonts::TextGlyph {
                face,
                gid: 1,
                ch: 'O',
                outline: 0,
                origin: Vec2::ZERO,
                x: Vec2::new(1000.0, 0.0),
                y: Vec2::new(0.0, 1000.0),
            },
            joined: "".into(),
        };
        let map = Map { from: Vec2::ZERO, s: 1.0, to: Vec2::ZERO, k: 1.0 };
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Bounds2::new(Vec2::new(x0, y0), Vec2::new(x1, y1));
        // The synthetic font's outlines place the outer square at x 0..800 and the counter at
        // x 200..600, y 300..700.
        assert!(!glyph_ink_meets_clip(&text, &map, &rect(250.0, 350.0, 550.0, 650.0)), "the counter is empty");
        assert!(glyph_ink_meets_clip(&text, &map, &rect(50.0, 150.0, 150.0, 250.0)), "the ring has ink");
        assert!(glyph_ink_meets_clip(&text, &map, &rect(-50.0, 400.0, 50.0, 600.0)), "crossing the outer edge");
        assert!(glyph_ink_meets_clip(&text, &map, &rect(-100.0, 0.0, 1000.0, 1000.0)), "containing the glyph");
    }
}

/// A layout's saved "extents" plot area honours "Center the plot" and the plot offset (#3821).
#[cfg(test)]
mod extents_placement_tests {
    use super::*;
    use cadcraft_doc::{Common, EntityKind, Layout, Line};
    use cadcraft_geom::Vec3;
    use serde_json::json;

    /// Margins `[left, bottom, right, top]` that differ on every side, so a centre taken on the
    /// whole sheet instead of the printable area shows.
    const MARGINS: [f64; 4] = [5.0, 8.0, 11.0, 3.0];
    /// The drawn rectangle, away from the origin.
    const RECT: ((f64, f64), (f64, f64)) = ((30.0, 40.0), (230.0, 150.0));

    /// An A4 landscape layout (297 x 210 mm) with a rectangle of four lines, set up as `edit` says.
    fn drawing(edit: impl FnOnce(&mut PageSetup)) -> Drawing {
        let mut d = Drawing::new_metric();
        let mut l = Layout::new("L1", 3);
        l.page = PageSetup {
            width_mm: 297.0,
            height_mm: 210.0,
            landscape: true,
            margins_mm: MARGINS,
            paper_mm: Some(true),
            plot_area: "extents".into(),
            ..PageSetup::default()
        };
        edit(&mut l.page);
        d.layouts.push(l);
        let ((x0, y0), (x1, y1)) = RECT;
        for (a, b) in [((x0, y0), (x1, y0)), ((x1, y0), (x1, y1)), ((x1, y1), (x0, y1)), ((x0, y1), (x0, y0))] {
            let line = EntityKind::Line(Line { a: Vec3::new(a.0, a.1, 0.0), b: Vec3::new(b.0, b.1, 0.0) });
            d.add(&Space::Paper("L1".into()), Common::default(), line).unwrap();
        }
        d
    }

    fn map(d: &Drawing, opts: serde_json::Value) -> Map {
        sheet(d, &Space::Paper("L1".into()), &PdfOptions::from_json(&opts)).unwrap().map
    }

    /// Where the rectangle's lower-left corner lands on the sheet, in paper units.
    fn rect_min_on_sheet(m: &Map) -> Vec2 {
        let ((x0, y0), _) = RECT;
        (Vec2::new(x0, y0) - m.from) * m.s + m.to
    }

    /// Printable area of the sheet above, from the margins: x 5 to 286, y 8 to 207.
    fn printable_min() -> Vec2 {
        Vec2::new(MARGINS[0], MARGINS[1])
    }

    fn printable_centre() -> Vec2 {
        Vec2::new((MARGINS[0] + 297.0 - MARGINS[2]) / 2.0, (MARGINS[1] + 210.0 - MARGINS[3]) / 2.0)
    }

    #[test]
    fn centred_extents_sit_on_the_printable_centre_at_1_to_1() {
        let d = drawing(|p| p.center = true);
        let m = map(&d, json!({}));
        assert_eq!(m.s, 1.0);
        // The rectangle is 200 x 110: its lower-left corner is half of that from the centre.
        let want = printable_centre() - Vec2::new(100.0, 55.0);
        assert!(rect_min_on_sheet(&m).dist(want) < 1e-9, "corner at {:?}, want {want:?}", rect_min_on_sheet(&m));
    }

    #[test]
    fn extents_that_are_not_centred_sit_at_the_plot_offset() {
        let d = drawing(|p| {
            p.center = false;
            p.plot_offset = [12.0, 7.0];
        });
        let m = map(&d, json!({}));
        let want = printable_min() + Vec2::new(12.0, 7.0);
        assert!(rect_min_on_sheet(&m).dist(want) < 1e-9, "corner at {:?}, want {want:?}", rect_min_on_sheet(&m));
        // No offset saved: the printable corner.
        let d = drawing(|p| p.center = false);
        assert!(rect_min_on_sheet(&map(&d, json!({}))).dist(printable_min()) < 1e-9);
    }

    /// Scale to fit placed the extents on the printable centre whatever the flag said.
    #[test]
    fn fitted_extents_follow_the_centre_flag_too() {
        let fit = (281.0_f64 / 200.0).min(199.0 / 110.0);
        let d = drawing(|p| {
            p.scale_to_fit = true;
            p.center = true;
        });
        let m = map(&d, json!({}));
        assert!((m.s - fit).abs() < 1e-9, "scale {}", m.s);
        let want = printable_centre() - Vec2::new(100.0, 55.0) * fit;
        assert!(rect_min_on_sheet(&m).dist(want) < 1e-9, "corner at {:?}, want {want:?}", rect_min_on_sheet(&m));
        let d = drawing(|p| {
            p.scale_to_fit = true;
            p.center = false;
            p.plot_offset = [2.0, 1.0];
        });
        let want = printable_min() + Vec2::new(2.0, 1.0);
        assert!(rect_min_on_sheet(&map(&d, json!({}))).dist(want) < 1e-9);
    }

    /// The saved offset is in millimetres (DXF groups 46 and 47), also when the paper units are inches.
    #[test]
    fn the_plot_offset_is_in_millimetres() {
        let d = drawing(|p| {
            p.paper_mm = Some(false);
            p.margins_mm = [25.4, 25.4, 25.4, 25.4];
            p.center = false;
            p.plot_offset = [12.7, 6.35];
        });
        // Paper units are inches: the printable corner is one inch in, the offset 12.7 and 6.35 mm, 0.5 and 0.25 inch.
        let m = map(&d, json!({}));
        let want = Vec2::new(1.0 + 0.5, 1.0 + 0.25);
        assert!(rect_min_on_sheet(&m).dist(want) < 1e-9, "corner at {:?}, want {want:?}", rect_min_on_sheet(&m));
    }

    /// Explicit options still win over the saved setup.
    #[test]
    fn explicit_options_override_the_saved_centring() {
        let d = drawing(|p| p.center = true);
        let m = map(&d, json!({"center": false, "offset": [10.0, 20.0]}));
        assert!(rect_min_on_sheet(&m).dist(printable_min() + Vec2::new(10.0, 20.0)) < 1e-9);
        let d = drawing(|p| p.center = false);
        let m = map(&d, json!({"center": true}));
        assert!(rect_min_on_sheet(&m).dist(printable_centre() - Vec2::new(100.0, 55.0)) < 1e-9);
    }

    /// An explicit offset with no `center` is placed at that offset whatever the saved centring is;
    /// `center: true` keeps the sheet centred, and a saved offset gives way to the call's.
    #[test]
    fn an_offset_without_center_wins_over_the_saved_centring() {
        let want = printable_min() + Vec2::new(10.0, 20.0);
        let d = drawing(|p| p.center = true);
        let m = map(&d, json!({"offset": [10.0, 20.0]}));
        assert!(rect_min_on_sheet(&m).dist(want) < 1e-9, "corner at {:?}, want {want:?}", rect_min_on_sheet(&m));
        let m = map(&d, json!({"center": true, "offset": [10.0, 20.0]}));
        let centred = printable_centre() - Vec2::new(100.0, 55.0);
        assert!(rect_min_on_sheet(&m).dist(centred) < 1e-9, "center: true stays centred, got {:?}", rect_min_on_sheet(&m));
        let d = drawing(|p| {
            p.center = false;
            p.plot_offset = [12.0, 7.0];
        });
        let m = map(&d, json!({"offset": [10.0, 20.0]}));
        assert!(rect_min_on_sheet(&m).dist(want) < 1e-9, "the call's offset beats the saved one");
        let d = drawing(|p| p.center = true);
        let m = map(&d, json!({}));
        assert!(rect_min_on_sheet(&m).dist(centred) < 1e-9, "no option keeps the saved centring");
    }

    /// The plain 1:1 plot of stored extents and Display, Limits and View keep the layout's
    /// own origin whatever the centre flag and offset say.
    #[test]
    fn the_plain_plot_and_the_other_plot_areas_stay_unplaced() {
        let d = drawing(|p| {
            p.center = true;
            p.plot_offset = [12.0, 7.0];
        });
        let m = map(&d, json!({"fit": false}));
        assert_eq!((m.s, m.from, m.to), (1.0, Vec2::ZERO, Vec2::ZERO), "fit: false without a scale is the plain plot");
        let layout = drawing(|p| {
            p.plot_area = "layout".into();
            p.center = true;
            p.plot_offset = [12.0, 7.0];
        });
        let m = map(&layout, json!({}));
        assert_eq!((m.s, m.from, m.to), (1.0, Vec2::ZERO, Vec2::new(7.0, 12.0)));
        for area in ["display", "limits", "view"] {
            let d = drawing(|p| {
                p.plot_area = area.into();
                p.center = true;
                p.plot_offset = [12.0, 7.0];
            });
            let m = map(&d, json!({}));
            assert_eq!((m.s, m.from, m.to), (1.0, Vec2::ZERO, Vec2::ZERO), "plot area {area}");
        }
    }

    /// Model's saved page setup places its plot with the same centring and plot offset rule as a
    /// layout's saved window or extents: an explicit offset without a `center` is used instead of
    /// the saved one, and the saved offset is in millimetres.
    #[test]
    fn a_saved_model_page_places_the_plot_at_its_plot_offset() {
        let mut d = Drawing::new_metric();
        d.add(&Space::Model, Common::default(), EntityKind::Line(Line { a: Vec3::new(30.0, 40.0, 0.0), b: Vec3::new(230.0, 150.0, 0.0) })).unwrap();
        d.model_page = Some(PageSetup {
            paper: "ISO A3 (297.00 x 420.00 MM)".into(),
            width_mm: 297.0,
            height_mm: 420.0,
            landscape: true,
            margins_mm: MARGINS,
            plot_area: "extents".into(),
            scale_to_fit: true,
            center: false,
            plot_offset: [12.0, 7.0],
            ..PageSetup::default()
        });
        let sheet_of = |opts: serde_json::Value| sheet(&d, &Space::Model, &PdfOptions::from_json(&opts)).unwrap();
        let page = page_for(&d, &Space::Model, &PdfOptions::from_json(&json!({}))).unwrap();
        let printable_min = Sheet::from_page(&page, paper::page_unit_mm(&d, &page)).printable.min;
        // Not centred: the plot area's corner sits at the printable corner plus the saved offset.
        let saved = sheet_of(json!({}));
        assert!(!o_center(&d, json!({})), "the saved centring is off");
        assert!(
            saved.map.to.dist(printable_min + Vec2::new(12.0, 7.0)) < 1e-9,
            "the saved offset: {:?}, want {:?}",
            saved.map.to,
            printable_min + Vec2::new(12.0, 7.0)
        );
        // An explicit offset without `center` wins over the saved offset.
        let explicit = sheet_of(json!({"offset": [20.0, 30.0]}));
        assert!(explicit.map.to.dist(printable_min + Vec2::new(20.0, 30.0)) < 1e-9, "the call's offset: {:?}", explicit.map.to);
        // `center: true` keeps the sheet centred despite the saved offset.
        let centred = sheet_of(json!({"center": true}));
        let sheet = Sheet::from_page(&page, paper::page_unit_mm(&d, &page));
        assert!(centred.map.to.dist(sheet.printable.center()) < 1e-9, "centred at {:?}", centred.map.to);
    }

    /// Whether the resolved options for `opts` centre the plot.
    fn o_center(d: &Drawing, opts: serde_json::Value) -> bool {
        with_saved_setup(d, &Space::Model, &PdfOptions::from_json(&opts)).center.unwrap_or(true)
    }
}
