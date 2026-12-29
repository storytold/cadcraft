//! -PLOT and -PAGESETUP typed at the command line: the plot and page setup options asked one
//! question at a time, so a script or an AutoLISP `(command …)` can set a layout's paper and plot
//! it without a dialog.
//!
//! Both are a prompt sequence over the `plot` and `pagesetup` command bodies: the answers become
//! those commands' JSON parameters and nothing here plots or stores by itself. An answer the
//! engine cannot honour (an upside-down plot, a shaded plot, a named page setup…) is refused with
//! a message and the question is asked again, so nothing is accepted without effect. Nothing
//! changes before the last question is answered: Esc leaves the drawing and the disk as they were.

use cadcraft_doc::{Orientation, PageSetup, PlotOutput, PlotterConfig, Space};
use cadcraft_geom::{Bounds2, Vec2};
use serde_json::{Map, Value, json};

use super::super::plotters::{
    custom_paper, device_names, device_paper, find_device, has_area, landscape_margins, named_device, path_refusal, plot_options, portrait_margins,
    screen_twist, sheet_window,
};
use super::prompts::current_layout;
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

/// The Model tab's name, as a layout answer and in the default file name.
const MODEL: &str = "Model";

/// The name of "no output device", as page setups store it.
const NO_DEVICE: &str = "None";

/// Keyword-only questions (Yes/No and the like): no text, number or point is an answer.
const KW: Accept = Accept { point: false, number: false, text: false, select: false, enter: true };

/// A value typed as text beside a keyword (a scale, an offset): a space ends it, as it ends a
/// number, so the answers of one script line stay apart.
const VALUE: Accept = Accept { point: false, number: true, text: true, select: false, enter: true };

/// The answers to a Yes/No question.
const YES_NO: &[&str] = &["Yes", "No"];

/// The largest plot offset the plotter takes, in millimetres.
const MAX_OFFSET_MM: f64 = cadcraft_render::paper::MAX_PLOT_OFFSET_MM;

/// Which command the questions belong to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// -PLOT: asks, then plots to a file.
    Plot,
    /// -PAGESETUP: asks, then stores the answers as the layout's page setup.
    PageSetup,
}

/// The question being asked.
#[derive(Clone, Copy, PartialEq)]
enum Ask {
    /// Every option in turn, or only the layout, the device and the file.
    Detailed,
    /// Which tab to plot or set up.
    Layout,
    /// A named page setup to plot with (the short form only).
    SetupName,
    /// The output device.
    Device,
    /// The paper size.
    Paper,
    /// Inches or millimetres, for the scale and the offset.
    Units,
    /// Portrait or landscape.
    Orientation,
    /// Whether the plot is turned upside down.
    UpsideDown,
    /// What part of the drawing is plotted.
    Area,
    /// The plot window's lower left corner.
    WindowFirst,
    /// The plot window's upper right corner, with the lower left one.
    WindowSecond(Vec2),
    /// The named view to plot.
    View,
    /// Fit to the paper, or plotted units per drawing unit.
    Scale,
    /// Where the plot sits on the paper.
    Offset,
    /// Whether a plot style table applies.
    Styles,
    /// Which plot style table.
    Table,
    /// Whether lineweights are plotted.
    Lineweights,
    /// Whether lineweights scale with the plot scale (a layout only).
    ScaleLineweights,
    /// How 3D views are shaded (the Model tab only).
    Shade,
    /// Whether paper space is plotted before the viewports (a layout only).
    PaperSpaceFirst,
    /// Whether paper space objects hide what is behind them (a layout only).
    HidePaperSpace,
    /// The file the plot is written to.
    File,
    /// Whether the answers become the layout's page setup.
    Save,
    /// Whether to plot.
    Proceed,
}

/// The part of the drawing a plot covers.
#[derive(Clone, Copy, PartialEq)]
enum Area {
    /// What the model view shows.
    Display,
    /// Everything drawn.
    Extents,
    /// The drawing limits.
    Limits,
    /// A layout's sheet.
    Layout,
    /// A rectangle of model space, by two corners, square to a view turned by this twist
    /// (degrees); or one of a layout's sheet, unturned.
    Window(Vec2, Vec2, f64),
}

/// A plot scale as answered.
#[derive(Clone, Copy, PartialEq)]
enum Scale {
    /// The plot area fills the printable area.
    Fit,
    /// Plotted units (in the answered paper units) per drawing unit.
    Ratio(f64),
}

/// Where a plot sits on its paper.
#[derive(Clone, Copy, PartialEq)]
enum Offset {
    /// Centred on the printable area.
    Center,
    /// From the sheet corner for Layout, otherwise the printable corner, in the answered paper units.
    At(f64, f64),
}

/// What has been answered so far. `None` is a question not answered or answered with Enter: the
/// default shown at the question then applies.
#[derive(Default)]
struct Answers {
    /// The tab: `Model` or a layout's name as the drawing spells it.
    layout: Option<String>,
    /// The device's name as its configuration spells it, or `None` for no device.
    device: Option<String>,
    /// The paper's name as the device (or the standard list) spells it.
    paper: Option<String>,
    /// Paper units: millimetres (`true`) or inches.
    millimeters: Option<bool>,
    /// Landscape (`true`) or portrait.
    landscape: Option<bool>,
    /// The plot area.
    area: Option<Area>,
    /// The plot scale.
    scale: Option<Scale>,
    /// The plot offset.
    offset: Option<Offset>,
    /// Whether a plot style table applies at all.
    styles: Option<bool>,
    /// The plot style table; `None` (the name) for no table.
    table: Option<String>,
    /// Whether lineweights are plotted.
    lineweights: Option<bool>,
    /// The output file.
    path: Option<String>,
    /// Store the answers as the layout's page setup.
    save: bool,
}

/// -PLOT and -PAGESETUP: the questions, in the order a script answers them.
///
/// -PLOT asks whether to go through every option. If so: the layout, the device, the paper, the
/// paper units, the orientation, upside down or not, the plot area (with a window's corners or a
/// view's name), the scale, the offset, plot styles and their table, lineweights, then on the
/// Model tab the shade plot setting and on a layout lineweight scaling, paper space first and
/// hiding paper space objects. If not: the layout, a page setup name and the device. Both end
/// with the file name, whether to save the answers to the page setup and whether to plot.
///
/// -PAGESETUP asks the layout and then the same options as the long form on a layout, and stores
/// them.
pub(super) struct PlotM {
    /// -PLOT or -PAGESETUP.
    form: Form,
    /// The question asked now.
    ask: Ask,
    /// Every option is asked (the long form).
    detailed: bool,
    /// The last question's answer: plot.
    proceed: bool,
    /// The answers so far.
    a: Answers,
}

