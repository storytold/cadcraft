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

use crate::{IoError, Result};

mod fonts;
mod outline;

/// PDF points per millimetre.
const PT_PER_MM: f64 = 72.0 / 25.4;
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
            model_view: None,
        }
    }
}

impl PdfOptions {
    /// Parse `{paper?, width?, height?, landscape?, fit?, scale?, center?, offset?: [x,y] mm,
    /// lineweights?, compress?, title?, window?: [[x1, y1], [x2, y2]], twist?: degrees (with a
    /// window, the view it is square to), plotArea?, margins?: [l, b, r, t] (mm),
    /// hyperlinks?: bool, plotTransparency?: bool, modelView?: {twist: radians, center: [x, y]}}`.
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

/// [`plot`], also returning the dashed runs its pages drew continuous because of a dash limit
/// ([`cadcraft_render::DisplayList::undashed`]).
pub fn plot_noted(d: &Drawing, space: &Space, opts: &Value) -> Result<(Vec<u8>, usize)> {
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

/// [`pdf`], also returning the dashed runs it drew continuous because of a dash limit
/// ([`cadcraft_render::DisplayList::undashed`]).
pub fn pdf_noted(d: &Drawing, space: &Space, o: &PdfOptions) -> Result<(Vec<u8>, usize)> {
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

/// [`pdf_items`], also returning the dashed runs its pages drew continuous because of a dash
/// limit ([`cadcraft_render::DisplayList::undashed`]).
pub fn pdf_items_noted(d: &Drawing, items: &[(Space, PdfOptions)], o: &PdfOptions) -> Result<(Vec<u8>, usize)> {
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
/// and dropped before the next. Also the dashed runs the pages drew continuous because of a dash
/// limit ([`cadcraft_render::DisplayList::undashed`]).
fn write_pdf(d: &Drawing, items: &[(Space, PdfOptions)], o: &PdfOptions, text_as_geometry: bool) -> std::result::Result<(Vec<u8>, usize), Failure> {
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
        let mut undashed = 0usize;
        for (s, po) in items {
            // Once the budget is spent no link is built (scanned and cloned) for later pages.
            let mut page = sheet(drawn, s, po, if annotations_left == 0 { &links[..0] } else { &links })?;
            // Only targets `write_page` accepts count against the budget.
            page.links.retain(|(_, url)| uri(url).is_some());
            page.links.truncate(annotations_left);
            annotations_left -= page.links.len();
            let doc = writer.document_mut();
            // Groups are added to the document, so they must exist before the page starts.
            groups.add(doc, d, &page.layers);
            write_page(doc, &page, &groups, &mut fonts, &mut images, o.portrait_media)?;
            undashed = undashed.saturating_add(page.list.undashed);
        }
        if items.len() == 1 && !groups.ids.is_empty() {
            writer.document_mut().set_optional_content_page_mode(true);
        }
        Ok((writer.finish()?, undashed))
    })
}

/// The PDF layers (optional content groups) of a file: one per drawing layer used, shared by
/// all pages, at most [`MAX_LAYERS`].
#[derive(Default)]
struct Groups {
    ids: std::collections::HashMap<u32, OcgId>,
}

impl Groups {
    /// Add groups for the drawing layers in `layers` that don't have one yet, named after the
    /// layer and visible when the layer is on in `d`, the drawing as given (not the copy that
    /// turns layers that are off on to plot them).
    fn add(&mut self, doc: &mut kr::Document, d: &Drawing, layers: &[u32]) {
        for l in layers {
            if self.ids.len() >= MAX_LAYERS || self.ids.contains_key(l) {
                continue;
            }
            let Some(layer) = d.layers.get(*l as usize) else { continue };
            let name: String = layer.name.chars().take(MAX_LAYER_NAME).collect();
            let id = doc.add_optional_content_group(name, layer.on);
            self.ids.insert(*l, id);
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
        // A layout is plotted over its own sheet: only its saved window applies, not one in the options.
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

/// Plot one space.
fn sheet(d: &Drawing, space: &Space, o: &PdfOptions, links_to: &[(Handle, String)]) -> Result<SheetPage> {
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
    let mut ropts = cadcraft_render::Options {
        transparency: o.plot_transparency.unwrap_or(page.plot_transparency),
        tolerance: 0.001,
        coarser_hatches: COARSER_HATCHES,
        min_dash: 0.0,
        text: true,
        linetypes: true,
        fill: true,
        lineweights,
        view_height: 0.0,
        plot_style_table,
        plot_scale: 1.0,
        view: None,
        on_screen: false,
        skip_viewport: None,
        cancel: None,
        clip_frames: false,
        view_twist: 0.0,
        view_center: Vec2::ZERO,
    };
    // A model plot shows the saved view, twist included, as AutoCAD plots it.
    let twist = if matches!(space, Space::Model) { plot_view_twist(d, o) } else { None };
    if let Some((t, c)) = twist {
        ropts.view_twist = t;
        ropts.view_center = c;
    }
    let k = unit_mm * PT_PER_MM;
    let window = o.window.filter(|w| !w.is_empty());
    let window_twist = window_turn(o, twist);
    let window_bounds = window.map(|w| turned_bounds(w, window_twist));
    let fit = o.fit.unwrap_or(matches!(space, Space::Model));
    // The scale is fitted to the turned bounds, so the estimate is too.
    let estimate_bounds = window_bounds.unwrap_or_else(|| turned_bounds(d.extents(space), twist));
    let est = plot_scale(&estimate_bounds, &sheet, fit, o.scale);
    let tol = TOLERANCE_MM / unit_mm / est.max(1e-300);
    let tolerance = if tol.is_finite() && tol > 0.0 { tol } else { ropts.tolerance };
    // Relative point sizes follow the plotted window (else the extents).
    let view_height = window.map(|w| w.height()).unwrap_or(0.0);
    // Fitted to the extents, the scale is only known once the list is built: a layout's pens stay 1:1.
    let pen_scale = if fit && window.is_none() { 1.0 } else { est };
    let list = cadcraft_render::build_plot(d, space, &cadcraft_render::Options { tolerance, view_height, plot_scale: pen_scale, ..ropts });
    let b = window_bounds.unwrap_or(list.bounds);
    let s = plot_scale(&b, &sheet, fit, o.scale);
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
    // The layers drawn on, in order of first use.
    let mut layers: Vec<u32> = Vec::new();
    if o.layers {
        let mut seen = std::collections::HashSet::new();
        for l in &list.prim_layers {
            if (*l as usize) < d.layers.len() && layers.len() < MAX_LAYERS && seen.insert(*l) {
                layers.push(*l);
            }
        }
    }
    // Under a twist a world window on the sheet is a parallelogram: clip to it
    // (intersected with the printable area), as PNG blanks to it. Computed
    // before links so annotations outside it are dropped too.
    let clip_poly = match (window_twist, window) {
        (Some((t, c)), Some(w)) => {
            let poly: Vec<Vec2> = w.corners().iter().map(|p| (c + (*p - c).rotate(t) - map.from) * map.s + map.to).collect();
            let clipped = clip_polygon_rect(poly, &sheet.printable);
            Some(if clipped.is_empty() { vec![sheet.printable.min * k; 3] } else { clipped.iter().map(|p| *p * k).collect() })
        }
        _ => None,
    };
    let links = links(&list, &map, &clip_pt, clip_poly.as_deref(), links_to);
    Ok(SheetPage { media, half_turn, list, map, clip_pt, clip_poly, layers, links, label: sheet_name(space) })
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
/// clipped to the plot area.
fn links(
    list: &cadcraft_render::DisplayList,
    map: &Map,
    clip_pt: &Bounds2,
    clip_poly: Option<&[Vec2]>,
    links: &[(Handle, String)],
) -> Vec<(Bounds2, String)> {
    if links.is_empty() {
        return Vec::new();
    }
    // Membership by handle, built once, so scanning primitives is O(primitives) rather than
    // O(primitives × links): otherwise the two counts multiply into excessive work (CWE-407).
    let linked: std::collections::HashSet<Handle> = links.iter().map(|(h, _)| *h).collect();
    let mut areas: std::collections::HashMap<Handle, Bounds2> = std::collections::HashMap::new();
    for p in &list.prims {
        if matches!(p.kind, Kind::Infinite { .. }) || !linked.contains(&p.handle) {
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
        let visible = clip_poly.is_none_or(|poly| rect_poly_intersect(&r, poly));
        if visible && r.min.x < r.max.x && r.min.y < r.max.y {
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
    let turned = portrait_media && w > h;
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
        let want = list.prim_layers.get(i).and_then(|l| groups.ids.get(l)).copied();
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
        let w = f64::from(prim.lw) * PT_PER_MM;
        let w = if w.is_finite() && w > 0.0 { w.min(100.0) } else { 0.0 };
        let m = Mark { rgb, t, w };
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
    // it still shows its edge; the page clip then cuts the stroke exactly.
    let reach = p.clip_pt.expand(m.w + 1.0);
    let Some(pts) = polyline_points(prim, raw, &p.map, &reach) else { return };
    if pts.len() < 2 {
        return;
    }
    // With a vertex out of range, keep the pieces inside that widened area.
    let runs = if pts.iter().all(|q| coord(*q).is_some()) { vec![pts] } else { clip::clip_polyline(&pts, &reach) };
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
    let mapped: Vec<Vec2> = raw.iter().map(|q| p.map.pt(*q)).collect();
    // With a vertex out of range, keep the parts inside the plot area.
    let tris = if mapped.iter().all(|q| coord(*q).is_some()) { mapped } else { clip::clip_triangles(&mapped, &p.clip_pt) };
    let tris: Vec<[outline::Pt; 3]> = tris.as_chunks::<3>().0.iter().filter_map(|[a, b, c]| Some([coord(*a)?, coord(*b)?, coord(*c)?])).collect();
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

/// Write one glyph as text in its embedded font: font size 1, placed by the glyph's matrix (one
/// em along each axis). A glyph whose matrix is out of range or collapses is left out.
fn glyph(s: &mut Surface<'_>, font: kr::text::Font, t: &cadcraft_render::PlotText, map: &Map, clip_pt: &Bounds2, rgb: Rgb, transparency: u8) {
    let k = map.s * map.k;
    let g = &t.glyph;
    let pt = map.pt(g.origin);
    // Why: cull against the shaped `PlotText::bounds` rather than `g.origin` so wide or rotated
    // glyphs whose origin sits just outside `clip_pt` are kept whenever their ink enters the clip.
    if t.bounds.is_empty() {
        if !clip_pt.contains(pt) {
            return;
        }
    } else {
        let glyph_pt = Bounds2::from_points(t.bounds.corners().map(|c| map.pt(c)));
        if !clip_pt.intersects(&glyph_pt) {
            return;
        }
    }
    let (Some((a, b)), Some((c, d)), Some((e, f))) = (coord(g.x * k), coord(g.y * k), coord(pt)) else { return };
    let det = a * d - b * c;
    if !det.is_finite() || det == 0.0 {
        return;
    }
    let text = format!("{}{}", g.ch, t.joined);
    let glyphs = [KrillaGlyph::new(GlyphId::new(u32::from(g.gid)), 0.0, 0.0, 0.0, 0.0, 0..text.len(), None)];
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
    use cadcraft_doc::{Common, EntityKind, Layout, Line};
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
        sheet(d, &Space::Paper("L1".into()), &PdfOptions::from_json(&opts), &[]).unwrap().map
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
        let plain = sheet(&d, &Space::Model, &PdfOptions::from_json(&o), &[]).unwrap();
        assert!((plain.map.s - 2.77).abs() < 1e-9, "unrotated fit {}", plain.map.s);
        // A live 90-degree twist swaps the extents to 50 x 100, fitted by height at 1.9 mm/unit.
        let mut turned = o.clone();
        turned["modelView"] = json!({"twist": std::f64::consts::FRAC_PI_2, "center": [0.0, 0.0]});
        let live_turned = sheet(&d, &Space::Model, &PdfOptions::from_json(&turned), &[]).unwrap();
        assert!((live_turned.map.s - 1.9).abs() < 1e-9, "live twisted fit {}", live_turned.map.s);
        // With the saved first tile twisted, an explicit live untwisted view wins over it.
        d.vports.push(cadcraft_doc::VportConfig {
            name: cadcraft_doc::VportConfig::ACTIVE.into(),
            tiles: vec![cadcraft_doc::VportTile { twist: std::f64::consts::FRAC_PI_2, center: Vec2::ZERO, ..Default::default() }],
        });
        let saved = sheet(&d, &Space::Model, &PdfOptions::from_json(&o), &[]).unwrap();
        assert!((saved.map.s - 1.9).abs() < 1e-9, "saved twisted fit {}", saved.map.s);
        let mut live_plain = o.clone();
        live_plain["modelView"] = json!({"twist": 0.0, "center": [0.0, 0.0]});
        let live = sheet(&d, &Space::Model, &PdfOptions::from_json(&live_plain), &[]).unwrap();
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
        let p = sheet(&d, &Space::Model, &PdfOptions::from_json(&o), &links_to).unwrap();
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
        let p = sheet(&d, &Space::Model, &PdfOptions::from_json(&o), &[]).unwrap();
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
        let p = sheet(&d, &Space::Model, &PdfOptions::from_json(&opts), &[]).unwrap();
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
        let p = sheet(&d, &Space::Model, &PdfOptions::from_json(&o), &[]).unwrap();
        let mm = |v: f64| v * PT_PER_MM;
        let want = Bounds2::new(Vec2::new(mm(91.5), mm(10.0)), Vec2::new(mm(205.5), mm(200.0)));
        assert!(p.clip_pt.min.dist(want.min) < 1e-6 && p.clip_pt.max.dist(want.max) < 1e-6, "clip {:?}, want {want:?}", p.clip_pt);
        // Without a window the plot area is still the whole printable area.
        let p =
            sheet(&d, &Space::Model, &PdfOptions::from_json(&json!({"paper": "A4", "landscape": true, "margins": [10, 10, 10, 10]})), &[]).unwrap();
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
        let sheet_of = |d: &Drawing, opts: serde_json::Value| sheet(d, &Space::Model, &PdfOptions::from_json(&opts), &[]).unwrap();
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
        let sheet_of = |opts: serde_json::Value| sheet(&d, &Space::Model, &PdfOptions::from_json(&opts), &[]).unwrap();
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

    /// An explicit `scale` beats a saved scale to fit, in the PDF as in the preview.
    #[test]
    fn an_explicit_scale_overrides_the_saved_scale_to_fit() {
        let d = drawing(true, 1.0);
        let m = map(&d, json!({"scale": 0.25}));
        assert!((m.s - 0.25).abs() < 1e-12, "{}", m.s);
        assert!(m.from.dist(Vec2::new(428.0, 297.0)) < 1e-9 && m.to.dist(Vec2::new(148.5, 105.0)) < 1e-9, "still placed: {:?} {:?}", m.from, m.to);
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
        sheet(d, &Space::Paper("L1".into()), &PdfOptions::from_json(&opts), &[]).unwrap().map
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
        let sheet_of = |opts: serde_json::Value| sheet(&d, &Space::Model, &PdfOptions::from_json(&opts), &[]).unwrap();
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