/// A refusal that asks the question again with `msg` on the command line.
fn refuse(msg: impl Into<String>) -> EngineError {
    EngineError::Other(msg.into())
}

/// An engine error as one command-line message, without the `invalid parameters for …` lead.
fn told(e: EngineError) -> String {
    match e {
        EngineError::BadParams { msg, .. } => msg,
        other => other.to_string(),
    }
}

/// The text typed at a name question; `None` for Enter, which takes the default.
fn typed(i: &Input) -> Option<String> {
    match i {
        Input::Text(t) | Input::Keyword(t) => Some(t.trim().to_string()).filter(|t| !t.is_empty()),
        _ => None,
    }
}

/// The keyword chosen at a keyword question; `None` for Enter. Anything else is not an answer.
fn keyword(i: &Input) -> Result<Option<&str>> {
    match i {
        Input::Enter => Ok(None),
        Input::Keyword(k) => Ok(Some(k.as_str())),
        _ => Err(refuse("Invalid option keyword.")),
    }
}

/// The answer to a Yes/No question, Enter giving `default`.
fn yes_no(i: &Input, default: bool) -> Result<bool> {
    Ok(keyword(i)?.map_or(default, |k| k == "Yes"))
}

/// The default of a Yes/No question, as shown.
fn yes_no_text(v: bool) -> &'static str {
    if v { "Yes" } else { "No" }
}

/// The `plotArea` and `window` parameters of an area answered for a layout.
fn layout_area_params(area: Option<Area>) -> Vec<(&'static str, Value)> {
    match area {
        Some(Area::Layout) => vec![("plotArea", json!("layout"))],
        Some(Area::Extents) => vec![("plotArea", json!("extents"))],
        Some(Area::Window(a, b, _)) => vec![("plotArea", json!("window")), ("window", json!([[a.x, a.y], [b.x, b.y]]))],
        _ => Vec::new(),
    }
}

/// A scale typed as `plotted=drawing` (or `plotted:drawing`), two positive numbers: plotted
/// units per drawing unit.
fn parse_ratio(t: &str) -> Option<f64> {
    let (a, b) = t.split_once(['=', ':'])?;
    let a: f64 = a.trim().parse().ok()?;
    let b: f64 = b.trim().parse().ok()?;
    let r = a / b;
    (a > 0.0 && b > 0.0 && r.is_finite() && r > 0.0).then_some(r)
}

/// A number as the prompts show it: up to six decimals, without trailing zeros.
fn number_text(v: f64) -> String {
    let t = format!("{v:.6}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A scale as its question shows and takes it: `1=50`, `2=1`.
fn ratio_text(r: f64) -> String {
    if r >= 1.0 { format!("{}=1", number_text(r)) } else { format!("1={}", number_text(1.0 / r)) }
}

/// An offset typed as `x,y`.
fn parse_offset(t: &str) -> Option<(f64, f64)> {
    let (x, y) = t.split_once(',')?;
    let x: f64 = x.trim().parse().ok()?;
    let y: f64 = y.trim().parse().ok()?;
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

/// Whether two paper names are the same paper: the same text, or the same standard size.
fn same_paper(a: &str, b: &str) -> bool {
    let standard = |n: &str| cadcraft_render::paper_size(n).map(|p| p.name);
    a.trim().eq_ignore_ascii_case(b.trim()) || standard(a).is_some_and(|n| standard(b) == Some(n))
}

/// Millimetres per paper unit of the sheet a Model plot with the resolved options `opts` draws
/// on: the plotter reads it from the paper, so a device's paper given by size is a millimetre
/// sheet and a standard size named alone has its own units.
fn model_sheet_unit_mm(d: &cadcraft_doc::Drawing, opts: &Value) -> f64 {
    let mut page = cadcraft_render::paper::model_page(d);
    if let Some(ps) = opts.get("paper").and_then(Value::as_str).and_then(cadcraft_render::paper_size) {
        page.paper = ps.name.into();
    }
    let size = |k: &str| opts.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0);
    if let (Some(w), Some(h)) = (size("width"), size("height")) {
        page.paper = format!("User ({w:.2} x {h:.2} MM)");
    }
    cadcraft_render::paper::model_unit_mm(&page)
}

impl PlotM {
    /// -PLOT, at its first question.
    pub(super) fn plot() -> Self {
        PlotM { form: Form::Plot, ask: Ask::Detailed, detailed: false, proceed: true, a: Answers::default() }
    }

    /// -PAGESETUP, at its first question.
    pub(super) fn page_setup() -> Self {
        PlotM { form: Form::PageSetup, ask: Ask::Layout, detailed: true, proceed: false, a: Answers::default() }
    }

    /// The tab the questions are about: the answered one, else the current tab (-PLOT) or the
    /// current layout, else the first one (-PAGESETUP, which has nothing to store on Model).
    fn tab(&self, s: &Session) -> Option<String> {
        self.a.layout.clone().or_else(|| match self.form {
            Form::Plot => Some(s.layout_space().tab_name().to_string()),
            Form::PageSetup => current_layout(s),
        })
    }

    /// The stored page setup of the tab; `None` on the Model tab, which stores none.
    fn page(&self, s: &Session) -> Option<PageSetup> {
        let tab = self.tab(s)?;
        s.try_doc()?.layout(&tab).map(|l| l.page.clone())
    }

    /// Whether the tab is a layout.
    fn on_layout(&self, s: &Session) -> bool {
        self.page(s).is_some()
    }

    /// The device's name: the answered one, else the page setup's, else none.
    fn device_name(&self, s: &Session) -> String {
        self.a.device.clone().or_else(|| self.page(s).map(|p| p.device)).filter(|d| !d.trim().is_empty()).unwrap_or_else(|| NO_DEVICE.into())
    }

    /// The device's configuration; `None` for no device or one that is gone.
    fn device(&self, s: &Session) -> Option<PlotterConfig> {
        find_device(&self.device_name(s))
    }

    /// Whether the layout keeps a sheet of the user's own size on the device answered (#4080): a
    /// device that writes a file keeps it unless a paper is named, as a page setup does when it
    /// changes device.
    fn keeps_custom(&self, s: &Session) -> bool {
        match (self.page(s), self.device(s)) {
            (Some(p), Some(d)) => self.a.paper.is_none() && !d.system && custom_paper(find_device(&p.device).as_ref(), &p),
            _ => false,
        }
    }

    /// The paper Enter takes: the page setup's while the device has it (or keeps its own size),
    /// else the device's default paper; without a device, the page setup's.
    fn default_paper(&self, s: &Session) -> Option<String> {
        if self.keeps_custom(s) {
            return self.page(s).map(|p| p.paper);
        }
        match (self.device(s), self.page(s)) {
            (Some(d), Some(p)) => device_paper(&d, &p.paper).or_else(|| d.default_paper()).map(|pp| pp.name.clone()),
            (Some(d), None) => d.default_paper().map(|pp| pp.name.clone()),
            (None, Some(p)) => Some(p.paper),
            (None, None) => None,
        }
    }

    /// The paper: answered, else the default.
    fn paper_name(&self, s: &Session) -> Option<String> {
        self.a.paper.clone().or_else(|| self.default_paper(s))
    }

    /// Whether a change of device gives the page's own paper another sheet or other margins than
    /// the page has: a page setup that changes device takes the new device's paper of that name,
    /// so a plot must take it too.
    fn device_replaces_paper(&self, s: &Session, page: &PageSetup) -> bool {
        if self.keeps_custom(s) {
            return false;
        }
        let Some(dev) = self.device(s).filter(|d| !page.device.eq_ignore_ascii_case(&d.name)) else { return false };
        let Some(paper) = device_paper(&dev, &page.paper) else { return false };
        // The page's margins are on the sheet as it lies; the paper's on its portrait sheet.
        let margins = if page.landscape { portrait_margins(page.margins_mm) } else { page.margins_mm };
        let differs = |a: f64, b: f64| (a - b).abs() > 1e-6;
        differs(paper.width, page.width_mm) || differs(paper.height, page.height_mm) || paper.margins.iter().zip(margins).any(|(a, b)| differs(*a, b))
    }

    /// The paper to pass on: the answered one, or the default when it is not the paper the page
    /// setup already has (a device without that paper, or the Model tab), or when a change of
    /// device gives that paper other margins. A page that keeps its paper is not given it again,
    /// so it keeps its margins.
    fn paper_to_send(&self, s: &Session) -> Option<String> {
        let paper = self.paper_name(s)?;
        let kept = self.a.paper.is_none() && self.page(s).is_some_and(|p| same_paper(&p.paper, &paper) && !self.device_replaces_paper(s, &p));
        (!kept).then_some(paper)
    }

    /// The margins of a layout that keeps its paper while its orientation turns, on the turned
    /// sheet: a page setup turns them with the sheet, so a plot does too. `None` when nothing
    /// turns or the paper is passed on (its margins then come with it).
    fn turned_margins(&self, s: &Session) -> Option<[f64; 4]> {
        let page = self.page(s)?;
        let landscape = self.landscape(s);
        if landscape == page.landscape || self.paper_to_send(s).is_some() {
            return None;
        }
        Some(if landscape { landscape_margins(page.margins_mm) } else { portrait_margins(page.margins_mm) })
    }

    /// The paper units Enter takes: the layout's while it keeps its paper, else the paper's own
    /// (inches for the inch sizes, millimetres for the others).
    fn default_millimeters(&self, s: &Session) -> bool {
        let paper = self.paper_name(s);
        if let (Some(page), Some(name), Ok(d)) = (self.page(s), paper.as_deref(), s.doc())
            && same_paper(&page.paper, name)
        {
            return cadcraft_render::paper::page_unit_mm(d, &page) == 1.0;
        }
        !paper.as_deref().and_then(cadcraft_render::paper_size).is_some_and(|p| p.imperial)
    }

    /// The paper units `pagesetup` leaves `page` with when it is given the answers without
    /// `paperUnits`: a standard size that is not the page's own brings millimetres when it is a
    /// millimetre size and else leaves the drawing's units; any other paper keeps the page's.
    fn implicit_millimeters(&self, s: &Session, page: &PageSetup) -> bool {
        let Ok(d) = s.doc() else { return true };
        let name = self.paper_name(s);
        let old = cadcraft_render::paper_size(&page.paper).map(|p| p.name);
        match name.as_deref().and_then(cadcraft_render::paper_size) {
            Some(new) if old != Some(new.name) => !new.imperial || cadcraft_render::paper::paper_unit_mm(d) == 1.0,
            _ => cadcraft_render::paper::page_unit_mm(d, page) == 1.0,
        }
    }

    /// Paper units: millimetres (`true`) or inches.
    fn millimeters(&self, s: &Session) -> bool {
        self.a.millimeters.unwrap_or_else(|| self.default_millimeters(s))
    }

    /// Millimetres per answered paper unit.
    fn unit_mm(&self, s: &Session) -> f64 {
        if self.millimeters(s) { 1.0 } else { 25.4 }
    }

    /// The orientation: answered, else the page setup's (the device's when the device changed,
    /// as a page setup takes it), else the device's.
    fn landscape(&self, s: &Session) -> bool {
        if let Some(l) = self.a.landscape {
            return l;
        }
        let of = |d: &PlotterConfig| d.orientation == Orientation::Landscape;
        match (self.page(s), self.device(s)) {
            (Some(p), Some(d)) if !p.device.eq_ignore_ascii_case(&d.name) && !self.keeps_custom(s) => of(&d),
            (Some(p), _) => p.landscape,
            (None, Some(d)) => of(&d),
            (None, None) => false,
        }
    }

    /// The plot area a layout's page setup stores, in lower case (`layout` unless a file said
    /// otherwise).
    fn stored_area(&self, s: &Session) -> String {
        self.page(s).map(|p| p.plot_area.to_ascii_lowercase()).filter(|a| !a.is_empty()).unwrap_or_else(|| "layout".into())
    }

    /// The scale: answered, else the layout's stored one in the answered paper units; fit on the
    /// Model tab.
    fn scale(&self, s: &Session) -> Scale {
        if let Some(sc) = self.a.scale {
            return sc;
        }
        match (self.page(s), s.doc()) {
            (Some(p), Ok(d)) if !p.scale_to_fit && p.scale.is_finite() && p.scale > 0.0 => {
                Scale::Ratio(p.scale * cadcraft_render::paper::page_unit_mm(d, &p) / self.unit_mm(s))
            }
            _ => Scale::Fit,
        }
    }

    /// Whether the plot can only be centred: an SVG plot of model space keeps its extents view,
    /// and `plot` refuses an offset for it, also 0,0.
    fn center_only(&self, s: &Session) -> bool {
        !self.on_layout(s) && self.device(s).is_some_and(|d| d.output == PlotOutput::Svg)
    }

    /// Whether the plot is of a window or the extents of a layout, answered or stored, which sit
    /// on the sheet by the page setup's centring and plot offset (#3821).
    fn places_area(&self, s: &Session) -> bool {
        if !self.on_layout(s) {
            return false;
        }
        // An answered area replaces the stored one.
        if let Some(area) = self.a.area {
            return area != Area::Layout;
        }
        if self.form == Form::PageSetup {
            // The stored placement is edited whatever device the page is set for.
            return self.page(s).is_some_and(|p| {
                let saved = cadcraft_render::paper::saved_plot(&p);
                saved.window.is_some() || saved.extents
            });
        }
        matches!(self.plotted_area(s), "Window" | "Extents")
    }

    /// Only -PAGESETUP can change a whole sheet's offset, including when switching to Layout.
    fn edits_layout_offset(&self, s: &Session) -> bool {
        self.form == Form::PageSetup && self.a.area.map_or_else(|| self.stored_area(s) == "layout", |a| a == Area::Layout)
    }

    /// The offset to store or print, in the units shown at the prompt.
    fn offset(&self, s: &Session) -> Offset {
        if let Some(o) = self.a.offset {
            return o;
        }
        if self.center_only(s) {
            return Offset::Center;
        }
        let placed = self.places_area(s);
        if let Some(p) = self.page(s) {
            // A sheet sits at the offset when the page setup stores Layout, and when Layout is
            // answered over a stored window or extents.
            let saved = cadcraft_render::paper::saved_plot(&p);
            let replaced = self.a.area == Some(Area::Layout) && (saved.window.is_some() || saved.extents);
            let whole = p.plot_area.eq_ignore_ascii_case("layout") || replaced;
            let sheet = whole && self.scale(s) != Scale::Fit && self.extension(s) != "svg";
            if !placed && !sheet && !self.edits_layout_offset(s) {
                return Offset::At(0.0, 0.0);
            }
            let unit = self.unit_mm(s);
            // A stored pair the plots refuse (a value not finite or past the limit) counts as none.
            let valid = p.plot_offset.iter().all(|v| v.is_finite() && v.abs() <= MAX_OFFSET_MM);
            let [x, y] = if valid { p.plot_offset.map(|v| v / unit) } else { [0.0; 2] };
            return if placed && p.center { Offset::Center } else { Offset::At(x, y) };
        }
        Offset::At(0.0, 0.0)
    }

    /// The `plot` / `pagesetup` parameters of an answered offset on a layout's window or extents: its
    /// centring, and its plot offset in millimetres when not centred. Empty when not answered.
    fn placement_params(&self, s: &Session, offset_key: &str) -> Vec<(&'static str, Value)> {
        if !self.places_area(s) {
            return Vec::new();
        }
        match self.a.offset {
            Some(Offset::Center) => vec![("center", json!(true))],
            Some(Offset::At(x, y)) => {
                let unit = self.unit_mm(s);
                vec![("center", json!(false)), (if offset_key == "offset" { "offset" } else { "plotOffset" }, json!([x * unit, y * unit]))]
            }
            None => Vec::new(),
        }
    }

    /// The area a plot of the layout covers, as its keyword: the plot window its page setup
    /// stores when that is a real one, its extents when that is what it stores and the device
    /// places them (#3821), else its sheet. Another stored area (display, limits) changes nothing
    /// in a plot.
    fn plotted_area(&self, s: &Session) -> &'static str {
        let window = self.page(s).is_some_and(|p| cadcraft_render::paper::saved_plot(&p).window.is_some());
        let extents = self.page(s).is_some_and(|p| cadcraft_render::paper::saved_plot(&p).extents);
        // An SVG plot of a layout places its saved window, but shows the whole sheet for saved extents.
        let svg = self.device(s).is_some_and(|d| d.output == PlotOutput::Svg);
        if window {
            "Window"
        } else if extents && !svg {
            "Extents"
        } else {
            "Layout"
        }
    }

    /// Whether the sheet of the layout the questions are about is on screen, with no viewport
    /// active: its points are then the sheet's.
    fn sheet_shown(&self, s: &Session) -> bool {
        self.tab(s).is_some_and(|tab| s.space().layout() == Some(tab.as_str()))
    }

    /// The window corners Enter takes: the plot window a layout stores, else 0,0.
    fn default_corners(&self, s: &Session) -> [Vec2; 2] {
        match self.page(s).and_then(|p| cadcraft_render::paper::saved_plot(&p).window) {
            Some(w) => [w.min, w.max],
            None => [Vec2::ZERO; 2],
        }
    }

    /// A window corner as its question shows it, in the coordinates it is typed in.
    fn corner_text(&self, s: &Session, p: Vec2) -> String {
        let p = if self.sheet_shown(s) { s.input_ucs().to_ucs(p) } else { p };
        format!("{},{}", number_text(p.x), number_text(p.y))
    }

    /// The answer to a window corner question, Enter giving `default`.
    fn corner(&self, s: &Session, i: &Input, default: Vec2) -> Result<Vec2> {
        match i {
            // Typed for a sheet that is not on screen, the coordinates are the sheet's, whatever
            // coordinate system the space on screen has.
            Input::Point(p) if p.is_finite() && self.on_layout(s) && !self.sheet_shown(s) => Ok(s.input_ucs().to_ucs(*p)),
            Input::Point(p) if p.is_finite() => Ok(*p),
            Input::Enter => Ok(default),
            _ => Err(refuse("Requires a point.")),
        }
    }

    /// Whether lineweights are plotted: answered, else the page setup's, else yes.
    fn lineweights(&self, s: &Session) -> bool {
        self.a.lineweights.unwrap_or_else(|| self.page(s).is_none_or(|p| p.lineweights))
    }

    /// The file extension of what the device writes.
    fn extension(&self, s: &Session) -> &'static str {
        self.device(s).map_or("pdf", |d| d.output.as_str())
    }

    /// The file Enter plots to: `<drawing>-<tab>.<type>` beside the drawing (in the working
    /// folder for a drawing never saved).
    fn default_path(&self, s: &Session) -> String {
        let tab = self.tab(s).unwrap_or_else(|| MODEL.into());
        // A layout name from a file may hold path separators; the suggestion is one file name.
        let tab: String = tab.chars().map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '_' } else { c }).collect();
        let st = s.try_state();
        let saved = st.and_then(|st| st.path.clone());
        let stem = |p: &str| std::path::Path::new(p).file_stem().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.is_empty());
        let drawing = saved.as_deref().and_then(stem).or_else(|| st.and_then(|st| stem(&st.title))).unwrap_or_else(|| "Drawing".into());
        let file = format!("{drawing}-{tab}.{}", self.extension(s));
        match saved {
            Some(p) => std::path::Path::new(&p).with_file_name(file).to_string_lossy().into_owned(),
            None => file,
        }
    }

    /// The tab called `name`: `Model` (-PLOT only) or a layout, as the drawing spells it.
    fn tab_named(&self, s: &Session, name: &str) -> Result<String> {
        if name.eq_ignore_ascii_case(MODEL) {
            return match self.form {
                Form::Plot => Ok(MODEL.into()),
                Form::PageSetup => Err(refuse("Model space page setups are not stored yet: name a layout.")),
            };
        }
        s.doc()?.layout(name).map(|l| l.name.clone()).ok_or_else(|| refuse(format!("No layout named \"{name}\".")))
    }

    /// `?` at the layout question: the tabs, in tab order.
    fn list_layouts(&self, s: &mut Session) -> Result<()> {
        let mut ls: Vec<_> = s.doc()?.layouts.iter().map(|l| (l.tab_order, l.name.clone())).collect();
        ls.sort();
        if self.form == Form::Plot {
            s.echo(format!("Layout: {MODEL}"));
        }
        for (_, n) in ls {
            s.echo(format!("Layout: {n}"));
        }
        Ok(())
    }

    /// `?` at the paper question: the device's papers, or the standard sizes without a device.
    fn list_papers(&self, s: &mut Session) {
        let names: Vec<String> = match self.device(s) {
            Some(d) => d.papers.iter().map(|p| p.name.clone()).collect(),
            None => cadcraft_render::PAPER_SIZES.iter().map(|p| p.name.to_string()).collect(),
        };
        for n in names {
            s.echo(format!("Paper: {n}"));
        }
    }

    /// The paper called `name` on the device (or among the standard sizes without one), as
    /// spelled there.
    fn paper_named(&self, s: &Session, name: &str) -> Result<String> {
        let found = match self.device(s) {
            Some(d) => device_paper(&d, name).map(|p| p.name.clone()),
            None => cadcraft_render::paper_size(name).map(|p| p.name.to_string()),
        };
        found.ok_or_else(|| refuse(format!("No paper size named \"{name}\" (enter ? for a list).")))
    }

    /// The model space view called `name` as a plot window.
    fn view_window(s: &Session, name: &str) -> Result<Area> {
        let d = s.doc()?;
        let v = d
            .views
            .iter()
            .find(|v| v.layout.is_none() && v.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| refuse(format!("No model space view named \"{name}\".")))?;
        if v.twist.abs() > 1e-9 {
            return Err(refuse(format!("View \"{}\" is twisted: plotting a twisted view is not available yet.", v.name)));
        }
        let half = Vec2::new(v.width / 2.0, v.height / 2.0);
        let w = Bounds2::new(v.center - half, v.center + half);
        if !(w.min.is_finite() && w.max.is_finite() && w.width() > 1e-9 && w.height() > 1e-9) {
            return Err(refuse(format!("View \"{}\" has no area.", v.name)));
        }
        // A named view is its own rectangle, whatever twist the screen has now.
        Ok(Area::Window(w.min, w.max, 0.0))
    }

    /// The question after the one just answered; `None` after the last one.
    fn next(&self, s: &Session) -> Option<Ask> {
        let plot = self.form == Form::Plot;
        Some(match self.ask {
            Ask::Detailed => Ask::Layout,
            Ask::Layout if plot && !self.detailed => Ask::SetupName,
            Ask::Layout | Ask::SetupName => Ask::Device,
            // A system printer prints: there is no file to name.
            Ask::Device if plot && !self.detailed && self.printer(s) => Ask::Save,
            Ask::Device if plot && !self.detailed => Ask::File,
            Ask::Device => Ask::Paper,
            Ask::Paper => Ask::Units,
            Ask::Units => Ask::Orientation,
            Ask::Orientation => Ask::UpsideDown,
            Ask::UpsideDown => Ask::Area,
            Ask::WindowFirst => Ask::WindowSecond(Vec2::ZERO),
            Ask::Area | Ask::WindowSecond(_) | Ask::View => Ask::Scale,
            Ask::Scale => Ask::Offset,
            Ask::Offset => Ask::Styles,
            Ask::Styles => Ask::Table,
            Ask::Table => Ask::Lineweights,
            Ask::Lineweights if self.on_layout(s) => Ask::ScaleLineweights,
            Ask::Lineweights => Ask::Shade,
            Ask::ScaleLineweights => Ask::PaperSpaceFirst,
            Ask::PaperSpaceFirst => Ask::HidePaperSpace,
            Ask::HidePaperSpace | Ask::Shade if plot && self.printer(s) => Ask::Save,
            Ask::HidePaperSpace | Ask::Shade if plot => Ask::File,
            Ask::HidePaperSpace | Ask::Shade => return None,
            Ask::File => Ask::Save,
            Ask::Save => Ask::Proceed,
            Ask::Proceed => return None,
        })
    }

    /// The `pagesetup` parameters that store the answers on the layout. A setting not asked (the
    /// short form) or left at a default that is the page's own is not sent, so the page keeps it.
    fn setup_params(&self, s: &Session) -> Value {
        let mut o = Map::new();
        if let Some(tab) = self.tab(s) {
            o.insert("layout".into(), json!(tab));
        }
        let page = self.page(s);
        if let Some(d) = &self.a.device
            && !page.as_ref().is_some_and(|p| p.device.eq_ignore_ascii_case(d))
        {
            o.insert("device".into(), json!(d));
        }
        if !self.detailed {
            return Value::Object(o);
        }
        if let Some(p) = self.paper_to_send(s) {
            o.insert("paper".into(), json!(p));
        }
        o.insert("landscape".into(), json!(self.landscape(s)));
        // The units answered, and the units Enter took when they are not the ones the page
        // would be left with: the scale below is in the units the question showed.
        let mm = self.millimeters(s);
        if self.a.millimeters.is_some() || page.as_ref().is_some_and(|p| self.implicit_millimeters(s, p) != mm) {
            o.insert("paperUnits".into(), json!(if mm { "mm" } else { "inches" }));
        }
        for (k, v) in layout_area_params(self.a.area) {
            o.insert(k.into(), v);
        }
        // A sheet keeps its centre flag. Only Window and Extents use it.
        if self.edits_layout_offset(s)
            && let Some(Offset::At(x, y)) = self.a.offset
        {
            let unit = self.unit_mm(s);
            o.insert("plotOffset".into(), json!([x * unit, y * unit]));
        }
        for (k, v) in self.placement_params(s, "plotOffset") {
            o.insert(k.into(), v);
        }
        match self.scale(s) {
            Scale::Fit => {
                o.insert("scaleToFit".into(), json!(true));
            }
            Scale::Ratio(r) => {
                o.insert("scaleToFit".into(), json!(false));
                o.insert("scale".into(), json!(r));
            }
        }
        if self.a.styles == Some(false) {
            o.insert("plotStyleTable".into(), json!(NO_DEVICE));
        } else if let Some(t) = &self.a.table {
            o.insert("plotStyleTable".into(), json!(t));
        }
        if let Some(l) = self.a.lineweights {
            o.insert("lineweights".into(), json!(l));
        }
        Value::Object(o)
    }

    /// The `plot` parameters of the answers, but for a scale ratio, which needs the sheet's
    /// units ([`PlotM::run_plot`]). The short form sends the tab, the device and the file: the
    /// rest is the page setup's.
    fn plot_params(&self, s: &Session) -> Value {
        let mut o = Map::new();
        o.insert("layout".into(), json!(self.tab(s).unwrap_or_else(|| MODEL.into())));
        o.insert("device".into(), json!(self.device_name(s)));
        if !self.printer(s) {
            o.insert("path".into(), json!(self.a.path.clone().unwrap_or_else(|| self.default_path(s))));
        }
        if !self.detailed {
            return Value::Object(o);
        }
        if let Some(p) = self.paper_to_send(s) {
            o.insert("paper".into(), json!(p));
        }
        o.insert("landscape".into(), json!(self.landscape(s)));
        if let Some(m) = self.turned_margins(s) {
            o.insert("margins".into(), json!(m));
        }
        let unit = self.unit_mm(s);
        if !self.on_layout(s) {
            let (area, window) = match self.a.area.unwrap_or(Area::Display) {
                Area::Extents => ("extents", None),
                Area::Limits => ("limits", None),
                Area::Window(a, b, twist) => {
                    o.insert("twist".into(), json!(twist));
                    ("window", Some(json!([[a.x, a.y], [b.x, b.y]])))
                }
                Area::Display | Area::Layout => ("display", None),
            };
            o.insert("plotArea".into(), json!(area));
            if let Some(w) = window {
                o.insert("window".into(), w);
            }
            match self.offset(s) {
                Offset::Center => {
                    o.insert("center".into(), json!(true));
                }
                Offset::At(x, y) => {
                    o.insert("center".into(), json!(false));
                    o.insert("offset".into(), json!([x * unit, y * unit]));
                }
            }
        } else {
            for (k, v) in layout_area_params(self.a.area) {
                o.insert(k.into(), v);
            }
            // Only Window and Extents accept a one-off placement.
            for (k, v) in self.placement_params(s, "offset") {
                o.insert(k.into(), v);
            }
        }
        o.insert("fit".into(), json!(self.scale(s) == Scale::Fit));
        if self.a.styles == Some(false) {
            o.insert("plotStyleTable".into(), json!(NO_DEVICE));
        } else if let Some(t) = &self.a.table {
            o.insert("plotStyleTable".into(), json!(t));
        }
        o.insert("lineweights".into(), json!(self.lineweights(s)));
        Value::Object(o)
    }

    /// Whether the output device is a system printer: the plot is printed, not written to a file.
    fn printer(&self, s: &Session) -> bool {
        self.device(s).is_some_and(|d| d.system)
    }

    /// Plot with the answers through the `plot` command's body; returns what it did, as the
    /// command says: the job a system printer was sent, or the file written.
    fn run_plot(&self, s: &mut Session, tab: &str) -> Result<String> {
        let params = self.plot_params(s);
        let mut opts = plot_options(s, &params, "plot")?;
        // The plotter's scale is in the sheet's own units per drawing unit: a layout's paper
        // units, or on the Model tab the units of the paper as the plotter reads it.
        if self.detailed
            && let Scale::Ratio(r) = self.scale(s)
        {
            let d = s.doc()?;
            let sheet = match self.page(s) {
                Some(p) => cadcraft_render::paper::page_unit_mm(d, &p),
                None => model_sheet_unit_mm(d, &opts),
            };
            if let Some(o) = opts.as_object_mut() {
                o.insert("scale".into(), json!(r * self.unit_mm(s) / sheet));
            }
        }
        let r = super::run_plot(s, &opts, "plot")?;
        if let (Some(printer), Some(job)) = (r.get("printer").and_then(Value::as_str), r.get("job").and_then(Value::as_str)) {
            return Ok(format!("Sent {tab} to {printer} (job {job})"));
        }
        Ok(format!("Plotted {tab} to {}", r.get("path").and_then(Value::as_str).unwrap_or_default()))
    }

    /// Every question is answered: plot, store, or both. A plot that fails stores nothing.
    fn finish(&self, s: &mut Session) -> Result<Step> {
        let tab = self.tab(s).unwrap_or_else(|| MODEL.into());
        if self.form == Form::Plot && self.proceed {
            match self.run_plot(s, &tab) {
                Ok(done) => s.echo(done),
                Err(e) => {
                    s.echo(told(e));
                    return Ok(Step::Done);
                }
            }
        }
        if self.form == Form::PageSetup || self.a.save {
            if let Some(why) = super::super::blocks::bedit::refused_layout_edit_in_editor(s) {
                s.echo(why);
            } else {
                match super::run_pagesetup(s, &self.setup_params(s)) {
                    Ok(_) => s.echo(format!("Page setup of layout \"{tab}\" saved.")),
                    Err(e) => s.echo(told(e)),
                }
            }
        }
        Ok(Step::Done)
    }
}

impl Interactive for PlotM {
    /// The command's name as typed.
    fn name(&self) -> &'static str {
        match self.form {
            Form::Plot => "-PLOT",
            Form::PageSetup => "-PAGESETUP",
        }
    }

    /// The question being asked, with the default Enter takes.
    fn prompt(&self, s: &Session) -> Prompt {
        let yes_no_q = |q: &str, default: bool| Prompt::new(q, KW).kw(YES_NO).default(yes_no_text(default));
        let layout = self.on_layout(s);
        let units = if self.millimeters(s) { "millimeters" } else { "inches" };
        match self.ask {
            Ask::Detailed => yes_no_q("Use the detailed configuration?", false),
            Ask::Layout => {
                let p =
                    Prompt::new(if self.form == Form::Plot { "Enter layout to plot or [?]" } else { "Enter layout to set up or [?]" }, Accept::TEXT);
                match self.tab(s) {
                    Some(t) => p.default(t),
                    None => p,
                }
            }
            Ask::SetupName => Prompt::new("Enter page setup to plot with", Accept::TEXT).default(""),
            Ask::Device => Prompt::new("Enter output device or [?]", Accept::TEXT).default(self.device_name(s)),
            Ask::Paper => {
                let p = Prompt::new("Enter paper size or [?]", Accept::TEXT);
                match self.paper_name(s) {
                    Some(n) => p.default(n),
                    None => p,
                }
            }
            Ask::Units => Prompt::new("Which paper units?", KW).kw(&["Inches", "Millimeters"]).default(if self.millimeters(s) {
                "Millimeters"
            } else {
                "Inches"
            }),
            Ask::Orientation => Prompt::new("Which drawing orientation?", KW).kw(&["Portrait", "Landscape"]).default(if self.landscape(s) {
                "Landscape"
            } else {
                "Portrait"
            }),
            Ask::UpsideDown => yes_no_q("Plot upside down?", false),
            Ask::Area if layout => {
                // -PLOT shows what the plot covers; -PAGESETUP what the page setup stores.
                let stored = self.stored_area(s);
                let shown = match self.form {
                    Form::Plot => self.plotted_area(s),
                    Form::PageSetup => {
                        ["Display", "Extents", "Layout", "View", "Window"].into_iter().find(|k| k.eq_ignore_ascii_case(&stored)).unwrap_or("Layout")
                    }
                };
                Prompt::new("Which plot area?", KW).kw(&["Display", "Extents", "Layout", "View", "Window"]).default(shown)
            }
            Ask::Area => Prompt::new("Which plot area?", KW).kw(&["Display", "Extents", "Limits", "View", "Window"]).default("Display"),
            Ask::WindowFirst => {
                Prompt::new("Specify lower left corner of window", Accept::POINT).default(self.corner_text(s, self.default_corners(s)[0]))
            }
            Ask::WindowSecond(_) => {
                Prompt::new("Specify upper right corner of window", Accept::POINT).default(self.corner_text(s, self.default_corners(s)[1]))
            }
            Ask::View => Prompt::new("Enter view name", Accept::TEXT),
            Ask::Scale => {
                let default = match self.scale(s) {
                    Scale::Fit => "Fit".to_string(),
                    Scale::Ratio(r) => ratio_text(r),
                };
                Prompt::new(format!("Enter plot scale (plotted {units}=drawing units)"), VALUE).kw(&["Fit"]).default(default)
            }
            Ask::Offset => {
                let default = match self.offset(s) {
                    Offset::Center => "Center".to_string(),
                    Offset::At(x, y) => format!("{},{}", number_text(x), number_text(y)),
                };
                let p = Prompt::new(format!("Enter plot offset in {units} (x,y)"), VALUE).default(default);
                // Only a window or extents can be centred on a layout.
                if layout && !self.places_area(s) { p } else { p.kw(&["Center"]) }
            }
            Ask::Styles => yes_no_q("Plot with plot styles?", true),
            Ask::Table => {
                let stored = self.a.table.clone().or_else(|| self.page(s).map(|p| p.plot_style_table)).unwrap_or_default();
                Prompt::new("Enter plot style table or [?] (. for none)", Accept::TEXT).default(stored)
            }
            Ask::Lineweights => yes_no_q("Plot with lineweights?", self.lineweights(s)),
            Ask::ScaleLineweights => yes_no_q("Scale the lineweights with the plot scale?", false),
            Ask::Shade => Prompt::new("Which shade plot setting?", KW)
                .kw(&["Asdisplayed", "Wireframe", "Hidden", "Visualstyles", "Rendered"])
                .default("Asdisplayed"),
            Ask::PaperSpaceFirst => yes_no_q("Plot paper space first?", false),
            Ask::HidePaperSpace => yes_no_q("Hide paper space objects?", false),
            Ask::File => Prompt::new("Enter output file name", Accept::TEXT).default(self.default_path(s)),
            Ask::Save => yes_no_q("Save these changes to the page setup?", false),
            Ask::Proceed => yes_no_q("Go ahead with the plot?", true),
        }
    }

    /// One answer: kept and the next question asked, or refused with a message so the same
    /// question is asked again; after the last one the plot or the page setup runs.
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if i == Input::Cancel {
            return Ok(Step::Cancel);
        }
        let text = typed(&i);
        match self.ask {
            Ask::Detailed => self.detailed = yes_no(&i, false)?,
            Ask::Layout => {
                if text.as_deref() == Some("?") {
                    self.list_layouts(s)?;
                    return Ok(Step::Continue);
                }
                let name = text.or_else(|| self.tab(s)).ok_or_else(|| refuse("Requires a layout name."))?;
                self.a.layout = Some(self.tab_named(s, &name)?);
            }
            Ask::SetupName => {
                if text.is_some() {
                    return Err(refuse("Named page setups are not available yet: press Enter for none."));
                }
            }
            Ask::Device => {
                match text.as_deref() {
                    Some("?") => {
                        s.echo(format!("Device: {NO_DEVICE}"));
                        for n in device_names() {
                            s.echo(format!("Device: {n}"));
                        }
                        return Ok(Step::Continue);
                    }
                    Some(t) if t.eq_ignore_ascii_case(NO_DEVICE) => self.a.device = Some(NO_DEVICE.into()),
                    Some(t) => {
                        let d = named_device(t).ok_or_else(|| refuse(format!("No output device named \"{t}\" (enter ? for a list).")))?;
                        self.a.device = Some(d.name);
                    }
                    // The layout's device: a printer it names is waited for, as a typed one is.
                    None => {
                        let _ = named_device(&self.device_name(s));
                    }
                }
                // A plot needs a device; a page setup may have none.
                if self.form == Form::Plot && self.device(s).is_none() {
                    s.echo(format!("The device \"{}\" cannot plot: name an output device.", self.device_name(s)));
                    return Ok(Step::Done);
                }
            }
            Ask::Paper => match text.as_deref() {
                Some("?") => {
                    self.list_papers(s);
                    return Ok(Step::Continue);
                }
                Some(t) => self.a.paper = Some(self.paper_named(s, t)?),
                None => {}
            },
            Ask::Units => {
                if let Some(k) = keyword(&i)? {
                    self.a.millimeters = Some(k == "Millimeters");
                }
            }
            Ask::Orientation => {
                if let Some(k) = keyword(&i)? {
                    self.a.landscape = Some(k == "Landscape");
                }
            }
            Ask::UpsideDown => {
                if yes_no(&i, false)? {
                    return Err(refuse("Plotting upside down is not available yet."));
                }
            }
            Ask::Area if self.on_layout(s) => match keyword(&i)? {
                // Enter keeps the area shown, with the stored window's corners.
                None => {}
                Some("Layout") => self.a.area = Some(Area::Layout),
                Some("Window") => {
                    self.ask = Ask::WindowFirst;
                    return Ok(Step::Continue);
                }
                Some("Extents") if self.form == Form::Plot && self.extension(s) == "svg" => {
                    return Err(refuse("An SVG plot of a layout shows its whole sheet or a window, not its extents."));
                }
                Some("Extents") => self.a.area = Some(Area::Extents),
                // A page setup from a file can store another area, and keeps it.
                Some(k) if self.form == Form::PageSetup && k.eq_ignore_ascii_case(&self.stored_area(s)) => {}
                Some(k) => return Err(refuse(format!("{k} is not available for a layout yet: answer Layout, Extents or Window."))),
            },
            Ask::Area => match keyword(&i)? {
                Some("Window") => {
                    self.ask = Ask::WindowFirst;
                    return Ok(Step::Continue);
                }
                Some("View") => {
                    self.ask = Ask::View;
                    return Ok(Step::Continue);
                }
                Some("Extents") => self.a.area = Some(Area::Extents),
                k => {
                    // The limits or the view (also Enter's) may have no area: `plot` refuses
                    // that at the end, so it is told here.
                    let (area, name) = if k == Some("Limits") { (Area::Limits, "limits") } else { (Area::Display, "display") };
                    super::plot_window(s, &json!({ "plotArea": name }), "plot", &Space::Model).map_err(|e| refuse(told(e)))?;
                    if k.is_some() {
                        self.a.area = Some(area);
                    }
                }
            },
            Ask::WindowFirst => {
                self.ask = Ask::WindowSecond(self.corner(s, &i, self.default_corners(s)[0])?);
                return Ok(Step::Continue);
            }
            Ask::WindowSecond(a) if self.on_layout(s) => {
                let b = self.corner(s, &i, self.default_corners(s)[1])?;
                let w = sheet_window(a, b, if self.sheet_shown(s) { screen_twist(s) } else { 0.0 });
                if !has_area(&w, 0.0) {
                    return Err(refuse("The window needs a width and a height."));
                }
                self.a.area = Some(Area::Window(w.min, w.max, 0.0));
            }
            Ask::WindowSecond(a) => {
                // The picked corners and the twist of the view they were picked in, kept as they
                // are: the window is square to that view, and `plot` rules on its area (#3401).
                let (b, twist) = (self.corner(s, &i, Vec2::ZERO)?, screen_twist(s).to_degrees());
                let window = json!({ "plotArea": "window", "window": [[a.x, a.y], [b.x, b.y]], "twist": twist });
                super::plot_window(s, &window, "plot", &Space::Model).map_err(|_| refuse("The window needs a width and a height."))?;
                self.a.area = Some(Area::Window(a, b, twist));
            }
            Ask::View => {
                let name = text.ok_or_else(|| refuse("Requires a view name."))?;
                self.a.area = Some(Self::view_window(s, &name)?);
            }
            Ask::Scale => match &i {
                Input::Enter => {}
                Input::Keyword(_) => self.a.scale = Some(Scale::Fit),
                Input::Text(t) => {
                    let r = parse_ratio(t).ok_or_else(|| refuse("Requires a scale as plotted units=drawing units, such as 1=50, or Fit."))?;
                    self.a.scale = Some(Scale::Ratio(r));
                }
                _ => return Err(refuse("Requires a scale as plotted units=drawing units, such as 1=50, or Fit.")),
            },
            Ask::Offset => match &i {
                Input::Enter => {}
                Input::Keyword(_) => self.a.offset = Some(Offset::Center),
                Input::Text(t) => {
                    let (x, y) = parse_offset(t).ok_or_else(|| refuse("Requires an offset as x,y."))?;
                    if self.center_only(s) {
                        return Err(refuse("An SVG plot of model space keeps its extents view: only Center is available."));
                    }
                    let unit = self.unit_mm(s);
                    if self.on_layout(s)
                        && !self.places_area(s)
                        && !self.edits_layout_offset(s)
                        && let Offset::At(a, b) = self.offset(s)
                    {
                        // The displayed value can be rounded, especially in inches. Keep the exact stored pair.
                        let same = |v, saved| v == saved || number_text(saved).parse::<f64>() == Ok(v);
                        if !same(x, a) || !same(y, b) {
                            return Err(refuse(format!("This sheet can only plot at the offset {},{}.", number_text(a), number_text(b))));
                        }
                    } else if (x * unit).abs() > MAX_OFFSET_MM || (y * unit).abs() > MAX_OFFSET_MM {
                        return Err(refuse("The offset is too large."));
                    }
                    self.a.offset = Some(Offset::At(x, y));
                }
                _ => return Err(refuse("Requires an offset as x,y.")),
            },
            Ask::Styles => self.a.styles = Some(yes_no(&i, true)?),
            Ask::Table => match text.as_deref() {
                Some("?") => {
                    for n in cadcraft_doc::plot_style_table_names(s.doc()?) {
                        s.echo(format!("Plot style table: {n}"));
                    }
                    return Ok(Step::Continue);
                }
                Some(t) if t == "." || cadcraft_doc::no_plot_style_table(t) => self.a.table = Some(NO_DEVICE.into()),
                Some(t) => match cadcraft_doc::plot_style_table(s.doc()?, t) {
                    Some(table) => self.a.table = Some(table.name),
                    // A table that is not there ends the command; nothing was plotted or stored.
                    None => {
                        s.echo(format!("No plot style table named \"{t}\": nothing was plotted or saved."));
                        return Ok(Step::Done);
                    }
                },
                None => {}
            },
            Ask::Lineweights => self.a.lineweights = Some(yes_no(&i, self.lineweights(s))?),
            Ask::ScaleLineweights => {
                if yes_no(&i, false)? {
                    return Err(refuse("Scaling lineweights with the plot scale is not available yet."));
                }
            }
            Ask::Shade => {
                if !matches!(keyword(&i)?, None | Some("Asdisplayed" | "Wireframe")) {
                    return Err(refuse("Hidden, shaded and rendered plots are not available yet: the plot is drawn as displayed."));
                }
            }
            Ask::PaperSpaceFirst => {
                if yes_no(&i, false)? {
                    return Err(refuse("Plotting paper space first is not available yet."));
                }
            }
            Ask::HidePaperSpace => {
                if yes_no(&i, false)? {
                    return Err(refuse("Hiding paper space objects is not available yet."));
                }
            }
            Ask::File => {
                let path = text.unwrap_or_else(|| self.default_path(s));
                // A name without a file type gets the type the device writes.
                let path = if std::path::Path::new(&path).extension().is_some() { path } else { format!("{path}.{}", self.extension(s)) };
                // A type the device does not write is refused by `plot`: told here, so only this
                // question is answered again.
                if let Some(why) = self.device(s).and_then(|d| path_refusal(&d, &path)) {
                    return Err(refuse(why));
                }
                self.a.path = Some(path);
            }
            Ask::Save => {
                let save = yes_no(&i, false)?;
                if save && !self.on_layout(s) {
                    return Err(refuse("Model space page setups are not stored yet."));
                }
                if save && let Some(why) = super::super::blocks::bedit::refused_layout_edit_in_editor(s) {
                    return Err(refuse(why));
                }
                self.a.save = save;
            }
            Ask::Proceed => self.proceed = yes_no(&i, true)?,
        }
        match self.next(s) {
            Some(ask) => {
                self.ask = ask;
                Ok(Step::Continue)
            }
            None => self.finish(s),
        }
    }
}
